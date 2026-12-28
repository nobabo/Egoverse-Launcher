use crate::*;
use std::collections::HashMap;

pub(crate) fn client_option_value(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(value) => Some(value.to_string()),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).ok(),
        Value::Null => None,
    }
}

pub(crate) fn apply_client_config_options(game_directory: &Path) -> Result<(), String> {
    with_client_config(|config, previous| merge_client_options(game_directory, config, previous))
}

pub(crate) fn merge_client_options(
    game_directory: &Path,
    client_config: &Value,
    previous: Option<&Value>,
) -> Result<(), String> {
    let options_path = game_directory.join("options.txt");
    let Some(configured_options) = client_config.get("options").and_then(Value::as_object) else {
        return Ok(());
    };

    if configured_options.is_empty() {
        return Ok(());
    }

    let mut lines = if options_path.exists() {
        fs::read_to_string(&options_path)
            .map_err(|error| {
                io_error(
                    "Minecraft 옵션 파일을 읽지 못했습니다",
                    &options_path,
                    error,
                )
            })?
            .lines()
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    let mut changed = false;
    let mut existing_keys = HashSet::new();
    let previous_options = previous.and_then(|config| config.get("options"));

    for line in &mut lines {
        let Some((key, current_value)) = line.split_once(':') else {
            continue;
        };
        existing_keys.insert(key.to_string());

        // Only migrate values still matching the previous launcher seed. In-game
        // edits, including a later return to the old defaults, belong to the player.
        let Some(old) = previous_options.and_then(|options| options.get(key)) else {
            continue;
        };
        let Some(new) = configured_options
            .get(key)
            .filter(|new| *new != old)
            .and_then(client_option_value)
        else {
            continue;
        };
        if client_option_value(old).as_deref() == Some(current_value) {
            *line = format!("{key}:{new}");
            changed = true;
        }
    }

    for (key, value) in configured_options {
        if existing_keys.contains(key) {
            continue;
        }

        let Some(value) = client_option_value(value) else {
            continue;
        };
        lines.push(format!("{key}:{value}"));
        changed = true;
    }

    if !changed {
        return Ok(());
    }

    fs::create_dir_all(game_directory).map_err(|error| {
        io_error(
            "Minecraft 옵션 폴더를 만들지 못했습니다",
            game_directory,
            error,
        )
    })?;
    // Do not reuse options.txt.tmp or options.txt.bak owned by the game or player.
    let mut temp = tempfile::NamedTempFile::new_in(game_directory)
        .map_err(|error| io_error("옵션 임시 파일을 만들지 못했습니다", game_directory, error))?;
    writeln!(temp, "{}", lines.join("\n"))
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|error| io_error("Minecraft 옵션을 쓰지 못했습니다", &options_path, error))?;
    temp.persist(&options_path).map_err(|error| {
        io_error(
            "Minecraft 옵션을 적용하지 못했습니다",
            &options_path,
            error.error,
        )
    })?;
    Ok(())
}

const DEFAULT_MOD_CONFIG_SEEDS: &[(&str, &str)] = &[
    (
        "config/xaero/minimap/profiles/default.cfg",
        include_str!("../../config/xaero/minimap/profiles/default.cfg"),
    ),
    (
        "config/sodiumextrainformation/telemetry-config.json",
        include_str!("../../config/mod-defaults/sodiumextrainformation/telemetry-config.json"),
    ),
    (
        "config/modmenu.json",
        include_str!("../../config/mod-defaults/modmenu.json"),
    ),
    (
        "config/iris.properties",
        include_str!("../../config/mod-defaults/iris.properties"),
    ),
    (
        "config/modernfix-mixins.properties",
        include_str!("../../config/mod-defaults/modernfix-mixins.properties"),
    ),
    // ChattyTimestamps 1.1.4 sets its formatter when it reads showDate. Starting
    // with no file can disconnect the client on its first system message.
    (
        "config/chattytimestamps.toml",
        include_str!("../../config/mod-defaults/chattytimestamps.toml"),
    ),
    (
        "config/xaero/minimap/client.cfg",
        include_str!("../../config/mod-defaults/xaero/minimap/client.cfg"),
    ),
    (
        "config/xaero/world-map/client.cfg",
        include_str!("../../config/mod-defaults/xaero/world-map/client.cfg"),
    ),
];

pub(crate) fn seed_xaero_minimap_profile(game_directory: &Path) -> Result<(), String> {
    for (relative_path, content) in DEFAULT_MOD_CONFIG_SEEDS {
        let path = game_directory.join(relative_path);
        if path
            .try_exists()
            .map_err(|error| io_error("기본 모드 설정 파일을 확인하지 못했습니다", &path, error))?
        {
            continue;
        }
        ensure_parent_dir(&path)?;
        write_config_file_atomically(&path, content)?;
    }
    Ok(())
}

pub(crate) fn descriptor_string<'a>(descriptor: &'a Value, field: &str) -> Result<&'a str, String> {
    descriptor
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("배포 manifest 항목이 비어 있습니다: {field}"))
}

pub(crate) fn descriptor_size(descriptor: &Value, field: &str) -> Result<u64, String> {
    descriptor
        .get(field)
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("배포 manifest 크기 항목이 올바르지 않습니다: {field}"))
}

pub(crate) fn descriptor_optional_string<'a>(
    descriptor: &'a Value,
    field: &str,
) -> Option<&'a str> {
    descriptor
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

pub(crate) fn descriptor_optional_size(descriptor: &Value, field: &str) -> Option<u64> {
    descriptor
        .get(field)
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
}

pub(crate) fn descriptor_required_sha256<'a>(
    descriptor: &'a Value,
    label: &str,
) -> Result<&'a str, String> {
    descriptor_optional_string(descriptor, "sha256").ok_or_else(|| {
        format!("{label} SHA-256 checksum이 manifest에 없습니다. 다운로드를 중단합니다.")
    })
}

pub(crate) fn find_extracted_runtime_root(
    staged_path: &Path,
    executable_path: &str,
) -> Option<PathBuf> {
    let direct_root = staged_path.to_path_buf();

    if direct_root.join(executable_path).exists() {
        return Some(direct_root);
    }

    let entries = fs::read_dir(staged_path).ok()?;

    for entry in entries.flatten() {
        let candidate_root = entry.path();

        if candidate_root.is_dir() && candidate_root.join(executable_path).exists() {
            return Some(candidate_root);
        }
    }

    None
}

pub(crate) fn verify_runtime_installation(
    data_directory: &Path,
    runtime: &Value,
    verification: &FileVerification,
) -> Result<PathBuf, String> {
    let executable_path = runtime_executable_path(data_directory, runtime);

    let runtime_root = runtime_current_path(data_directory, runtime);
    verify_runtime_managed_files(&runtime_root, runtime, verification)?;
    Ok(executable_path)
}

pub(crate) fn verify_runtime_managed_files(
    runtime_root: &Path,
    runtime: &Value,
    verification: &FileVerification,
) -> Result<(), String> {
    let managed_files = runtime
        .get("managedFiles")
        .and_then(Value::as_array)
        .filter(|files| !files.is_empty())
        .ok_or_else(|| "Java runtime 실행 파일 inventory가 없습니다.".to_string())?;
    verify_files_in_parallel(managed_files, |file| {
        let relative_path = validated_artifact_relative_path(descriptor_string(file, "path")?)?;
        verification.check(runtime_root, &runtime_root.join(relative_path), file)
    })?;
    let allowed = managed_files
        .iter()
        .filter_map(|file| file["path"].as_str())
        .map(|path| runtime_root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR)))
        .collect();
    check_file_inventory(&runtime_root.join("bin"), &allowed)
}

pub(crate) fn migrate_legacy_runtime_if_needed(
    data_directory: &Path,
    runtime: &Value,
) -> Result<(), String> {
    let current_path = runtime_current_path(data_directory, runtime);
    let legacy_path = legacy_runtime_current_path(data_directory, runtime);

    if current_path.exists() || !legacy_path.exists() {
        return Ok(());
    }

    if let Some(parent) = current_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| io_error("Java runtime 폴더를 만들지 못했습니다", parent, error))?;
    }

    fs::rename(&legacy_path, &current_path).map_err(|error| {
        contextual_error(
            &format!(
                "레거시 Java runtime 경로를 새 경로로 이동하지 못했습니다 (from: {}, to: {})",
                display_path(&legacy_path),
                display_path(&current_path)
            ),
            error,
        )
    })?;
    let _ = fs::remove_dir(data_directory.join("runtime").join("current"));
    Ok(())
}

pub(crate) fn ensure_runtime_installed(
    app: &tauri::AppHandle,
    data_directory: &Path,
    runtime: &Value,
    force_install: bool,
    verification: &FileVerification,
) -> Result<PathBuf, String> {
    emit_launch_state(app, "실행 준비 파일 확인", 0.16);
    migrate_legacy_runtime_if_needed(data_directory, runtime)?;
    let download_path = runtime_download_path(data_directory, runtime);

    if !force_install {
        if let Ok(executable_path) =
            verify_runtime_installation(data_directory, runtime, verification)
        {
            remove_file_if_exists(&download_path)?;
            remove_path_if_exists(&runtime_staged_root_path(data_directory))?;
            cleanup_empty_launcher_cache_dirs(data_directory);
            return Ok(executable_path);
        }
    }

    emit_launch_state(app, "실행 준비 파일 다운로드", 0.24);
    ensure_cached_artifact(
        descriptor_string(runtime, "url")?,
        &download_path,
        Some(descriptor_required_sha256(runtime, "Runtime archive")?),
        descriptor_optional_size(runtime, "size"),
        "Runtime archive",
    )?;

    emit_launch_state(app, "실행 준비 파일 압축 해제", 0.44);
    let staged_path = runtime_staged_path(data_directory, runtime);
    extract_zip_archive(&download_path, &staged_path, RUNTIME_ZIP_EXTRACTION_LIMITS)?;

    let executable_path = runtime
        .get("executablePath")
        .and_then(Value::as_str)
        .unwrap_or(if cfg!(windows) {
            "bin/javaw.exe"
        } else {
            "bin/java"
        });
    let runtime_root = find_extracted_runtime_root(&staged_path, executable_path)
        .ok_or_else(|| "Runtime 압축 해제 후 Java 실행 파일을 찾지 못했습니다.".to_string())?;

    if runtime_root != staged_path {
        let normalized_staged_path = staged_path.with_file_name(format!(
            "{}-normalized",
            staged_path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("runtime")
        ));
        remove_path_if_exists(&normalized_staged_path)?;
        fs::rename(&runtime_root, &normalized_staged_path).map_err(|error| {
            contextual_error(
                &format!(
                    "Java runtime 루트 폴더를 정규화 위치로 이동하지 못했습니다 (from: {}, to: {})",
                    display_path(&runtime_root),
                    display_path(&normalized_staged_path)
                ),
                error,
            )
        })?;
        remove_path_if_exists(&staged_path)?;
        fs::rename(&normalized_staged_path, &staged_path).map_err(|error| {
            contextual_error(
                &format!(
                    "Java runtime 정규화 폴더를 staged 위치로 이동하지 못했습니다 (from: {}, to: {})",
                    display_path(&normalized_staged_path),
                    display_path(&staged_path)
                ),
                error,
            )
        })?;
    }

    emit_launch_state(app, "실행 준비 파일 적용", 0.50);
    let runtime_root = runtime_current_path(data_directory, runtime);
    verification.forget_under(&runtime_root);
    replace_directory_atomic(&runtime_root, &staged_path)?;
    let executable_path = verify_runtime_installation(data_directory, runtime, verification)?;
    remove_file_if_exists(&download_path)?;
    remove_path_if_exists(&runtime_staged_root_path(data_directory))?;
    cleanup_empty_launcher_cache_dirs(data_directory);
    Ok(executable_path)
}

pub(crate) fn validated_artifact_relative_path(value: &str) -> Result<PathBuf, String> {
    let normalized = value.replace('\\', "/");
    let path = Path::new(&normalized);
    if normalized.split('/').any(|part| !safe_path_component(part)) || path.is_absolute() {
        return Err(format!(
            "다운로드 artifact 경로가 올바르지 않습니다: {value}"
        ));
    }

    Ok(path.to_path_buf())
}

pub(crate) fn maven_artifact_relative_path(name: &str) -> Result<String, String> {
    let parts = name.split(':').collect::<Vec<_>>();

    if parts.len() < 3 {
        return Err(format!("Maven 좌표가 올바르지 않습니다: {name}"));
    }

    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let classifier = parts.get(3).copied();
    let file_name = match classifier {
        Some(classifier) => format!("{artifact}-{version}-{classifier}.jar"),
        None => format!("{artifact}-{version}.jar"),
    };

    Ok(format!("{group_path}/{artifact}/{version}/{file_name}"))
}

pub(crate) fn ensure_remote_artifact(
    url: &str,
    target_path: &Path,
    sha1: Option<&str>,
    size: Option<u64>,
    label: &str,
) -> Result<(), String> {
    ensure_cached_artifact_with_checksum(
        url,
        target_path,
        sha1,
        ChecksumAlgorithm::Sha1,
        size,
        label,
    )
    .map(|_| ())
}

// Keep this conservative to avoid CDN throttling and Windows disk/AV spikes.
pub(crate) const MINECRAFT_DOWNLOAD_CONCURRENCY: usize = 10;

pub(crate) struct RemoteArtifactTask {
    url: String,
    target_path: PathBuf,
    checksum: Option<String>,
    checksum_algorithm: ChecksumAlgorithm,
    size: Option<u64>,
    label: String,
    error_context: String,
    progress_label: String,
}

pub(crate) fn remote_artifact_task(
    url: &str,
    target_path: PathBuf,
    sha1: Option<&str>,
    size: Option<u64>,
    label: &str,
    error_context: String,
) -> RemoteArtifactTask {
    RemoteArtifactTask {
        url: url.to_string(),
        target_path,
        checksum: sha1.map(str::to_string),
        checksum_algorithm: ChecksumAlgorithm::Sha1,
        size,
        label: label.to_string(),
        error_context,
        progress_label: label.to_string(),
    }
}

pub(crate) fn locked_remote_artifact_task(
    artifact: &Value,
    target_path: PathBuf,
    label: &str,
    error_context: String,
) -> Result<RemoteArtifactTask, String> {
    Ok(RemoteArtifactTask {
        url: descriptor_string(artifact, "url")?.to_string(),
        target_path,
        checksum: Some(descriptor_required_sha256(artifact, label)?.to_string()),
        checksum_algorithm: ChecksumAlgorithm::Sha256,
        size: Some(descriptor_size(artifact, "size")?),
        label: label.to_string(),
        error_context,
        progress_label: label.to_string(),
    })
}

pub(crate) fn run_remote_artifact_task(task: &RemoteArtifactTask) -> Result<(), String> {
    ensure_cached_artifact_with_checksum(
        &task.url,
        &task.target_path,
        task.checksum.as_deref(),
        task.checksum_algorithm,
        task.size,
        &task.label,
    )
    .map(|_| ())
    .map_err(|error| format!("{}: {error}", task.error_context))
}

struct LockedArtifacts<'a>(HashMap<&'a str, HashMap<&'a str, &'a Value>>);

impl<'a> LockedArtifacts<'a> {
    fn new(lock: &'a Value) -> Result<Self, String> {
        let artifacts = lock
            .get("artifacts")
            .and_then(Value::as_array)
            .ok_or_else(|| "서명된 Minecraft artifact lock에 artifacts가 없습니다.".to_string())?;
        let mut index = Self(HashMap::new());
        for artifact in artifacts {
            let kind = descriptor_string(artifact, "kind")?;
            let path = descriptor_string(artifact, "path")?;
            if index
                .0
                .entry(kind)
                .or_default()
                .insert(path, artifact)
                .is_some()
            {
                return Err(format!(
                    "서명된 Minecraft artifact lock에 중복 항목이 있습니다: {kind}:{path}"
                ));
            }
        }
        Ok(index)
    }

    fn get(&self, kind: &str, path: &str) -> Result<&'a Value, String> {
        self.0
            .get(kind)
            .and_then(|paths| paths.get(path))
            .copied()
            .ok_or_else(|| {
                format!("서명된 Minecraft artifact lock에 항목이 없습니다: {kind}:{path}")
            })
    }
}

pub(crate) fn ensure_locked_json_artifact(
    descriptor: &Value,
    target_path: &Path,
    label: &str,
) -> Result<Value, String> {
    ensure_cached_artifact(
        descriptor_string(descriptor, "url")?,
        target_path,
        Some(descriptor_required_sha256(descriptor, label)?),
        Some(descriptor_size(descriptor, "size")?),
        label,
    )?;
    read_locked_json(target_path, descriptor)
}

fn matching_locked_json(descriptor: &Value, bytes: &[u8]) -> Result<Option<Value>, String> {
    let expected_size = descriptor_size(descriptor, "size")?;
    let expected_hash = descriptor_required_sha256(descriptor, "실행 메타데이터")?;
    if bytes.len() as u64 != expected_size
        || format!("{:x}", Sha256::digest(bytes)) != expected_hash
    {
        return Ok(None);
    }
    serde_json::from_slice(bytes)
        .map(Some)
        .map_err(|error| format!("고정된 실행 메타데이터 JSON을 읽지 못했습니다: {error}"))
}

fn ensure_locked_fabric_profile(descriptor: &Value, target_path: &Path) -> Result<Value, String> {
    // Fabric Meta generates timestamps on demand. Use the exact original response
    // only when the verified distribution descriptor authenticates its bytes.
    if let Some(profile) = matching_locked_json(
        descriptor,
        include_bytes!("../../config/fabric-profile.snapshot.json"),
    )? {
        return Ok(profile);
    }
    ensure_locked_json_artifact(descriptor, target_path, "Fabric profile metadata")
}

pub(crate) fn ensure_remote_artifacts_parallel<F>(
    tasks: Vec<RemoteArtifactTask>,
    mut on_task_finished: F,
) -> Result<(), String>
where
    F: FnMut(usize, usize, &RemoteArtifactTask),
{
    if tasks.is_empty() {
        return Ok(());
    }

    let total = tasks.len();
    let mut completed = 0usize;
    let worker_count = total.min(MINECRAFT_DOWNLOAD_CONCURRENCY.max(1));
    let next_index = std::sync::atomic::AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel::<(usize, Result<(), String>)>();
    let mut first_error = None;

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);

        for _ in 0..worker_count {
            let tx = tx.clone();
            let tasks = &tasks;
            let next_index = &next_index;
            let failed = &failed;

            handles.push(scope.spawn(move || loop {
                if failed.load(Ordering::SeqCst) {
                    break;
                }

                let index = next_index.fetch_add(1, Ordering::SeqCst);
                if index >= tasks.len() {
                    break;
                }

                let result = run_remote_artifact_task(&tasks[index]);
                if result.is_err() {
                    failed.store(true, Ordering::SeqCst);
                }
                if tx.send((index, result)).is_err() {
                    break;
                }
            }));
        }

        drop(tx);

        for (index, result) in rx {
            completed += 1;
            let task = &tasks[index];
            on_task_finished(completed, total, task);

            if let Err(error) = result {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }

        for handle in handles {
            if handle.join().is_err() && first_error.is_none() {
                first_error = Some("다운로드 작업이 중단되었습니다.".to_string());
            }
        }
    });

    if let Some(error) = first_error {
        return Err(error);
    }

    Ok(())
}

pub(crate) fn push_unique_download_task(
    tasks: &mut Vec<RemoteArtifactTask>,
    seen_targets: &mut HashSet<PathBuf>,
    task: RemoteArtifactTask,
) {
    if seen_targets.insert(task.target_path.clone()) {
        tasks.push(task);
    }
}

pub(crate) fn library_allowed_on_windows(library: &Value) -> bool {
    let Some(rules) = library.get("rules").and_then(Value::as_array) else {
        return true;
    };
    let mut allowed = false;

    for rule in rules {
        let action = rule
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("allow");
        let os_matches = rule
            .get("os")
            .and_then(Value::as_object)
            .and_then(|os| os.get("name"))
            .and_then(Value::as_str)
            .is_none_or(|name| name == "windows");

        if os_matches {
            allowed = action != "disallow";
        }
    }

    allowed
}

pub(crate) fn flatten_argument_list(raw_arguments: Option<&Value>) -> Vec<String> {
    let mut args = Vec::new();

    for entry in raw_arguments
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        if let Some(value) = entry.as_str() {
            args.push(value.to_string());
            continue;
        }

        if !entry.is_object() || !library_allowed_on_windows(entry) {
            continue;
        }

        match entry.get("value") {
            Some(Value::String(value)) => args.push(value.to_string()),
            Some(Value::Array(values)) => {
                args.extend(values.iter().filter_map(Value::as_str).map(str::to_string));
            }
            _ => {}
        }
    }

    args
}

pub(crate) fn normalize_launch_args(
    args: Vec<String>,
    version_id: &str,
    asset_index_name: &str,
) -> Vec<String> {
    let mut normalized = Vec::new();
    let mut index = 0;

    while index < args.len() {
        let current = &args[index];
        let next = args.get(index + 1);
        let is_quick_play_arg = current.starts_with("--quickPlay");

        if current == "-cp"
            || current == "${classpath}"
            || current == "--demo"
            || (current == "--clientId" && next.is_some_and(|value| value == "${clientid}"))
            || (current == "--xuid" && next.is_some_and(|value| value == "${auth_xuid}"))
            || is_quick_play_arg
            || current.starts_with("${quickPlay")
        {
            index += if current == "-cp"
                || current == "--clientId"
                || current == "--xuid"
                || (is_quick_play_arg && next.is_some_and(|value| value.starts_with("${quickPlay")))
            {
                2
            } else {
                1
            };
            continue;
        }

        normalized.push(
            current
                .replace("${version_name}", version_id)
                .replace("${assets_root}", "${assets_directory}")
                .replace("${assets_index_name}", asset_index_name)
                .replace("${version_type}", "release"),
        );
        index += 1;
    }

    normalized
}

fn maven_library_download_task(
    libraries_root: &Path,
    library: &Value,
    artifact_lock: &LockedArtifacts<'_>,
) -> Result<Option<(RemoteArtifactTask, String)>, String> {
    if !library_allowed_on_windows(library) {
        return Ok(None);
    }

    if let Some(artifact) = library.pointer("/downloads/artifact") {
        let artifact_path = descriptor_string(artifact, "path")?.to_string();
        let artifact_relative_path = validated_artifact_relative_path(&artifact_path)?;
        let target_path = libraries_root.join(&artifact_relative_path);
        let classpath_entry = format!(
            "libraries/{}",
            artifact_relative_path.to_string_lossy().replace('\\', "/")
        );
        let locked = artifact_lock.get("library", &artifact_path)?;
        if descriptor_string(locked, "url")? != descriptor_string(artifact, "url")? {
            return Err(format!(
                "서명된 artifact URL이 Minecraft metadata와 일치하지 않습니다: {artifact_path}"
            ));
        }
        let task = locked_remote_artifact_task(
            locked,
            target_path,
            &artifact_path,
            format!("Minecraft 라이브러리 설치 실패 ({artifact_path})"),
        )?;
        return Ok(Some((task, classpath_entry)));
    }

    let name = descriptor_string(library, "name")?;
    let relative_path = maven_artifact_relative_path(name)?;
    let base_url = library
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("https://libraries.minecraft.net/");
    let url = format!("{}/{relative_path}", base_url.trim_end_matches('/'));
    let artifact_relative_path = validated_artifact_relative_path(&relative_path)?;
    let target_path = libraries_root.join(&artifact_relative_path);
    let classpath_entry = format!("libraries/{relative_path}");

    let locked = artifact_lock.get("library", &relative_path)?;
    if descriptor_string(locked, "url")? != url {
        return Err(format!(
            "서명된 artifact URL이 Fabric profile과 일치하지 않습니다: {relative_path}"
        ));
    }
    let task = locked_remote_artifact_task(
        locked,
        target_path,
        &relative_path,
        format!("Minecraft 라이브러리 설치 실패 ({relative_path})"),
    )?;
    Ok(Some((task, classpath_entry)))
}

fn native_library_download_task(
    libraries_root: &Path,
    library: &Value,
    artifact_lock: &LockedArtifacts<'_>,
) -> Result<Option<(RemoteArtifactTask, String, PathBuf)>, String> {
    if !library_allowed_on_windows(library) {
        return Ok(None);
    }

    let Some(native_key) = library
        .get("natives")
        .and_then(Value::as_object)
        .and_then(|natives| natives.get("windows"))
        .and_then(Value::as_str)
    else {
        return Ok(None);
    };
    let native_key = native_key.replace(
        "${arch}",
        if cfg!(target_pointer_width = "64") {
            "64"
        } else {
            "32"
        },
    );
    let Some(classifier) = library.pointer(&format!("/downloads/classifiers/{native_key}")) else {
        return Ok(None);
    };
    let artifact_path = descriptor_string(classifier, "path")?.to_string();
    let artifact_relative_path = validated_artifact_relative_path(&artifact_path)?;
    let target_path = libraries_root.join(&artifact_relative_path);

    let locked = artifact_lock.get("native-archive", &artifact_path)?;
    if descriptor_string(locked, "url")? != descriptor_string(classifier, "url")? {
        return Err(format!(
            "서명된 native artifact URL이 Minecraft metadata와 일치하지 않습니다: {artifact_path}"
        ));
    }
    let task = locked_remote_artifact_task(
        locked,
        target_path.clone(),
        &artifact_path,
        format!("Minecraft native 라이브러리 설치 실패 ({artifact_path})"),
    )?;
    Ok(Some((task, artifact_path, target_path)))
}

fn ensure_minecraft_libraries_parallel(
    libraries_root: &Path,
    natives_root: &Path,
    libraries: &[Value],
    artifact_lock: &LockedArtifacts<'_>,
    classpath: &mut Vec<String>,
) -> Result<(), String> {
    let mut downloads = Vec::new();
    let mut seen_targets = HashSet::new();
    let mut classpath_entries = Vec::new();
    let mut native_archives = Vec::new();
    let mut seen_native_archives = HashSet::new();

    for library in libraries {
        if let Some((task, classpath_entry)) =
            maven_library_download_task(libraries_root, library, artifact_lock)?
        {
            classpath_entries.push(classpath_entry);
            push_unique_download_task(&mut downloads, &mut seen_targets, task);
        }

        if let Some((task, artifact_path, target_path)) =
            native_library_download_task(libraries_root, library, artifact_lock)?
        {
            if seen_native_archives.insert(target_path.clone()) {
                native_archives.push((artifact_path, target_path));
            }
            push_unique_download_task(&mut downloads, &mut seen_targets, task);
        }
    }

    ensure_remote_artifacts_parallel(downloads, |_, _, _| {})?;
    classpath.extend(classpath_entries);

    for (artifact_path, target_path) in native_archives {
        extract_zip_file_with_limits(&target_path, natives_root, NATIVE_ZIP_EXTRACTION_LIMITS)
            .map_err(|error| {
                format!("Minecraft native 라이브러리 압축 해제 실패 ({artifact_path}): {error}")
            })?;
    }

    Ok(())
}

fn ensure_maven_libraries_parallel(
    libraries_root: &Path,
    libraries: &[Value],
    artifact_lock: &LockedArtifacts<'_>,
    classpath: &mut Vec<String>,
) -> Result<(), String> {
    let mut downloads = Vec::new();
    let mut seen_targets = HashSet::new();
    let mut classpath_entries = Vec::new();

    for library in libraries {
        if let Some((task, classpath_entry)) =
            maven_library_download_task(libraries_root, library, artifact_lock)?
        {
            classpath_entries.push(classpath_entry);
            push_unique_download_task(&mut downloads, &mut seen_targets, task);
        }
    }

    ensure_remote_artifacts_parallel(downloads, |_, _, _| {})?;
    classpath.extend(classpath_entries);
    Ok(())
}

pub(crate) fn minecraft_asset_file_name(asset_name: &str, hash: &str) -> String {
    Path::new(asset_name)
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .filter(|file_name| !file_name.trim().is_empty())
        .unwrap_or(hash)
        .to_string()
}

pub(crate) fn ensure_minecraft_assets(
    app: &tauri::AppHandle,
    assets_root: &Path,
    version_json: &Value,
) -> Result<String, String> {
    let asset_index = version_json
        .get("assetIndex")
        .ok_or_else(|| "Minecraft assetIndex가 없습니다.".to_string())?;
    let asset_index_id = descriptor_string(asset_index, "id")?.to_string();
    let checksum = descriptor_string(asset_index, "sha1")?;
    if !safe_path_component(&asset_index_id)
        || checksum.len() != 40
        || !checksum.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("Minecraft assetIndex 경로나 SHA-1이 잘못되었습니다.".into());
    }
    let asset_index_path = assets_root
        .join("indexes")
        .join(format!("{asset_index_id}.json"));

    ensure_remote_artifact(
        descriptor_string(asset_index, "url")?,
        &asset_index_path,
        Some(checksum),
        descriptor_optional_size(asset_index, "size"),
        "asset index",
    )
    .map_err(|error| format!("Minecraft asset index 설치 실패: {error}"))?;

    let bytes = fs::read(&asset_index_path).map_err(|e| e.to_string())?;
    if !format!("{:x}", Sha1::digest(&bytes)).eq_ignore_ascii_case(checksum) {
        return Err("Minecraft assetIndex 해시가 일치하지 않습니다.".into());
    }
    let asset_index_json: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let objects = asset_index_json
        .get("objects")
        .and_then(Value::as_object)
        .ok_or_else(|| "Minecraft asset index objects가 없습니다.".to_string())?;

    let mut asset_downloads = Vec::new();
    let mut seen_targets = HashSet::new();

    for (asset_name, object) in objects {
        let Some(hash) = object.get("hash").and_then(Value::as_str) else {
            continue;
        };
        if hash.len() != 40 || !hash.chars().all(|character| character.is_ascii_hexdigit()) {
            return Err(format!(
                "Minecraft asset hash가 올바르지 않습니다: {asset_name} ({hash})"
            ));
        }

        let object_path = assets_root.join("objects").join(&hash[0..2]).join(hash);
        let url = format!(
            "https://resources.download.minecraft.net/{}/{}",
            &hash[0..2],
            hash
        );
        let mut task = remote_artifact_task(
            &url,
            object_path.clone(),
            Some(hash),
            object.get("size").and_then(Value::as_u64),
            hash,
            format!(
                "Minecraft 리소스 다운로드 실패 (asset: {asset_name}, hash: {hash}, target: {})",
                display_path(&object_path)
            ),
        );
        task.progress_label = minecraft_asset_file_name(asset_name, hash);
        push_unique_download_task(&mut asset_downloads, &mut seen_targets, task);
    }

    let mut report_progress = file_progress_reporter(app, 0.76, 0.86, "다운로드중");
    ensure_remote_artifacts_parallel(asset_downloads, |completed, total, task| {
        report_progress(completed, total, Path::new(&task.progress_label));
    })?;

    Ok(asset_index_id)
}

fn ensure_fabric_remote_client_installed(
    app: &tauri::AppHandle,
    data_directory: &Path,
    server_manifest: &Value,
    channel: &Value,
    client_bundle: &Value,
    install_checkpoint: &mut Value,
    verification: &FileVerification,
) -> Result<(PathBuf, Value), String> {
    let minecraft_version = descriptor_string(server_manifest, "minecraftVersion")?;
    let loader_version = descriptor_string(client_bundle, "loaderVersion")?.to_string();
    if loader_version == "latest" {
        return Err("Fabric loader 버전은 signed manifest에 고정되어야 합니다.".to_string());
    }
    let artifact_lock = client_bundle
        .get("lock")
        .ok_or_else(|| "서명된 Minecraft artifact lock이 없습니다.".to_string())?;
    if descriptor_string(artifact_lock, "minecraftVersion")? != minecraft_version
        || descriptor_string(artifact_lock, "loaderVersion")? != loader_version
    {
        return Err("Minecraft artifact lock 버전이 실행 설정과 일치하지 않습니다.".to_string());
    }
    let locked_artifacts = LockedArtifacts::new(artifact_lock)?;

    let staged_path = profile_staged_path(data_directory, channel);
    ensure_local_path(&staged_path)?;
    fs::create_dir_all(&staged_path).map_err(|error| {
        io_error(
            "Fabric staged 폴더를 만들지 못했습니다",
            &staged_path,
            error,
        )
    })?;

    emit_launch_state(app, "Minecraft 설치 1/5: 실행 정보 확인", 0.58);
    let metadata_root = data_directory
        .join("downloads")
        .join("minecraft-metadata")
        .join(minecraft_version);
    let version_json_path = metadata_root.join("version.json");
    let version_json = ensure_locked_json_artifact(
        artifact_lock
            .get("versionMetadata")
            .ok_or_else(|| "artifact lock에 Minecraft version metadata가 없습니다.".to_string())?,
        &version_json_path,
        "Minecraft version metadata",
    )?;
    if version_json.get("id").and_then(Value::as_str) != Some(minecraft_version) {
        return Err("고정된 Minecraft version metadata의 id가 일치하지 않습니다.".to_string());
    }
    let fabric_profile_path = metadata_root.join(format!("fabric-{loader_version}.json"));
    let fabric_profile_descriptor = artifact_lock
        .get("fabricProfile")
        .ok_or_else(|| "artifact lock에 Fabric profile metadata가 없습니다.".to_string())?;
    let fabric_profile =
        ensure_locked_fabric_profile(fabric_profile_descriptor, &fabric_profile_path)?;
    if fabric_profile
        .get("mainClass")
        .and_then(Value::as_str)
        .is_none()
    {
        return Err("고정된 Fabric profile에 mainClass가 없습니다.".to_string());
    }
    mark_install_checkpoint(install_checkpoint, MINECRAFT_INSTALL_STAGES[0])?;

    let game_root = staged_path.clone();
    let libraries_root = game_root.join("libraries");
    let natives_root = game_root.join("natives");
    remove_path_if_exists(&natives_root)?;
    let versions_root = game_root.join("versions").join(minecraft_version);
    let assets_root = game_root.join("assets");
    fs::create_dir_all(&libraries_root).map_err(|error| {
        io_error(
            "Minecraft libraries 폴더를 만들지 못했습니다",
            &libraries_root,
            error,
        )
    })?;
    fs::create_dir_all(&natives_root).map_err(|error| {
        io_error(
            "Minecraft natives 폴더를 만들지 못했습니다",
            &natives_root,
            error,
        )
    })?;
    fs::create_dir_all(&versions_root).map_err(|error| {
        io_error(
            "Minecraft versions 폴더를 만들지 못했습니다",
            &versions_root,
            error,
        )
    })?;
    emit_launch_state(app, "Minecraft 설치 2/5: 기본 라이브러리", 0.64);
    let mut classpath = Vec::new();
    ensure_minecraft_libraries_parallel(
        &libraries_root,
        &natives_root,
        version_json
            .get("libraries")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        &locked_artifacts,
        &mut classpath,
    )?;
    mark_install_checkpoint(install_checkpoint, MINECRAFT_INSTALL_STAGES[1])?;

    emit_launch_state(app, "Minecraft 설치 3/5: Fabric 라이브러리", 0.70);
    ensure_maven_libraries_parallel(
        &libraries_root,
        fabric_profile
            .get("libraries")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        &locked_artifacts,
        &mut classpath,
    )?;
    mark_install_checkpoint(install_checkpoint, MINECRAFT_INSTALL_STAGES[2])?;

    let client_jar_relative = format!("versions/{minecraft_version}/{minecraft_version}.jar");
    let locked_client = locked_artifacts.get("client", &client_jar_relative)?;
    let client_download = version_json
        .pointer("/downloads/client")
        .ok_or_else(|| "Minecraft client 다운로드 정보가 없습니다.".to_string())?;
    if descriptor_string(locked_client, "url")? != descriptor_string(client_download, "url")? {
        return Err(
            "서명된 client artifact URL이 Minecraft metadata와 일치하지 않습니다.".to_string(),
        );
    }
    emit_launch_state(app, "Minecraft 설치 4/5: 클라이언트 파일", 0.73);
    ensure_cached_artifact(
        descriptor_string(locked_client, "url")?,
        &staged_path.join(&client_jar_relative),
        Some(descriptor_required_sha256(
            locked_client,
            "Minecraft client jar",
        )?),
        Some(descriptor_size(locked_client, "size")?),
        "Minecraft client jar",
    )
    .map(|_| ())
    .map_err(|error| format!("Minecraft client jar 설치 실패: {error}"))?;
    classpath.push(client_jar_relative);
    mark_install_checkpoint(install_checkpoint, MINECRAFT_INSTALL_STAGES[3])?;

    emit_launch_state(app, "Minecraft 설치 5/5: 리소스 파일", 0.76);
    let asset_index_name = ensure_minecraft_assets(app, &assets_root, &version_json)?;
    mark_install_checkpoint(install_checkpoint, MINECRAFT_INSTALL_STAGES[4])?;
    let launch_profile = fabric_launch_profile(
        channel,
        &version_json,
        &fabric_profile,
        &asset_index_name,
        classpath,
    )?;
    verify_native_files(&staged_path, artifact_lock)?;
    let launch_profile_path = staged_path.join("launch-profile.json");
    write_normalized_launch_profile(&launch_profile_path, launch_profile)?;

    emit_launch_state(app, "게임 파일 적용", 0.88);
    preserve_profile_content(&profile_root_path(), &staged_path)?;
    replace_directory_atomic(&profile_root_path(), &staged_path)?;
    remove_path_if_exists(&profile_staged_root_path(data_directory))?;
    cleanup_empty_launcher_cache_dirs(data_directory);
    verify_profile_installation(data_directory, channel, verification)
}

pub(crate) fn locked_profile_artifact_path(artifact: &Value) -> Result<PathBuf, String> {
    let kind = descriptor_string(artifact, "kind")?;
    let path = validated_artifact_relative_path(descriptor_string(artifact, "path")?)?;
    match kind {
        "library" | "native-archive" => Ok(Path::new("libraries").join(path)),
        "client" => Ok(path),
        _ => Err(format!("지원하지 않는 locked artifact 종류입니다: {kind}")),
    }
}

pub(crate) fn verify_locked_profile_artifacts(
    profile_root: &Path,
    launch_profile: &Value,
    channel: &Value,
    verification: &FileVerification,
) -> Result<Vec<String>, String> {
    let lock = channel
        .pointer("/clientBundle/lock")
        .ok_or("서명된 Minecraft artifact lock이 없습니다.")?;
    let artifacts = lock
        .get("artifacts")
        .and_then(Value::as_array)
        .ok_or_else(|| "서명된 Minecraft artifact lock이 비어 있습니다.".to_string())?;
    let verified_classpath = verify_files_in_parallel(artifacts, |artifact| {
        let relative_path = locked_profile_artifact_path(artifact)?;
        let relative_text = relative_path.to_string_lossy().replace('\\', "/");
        let kind = descriptor_string(artifact, "kind")?;
        verification.check(profile_root, &profile_root.join(relative_path), artifact)?;
        Ok(matches!(kind, "library" | "client").then_some(relative_text))
    })?;
    let mut expected: Vec<_> = verified_classpath.into_iter().flatten().collect();
    expected.sort();
    expected.dedup();
    let mut cached = value_string_vec(launch_profile.get("classpath"));
    cached.sort();
    cached.dedup();
    if expected.is_empty() || cached != expected {
        return Err(
            "launch-profile.json classpath가 signed artifact lock과 일치하지 않습니다.".to_string(),
        );
    }
    Ok(expected)
}

fn fabric_launch_profile(
    channel: &Value,
    version: &Value,
    fabric: &Value,
    asset_index: &str,
    classpath: Vec<String>,
) -> Result<Value, String> {
    let bundle = &channel["clientBundle"];
    let lock = &bundle["lock"];
    let minecraft = descriptor_string(lock, "minecraftVersion")?;
    if version["id"] != minecraft || !safe_path_component(asset_index) {
        return Err("Minecraft 실행 메타데이터가 올바르지 않습니다.".into());
    }
    let version_id = fabric["id"].as_str().unwrap_or(minecraft);
    let arguments = |key: &str| {
        let mut args = flatten_argument_list(version["arguments"].get(key));
        args.extend(flatten_argument_list(fabric["arguments"].get(key)));
        normalize_launch_args(args, version_id, asset_index)
    };
    Ok(json!({
        "schemaVersion": 1,
        "bundleId": bundle["bundleId"].as_str().unwrap_or("egoverse-client"),
        "bundleVersion": channel["version"],
        "minecraftVersion": minecraft,
        "loader": "fabric",
        "mainClass": descriptor_string(fabric, "mainClass")?,
        "classpath": classpath,
        "jvmArgs": arguments("jvm"),
        "gameArgs": arguments("game"),
        "gameDirectory": ".",
        "assetsDirectory": "assets",
        "nativesDirectory": "natives",
        "loggingConfigFile": "",
        "auth": { "required": true },
        "java": { "requiredMajorVersion": version.pointer("/javaVersion/majorVersion").and_then(Value::as_u64).unwrap_or(25) },
        "metadata": {
            "source": "fabricRemote",
            "fabricLoaderVersion": lock["loaderVersion"],
            "fabricProfileUrl": lock["fabricProfile"]["url"]
        }
    }))
}

fn read_locked_json(path: &Path, descriptor: &Value) -> Result<Value, String> {
    ensure_local_path(path)?;
    let size = descriptor_size(descriptor, "size")?;
    if size > 16 * 1024 * 1024 {
        return Err("실행 메타데이터가 너무 큽니다.".into());
    }
    let mut bytes = Vec::new();
    open_local_file(path, OpenOptions::new().read(true))
        .and_then(|file| file.take(size + 1).read_to_end(&mut bytes))
        .map_err(|e| io_error("실행 메타데이터를 읽지 못했습니다", path, e))?;
    // Parse the exact bytes we hashed, without reopening a replaceable path.
    matching_locked_json(descriptor, &bytes)?
        .ok_or_else(|| "실행 메타데이터가 서명된 해시와 일치하지 않습니다.".into())
}

fn check_file_inventory(directory: &Path, allowed: &HashSet<PathBuf>) -> Result<(), String> {
    ensure_local_path(directory)?;
    if !directory.exists() {
        return Ok(());
    }
    let mut pending = vec![directory.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if is_profile_link(&meta) || (!meta.is_dir() && !allowed.contains(&path)) {
                return Err(format!(
                    "등록되지 않은 실행 파일 또는 연결 경로입니다: {}",
                    display_path(&path)
                ));
            }
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

fn verify_native_files(root: &Path, lock: &Value) -> Result<(), String> {
    let dir = root.join("natives");
    let mut allowed = HashSet::new();
    for artifact in lock["artifacts"]
        .as_array()
        .ok_or("라이브러리 목록이 없습니다.")?
        .iter()
        .filter(|item| item["kind"] == "native-archive")
    {
        let source = root.join(locked_profile_artifact_path(artifact)?);
        ensure_safe_profile_path(root, &source)?;
        validate_zip_archive_limits(&source, NATIVE_ZIP_EXTRACTION_LIMITS)?;
        let file = File::open(&source).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let path = dir.join(entry.enclosed_name().ok_or("잘못된 native 경로입니다.")?);
            ensure_safe_profile_path(root, &path)?;
            let mut digest = Sha256::new();
            let size = entry.size();
            let read =
                io::copy(&mut entry.take(size + 1), &mut digest).map_err(|e| e.to_string())?;
            if read != size || sha256_file(&path)? != format!("{:x}", digest.finalize()) {
                return Err("압축 해제된 native 파일이 일치하지 않습니다.".into());
            }
            allowed.insert(path);
        }
    }
    check_file_inventory(&dir, &allowed)
}

fn verified_launch_profile(
    data_directory: &Path,
    channel: &Value,
    classpath: Vec<String>,
) -> Result<Value, String> {
    let lock = channel
        .pointer("/clientBundle/lock")
        .ok_or("클라이언트 실행 정보에 서명된 잠금 파일이 필요합니다.")?;
    let metadata = data_directory
        .join("downloads/minecraft-metadata")
        .join(descriptor_string(lock, "minecraftVersion")?);
    let version = ensure_locked_json_artifact(
        &lock["versionMetadata"],
        &metadata.join("version.json"),
        "Minecraft version metadata",
    )?;
    let fabric_path = metadata.join(format!(
        "fabric-{}.json",
        descriptor_string(lock, "loaderVersion")?
    ));
    let fabric = ensure_locked_fabric_profile(&lock["fabricProfile"], &fabric_path)?;
    // Use only authenticated metadata and the verified lock for execution.
    fabric_launch_profile(
        channel,
        &version,
        &fabric,
        descriptor_string(&version["assetIndex"], "id")?,
        classpath,
    )
}

pub(crate) fn verify_profile_installation(
    data_directory: &Path,
    channel: &Value,
    verification: &FileVerification,
) -> Result<(PathBuf, Value), String> {
    let current_path = profile_root_path();
    let path = current_path.join("launch-profile.json");
    ensure_local_path(&path)?;
    let cached = read_json_file(&path)?;
    let classpath = verify_locked_profile_artifacts(&current_path, &cached, channel, verification)?;
    let profile = verified_launch_profile(data_directory, channel, classpath)?;
    ensure_required_launch_profile_fields(&profile)?;
    verify_native_files(&current_path, &channel["clientBundle"]["lock"])?;
    Ok((current_path, profile))
}

pub(crate) fn ensure_required_launch_profile_fields(launch_profile: &Value) -> Result<(), String> {
    for field in [
        "bundleId",
        "bundleVersion",
        "minecraftVersion",
        "loader",
        "mainClass",
        "gameDirectory",
        "assetsDirectory",
        "nativesDirectory",
    ] {
        let value = descriptor_string(launch_profile, field)?;
        if matches!(
            field,
            "gameDirectory" | "assetsDirectory" | "nativesDirectory"
        ) {
            validate_launch_profile_relative_path(field, value)?;
        }
    }

    let classpath = value_string_vec(launch_profile.get("classpath"));
    if classpath.is_empty() {
        return Err("launch-profile.json classpath 항목이 비어 있습니다.".to_string());
    }
    for entry in &classpath {
        validate_launch_profile_relative_path("classpath", entry)?;
    }

    if value_string_vec(launch_profile.get("gameArgs"))
        .iter()
        .any(|arg| {
            arg == "--demo" || arg.starts_with("--quickPlay") || arg.starts_with("${quickPlay")
        })
    {
        return Err(
            "launch-profile.json에 레거시 quick play 또는 demo 인자가 남아 있습니다.".to_string(),
        );
    }

    Ok(())
}

pub(crate) fn validate_launch_profile_relative_path(
    field: &str,
    value: &str,
) -> Result<(), String> {
    let path = Path::new(value);
    if value.trim().is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "launch-profile.json {field} 경로는 번들 내부 상대 경로여야 합니다: {value}"
        ));
    }
    Ok(())
}

pub(crate) fn normalize_profile_relative_path(value: &str) -> String {
    let normalized = value.replace('\\', "/");

    if normalized == "game/.minecraft" {
        return ".".to_string();
    }

    normalized
        .strip_prefix("game/.minecraft/")
        .unwrap_or(&normalized)
        .to_string()
}

pub(crate) fn normalize_profile_launch_profile(launch_profile: &mut Value) {
    let Some(profile) = launch_profile.as_object_mut() else {
        return;
    };

    for field in ["gameDirectory", "assetsDirectory", "nativesDirectory"] {
        if let Some(Value::String(value)) = profile.get_mut(field) {
            *value = normalize_profile_relative_path(value);
        }
    }

    for field in ["classpath", "classPath"] {
        let Some(Value::Array(entries)) = profile.get_mut(field) else {
            continue;
        };

        for entry in entries {
            if let Value::String(value) = entry {
                *value = normalize_profile_relative_path(value);
            }
        }
    }
}

pub(crate) fn write_normalized_launch_profile(
    path: &Path,
    mut launch_profile: Value,
) -> Result<(), String> {
    normalize_profile_launch_profile(&mut launch_profile);
    let content =
        serde_json::to_string_pretty(&launch_profile).map_err(|error| error.to_string())?;
    write_config_file_atomically(path, &format!("{content}\n"))
}

pub(crate) fn migrate_legacy_client_profile_if_needed(
    data_directory: &Path,
    server_manifest: &Value,
) -> Result<(), String> {
    let profile_path = profile_root_path();
    let legacy_data_profile_path = legacy_data_profile_path(data_directory);
    let legacy_current_path = legacy_client_current_path(data_directory, server_manifest);
    let legacy_profile_path = legacy_current_path.join("game").join(".minecraft");
    let legacy_launch_profile_path = legacy_current_path.join("launch-profile.json");

    if !profile_path.exists() && legacy_data_profile_path.exists() {
        if let Some(parent) = profile_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                io_error(
                    "Minecraft 프로필 상위 폴더를 만들지 못했습니다",
                    parent,
                    error,
                )
            })?;
        }

        fs::rename(&legacy_data_profile_path, &profile_path).map_err(|error| {
            contextual_error(
                &format!(
                    "data 안의 Minecraft 프로필을 루트 경로로 이동하지 못했습니다 (from: {}, to: {})",
                    display_path(&legacy_data_profile_path),
                    display_path(&profile_path)
                ),
                error,
            )
        })?;
    }

    if !profile_path.exists() && legacy_profile_path.exists() {
        if let Some(parent) = profile_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                io_error(
                    "Minecraft 프로필 상위 폴더를 만들지 못했습니다",
                    parent,
                    error,
                )
            })?;
        }

        fs::rename(&legacy_profile_path, &profile_path).map_err(|error| {
            contextual_error(
                &format!(
                    "레거시 Minecraft 프로필을 새 경로로 이동하지 못했습니다 (from: {}, to: {})",
                    display_path(&legacy_profile_path),
                    display_path(&profile_path)
                ),
                error,
            )
        })?;
    }

    let launch_profile_path = profile_path.join("launch-profile.json");

    if profile_path.exists() && !launch_profile_path.exists() && legacy_launch_profile_path.exists()
    {
        let legacy_launch_profile = read_json_file(&legacy_launch_profile_path)?;
        write_normalized_launch_profile(&launch_profile_path, legacy_launch_profile)?;
    }

    if profile_path.exists() {
        let _ = remove_path_if_exists(&legacy_current_path);
    }

    let _ = remove_path_if_exists(&legacy_client_staged_root_path(
        data_directory,
        server_manifest,
    ));
    Ok(())
}

pub(crate) fn ensure_client_bundle_installed(
    app: &tauri::AppHandle,
    data_directory: &Path,
    server_manifest: &Value,
    channel: &Value,
    force_install: bool,
    install_checkpoint: &mut Value,
    verification: &FileVerification,
) -> Result<(PathBuf, Value), String> {
    emit_launch_state(app, "게임 파일 확인", 0.54);
    migrate_legacy_client_profile_if_needed(data_directory, server_manifest)?;

    if !force_install {
        if let Ok(profile) = verify_profile_installation(data_directory, channel, verification) {
            for stage in MINECRAFT_INSTALL_STAGES {
                mark_install_checkpoint(install_checkpoint, stage)?;
            }
            remove_path_if_exists(&profile_staged_root_path(data_directory))?;
            cleanup_empty_launcher_cache_dirs(data_directory);
            return Ok(profile);
        }
    }

    verification.forget_under(&profile_root_path());
    let client_bundle = channel
        .get("clientBundle")
        .ok_or_else(|| "배포 manifest에 clientBundle 정보가 없습니다.".to_string())?;

    if client_bundle.get("sourceType").and_then(Value::as_str) != Some("fabricRemote") {
        return Err("서명된 Fabric artifact lock이 있는 클라이언트만 지원합니다.".into());
    }
    ensure_fabric_remote_client_installed(
        app,
        data_directory,
        server_manifest,
        channel,
        client_bundle,
        install_checkpoint,
        verification,
    )
}

#[cfg(test)]
mod client_config_tests {
    use super::*;

    #[test]
    fn seeds_mod_defaults_once_and_preserves_existing_preferences() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-xaero-profile-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let path = root.join("config/xaero/minimap/profiles/default.cfg");
        seed_xaero_minimap_profile(&root).unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .lines()
            .any(|line| line == "minimap_open_slime_chunks_screen = false"));

        let timestamps = root.join("config/chattytimestamps.toml");
        assert!(fs::read_to_string(&timestamps)
            .unwrap()
            .lines()
            .any(|line| line == "showDate = true"));
        let custom_timestamps = "displayType = \"HOVER_TEXT\"\nshowDate = false\n";
        fs::write(&timestamps, custom_timestamps).unwrap();
        let existing = "profile_name = Default\nminimap_open_slime_chunks_screen = true\n";
        fs::write(&path, existing).unwrap();
        seed_xaero_minimap_profile(&root).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), existing);
        assert_eq!(fs::read_to_string(timestamps).unwrap(), custom_timestamps);

        assert!(fs::read_to_string(
            root.join("config/sodiumextrainformation/telemetry-config.json")
        )
        .unwrap()
        .contains("\"enable_telemetry\": false"));
        assert!(fs::read_to_string(root.join("config/modmenu.json"))
            .unwrap()
            .contains("\"update_checker\": false"));
        assert!(fs::read_to_string(root.join("config/iris.properties"))
            .unwrap()
            .contains("disableUpdateMessage=true"));
        assert!(
            fs::read_to_string(root.join("config/modernfix-mixins.properties"))
                .unwrap()
                .contains("mixin.perf.remove_biome_temperature_cache=false")
        );
        assert!(!root.join("config/kokonut-updater.properties").exists());

        remove_path_if_exists(&root).unwrap();
    }
}

#[cfg(test)]
mod launch_profile_path_tests {
    use super::*;

    fn locked_test_channel(root: &Path) -> (Value, Value) {
        let library_path = root.join("libraries/example/library.jar");
        let client_path = root.join("versions/1.0/client.jar");
        ensure_parent_dir(&library_path).unwrap();
        ensure_parent_dir(&client_path).unwrap();
        fs::write(&library_path, b"library").unwrap();
        fs::write(&client_path, b"client").unwrap();
        let channel = json!({
            "clientBundle": {
                "lock": {
                    "artifacts": [
                        {
                            "url": "https://libraries.minecraft.net/example/library.jar",
                            "path": "example/library.jar",
                            "kind": "library",
                            "size": 7,
                            "sha256": sha256_file(&library_path).unwrap()
                        },
                        {
                            "url": "https://piston-data.mojang.com/client.jar",
                            "path": "versions/1.0/client.jar",
                            "kind": "client",
                            "size": 6,
                            "sha256": sha256_file(&client_path).unwrap()
                        }
                    ]
                }
            }
        });
        let profile = json!({
            "classpath": ["libraries/example/library.jar", "versions/1.0/client.jar"]
        });
        (channel, profile)
    }

    #[test]
    fn bundled_fabric_snapshot_matches_the_signed_descriptor_without_network() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../config/distribution.json")).unwrap();
        let lock: Value =
            serde_json::from_str(include_str!("../../config/minecraft-artifacts.lock.json"))
                .unwrap();
        let descriptor = &manifest["channels"]["stable"]["clientBundle"]["lock"]["fabricProfile"];
        assert_eq!(descriptor, &lock["fabricProfile"]);
        let profile =
            ensure_locked_fabric_profile(descriptor, Path::new("unused-fabric-cache.json"))
                .expect("the embedded original response must work without downloads");
        assert_eq!(profile["inheritsFrom"], lock["minecraftVersion"]);
        assert_eq!(
            profile["id"],
            format!(
                "fabric-loader-{}-{}",
                lock["loaderVersion"].as_str().unwrap(),
                lock["minecraftVersion"].as_str().unwrap()
            )
        );
        let mut bytes = include_bytes!("../../config/fabric-profile.snapshot.json").to_vec();
        bytes[0] ^= 1;
        assert!(matching_locked_json(descriptor, &bytes).unwrap().is_none());
        bytes.push(b' ');
        assert!(matching_locked_json(descriptor, &bytes).unwrap().is_none());
    }

    #[test]
    fn accepts_bundle_relative_paths() {
        assert!(validate_launch_profile_relative_path("gameDirectory", ".").is_ok());
        assert!(
            validate_launch_profile_relative_path("classpath", "libraries/example.jar").is_ok()
        );
    }

    #[test]
    fn rejects_paths_outside_the_bundle() {
        assert!(validate_launch_profile_relative_path("gameDirectory", "../outside").is_err());
        assert!(validate_launch_profile_relative_path("classpath", "C:\\outside.jar").is_err());
    }

    #[test]
    fn locked_profile_rejects_tampering_and_classpath_injection() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-locked-profile-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let (channel, mut profile) = locked_test_channel(&root);
        assert!(verify_locked_profile_artifacts(
            &root,
            &profile,
            &channel,
            &FileVerification::default()
        )
        .is_ok());

        profile
            .get_mut("classpath")
            .and_then(Value::as_array_mut)
            .unwrap()
            .push(Value::String("libraries/evil.jar".to_string()));
        assert!(verify_locked_profile_artifacts(
            &root,
            &profile,
            &channel,
            &FileVerification::default()
        )
        .is_err());

        profile
            .get_mut("classpath")
            .and_then(Value::as_array_mut)
            .unwrap()
            .pop();
        fs::write(root.join("libraries/example/library.jar"), b"tampered").unwrap();
        assert!(verify_locked_profile_artifacts(
            &root,
            &profile,
            &channel,
            &FileVerification::default()
        )
        .is_err());
        remove_path_if_exists(&root).unwrap();
    }

    #[test]
    fn only_locked_metadata_and_files_control_launch() {
        let root = tempfile::tempdir().unwrap();
        let (mut channel, mut cached) = locked_test_channel(root.path());
        let metadata = root.path().join("downloads/minecraft-metadata/1.0");
        fs::create_dir_all(&metadata).unwrap();
        let lock = &mut channel["clientBundle"]["lock"];
        lock["minecraftVersion"] = json!("1.0");
        lock["loaderVersion"] = json!("test");
        for (key, name, value) in [
            (
                "versionMetadata",
                "version.json",
                json!({"id": "1.0", "assetIndex": {"id":"1"}}),
            ),
            (
                "fabricProfile",
                "fabric-test.json",
                json!({"mainClass":"trusted.Main", "arguments":{"jvm":["-Dtrusted=true"]}}),
            ),
        ] {
            let bytes = serde_json::to_vec(&value).unwrap();
            fs::write(metadata.join(name), &bytes).unwrap();
            lock[key] = json!({
                "url": format!("https://libraries.minecraft.net/{name}"),
                "sha256": format!("{:x}", Sha256::digest(&bytes)),
                "size": bytes.len()
            });
        }
        cached["mainClass"] = json!("other.Main");
        cached["jvmArgs"] = json!(["-jar", "other.jar"]);
        cached["gameDirectory"] = json!("../other");
        fs::write(
            root.path()
                .join("libraries/example/library-natives-windows.jar"),
            b"extra",
        )
        .unwrap();
        let paths = verify_locked_profile_artifacts(
            root.path(),
            &cached,
            &channel,
            &FileVerification::default(),
        )
        .unwrap();
        let profile = verified_launch_profile(root.path(), &channel, paths).unwrap();
        assert_eq!(profile["mainClass"], "trusted.Main");
        assert_eq!(profile["gameDirectory"], ".");
        assert_eq!(profile["classpath"], cached["classpath"]);
        assert_eq!(profile["jvmArgs"], json!(["-Dtrusted=true"]));
        let lock = &channel["clientBundle"]["lock"];
        fs::write(metadata.join("version.json"), b"{}").unwrap();
        assert!(
            read_locked_json(&metadata.join("version.json"), &lock["versionMetadata"]).is_err()
        );
        let natives = root.path().join("natives");
        fs::create_dir(&natives).unwrap();
        verify_native_files(root.path(), lock).unwrap();
        fs::write(natives.join("unknown.dll"), b"extra").unwrap();
        assert!(verify_native_files(root.path(), lock).is_err());
    }

    #[test]
    fn runtime_inventory_rejects_a_tampered_dll() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-runtime-inventory-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let target = root.join("bin/example.dll");
        ensure_parent_dir(&target).unwrap();
        let java = root.join("bin/javaw.exe");
        fs::write(&java, b"java").unwrap();
        fs::write(&target, b"trusted").unwrap();
        let runtime = json!({
            "managedFiles": [{
                "path": "bin/javaw.exe",
                "size": 4,
                "sha256": sha256_file(&java).unwrap()
            }, {
                "path": "bin/example.dll",
                "size": 7,
                "sha256": sha256_file(&target).unwrap()
            }]
        });
        assert!(
            verify_runtime_managed_files(&root, &runtime, &FileVerification::default()).is_ok()
        );
        let extra = root.join("bin/version.dll");
        fs::write(&extra, b"unknown").unwrap();
        assert!(
            verify_runtime_managed_files(&root, &runtime, &FileVerification::default()).is_err()
        );
        fs::remove_file(extra).unwrap();
        fs::write(&target, b"altered").unwrap();
        assert!(
            verify_runtime_managed_files(&root, &runtime, &FileVerification::default()).is_err()
        );
        remove_path_if_exists(&root).unwrap();
    }
}
