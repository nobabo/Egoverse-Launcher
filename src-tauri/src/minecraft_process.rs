use crate::*;
use std::process::ExitStatus;

struct MinecraftLogFilter {
    include_current_entry: bool,
}

impl MinecraftLogFilter {
    fn new() -> Self {
        Self {
            include_current_entry: true,
        }
    }

    fn should_include(&mut self, line: &str) -> bool {
        if let Some(level) = minecraft_log_level(line) {
            self.include_current_entry = matches!(level, "ERROR" | "FATAL");
        }

        self.include_current_entry
    }
}

fn minecraft_log_level(line: &str) -> Option<&str> {
    let (_, thread_and_level) = line.split_once("] [")?;
    let header_end = thread_and_level.find("]: ")?;
    let (_, level) = thread_and_level[..header_end].rsplit_once('/')?;

    (!level.is_empty() && level.bytes().all(|byte| byte.is_ascii_uppercase())).then_some(level)
}

const MAX_PROCESS_LOG_BYTES: usize = 16 * 1024 * 1024;
const PROCESS_EXIT_LOG_RESERVE_BYTES: usize = 1024;
const MAX_PROCESS_OUTPUT_BYTES: usize = MAX_PROCESS_LOG_BYTES - PROCESS_EXIT_LOG_RESERVE_BYTES;
const MAX_PROCESS_LOG_LINE_BYTES: usize = 64 * 1024;

struct LimitedLogWriter<W> {
    writer: W,
    remaining: usize,
}

fn copy_process_log<R: io::BufRead, W: Write>(
    mut reader: R,
    writer: &Mutex<LimitedLogWriter<W>>,
    secrets: &[String],
    preserve_raw: bool,
) {
    let mut filter = MinecraftLogFilter::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let read = io::BufRead::read_until(
            &mut reader
                .by_ref()
                .take((MAX_PROCESS_LOG_LINE_BYTES + 1) as u64),
            b'\n',
            &mut bytes,
        );
        match read {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let mut line = if bytes.len() > MAX_PROCESS_LOG_LINE_BYTES {
            if bytes.last() != Some(&b'\n') && reader.skip_until(b'\n').is_err() {
                break;
            }
            "[launcher] oversized log line omitted\n".to_string()
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let include =
            filter.should_include(&line) || (preserve_raw && minecraft_log_level(&line).is_none());
        if !include {
            continue;
        }
        for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
            line = line.replace(secret, "[REDACTED]");
        }
        let Ok(mut output) = writer.lock() else { break };
        if line.len() <= output.remaining {
            if output.writer.write_all(line.as_bytes()).is_err() {
                break;
            }
            output.remaining -= line.len();
        } else {
            // Keep draining the process pipes after the storage budget is exhausted.
            output.remaining = 0;
        }
    }
}

fn spawn_filtered_log_reader<R>(
    reader: R,
    writer: Arc<Mutex<LimitedLogWriter<File>>>,
    secrets: Arc<Vec<String>>,
    preserve_raw: bool,
) -> std::thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    std::thread::spawn(move || {
        copy_process_log(io::BufReader::new(reader), &writer, &secrets, preserve_raw);
    })
}

pub(crate) fn capture_filtered_minecraft_logs(
    child: &mut Child,
    log_file: File,
    secrets: Vec<String>,
) -> Vec<std::thread::JoinHandle<()>> {
    let writer = Arc::new(Mutex::new(LimitedLogWriter {
        writer: log_file,
        remaining: MAX_PROCESS_OUTPUT_BYTES,
    }));
    let secrets = Arc::new(secrets);
    let mut readers = Vec::with_capacity(2);
    if let Some(stdout) = child.stdout.take() {
        readers.push(spawn_filtered_log_reader(
            stdout,
            Arc::clone(&writer),
            Arc::clone(&secrets),
            false,
        ));
    }
    if let Some(stderr) = child.stderr.take() {
        readers.push(spawn_filtered_log_reader(stderr, writer, secrets, true));
    }
    readers
}

pub(crate) struct MinecraftProcessContext {
    pub(crate) log_path: PathBuf,
    pub(crate) game_directory: PathBuf,
    pub(crate) started_at: SystemTime,
    pub(crate) secrets: Vec<String>,
}

const MAX_CRASH_REPORT_BYTES: u64 = 64 * 1024;

fn recent_minecraft_crash_report(context: &MinecraftProcessContext) -> Option<(PathBuf, String)> {
    let path = fs::read_dir(context.game_directory.join("crash-reports"))
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("crash-") && name.ends_with("-client.txt")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(modified, _)| *modified >= context.started_at)
        .max_by_key(|(modified, _)| *modified)?
        .1;
    let mut bytes = Vec::new();
    File::open(&path)
        .ok()?
        .take(MAX_CRASH_REPORT_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let mut report = String::from_utf8_lossy(&bytes).into_owned();
    if !report.starts_with("---- Minecraft Crash Report ----") {
        return None;
    }
    for secret in context.secrets.iter().filter(|secret| !secret.is_empty()) {
        report = report.replace(secret, "[REDACTED]");
    }
    Some((path, report))
}

fn minecraft_crash_summary(report: &str) -> String {
    let mut lines = report
        .lines()
        .skip_while(|line| !line.starts_with("Description:"));
    let description = lines.next().unwrap_or_default();
    let exception = lines
        .find(|line| !line.trim().is_empty())
        .unwrap_or(description);
    let cause = lines
        .take_while(|line| !line.starts_with("A detailed walkthrough"))
        .filter(|line| line.starts_with("Caused by: "))
        .last();
    let summary = match cause {
        Some(cause) => format!("{exception}\n{cause}"),
        None => exception.to_string(),
    };
    summary.chars().take(2048).collect()
}

fn append_minecraft_diagnostics(
    context: &MinecraftProcessContext,
    exit_log: &Value,
    crash_report: Option<&str>,
) {
    let Ok(mut file) = OpenOptions::new().append(true).open(&context.log_path) else {
        return;
    };
    let Ok(metadata) = file.metadata() else {
        return;
    };
    let remaining =
        MAX_PROCESS_LOG_BYTES.saturating_sub(usize::try_from(metadata.len()).unwrap_or(usize::MAX));
    let exit_line = format!("\n[launcher] Minecraft process result {exit_log}\n");
    if exit_line.len() > remaining || file.write_all(exit_line.as_bytes()).is_err() {
        return;
    }

    if let Some(report) = crash_report {
        let diagnostic = format!("\n[launcher] Minecraft crash report\n{report}\n");
        let limit = (remaining - exit_line.len()).min(diagnostic.len());
        let prefix = &diagnostic.as_bytes()[..limit];
        let limit = std::str::from_utf8(prefix)
            .map(|text| text.len())
            .unwrap_or_else(|error| error.valid_up_to());
        let _ = file.write_all(&prefix[..limit]);
    }
}

fn record_minecraft_process_exit(
    context: &MinecraftProcessContext,
    process_id: u32,
    ended_at_ms: i64,
    wait_result: &io::Result<ExitStatus>,
    termination_requested: bool,
) -> Value {
    let exit_status = wait_result.as_ref().ok();
    let wait_error = wait_result.as_ref().err();
    let abnormal_exit =
        !termination_requested && exit_status.is_some_and(|status| !status.success());
    let crash_report = if abnormal_exit {
        recent_minecraft_crash_report(context)
    } else {
        None
    };
    let exit_code = exit_status.and_then(ExitStatus::code);
    let exit_log = json!({
        "endedAtMs": ended_at_ms,
        "processId": process_id,
        "exitCode": exit_code,
        "processStatus": exit_status.map(ToString::to_string),
        "terminationRequested": termination_requested,
        "waitErrorKind": wait_error.map(|error| format!("{:?}", error.kind())),
        "waitOsError": wait_error.and_then(io::Error::raw_os_error),
        "crashReportFound": crash_report.is_some()
    });
    append_minecraft_diagnostics(
        context,
        &exit_log,
        crash_report.as_ref().map(|(_, report)| report.as_str()),
    );

    let mut payload = json!({
        "stage": "game-ended",
        "label": "게임 종료",
        "progress": 1.0,
        "processId": process_id,
        "terminationRequested": termination_requested,
        "logPath": launcher_storage_relative_path(&context.log_path)
    });
    if let Some(error) = wait_error {
        payload["errorDetail"] = Value::String(error.to_string());
    } else {
        payload["exitCode"] = json!(exit_code);
    }
    if let Some((path, report)) = crash_report {
        payload["errorDetail"] = Value::String(minecraft_crash_summary(&report));
        payload["crashReportPath"] = Value::String(
            launcher_storage_relative_path(&path).unwrap_or_else(|| display_path(&path)),
        );
    }

    payload
}

pub(crate) fn monitor_game_process(
    app: tauri::AppHandle,
    mut child: Child,
    process_id: u32,
    context: MinecraftProcessContext,
    log_readers: Vec<std::thread::JoinHandle<()>>,
    profile_lock: File,
) {
    tauri::async_runtime::spawn_blocking(move || {
        let wait_result = child.wait();
        let ended_at_ms = now_ms();
        drop(profile_lock);
        for reader in log_readers {
            let _ = reader.join();
        }
        let termination_requested = GAME_TERMINATION_REQUESTED.swap(false, Ordering::SeqCst);
        GAME_PROCESS_ID.store(0, Ordering::SeqCst);
        focus_launcher_window(&app);

        let payload = record_minecraft_process_exit(
            &context,
            process_id,
            ended_at_ms,
            &wait_result,
            termination_requested,
        );
        let _ = app.emit("launcher:launch-state-changed", payload);
    });
}

#[cfg(windows)]
pub(crate) fn terminate_process_tree(process_id: u32) -> Result<(), String> {
    let pid = process_id.to_string();
    let output = Command::new("taskkill.exe")
        .args(["/PID", &pid, "/T", "/F"])
        .output()
        .map_err(|error| {
            contextual_error("Minecraft 프로세스 종료 명령을 실행하지 못했습니다", error)
        })?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };

    Err(if detail.is_empty() {
        format!("Minecraft 프로세스를 종료하지 못했습니다. PID: {process_id}")
    } else {
        format!("Minecraft 프로세스를 종료하지 못했습니다. PID: {process_id}\n{detail}")
    })
}

#[cfg(not(windows))]
pub(crate) fn terminate_process_tree(process_id: u32) -> Result<(), String> {
    let pid = process_id.to_string();
    let output = Command::new("kill")
        .args(["-TERM", &pid])
        .output()
        .map_err(|error| {
            contextual_error("Minecraft 프로세스 종료 명령을 실행하지 못했습니다", error)
        })?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("Minecraft 프로세스를 종료하지 못했습니다. PID: {process_id}")
        } else {
            format!("Minecraft 프로세스를 종료하지 못했습니다. PID: {process_id}\n{stderr}")
        })
    }
}

pub(crate) fn terminate_launched_minecraft() -> Result<Value, String> {
    let process_id = GAME_PROCESS_ID.load(Ordering::SeqCst);

    if process_id == 0 {
        return Ok(json!({
            "ok": true,
            "mode": "not-running",
            "message": "런처로 실행 중인 Minecraft가 없습니다."
        }));
    }

    GAME_TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
    if let Err(error) = terminate_process_tree(process_id) {
        GAME_TERMINATION_REQUESTED.store(false, Ordering::SeqCst);
        return Err(error);
    }

    Ok(json!({
        "ok": true,
        "mode": "terminating",
        "message": "Minecraft 종료 명령을 보냈습니다.",
        "processId": process_id
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom};
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;

    fn test_exit_status(code: u8) -> ExitStatus {
        #[cfg(unix)]
        let raw = i32::from(code) << 8;
        #[cfg(windows)]
        let raw = u32::from(code);
        ExitStatus::from_raw(raw)
    }

    fn crash_context(name: &str) -> MinecraftProcessContext {
        let root = std::env::temp_dir().join(format!(
            "egoverse-crash-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("crash-reports")).unwrap();
        let log_path = root.join("process.log");
        fs::write(&log_path, "JVM warning\n").unwrap();
        MinecraftProcessContext {
            log_path,
            game_directory: root,
            started_at: UNIX_EPOCH + Duration::from_secs(1000),
            secrets: vec!["secret-token".to_string()],
        }
    }

    fn write_crash(
        context: &MinecraftProcessContext,
        name: &str,
        text: &str,
        seconds: u64,
    ) -> PathBuf {
        let path = context.game_directory.join("crash-reports").join(name);
        fs::write(&path, text).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
            .unwrap();
        path
    }

    #[test]
    fn javaw_crash_report_supplies_the_root_cause_and_redacts_tokens() {
        let context = crash_context("javaw");
        let report = "---- Minecraft Crash Report ----\nDescription: Initializing game\n\njava.lang.RuntimeException: entrypoint toadlib\n\tat example.Main.run(Main.java:1)\nCaused by: java.lang.NoClassDefFoundError: de/marhali/json5/Json5Element\nCaused by: java.lang.ClassNotFoundException: de.marhali.json5.Json5Element\n\nA detailed walkthrough\nSession: secret-token\n";
        write_crash(&context, "crash-old-client.txt", report, 999);
        let expected = write_crash(&context, "crash-new-client.txt", report, 1001);
        let (path, text) = recent_minecraft_crash_report(&context).unwrap();
        assert_eq!(path, expected);
        assert!(!text.contains("secret-token"));
        assert!(text.contains("[REDACTED]"));
        assert_eq!(minecraft_crash_summary(&text), "java.lang.RuntimeException: entrypoint toadlib\nCaused by: java.lang.ClassNotFoundException: de.marhali.json5.Json5Element");
        let payload =
            record_minecraft_process_exit(&context, 42, 1_002_000, &Ok(test_exit_status(1)), false);
        assert_eq!(payload["errorDetail"], minecraft_crash_summary(&text));
        let logged = fs::read_to_string(&context.log_path).unwrap();
        assert!(logged.contains("\"crashReportFound\":true"));
        assert!(logged.contains("Minecraft crash report"));
        assert!(logged.contains("Json5Element"));
        assert!(!logged.contains("secret-token"));
        fs::remove_dir_all(&context.game_directory).unwrap();
    }

    #[test]
    fn crash_diagnostics_ignore_previous_runs_and_bound_untrusted_reports() {
        let context = crash_context("bounds");
        write_crash(
            &context,
            "crash-old-client.txt",
            "---- Minecraft Crash Report ----",
            999,
        );
        write_crash(&context, "unrelated.txt", "not a crash", 1001);
        assert!(recent_minecraft_crash_report(&context).is_none());
        write_crash(&context, "crash-invalid-client.txt", "invalid report", 1001);
        assert!(recent_minecraft_crash_report(&context).is_none());
        let report = format!(
            "---- Minecraft Crash Report ----\nDescription: Initializing game\n\n{}",
            "가".repeat(100_000)
        );
        write_crash(&context, "crash-large-client.txt", &report, 1002);
        let (_, text) = recent_minecraft_crash_report(&context).unwrap();
        assert!(text.len() <= MAX_CRASH_REPORT_BYTES as usize + 3);
        assert_eq!(minecraft_crash_summary(&text).chars().count(), 2048);
        File::options()
            .write(true)
            .open(&context.log_path)
            .unwrap()
            .set_len(MAX_PROCESS_OUTPUT_BYTES as u64)
            .unwrap();
        record_minecraft_process_exit(&context, 42, 1_003_000, &Ok(test_exit_status(1)), false);
        let written_size = fs::metadata(&context.log_path).unwrap().len();
        assert!(
            (MAX_PROCESS_LOG_BYTES as u64 - 2..=MAX_PROCESS_LOG_BYTES as u64)
                .contains(&written_size)
        );
        assert!(fs::read_to_string(&context.log_path).is_ok());
        fs::remove_dir_all(&context.game_directory).unwrap();
    }

    #[test]
    fn process_result_is_saved_with_full_output_and_no_crash_report() {
        let context = crash_context("process-result");
        let cases = [
            (Ok(test_exit_status(0)), Some(0), false),
            (Ok(test_exit_status(47)), Some(47), false),
            #[cfg(windows)]
            (
                Ok(ExitStatus::from_raw(0xc000_0005)),
                Some(0xc000_0005_u32 as i32),
                false,
            ),
            (Ok(test_exit_status(1)), Some(1), true),
            (Err(io::Error::from_raw_os_error(5)), None, false),
        ];
        for (wait_result, exit_code, termination_requested) in cases {
            File::create(&context.log_path)
                .unwrap()
                .set_len(MAX_PROCESS_OUTPUT_BYTES as u64)
                .unwrap();
            record_minecraft_process_exit(
                &context,
                42,
                1_002_000,
                &wait_result,
                termination_requested,
            );

            let mut file = File::open(&context.log_path).unwrap();
            assert!(file.metadata().unwrap().len() <= MAX_PROCESS_LOG_BYTES as u64);
            file.seek(SeekFrom::Start(MAX_PROCESS_OUTPUT_BYTES as u64))
                .unwrap();
            let mut entry = String::new();
            file.read_to_string(&mut entry).unwrap();
            let diagnostic: Value = serde_json::from_str(
                entry
                    .strip_prefix("\n[launcher] Minecraft process result ")
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(diagnostic["exitCode"], json!(exit_code));
            assert_eq!(diagnostic["terminationRequested"], termination_requested);
            assert_eq!(diagnostic["crashReportFound"], false);
            assert_eq!(diagnostic["processId"], 42);
            assert_eq!(diagnostic["endedAtMs"], 1_002_000);
            assert_eq!(
                diagnostic["waitOsError"],
                json!(wait_result.as_ref().err().and_then(io::Error::raw_os_error))
            );
        }
        fs::remove_dir_all(&context.game_directory).unwrap();
    }

    #[test]
    fn captures_startup_failures_and_stderr_while_redacting_session_tokens() {
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 4096,
        });
        copy_process_log(io::Cursor::new(b"Unrecognized VM option 'bad'\nError: Could not create the Java Virtual Machine.\n"), &output, &[], false);
        copy_process_log(
            io::Cursor::new(b"[12:00:00] [main/INFO]: ignored\nException: token=secret-token\n"),
            &output,
            &["secret-token".to_string()],
            true,
        );
        let text = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert!(text.contains("Could not create the Java Virtual Machine"));
        assert!(text.contains("Exception: token=[REDACTED]"));
        assert!(!text.contains("secret-token"));
        assert!(!text.contains("ignored"));
    }

    #[test]
    fn oversized_lines_are_discarded_and_output_stays_bounded() {
        let mut input = vec![b'x'; MAX_PROCESS_LOG_LINE_BYTES + 20];
        input.extend_from_slice(b"\nError: usable diagnostic\n");
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 256,
        });
        copy_process_log(io::Cursor::new(input), &output, &[], true);
        let text = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert!(text.contains("oversized log line omitted"));
        assert!(text.contains("usable diagnostic"));
        let input = "error\n".repeat(100);
        let mut reader = io::Cursor::new(input.as_bytes());
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 16,
        });
        copy_process_log(&mut reader, &output, &[], true);
        assert_eq!(reader.position(), input.len() as u64);
        assert!(output.into_inner().unwrap().writer.len() <= 16);
    }

    #[test]
    fn minecraft_log_filter_keeps_error_entries_and_continuations() {
        let mut filter = MinecraftLogFilter::new();
        let lines = [
            "[17:32:35] [main/INFO]: Loading Minecraft\n",
            "\t- fabric-api 1.0\n",
            "[17:32:36] [main/WARN]: Optional dependency is missing\n",
            "\tdependency detail\n",
            "[17:32:37] [Render thread/ERROR]: Renderer failed\n",
            "java.lang.IllegalStateException: broken\n",
            "\tat example.Main.run(Main.java:1)\n",
            "[17:32:38] [Render thread/DEBUG]: Retrying\n",
            "debug detail\n",
        ];

        let included: Vec<&str> = lines
            .into_iter()
            .filter(|line| filter.should_include(line))
            .collect();

        assert_eq!(
            included,
            vec![
                "[17:32:37] [Render thread/ERROR]: Renderer failed\n",
                "java.lang.IllegalStateException: broken\n",
                "\tat example.Main.run(Main.java:1)\n",
            ]
        );
    }

    #[test]
    fn minecraft_log_level_rejects_non_log_lines() {
        assert_eq!(
            minecraft_log_level("[17:32:36] [main/WARN]: warning"),
            Some("WARN")
        );
        assert_eq!(minecraft_log_level("java.lang.Error: failure"), None);
        assert_eq!(minecraft_log_level("[17:32:36] malformed"), None);
    }
}
