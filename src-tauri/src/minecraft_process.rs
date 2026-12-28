use crate::*;
use std::borrow::Cow;
use std::process::ExitStatus;
use std::sync::atomic::AtomicU8;
use std::time::Instant;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, FlashWindowEx, GetClientRect, GetForegroundWindow,
    GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SetForegroundWindow, ShowWindowAsync, FLASHWINFO, FLASHW_TRAY, GWL_EXSTYLE, GWL_STYLE,
    GW_OWNER, SW_RESTORE, WS_CHILD, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

const WINDOW_POLL_INTERVAL: Duration = Duration::from_millis(50);
const WINDOW_WAIT_LIMIT: Duration = Duration::from_secs(90);
const FOREGROUND_WAIT_LIMIT: Duration = Duration::from_millis(350);
const AOT_STARTUP_FAILURE_LIMIT: Duration = Duration::from_secs(15);
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
static GAME_PROCESS_CONTROL: Mutex<Option<OwnedHandle>> = Mutex::new(None);
static ACTIVE_LAUNCH_LOG: Mutex<Option<ActiveLaunchLog>> = Mutex::new(None);
static GAME_LAUNCH_STATE: Mutex<GameLaunchState> = Mutex::new(GameLaunchState {
    sequence: 0,
    latest: None,
});

struct GameLaunchState {
    sequence: u64,
    latest: Option<Value>,
}

impl GameLaunchState {
    fn record(&mut self, mut payload: Value) -> Value {
        self.sequence += 1;
        payload["sequence"] = json!(self.sequence);
        self.latest = Some(payload.clone());
        payload
    }
}

#[tauri::command]
pub(crate) fn get_minecraft_launch_state() -> Option<Value> {
    GAME_LAUNCH_STATE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .latest
        .clone()
}

pub(crate) fn running_minecraft_launch_state() -> Option<Value> {
    let _control = GAME_PROCESS_CONTROL
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if GAME_PROCESS_ID.load(Ordering::SeqCst) == 0 {
        return None;
    }
    get_minecraft_launch_state()
}

fn publish_game_launch_state(app: &tauri::AppHandle, payload: Value) -> Value {
    let payload = GAME_LAUNCH_STATE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .record(payload);
    let _ = app.emit("launcher:launch-state-changed", &payload);
    payload
}

struct ActiveLaunchLog {
    path: PathBuf,
    started_at: Instant,
    writer: Arc<Mutex<LimitedLogWriter<File>>>,
}

pub(crate) fn begin_launch_log(started_at: Instant) -> Result<PathBuf, String> {
    begin_launch_log_at(minecraft_process_log_path()?, started_at)
}

fn begin_launch_log_at(log_path: PathBuf, started_at: Instant) -> Result<PathBuf, String> {
    let log_file = File::create_new(&log_path).map_err(|error| {
        io_error(
            "Minecraft 프로세스 로그 파일을 만들지 못했습니다",
            &log_path,
            error,
        )
    })?;
    let writer = Arc::new(Mutex::new(LimitedLogWriter {
        writer: log_file,
        remaining: MAX_PROCESS_OUTPUT_BYTES,
    }));
    let session = ActiveLaunchLog {
        path: log_path.clone(),
        started_at,
        writer,
    };
    {
        let mut active = ACTIVE_LAUNCH_LOG
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *active = Some(session);
    }
    log_launch_event(&format!(
        "Launch requested (launcher={}, pid={})",
        current_launcher_version(),
        std::process::id()
    ));
    Ok(log_path)
}

pub(crate) fn log_launch_event(message: &str) {
    let (started_at, writer) = {
        let active = ACTIVE_LAUNCH_LOG
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(session) = active.as_ref() else {
            return;
        };
        (session.started_at, Arc::clone(&session.writer))
    };
    let line = format!(
        "[launcher +{}ms] {}",
        started_at.elapsed().as_millis(),
        message.replace(['\r', '\n'], " ")
    );
    let Ok(mut output) = writer.lock() else {
        return;
    };
    output.write_line(&redact_log_secrets(Cow::Borrowed(&line), &[]));
    let _ = output.writer.flush();
}

pub(crate) fn finish_launch_log(error: Option<&str>) {
    if let Some(error) = error {
        log_launch_event(&format!("Launch failed: {error}"));
    }
    let mut active = ACTIVE_LAUNCH_LOG
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    *active = None;
}

fn active_launch_log_target() -> Option<(PathBuf, Arc<Mutex<LimitedLogWriter<File>>>)> {
    let active = ACTIVE_LAUNCH_LOG
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    active
        .as_ref()
        .map(|session| (session.path.clone(), Arc::clone(&session.writer)))
}

fn safe_jvm_flags_summary(java_entry: &[String]) -> String {
    let mut flags = Vec::new();
    let mut skip_next = false;
    for arg in java_entry {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-cp" || arg == "-classpath" {
            skip_next = true;
            continue;
        }
        if !arg.starts_with('-') {
            continue;
        }
        let lower = arg.to_ascii_lowercase();
        if lower.contains("token") || lower.contains("secret") || lower.contains("password") {
            flags.push("[REDACTED]".to_string());
        } else {
            flags.push(arg.clone());
        }
    }
    flags.join(" ")
}

struct WindowSearch {
    process_id: u32,
    window: HWND,
    client_area: i64,
}

fn window_process_id(window: HWND) -> u32 {
    let mut process_id = 0;
    if !window.is_null() {
        unsafe { GetWindowThreadProcessId(window, &mut process_id) };
    }
    process_id
}

unsafe extern "system" fn find_process_window(window: HWND, data: LPARAM) -> BOOL {
    // EnumWindows calls back synchronously while this search is alive on the caller's stack.
    let search = unsafe { &mut *(data as *mut WindowSearch) };
    if window_process_id(window) != search.process_id || unsafe { IsWindowVisible(window) } == 0 {
        return 1;
    }
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    let extended_style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
    let owner = unsafe { GetWindow(window, GW_OWNER) };
    // SDL's fullscreen and borderless windows can be untitled WS_POPUP windows.
    if style & WS_CHILD != 0
        || extended_style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0
        || (!owner.is_null() && extended_style & WS_EX_APPWINDOW == 0)
    {
        return 1;
    }

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(window, &mut rect) } != 0 && rect.right > 0 && rect.bottom > 0 {
        let area = i64::from(rect.right) * i64::from(rect.bottom);
        if area > search.client_area {
            search.window = window;
            search.client_area = area;
        }
    }
    1
}

fn game_window(process_id: u32) -> Option<HWND> {
    let mut search = WindowSearch {
        process_id,
        window: std::ptr::null_mut(),
        client_area: 0,
    };
    unsafe {
        EnumWindows(
            Some(find_process_window),
            &mut search as *mut WindowSearch as LPARAM,
        )
    };
    (!search.window.is_null()).then_some(search.window)
}

fn game_window_is_foreground(window: HWND) -> bool {
    unsafe { GetForegroundWindow() == window && IsIconic(window) == 0 }
}

fn activate_game_window(app: &tauri::AppHandle, process_id: u32, window: HWND) -> bool {
    if game_window_is_foreground(window) {
        return true;
    }

    let deadline = Instant::now() + FOREGROUND_WAIT_LIMIT;
    let window_handle = window as isize;
    let (reply, request) = std::sync::mpsc::channel();
    if app
        .run_on_main_thread(move || {
            let window = window_handle as HWND;
            if Instant::now() >= deadline || window_process_id(window) != process_id {
                return;
            }
            let foreground_pid = window_process_id(unsafe { GetForegroundWindow() });
            let granted = unsafe { AllowSetForegroundWindow(process_id) } != 0;
            let restored =
                unsafe { IsIconic(window) != 0 && ShowWindowAsync(window, SW_RESTORE) != 0 };
            let requested = unsafe { SetForegroundWindow(window) } != 0;
            let _ = reply.send((foreground_pid, granted, restored, requested));
        })
        .is_err()
    {
        return false;
    }
    let Ok((foreground_pid, granted, restored, requested)) =
        request.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    else {
        return false;
    };
    log_launch_event(&format!(
        "Game window foreground request (pid={process_id}, foregroundPid={foreground_pid}, granted={granted}, restoreQueued={restored}, requested={requested})"
    ));

    // Activation in the game's input queue can finish after SetForegroundWindow returns.
    while (requested || restored) && !game_window_is_foreground(window) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || window_process_id(window) != process_id {
            break;
        }
        std::thread::sleep(WINDOW_POLL_INTERVAL.min(remaining));
    }
    game_window_is_foreground(window)
}

fn flash_game_window(process_id: u32, window: HWND) {
    if window_process_id(window) == process_id && !game_window_is_foreground(window) {
        let flash = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: window,
            dwFlags: FLASHW_TRAY,
            uCount: 3,
            dwTimeout: 0,
        };
        unsafe { FlashWindowEx(&flash) };
    }
}

fn hand_off_game_window(
    mut activate: impl FnMut() -> bool,
    minimize_launcher: impl FnOnce(),
    request_attention: impl FnOnce(),
) -> bool {
    let activated = activate();
    minimize_launcher();
    let activated = activated || activate();
    if !activated {
        request_attention();
    }
    activated
}

fn emit_game_window_state(
    app: &tauri::AppHandle,
    process_id: u32,
    stage: &str,
    label: &str,
    progress: f64,
) -> Value {
    log_launch_event(&format!("[window pid={process_id}] {stage}: {label}"));
    publish_game_launch_state(
        app,
        json!({
            "stage": stage, "processId": process_id, "label": label, "progress": progress
        }),
    )
}

fn minecraft_startup_stage(line: &str) -> Option<(u8, &'static str, f64)> {
    // Crash reports also contain "Backend library: LWJGL" without a working renderer.
    if minecraft_log_level(line) != Some("INFO") {
        return None;
    }
    if line.contains("Backend library: LWJGL")
        || line.contains("SDL [SYSTEM]:")
        || line.contains("ARB_direct_state_access")
    {
        return Some((5, "렌더러 및 게임 창 준비 중", 0.99));
    }
    if line.contains("Setting user:") || line.contains("Loading XaeroLib") {
        return Some((4, "모드 초기화 중", 0.98));
    }
    if line.contains("Datafixer Bootstrap") || line.contains("Environment: Environment[") {
        return Some((3, "게임 데이터 초기화 중", 0.96));
    }
    if line.contains("SpongePowered MIXIN Subsystem") || line.contains("Initializing MixinExtras") {
        return Some((2, "Mixin 모듈 적용 중", 0.94));
    }
    if line.contains("Loading Minecraft ") || (line.contains("Loading ") && line.contains(" mods:"))
    {
        return Some((1, "모드 목록 스캔 중", 0.93));
    }
    None
}

struct StartupProgressTracker {
    app: tauri::AppHandle,
    process_id: u32,
    state: Mutex<(u8, bool)>,
    connection_stage: AtomicU8,
}

fn connection_milestone(stage: &AtomicU8, line: &str) -> Option<&'static str> {
    let (_, entry) = line.split_once("] [")?;
    let message = entry.strip_prefix("Render thread/INFO]: ")?.trim_end();
    let (previous, label) = if message.starts_with("Connecting to ") {
        (0, "First multiplayer connection attempt")
    } else {
        message
            .strip_prefix("Loaded ")?
            .strip_suffix(" advancements")?
            .parse::<u32>()
            .ok()?;
        (1, "First advancement sync")
    };
    stage
        .compare_exchange(previous, previous + 1, Ordering::Relaxed, Ordering::Relaxed)
        .ok()
        .map(|_| label)
}

impl StartupProgressTracker {
    fn new(app: tauri::AppHandle, process_id: u32) -> Self {
        Self {
            app,
            process_id,
            state: Mutex::new((0, false)),
            connection_stage: AtomicU8::new(0),
        }
    }

    fn observe_line(&self, line: &str) {
        let connection_stage = self.connection_stage.load(Ordering::Relaxed);
        if connection_stage == 2 {
            return;
        }
        // Quick Play normally starts after window handoff. Keep only the timing,
        // never the address, user, or the rest of the original log entry.
        if let Some(milestone) = connection_milestone(&self.connection_stage, line) {
            log_launch_event(milestone);
            return;
        }
        if connection_stage != 0 {
            return;
        }
        let Some((stage, label, progress)) = minecraft_startup_stage(line) else {
            return;
        };
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let (highest_stage, settled) = &mut *guard;
        if *settled || stage <= *highest_stage {
            return;
        }
        *highest_stage = stage;
        emit_game_window_state(
            &self.app,
            self.process_id,
            "game-window-pending",
            label,
            progress,
        );
    }

    fn settle_and_emit(&self, stage: &str, label: &str, progress: f64) -> Value {
        let mut guard = self.state.lock().unwrap_or_else(|error| error.into_inner());
        guard.1 = true;
        emit_game_window_state(&self.app, self.process_id, stage, label, progress)
    }

    fn mark_settled(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|error| error.into_inner());
        guard.1 = true;
    }
}

fn wait_for_game_window(
    app: &tauri::AppHandle,
    child: &mut Child,
    spawn_time: Instant,
    startup_tracker: Option<&StartupProgressTracker>,
) -> (io::Result<ExitStatus>, bool) {
    let deadline = spawn_time + WINDOW_WAIT_LIMIT;
    let process_id = child.id();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Some(tracker) = startup_tracker {
                    tracker.mark_settled();
                }
                return (Ok(status), false);
            }
            Err(error) => {
                if let Some(tracker) = startup_tracker {
                    tracker.mark_settled();
                }
                return (Err(error), false);
            }
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            if let Some(tracker) = startup_tracker {
                tracker.settle_and_emit(
                    "game-window-timeout",
                    "게임 창 대기 시간이 지났습니다",
                    1.0,
                );
            } else {
                emit_game_window_state(
                    app,
                    process_id,
                    "game-window-timeout",
                    "게임 창 대기 시간이 지났습니다",
                    1.0,
                );
            }
            return (child.wait(), false);
        }
        if let Some(window) = game_window(process_id) {
            log_launch_event(&format!(
                "Game window detected (pid={process_id}, afterSpawnMs={})",
                spawn_time.elapsed().as_millis()
            ));
            if let Some(tracker) = startup_tracker {
                tracker.settle_and_emit("game-window-ready", "게임 창을 열었습니다", 1.0);
            } else {
                emit_game_window_state(
                    app,
                    process_id,
                    "game-window-ready",
                    "게임 창을 열었습니다",
                    1.0,
                );
            }
            let activated = hand_off_game_window(
                || activate_game_window(app, process_id, window),
                || minimize_launcher_window(app),
                || flash_game_window(process_id, window),
            );
            log_launch_event(&format!(
                "Game window handoff (pid={process_id}, activated={activated})"
            ));
            return (child.wait(), true);
        }
        std::thread::sleep(
            WINDOW_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

struct MinecraftLogFilter {
    include_current_entry: bool,
}

impl MinecraftLogFilter {
    fn new() -> Self {
        Self {
            include_current_entry: true,
        }
    }

    fn should_include(&mut self, line: &str, preserve_raw: bool) -> bool {
        if let Some(level) = minecraft_log_level(line) {
            self.include_current_entry = matches!(level, "ERROR" | "FATAL");
            self.include_current_entry
        } else {
            preserve_raw || self.include_current_entry
        }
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

impl<W: Write> LimitedLogWriter<W> {
    fn write_line(&mut self, line: &str) {
        let needs_newline = !line.ends_with('\n');
        let length = line.len() + usize::from(needs_newline);
        if length > self.remaining
            || self.writer.write_all(line.as_bytes()).is_err()
            || (needs_newline && self.writer.write_all(b"\n").is_err())
        {
            self.remaining = 0;
            return;
        }
        self.remaining -= length;
    }
}

fn redact_log_secrets<'a>(mut text: Cow<'a, str>, secrets: &[String]) -> Cow<'a, str> {
    for secret in secrets {
        if !secret.is_empty() && text.contains(secret.as_str()) {
            text = Cow::Owned(text.replace(secret, "[REDACTED]"));
        }
    }
    let sensitive = |line: &str| {
        let lower = line.to_ascii_lowercase();
        [
            "authorization:",
            "bearer ",
            "access_token",
            "refresh_token",
            "accesstoken",
            "refreshtoken",
            "client_secret",
            "code_verifier",
            "password=",
            "xbl3.0 ",
            "?code=",
            "&code=",
            "?sig=",
            "&sig=",
            "x-amz-signature=",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
            || lower
                .split_once("token=")
                .is_some_and(|(_, value)| value.trim_end() != "[redacted]")
    };
    if text.lines().any(sensitive) {
        return Cow::Owned(
            text.split_inclusive('\n')
                .map(|line| {
                    if !sensitive(line) {
                        return line;
                    }
                    if line.ends_with('\n') {
                        "[REDACTED]\n"
                    } else {
                        "[REDACTED]"
                    }
                })
                .collect(),
        );
    }
    text
}

fn aot_log_failure(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    if let Some((prefix, tag_and_message)) = line
        .split_once("][aot")
        .or_else(|| line.split_once("][cds"))
    {
        if prefix.ends_with("[error") {
            return true;
        }
        if prefix.ends_with("[warning") {
            let message = tag_and_message
                .split_once(']')
                .map_or("", |(_, message)| message);
            let archive_failure = (message.contains("cache") || message.contains("archive"))
                && [
                    "cannot",
                    "could not",
                    "unable",
                    "failed",
                    "incompatible",
                    "not supported",
                    "not found",
                    "truncated",
                    "different version",
                    "disabled",
                    "mismatch",
                ]
                .iter()
                .any(|word| message.contains(word));
            return archive_failure || message.contains("checksum verification failed");
        }
    }
    (line.contains("unrecognized vm option") && line.contains("aotcache"))
        || line.contains("unable to use shared archive")
        || line.contains("error has occurred while processing the shared archive")
}

#[cfg(test)]
fn copy_process_log<R: io::BufRead, W: Write>(
    reader: R,
    writer: &Mutex<LimitedLogWriter<W>>,
    secrets: &[String],
    preserve_raw: bool,
    aot_failure: Option<&AtomicBool>,
) {
    copy_process_log_with_tracker(reader, writer, secrets, preserve_raw, aot_failure, None);
}

fn copy_process_log_with_tracker<R: io::BufRead, W: Write>(
    mut reader: R,
    writer: &Mutex<LimitedLogWriter<W>>,
    secrets: &[String],
    preserve_raw: bool,
    aot_failure: Option<&AtomicBool>,
    startup_tracker: Option<&StartupProgressTracker>,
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
        let line = if bytes.len() > MAX_PROCESS_LOG_LINE_BYTES {
            if bytes.last() != Some(&b'\n') && reader.skip_until(b'\n').is_err() {
                break;
            }
            Cow::Borrowed("[launcher] oversized log line omitted\n")
        } else {
            String::from_utf8_lossy(&bytes)
        };
        if let Some(tracker) = startup_tracker {
            tracker.observe_line(&line);
        }
        let archive_error = aot_failure.is_some_and(|flag| {
            if !flag.load(Ordering::Relaxed) && aot_log_failure(&line) {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
            false
        });
        if !filter.should_include(&line, preserve_raw) && !archive_error {
            continue;
        }
        let line = redact_log_secrets(line, secrets);
        let Ok(mut output) = writer.lock() else { break };
        output.write_line(&line);
        if output.remaining == 0 {
            drop(output);
            // The game can keep writing to the pipe without further parsing or disk I/O.
            let _ = io::copy(&mut reader, &mut io::sink());
            break;
        }
    }
}

fn spawn_filtered_log_reader<R>(
    reader: R,
    writer: Arc<Mutex<LimitedLogWriter<File>>>,
    secrets: Arc<Vec<String>>,
    preserve_raw: bool,
    aot_failure: Option<Arc<AtomicBool>>,
    startup_tracker: Option<Arc<StartupProgressTracker>>,
) -> std::thread::JoinHandle<()>
where
    R: Read + Send + 'static,
{
    std::thread::spawn(move || {
        copy_process_log_with_tracker(
            io::BufReader::new(reader),
            &writer,
            &secrets,
            preserve_raw,
            aot_failure.as_deref(),
            startup_tracker.as_deref(),
        );
    })
}

fn capture_filtered_minecraft_logs_with_writer(
    child: &mut Child,
    writer: Arc<Mutex<LimitedLogWriter<File>>>,
    secrets: Vec<String>,
    aot_failure: Option<Arc<AtomicBool>>,
    startup_tracker: Option<Arc<StartupProgressTracker>>,
) -> Vec<std::thread::JoinHandle<()>> {
    let secrets = Arc::new(secrets);
    let mut readers = Vec::with_capacity(2);
    if let Some(stdout) = child.stdout.take() {
        readers.push(spawn_filtered_log_reader(
            stdout,
            Arc::clone(&writer),
            Arc::clone(&secrets),
            false,
            aot_failure.clone(),
            startup_tracker,
        ));
    }
    if let Some(stderr) = child.stderr.take() {
        readers.push(spawn_filtered_log_reader(
            stderr,
            writer,
            secrets,
            true,
            aot_failure,
            None,
        ));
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
    let directory = context.game_directory.join("crash-reports");
    ensure_local_path(&directory).ok()?;
    let path = fs::read_dir(directory)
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
    let report = String::from_utf8_lossy(&bytes);
    if !report.starts_with("---- Minecraft Crash Report ----") {
        return None;
    }
    Some((
        path,
        redact_log_secrets(report, &context.secrets).into_owned(),
    ))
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
    if ensure_local_path(&context.log_path).is_err() {
        return;
    }
    let Ok(mut file) = open_local_file(
        &context.log_path,
        OpenOptions::new().read(true).append(true),
    ) else {
        return;
    };
    if ensure_single_link(&file).is_err() {
        return;
    }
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

pub(crate) struct MinecraftCommand {
    pub(crate) java_executable: PathBuf,
    pub(crate) args: LaunchArguments,
    pub(crate) game_directory: PathBuf,
    pub(crate) secrets: Vec<String>,
}

struct RunningMinecraft {
    child: Child,
    log_readers: Vec<std::thread::JoinHandle<()>>,
    context: MinecraftProcessContext,
    spawn_time: Instant,
    aot_failure: Option<Arc<AtomicBool>>,
    startup_tracker: Arc<StartupProgressTracker>,
}

impl MinecraftCommand {
    fn spawn(
        &self,
        app: &tauri::AppHandle,
        cache: Option<&AotCache>,
        job: &mut Option<OwnedHandle>,
    ) -> Result<RunningMinecraft, String> {
        let (log_path, log_writer) = if let Some(active) = active_launch_log_target() {
            active
        } else {
            let log_path = minecraft_process_log_path()?;
            let log_file = File::create_new(&log_path).map_err(|error| {
                io_error(
                    "Minecraft 프로세스 로그 파일을 만들지 못했습니다",
                    &log_path,
                    error,
                )
            })?;
            (
                log_path,
                Arc::new(Mutex::new(LimitedLogWriter {
                    writer: log_file,
                    remaining: MAX_PROCESS_OUTPUT_BYTES,
                })),
            )
        };
        let mut command = Command::new(&self.java_executable);
        clear_java_environment(&mut command);
        if let Some(cache) = cache {
            cache.configure(&mut command);
        }
        command
            .args(&self.args.values)
            .current_dir(&self.game_directory)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        log_launch_event(&format!(
            "Spawning Java (java={}, cwd={}, aot={}, jvm=[{}])",
            display_path(&self.java_executable),
            display_path(&self.game_directory),
            if cache.is_some() {
                "enabled"
            } else {
                "disabled"
            },
            safe_jvm_flags_summary(self.args.java_entry()),
        ));
        let started_at = SystemTime::now();
        let mut child = command.spawn().map_err(|error| {
            contextual_error(
                &format!(
                    "Java 프로세스를 시작하지 못했습니다 (java: {}, cwd: {}, log: {})",
                    display_path(&self.java_executable),
                    display_path(&self.game_directory),
                    display_path(&log_path),
                ),
                error,
            )
        })?;
        *job = Some(create_game_job(&child).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?);
        let spawn_time = Instant::now();
        let process_id = child.id();
        log_launch_event(&format!("Spawned Java process (pid={process_id})"));
        let foreground_granted = unsafe { AllowSetForegroundWindow(process_id) } != 0;
        log_launch_event(&format!(
            "Java foreground permission (pid={process_id}, granted={foreground_granted})"
        ));
        GAME_PROCESS_ID.store(process_id, Ordering::SeqCst);
        let aot_failure = cache.map(|_| Arc::new(AtomicBool::new(false)));
        let startup_tracker = Arc::new(StartupProgressTracker::new(app.clone(), process_id));
        let log_readers = capture_filtered_minecraft_logs_with_writer(
            &mut child,
            log_writer,
            self.secrets.clone(),
            aot_failure.clone(),
            Some(Arc::clone(&startup_tracker)),
        );
        Ok(RunningMinecraft {
            child,
            log_readers,
            context: MinecraftProcessContext {
                log_path,
                game_directory: self.game_directory.clone(),
                started_at,
                secrets: self.secrets.clone(),
            },
            spawn_time,
            aot_failure,
            startup_tracker,
        })
    }
}

pub(crate) fn start_minecraft_process(
    app: &tauri::AppHandle,
    command: MinecraftCommand,
    mut cache: Option<AotCache>,
    profile_lock: File,
    launch_started_at: Instant,
) -> Result<Value, String> {
    let mut control = GAME_PROCESS_CONTROL
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    GAME_TERMINATION_REQUESTED.store(false, Ordering::SeqCst);
    let running = match command.spawn(app, cache.as_ref(), &mut control) {
        Ok(running) => running,
        Err(error) => {
            let Some(failed) = cache.take() else {
                return Err(error);
            };
            failed.disable();
            command.spawn(app, None, &mut control)?
        }
    };
    let process_id = running.child.id();
    let spawn_elapsed_ms = running
        .spawn_time
        .duration_since(launch_started_at)
        .as_millis();
    let log_path = running.context.log_path.clone();
    let launch_state = emit_game_window_state(
        app,
        process_id,
        "game-window-pending",
        "게임 창을 여는 중",
        0.92,
    );
    drop(control);
    monitor_game_process(app.clone(), command, running, cache, profile_lock);

    Ok(json!({
        "ok": true,
        "mode": "launched",
        "message": "Minecraft 프로세스를 시작했습니다.",
        "processId": process_id,
        "windowPending": true,
        "launchState": launch_state,
        "spawnElapsedMs": spawn_elapsed_ms,
        "logPath": log_path
    }))
}

fn aot_failed_before_window(
    status: &io::Result<ExitStatus>,
    elapsed: Duration,
    aot_error: bool,
    saw_window: bool,
    terminated: bool,
) -> bool {
    !saw_window
        && !terminated
        && status.as_ref().is_ok_and(|status| {
            aot_error || (!status.success() && elapsed <= AOT_STARTUP_FAILURE_LIMIT)
        })
}

fn monitor_game_process(
    app: tauri::AppHandle,
    command: MinecraftCommand,
    mut running: RunningMinecraft,
    mut cache: Option<AotCache>,
    profile_lock: File,
) {
    tauri::async_runtime::spawn_blocking(move || loop {
        let process_id = running.child.id();
        let (wait_result, saw_window) = wait_for_game_window(
            &app,
            &mut running.child,
            running.spawn_time,
            Some(&running.startup_tracker),
        );
        let elapsed = running.spawn_time.elapsed();
        let ended_at_ms = now_ms();
        for reader in running.log_readers {
            let _ = reader.join();
        }
        let aot_error = running
            .aot_failure
            .is_some_and(|error| error.load(Ordering::Relaxed));
        let mut control = GAME_PROCESS_CONTROL
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        control.take();
        let termination_requested = GAME_TERMINATION_REQUESTED.load(Ordering::SeqCst);
        let mut payload = record_minecraft_process_exit(
            &running.context,
            process_id,
            ended_at_ms,
            &wait_result,
            termination_requested,
        );
        if let Some(attempted_cache) = cache.take() {
            let retry = aot_failed_before_window(
                &wait_result,
                elapsed,
                aot_error,
                saw_window,
                termination_requested,
            );
            if aot_error || retry {
                attempted_cache.disable();
            } else if !termination_requested
                && saw_window
                && wait_result.as_ref().is_ok_and(ExitStatus::success)
            {
                attempted_cache.promote_training_archive();
            }
            if retry {
                match command.spawn(&app, None, &mut control) {
                    Ok(retried) => {
                        emit_game_window_state(
                            &app,
                            retried.child.id(),
                            "game-window-pending",
                            "AOT 캐시 없이 게임 창을 여는 중",
                            0.92,
                        );
                        running = retried;
                        continue;
                    }
                    Err(error) => payload["errorDetail"] = json!(error),
                }
            }
        }

        GAME_TERMINATION_REQUESTED.store(false, Ordering::SeqCst);
        finish_launch_log(None);
        drop(profile_lock);
        GAME_PROCESS_ID.store(0, Ordering::SeqCst);
        focus_launcher_window(&app);
        publish_game_launch_state(&app, payload);
        break;
    });
}

// Keep the kernel object for this launch. A PID can already belong to a different
// process by the time the monitor has drained the log pipes.
fn create_game_job(child: &Child) -> Result<OwnedHandle, String> {
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    // CreateJobObjectW returns a new owned handle or NULL. The child is still borrowed here.
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error().to_string());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(format!(
            "Minecraft 프로세스 관리에 실패했습니다. {}",
            io::Error::last_os_error()
        ));
    }
    Ok(job)
}

fn terminate_game_job(job: &OwnedHandle) -> Result<(), String> {
    use windows_sys::Win32::System::JobObjects::TerminateJobObject;
    if unsafe { TerminateJobObject(job.as_raw_handle(), 1) } == 0 {
        return Err(format!(
            "Minecraft 프로세스를 종료하지 못했습니다. {}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}

pub(crate) fn terminate_launched_minecraft() -> Result<Value, String> {
    let control = GAME_PROCESS_CONTROL
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let process_id = GAME_PROCESS_ID.load(Ordering::SeqCst);

    if process_id == 0 {
        return Ok(json!({
            "ok": true,
            "mode": "not-running",
            "message": "런처로 실행 중인 Minecraft가 없습니다."
        }));
    }

    let job = control
        .as_ref()
        .ok_or("실행 중인 Minecraft 작업을 찾지 못했습니다.")?;
    GAME_TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
    if let Err(error) = terminate_game_job(job) {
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

    #[test]
    fn diagnostic_lines_hide_unknown_credentials_without_losing_context() {
        let input =
            "before\nAuthorization: Bearer unknown\nurl?token=other\nrefresh_token: private\nafter";
        assert_eq!(
            redact_log_secrets(Cow::Borrowed(input), &[]),
            "before\n[REDACTED]\n[REDACTED]\n[REDACTED]\nafter"
        );
    }

    #[test]
    fn game_job_terminates_the_assigned_child() {
        const CHILD: &str = "EGOVERSE_TEST_JOB_CHILD";
        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(Duration::from_secs(10));
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "minecraft_process::tests::game_job_terminates_the_assigned_child",
            ])
            .env(CHILD, "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let result = create_game_job(&child).and_then(|job| terminate_game_job(&job));
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().unwrap();
        result.unwrap();
        assert_eq!(status.code(), Some(1));
    }

    #[test]
    fn window_search_accepts_borderless_windows_and_ignores_helpers_for_the_pid() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, ShowWindow, SW_SHOWNOACTIVATE, WS_POPUP,
        };
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe { DestroyWindow(self.0) };
            }
        }
        let static_class: Vec<_> = "STATIC\0".encode_utf16().collect();
        let create = |extended_style, owner, width, visible| {
            let window = unsafe {
                CreateWindowExW(
                    extended_style,
                    static_class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    -10_000,
                    -10_000,
                    width,
                    width,
                    owner,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!window.is_null(), "{}", io::Error::last_os_error());
            if visible {
                unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
            }
            TestWindow(window)
        };
        let hidden = create(0, std::ptr::null_mut(), 40, false);
        let _owned = create(0, hidden.0, 120, true);
        let _empty = create(0, std::ptr::null_mut(), 0, true);
        let _tool = create(WS_EX_TOOLWINDOW, std::ptr::null_mut(), 120, true);
        let _no_activate = create(WS_EX_NOACTIVATE, std::ptr::null_mut(), 120, true);
        let process_id = std::process::id();
        assert!(game_window(process_id).is_none());
        let ready = create(0, std::ptr::null_mut(), 80, true);
        let _smaller = create(0, std::ptr::null_mut(), 40, true);
        assert_eq!(game_window(process_id), Some(ready.0));
        let owned_app = create(WS_EX_APPWINDOW, hidden.0, 100, true);
        assert_eq!(game_window(process_id), Some(owned_app.0));
        assert!(game_window(0).is_none());
    }

    #[test]
    fn game_window_handoff_minimizes_the_launcher_even_when_activation_is_denied() {
        use std::cell::RefCell;

        for (outcomes, expected_actions) in [
            ([true, false], vec!["activate", "minimize"]),
            ([false, true], vec!["activate", "minimize", "activate"]),
            (
                [false, false],
                vec!["activate", "minimize", "activate", "flash"],
            ),
        ] {
            let actions = RefCell::new(Vec::new());
            let mut activation = outcomes.into_iter();
            let activated = hand_off_game_window(
                || {
                    actions.borrow_mut().push("activate");
                    activation.next().unwrap()
                },
                || actions.borrow_mut().push("minimize"),
                || actions.borrow_mut().push("flash"),
            );
            assert_eq!(activated, outcomes.into_iter().any(|value| value));
            assert_eq!(actions.into_inner(), expected_actions);
        }
    }

    #[test]
    fn launch_state_snapshot_advances_across_process_replacement_and_exit() {
        let mut state = GameLaunchState {
            sequence: 0,
            latest: None,
        };
        let pending = state.record(json!({ "stage": "game-window-pending", "processId": 42 }));
        let retry = state.record(json!({ "stage": "game-window-pending", "processId": 43 }));
        let ready = state.record(json!({ "stage": "game-window-ready", "processId": 43 }));
        let ended = state.record(json!({ "stage": "game-ended", "processId": 43 }));
        assert_eq!(pending["sequence"], 1);
        assert_eq!(retry["sequence"], 2);
        assert_eq!(ready["sequence"], 3);
        assert_eq!(ended["sequence"], 4);
        assert_eq!(state.latest, Some(ended));
    }

    #[test]
    fn aot_diagnostics_trigger_fallback_without_exposing_log_secrets() {
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 4096,
        });
        let failure = AtomicBool::new(false);
        copy_process_log(
            io::Cursor::new(b"[12:00:00] [main/INFO]: ignored\n[0.1s][warning][aot] Preload Warning: Cannot find OptionalClass\n[0.2s][warning][aot] The AOT cache was truncated: secret-token\n"),
            &output,
            &["secret-token".to_string()],
            false,
            Some(&failure),
        );
        assert!(failure.load(Ordering::Relaxed));
        let output = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert!(output.contains("truncated: [REDACTED]"));
        assert!(!output.contains("OptionalClass"));
        assert!(aot_log_failure(
            "Unrecognized VM option 'AOTCacheOutput=cache.aot'"
        ));
        assert!(aot_log_failure(
            "[0.1s][error][cds] shared archive is unusable"
        ));
    }

    #[test]
    fn aot_retry_is_limited_to_unexpected_exits_without_a_window() {
        let crash = Ok(test_exit_status(1));
        let clean = Ok(test_exit_status(0));
        let early = Duration::from_secs(14);
        let late = Duration::from_secs(20);
        assert!(aot_failed_before_window(&crash, early, false, false, false));
        assert!(aot_failed_before_window(&clean, late, true, false, false));
        assert!(!aot_failed_before_window(&crash, late, false, false, false));
        assert!(!aot_failed_before_window(&crash, early, true, true, false));
        assert!(!aot_failed_before_window(&crash, early, true, false, true));
        assert!(!aot_failed_before_window(
            &clean, early, false, false, false
        ));
    }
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
        copy_process_log(io::Cursor::new(b"Unrecognized VM option 'bad'\nError: Could not create the Java Virtual Machine.\n"), &output, &[], false, None);
        copy_process_log(
            io::Cursor::new(b"[12:00:00] [main/INFO]: ignored\nException: token=secret-token\n"),
            &output,
            &["secret-token".to_string()],
            true,
            None,
        );
        let text = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert!(text.contains("Could not create the Java Virtual Machine"));
        assert!(text.contains("Exception: token=[REDACTED]"));
        assert!(!text.contains("secret-token"));
        assert!(!text.contains("ignored"));
    }

    #[test]
    fn filter_preserves_lossy_stderr_and_redacts_each_token_before_writing() {
        let input = b"[12:00:00] [main/INFO]: ignored token-a\nraw \xff token-a/token-b/token-a";
        let secrets = ["token-a".to_string(), "token-b".to_string(), String::new()];
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 4096,
        });
        copy_process_log(io::Cursor::new(input), &output, &secrets, true, None);
        output
            .lock()
            .unwrap()
            .write_line("[launcher +2ms] 게임 창을 열었습니다");
        let text = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert_eq!(
            text,
            "raw � [REDACTED]/[REDACTED]/[REDACTED]\n[launcher +2ms] 게임 창을 열었습니다\n"
        );
    }

    #[test]
    fn oversized_lines_are_discarded_and_output_stays_bounded() {
        let mut input = vec![b'x'; MAX_PROCESS_LOG_LINE_BYTES + 20];
        input.extend_from_slice(b"\nError: usable diagnostic\n");
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 256,
        });
        copy_process_log(io::Cursor::new(input), &output, &[], true, None);
        let text = String::from_utf8(output.into_inner().unwrap().writer).unwrap();
        assert!(text.contains("oversized log line omitted"));
        assert!(text.contains("usable diagnostic"));
        let input = "error\n".repeat(100);
        let mut reader = io::Cursor::new(input.as_bytes());
        let output = Mutex::new(LimitedLogWriter {
            writer: Vec::new(),
            remaining: 16,
        });
        copy_process_log(&mut reader, &output, &[], true, None);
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
            .filter(|line| filter.should_include(line, false))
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

    #[test]
    fn launch_log_records_events_immediately_and_redacts_sensitive_jvm_flags() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("launch-session.log");
        let started = Instant::now();
        begin_launch_log_at(path.clone(), started).unwrap();
        log_launch_event("[stage  10%] 앱 설정을 읽는 중");
        finish_launch_log(Some("test failure"));

        let written = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = written.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("Launch requested"));
        assert!(lines[1].ends_with("[stage  10%] 앱 설정을 읽는 중"));
        assert!(lines[2].ends_with("Launch failed: test failure"));
        assert!(lines.iter().all(|line| line.starts_with("[launcher +")));
        assert!(written.ends_with('\n'));

        let summary = safe_jvm_flags_summary(&[
            "-Xmx8192M".to_string(),
            "-Xms512M".to_string(),
            "-Dauth.token=secret-value".to_string(),
            "-cp".to_string(),
            "C:\\libs\\a.jar;C:\\libs\\b.jar".to_string(),
            "net.fabricmc.loader.impl.launch.knot.KnotClient".to_string(),
        ]);
        assert!(summary.contains("-Xmx8192M -Xms512M"));
        assert!(summary.contains("[REDACTED]"));
        assert!(!summary.contains("secret-value"));
        assert!(!summary.contains("a.jar"));
    }

    #[test]
    fn minecraft_startup_stage_matches_ordered_milestones() {
        let milestones = [
            "[04:06:49] [main/INFO]: Loading Minecraft 26.3 with Fabric Loader 0.20.1",
            "[04:06:50] [main/INFO]: SpongePowered MIXIN Subsystem Version=0.8.7",
            "[04:06:56] [Datafixer Bootstrap #0/INFO]: 307 Datafixer optimizations took 615 milliseconds",
            "[04:07:05] [Render thread/INFO]: Setting user: nobabo",
            "[04:07:13] [Render thread/INFO]: Backend library: LWJGL version 3.4.3-snapshot",
        ];
        let mut previous_stage = 0;
        let mut previous_progress = 0.0;
        for line in milestones {
            let (stage, label, progress) =
                minecraft_startup_stage(line).expect("milestone should match");
            assert!(stage > previous_stage);
            assert!(progress > previous_progress);
            assert!(!label.is_empty());
            previous_stage = stage;
            previous_progress = progress;
        }
        assert_eq!(
            minecraft_startup_stage("[04:07:10] [Render thread/INFO]: Random mod log"),
            None
        );
        assert_eq!(
            minecraft_startup_stage("\tBackend library: LWJGL version 3.4.3"),
            None
        );
    }

    #[test]
    fn multiplayer_milestones_are_ordered_once_and_exclude_chat_and_addresses() {
        let stage = AtomicU8::new(0);
        let connect = "[04:07:21] [Render thread/INFO]: Connecting to localhost, 25569";
        let loaded = "[04:07:30] [Render thread/INFO]: Loaded 30 advancements\r\n";
        let observe = |line| connection_milestone(&stage, line);
        assert_eq!(observe(loaded), None);
        assert_eq!(
            observe("[04:07:20] [Render thread/INFO]: [CHAT] Connecting to other.example"),
            None
        );
        assert_eq!(
            observe(connect),
            Some("First multiplayer connection attempt")
        );
        assert_eq!(observe(connect), None);
        assert_eq!(
            observe("[04:07:29] [Render thread/INFO]: Loaded 2042 recipes"),
            None
        );
        assert_eq!(observe(loaded), Some("First advancement sync"));
        assert_eq!(observe(loaded), None);
    }
}
