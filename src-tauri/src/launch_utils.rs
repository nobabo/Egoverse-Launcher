use crate::*;
use std::io::BufRead;

const FILE_HASH_BUFFER_SIZE: usize = 128 * 1024;
const MAX_FILE_VERIFICATION_WORKERS: usize = 8;

pub(crate) fn is_profile_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

// Overlay extraction and mod management operate on existing user directories.
// Check every ancestor so an existing link cannot redirect a write elsewhere.
pub(crate) fn ensure_safe_profile_path(root: &Path, path: &Path) -> Result<(), String> {
    if !path_is_inside(root, path) {
        return Err("파일 경로가 허용된 폴더 밖으로 나갑니다.".to_string());
    }
    let mut current = Some(path);
    while let Some(candidate) = current {
        match fs::symlink_metadata(candidate) {
            Ok(metadata) if is_profile_link(&metadata) => {
                return Err(format!(
                    "파일 경로에 심볼릭 링크나 junction을 사용할 수 없습니다: {}",
                    display_path(candidate)
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(io_error(
                    "파일 경로를 확인하지 못했습니다",
                    candidate,
                    error,
                ))
            }
        }
        if candidate == root {
            break;
        }
        current = candidate.parent();
    }
    Ok(())
}

pub(crate) const GAME_RESOLUTION_OPTIONS: &[&str] = &[
    "default",
    "1280x720",
    "1366x768",
    "1600x900",
    "1920x1080",
    "2560x1440",
];

pub(crate) fn value_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn value_string_vec(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn split_user_args(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|argument| !argument.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn emit_launch_state(app: &tauri::AppHandle, label: &str, progress: f64) {
    let percent = (progress.clamp(0.0, 1.0) * 100.0).round() as u32;
    log_launch_event(&format!("[stage {percent:>3}%] {label}"));
    let _ = app.emit(
        "launcher:launch-state-changed",
        json!({
            "label": label,
            "progress": progress
        }),
    );
}

pub(crate) fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn io_error(action: &str, path: &Path, error: impl std::fmt::Display) -> String {
    format!("{action}: {} ({error})", display_path(path))
}

pub(crate) fn contextual_error(context: &str, error: impl std::fmt::Display) -> String {
    format!("{context}: {error}")
}

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    hash_file::<Sha256>(path, "SHA-256")
}

pub(crate) fn sha1_file(path: &Path) -> Result<String, String> {
    hash_file::<Sha1>(path, "SHA-1")
}

fn hash_file<D: Digest>(path: &Path, algorithm: &str) -> Result<String, String>
where
    sha2::digest::Output<D>: std::fmt::LowerHex,
{
    let file = File::open(path).map_err(|error| {
        io_error(
            &format!("{algorithm} 계산을 위해 파일을 열지 못했습니다"),
            path,
            error,
        )
    })?;
    let mut reader = io::BufReader::with_capacity(FILE_HASH_BUFFER_SIZE, file);
    let mut hasher = D::new();
    loop {
        let bytes = match reader.fill_buf() {
            Ok(bytes) if bytes.is_empty() => break,
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(io_error(
                    &format!("{algorithm} 계산 중 파일을 읽지 못했습니다"),
                    path,
                    error,
                ));
            }
        };
        let count = bytes.len();
        hasher.update(bytes);
        reader.consume(count);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub(crate) fn verify_files_in_parallel<T, R>(
    files: &[T],
    verify: impl Fn(&T) -> Result<R, String> + Sync,
) -> Result<Vec<R>, String>
where
    T: Sync,
    R: Send,
{
    let worker_count = std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(MAX_FILE_VERIFICATION_WORKERS)
        .min(files.len());
    if worker_count <= 1 {
        return files.iter().map(verify).collect();
    }

    std::thread::scope(|scope| {
        let verify = &verify;
        let handles: Vec<_> = files
            .chunks(files.len().div_ceil(worker_count))
            .map(|chunk| {
                scope.spawn(move || chunk.iter().map(verify).collect::<Result<Vec<_>, _>>())
            })
            .collect();
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| "파일 무결성 검증 스레드가 중단되었습니다.".to_string())?
            })
            .collect();
        let mut verified = Vec::with_capacity(files.len());
        for result in results {
            verified.extend(result?);
        }
        Ok(verified)
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ZipExtractionLimits {
    pub(crate) max_file_count: usize,
    pub(crate) max_entry_count: usize,
    pub(crate) max_path_depth: usize,
    pub(crate) max_uncompressed_size: u64,
}

pub(crate) const RUNTIME_ZIP_EXTRACTION_LIMITS: ZipExtractionLimits = ZipExtractionLimits {
    max_file_count: 20_000,
    max_entry_count: 24_000,
    max_path_depth: 32,
    max_uncompressed_size: 1024 * 1024 * 1024,
};
pub(crate) const CLIENT_ZIP_EXTRACTION_LIMITS: ZipExtractionLimits = ZipExtractionLimits {
    max_file_count: 50_000,
    max_entry_count: 60_000,
    max_path_depth: 32,
    max_uncompressed_size: 2 * 1024 * 1024 * 1024,
};
pub(crate) const NATIVE_ZIP_EXTRACTION_LIMITS: ZipExtractionLimits = ZipExtractionLimits {
    max_file_count: 2_000,
    max_entry_count: 2_500,
    max_path_depth: 16,
    max_uncompressed_size: 512 * 1024 * 1024,
};
pub(crate) const MAX_UNSIZED_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(crate) fn account_zip_entry(
    path: &Path,
    name: &str,
    is_directory: bool,
    uncompressed_size: u64,
    limits: ZipExtractionLimits,
    file_count: &mut usize,
    total_uncompressed_size: &mut u64,
) -> Result<(), String> {
    let path_depth = path.components().count();
    if path_depth > limits.max_path_depth {
        return Err(format!(
            "압축 파일 경로 중첩이 제한을 초과했습니다: {path_depth}/{} ({})",
            limits.max_path_depth,
            path.display()
        ));
    }
    if is_directory {
        return (uncompressed_size == 0).then_some(()).ok_or_else(|| {
            format!("압축 파일 디렉터리 엔트리의 크기 정보가 비정상입니다: {name}")
        });
    }

    *file_count = file_count
        .checked_add(1)
        .ok_or_else(|| "압축 파일 개수 계산이 초과되었습니다.".to_string())?;
    if *file_count > limits.max_file_count {
        return Err(format!(
            "압축 파일 개수가 제한을 초과했습니다: {file_count}/{}",
            limits.max_file_count
        ));
    }
    *total_uncompressed_size = total_uncompressed_size
        .checked_add(uncompressed_size)
        .ok_or_else(|| "압축 해제 크기 계산이 overflow되었습니다.".to_string())?;
    if *total_uncompressed_size > limits.max_uncompressed_size {
        return Err(format!(
            "압축 해제 크기가 제한을 초과했습니다: {}/{} bytes",
            total_uncompressed_size, limits.max_uncompressed_size
        ));
    }
    Ok(())
}

pub(crate) fn validate_zip_archive_limits(
    zip_path: &Path,
    limits: ZipExtractionLimits,
) -> Result<usize, String> {
    let file = File::open(zip_path)
        .map_err(|error| io_error("압축 파일을 열지 못했습니다", zip_path, error))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| {
        contextual_error(
            &format!("압축 파일을 읽지 못했습니다 ({})", display_path(zip_path)),
            error,
        )
    })?;
    let entry_count = archive.len();

    if entry_count > limits.max_entry_count {
        return Err(format!(
            "압축 파일 엔트리 수가 제한을 초과했습니다: {entry_count}/{}",
            limits.max_entry_count
        ));
    }

    let mut file_count = 0usize;
    let mut total_uncompressed_size = 0u64;
    let mut seen_paths = HashSet::new();

    for index in 0..entry_count {
        let file = archive.by_index(index).map_err(|error| {
            contextual_error(
                &format!("압축 파일 엔트리를 읽지 못했습니다 (index: {index})"),
                error,
            )
        })?;
        let file_name = file
            .name()
            .map_err(|error| {
                contextual_error(
                    &format!("압축 파일 엔트리 이름을 읽지 못했습니다 (index: {index})"),
                    error,
                )
            })?
            .into_owned();
        let enclosed_path = file.enclosed_name().ok_or_else(|| {
            format!("압축 파일에 허용되지 않은 경로가 포함되어 있습니다: {file_name}")
        })?;
        if !seen_paths.insert(enclosed_path.to_path_buf()) {
            return Err(format!(
                "압축 파일에 중복 경로가 포함되어 있습니다: {}",
                enclosed_path.display()
            ));
        }

        account_zip_entry(
            &enclosed_path,
            &file_name,
            file.is_dir(),
            file.size(),
            limits,
            &mut file_count,
            &mut total_uncompressed_size,
        )?;
    }

    Ok(file_count)
}

pub(crate) fn extract_zip_file_with_limits_and_progress<F>(
    zip_path: &Path,
    destination: &Path,
    limits: ZipExtractionLimits,
    root_prefixes: &[&str],
    preserve_existing_files: bool,
    mut on_file: F,
) -> Result<(), String>
where
    F: FnMut(usize, usize, &Path),
{
    ensure_safe_profile_path(destination, destination)?;
    let preflight_file_count = preserve_existing_files
        .then(|| validate_zip_archive_limits(zip_path, limits))
        .transpose()?;
    fs::create_dir_all(destination).map_err(|error| {
        io_error(
            "압축 해제 대상 폴더를 만들지 못했습니다",
            destination,
            error,
        )
    })?;

    let file = File::open(zip_path)
        .map_err(|error| io_error("압축 파일을 열지 못했습니다", zip_path, error))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| {
        contextual_error(
            &format!("압축 파일을 읽지 못했습니다 ({})", display_path(zip_path)),
            error,
        )
    })?;
    let mut seen_paths = HashSet::new();
    let mut seen_output_paths = HashSet::new();
    let entry_count = archive.len();
    if entry_count > limits.max_entry_count {
        return Err(format!(
            "압축 파일 엔트리 수가 제한을 초과했습니다: {entry_count}/{}",
            limits.max_entry_count
        ));
    }
    let total_file_count = preflight_file_count.unwrap_or(entry_count);
    let mut file_count = 0usize;
    let mut total_uncompressed_size = 0u64;
    let mut extracted_file_count = 0usize;

    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|error| {
            contextual_error(
                &format!("압축 파일 엔트리를 읽지 못했습니다 (index: {index})"),
                error,
            )
        })?;
        let file_name = file
            .name()
            .map_err(|error| {
                contextual_error(
                    &format!("압축 파일 엔트리 이름을 읽지 못했습니다 (index: {index})"),
                    error,
                )
            })?
            .into_owned();
        let enclosed_path = file.enclosed_name().ok_or_else(|| {
            format!("압축 파일에 허용되지 않은 경로가 포함되어 있습니다: {file_name}")
        })?;
        if !seen_paths.insert(enclosed_path.to_path_buf()) {
            return Err(format!(
                "압축 파일에 중복 경로가 포함되어 있습니다: {}",
                enclosed_path.display()
            ));
        }

        account_zip_entry(
            &enclosed_path,
            &file_name,
            file.is_dir(),
            file.size(),
            limits,
            &mut file_count,
            &mut total_uncompressed_size,
        )?;

        let Some(relative_output_path) = zip_entry_output_path(&enclosed_path, root_prefixes)
        else {
            continue;
        };

        if !seen_output_paths.insert(relative_output_path.clone()) {
            return Err(format!(
                "압축 파일에 중복 출력 경로가 포함되어 있습니다: {}",
                relative_output_path.display()
            ));
        }

        let output_path = destination.join(relative_output_path);
        ensure_safe_profile_path(destination, &output_path)?;

        if file.is_dir() {
            if !preserve_existing_files || !output_path.exists() {
                fs::create_dir_all(&output_path).map_err(|error| {
                    io_error("압축 해제 폴더를 만들지 못했습니다", &output_path, error)
                })?;
            }
            continue;
        }

        if preserve_existing_files && output_path.exists() {
            continue;
        }

        extracted_file_count += 1;
        on_file(extracted_file_count, total_file_count, &output_path);

        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                io_error(
                    "압축 해제 대상 상위 폴더를 만들지 못했습니다",
                    parent,
                    error,
                )
            })?;
        }

        let expected_size = file.size();
        let mut output_file = File::create(&output_path)
            .map_err(|error| io_error("압축 해제 파일을 만들지 못했습니다", &output_path, error))?;
        let mut limited_reader = (&mut file).take(expected_size + 1);
        let written_size = io::copy(&mut limited_reader, &mut output_file)
            .map_err(|error| io_error("압축 해제 파일을 쓰지 못했습니다", &output_path, error))?;

        if written_size != expected_size {
            return Err(format!(
                "압축 파일 엔트리의 실제 해제 크기가 비정상입니다: {} (expected: {expected_size}, actual: {written_size})",
                output_path.display()
            ));
        }
    }

    Ok(())
}

pub(crate) fn extract_zip_file_with_limits(
    zip_path: &Path,
    destination: &Path,
    limits: ZipExtractionLimits,
) -> Result<(), String> {
    extract_zip_file_with_limits_and_progress(
        zip_path,
        destination,
        limits,
        &[],
        false,
        |_, _, _| {},
    )
}

pub(crate) fn zip_entry_output_path(
    enclosed_path: &Path,
    root_prefixes: &[&str],
) -> Option<PathBuf> {
    for root_prefix in root_prefixes {
        let Ok(stripped_path) = enclosed_path.strip_prefix(root_prefix) else {
            continue;
        };

        if stripped_path.as_os_str().is_empty() {
            return None;
        }

        return Some(stripped_path.to_path_buf());
    }

    Some(enclosed_path.to_path_buf())
}

pub(crate) fn remove_path_if_exists(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }

    if path.is_dir() {
        fs::remove_dir_all(path)
            .map_err(|error| io_error("폴더를 삭제하지 못했습니다", path, error))
    } else {
        fs::remove_file(path).map_err(|error| io_error("파일을 삭제하지 못했습니다", path, error))
    }
}

pub(crate) fn remove_empty_dir_best_effort(path: &Path) {
    match fs::remove_dir(path) {
        Ok(()) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) => {}
        Err(_) => {}
    }
}

pub(crate) fn cleanup_empty_launcher_cache_dirs(data_directory: &Path) {
    for relative_path in [
        Path::new("downloads").join("release-archives"),
        Path::new("downloads").join("modpack-files"),
        Path::new("downloads").join("runtime"),
        Path::new("downloads").join("client"),
        PathBuf::from("downloads"),
        Path::new("staged").join("profile"),
        PathBuf::from("staged"),
        Path::new("runtime").join("staged"),
    ] {
        remove_empty_dir_best_effort(&data_directory.join(relative_path));
    }
}

pub(crate) fn remove_path_if_exists_with_permission_repair(path: &Path) -> Result<(), String> {
    match remove_path_if_exists(path) {
        Ok(()) => Ok(()),
        Err(first_error) => {
            repair_path_permissions_deep(path)?;
            remove_path_if_exists(path).map_err(|second_error| {
                format!(
                    "경로 삭제가 권한 보정 후에도 실패했습니다: {} first: {first_error}; second: {second_error}",
                    display_path(path)
                )
            })
        }
    }
}

pub(crate) fn extract_zip_archive(
    zip_path: &Path,
    destination: &Path,
    limits: ZipExtractionLimits,
) -> Result<(), String> {
    remove_path_if_exists_with_permission_repair(destination)?;
    extract_zip_file_with_limits(zip_path, destination, limits)
}

const FILE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

fn should_report_file_progress(
    previous: &mut Option<std::time::Instant>,
    now: std::time::Instant,
    last_file: bool,
) -> bool {
    if !last_file && previous.is_some_and(|last| now.duration_since(last) < FILE_PROGRESS_INTERVAL)
    {
        return false;
    }
    *previous = Some(now);
    true
}

pub(crate) fn file_progress_reporter<'a>(
    app: &'a tauri::AppHandle,
    start: f64,
    end: f64,
    action: &'static str,
) -> impl FnMut(usize, usize, &Path) + 'a {
    let mut previous = None;
    move |completed, total, path| {
        if should_report_file_progress(&mut previous, std::time::Instant::now(), completed == total)
        {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("파일");
            let fraction = completed as f64 / total.max(1) as f64;
            emit_launch_state(
                app,
                &format!("{name} {action}"),
                start + (end - start) * fraction,
            );
        }
    }
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
pub(crate) fn clear_readonly_recursively(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }

    let metadata = fs::metadata(path)
        .map_err(|error| io_error("권한 보정 대상 정보를 읽지 못했습니다", path, error))?;

    if metadata.is_dir() {
        for entry in fs::read_dir(path)
            .map_err(|error| io_error("권한 보정 대상 폴더를 읽지 못했습니다", path, error))?
        {
            let entry = entry.map_err(|error| {
                contextual_error("권한 보정 대상 항목을 읽지 못했습니다", error)
            })?;
            clear_readonly_recursively(&entry.path())?;
        }
    }

    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)
            .map_err(|error| io_error("읽기 전용 속성을 해제하지 못했습니다", path, error))?;
    }

    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn clear_readonly_recursively(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub(crate) fn current_windows_accounts() -> Vec<String> {
    let username = std::env::var("USERNAME")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let domain = std::env::var("USERDOMAIN")
        .ok()
        .filter(|value| !value.trim().is_empty());

    let mut accounts = Vec::new();

    if let (Some(domain), Some(username)) = (&domain, &username) {
        accounts.push(format!("{domain}\\{username}"));
    }

    if let Some(username) = username {
        if !accounts.iter().any(|account| account == &username) {
            accounts.push(username);
        }
    }

    accounts
}

#[cfg(windows)]
pub(crate) fn grant_current_user_full_control(path: &Path, recursive: bool) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }

    let accounts = current_windows_accounts();
    if accounts.is_empty() {
        return Ok(());
    }

    let mut errors = Vec::new();

    for account in accounts {
        let output = Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg(format!("{account}:(OI)(CI)F"))
            .arg("/C")
            .arg("/Q")
            .args(if recursive { &["/T"][..] } else { &[][..] })
            .output()
            .map_err(|error| {
                contextual_error("icacls 권한 보정 명령을 실행하지 못했습니다", error)
            })?;

        if output.status.success() {
            return Ok(());
        }

        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        errors.push(format!(
            "{account}: status={} stdout=\"{}\" stderr=\"{}\"",
            output.status, stdout, stderr
        ));
    }

    Err(format!(
        "현재 사용자에게 폴더 권한을 부여하지 못했습니다: {} ({})",
        display_path(path),
        errors.join("; ")
    ))
}

#[cfg(not(windows))]
pub(crate) fn grant_current_user_full_control(
    _path: &Path,
    _recursive: bool,
) -> Result<(), String> {
    Ok(())
}

pub(crate) fn repair_path_permissions_deep(path: &Path) -> Result<(), String> {
    clear_readonly_recursively(path)?;
    grant_current_user_full_control(path, true)
}

pub(crate) fn rename_with_permission_repair(
    from: &Path,
    to: &Path,
    action: &str,
) -> Result<(), String> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(first_error) => {
            let first_error_message = first_error.to_string();
            let first_error_kind = first_error.kind();

            if let Some(parent) = to.parent() {
                repair_path_permissions_deep(parent)?;
            }
            repair_path_permissions_deep(from)?;
            if to.exists() {
                repair_path_permissions_deep(to)?;
            }

            let mut last_error = None;
            for attempt in 1..=3 {
                match fs::rename(from, to) {
                    Ok(()) => return Ok(()),
                    Err(error) => {
                        last_error = Some(error);
                        if attempt < 3 {
                            std::thread::sleep(Duration::from_millis(250 * attempt));
                        }
                    }
                }
            }

            let second_error = last_error
                .map(|error| error.to_string())
                .unwrap_or_else(|| "알 수 없는 오류".to_string());
            let locked_hint = if first_error_kind == io::ErrorKind::PermissionDenied {
                " 실행 중인 Minecraft/Java 또는 파일 탐색기/백신이 폴더를 사용 중일 수 있습니다. 게임과 관련 창을 모두 닫은 뒤 다시 시도해 주세요."
            } else {
                ""
            };

            Err(format!(
                "{action} (from: {}, to: {}) 권한 보정 후에도 실패했습니다.{locked_hint} first: {first_error_message}; second: {second_error}",
                display_path(from),
                display_path(to)
            ))
        }
    }
}

pub(crate) fn replace_directory_atomic(
    current_path: &Path,
    staged_path: &Path,
) -> Result<(), String> {
    if !staged_path.exists() {
        return Err(format!(
            "새 설치 폴더가 없습니다: {}",
            display_path(staged_path)
        ));
    }

    if let Some(parent) = current_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            io_error(
                "현재 설치 위치의 상위 폴더를 만들지 못했습니다",
                parent,
                error,
            )
        })?;
    }

    let backup_path = current_path.with_file_name(format!(
        "{}.backup-{}",
        current_path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("current"),
        now_ms()
    ));
    let current_exists = current_path.exists();

    if current_exists {
        if backup_path.exists() {
            return Err(format!(
                "설치 백업 위치가 이미 사용 중입니다: {}",
                display_path(&backup_path)
            ));
        }
        rename_with_permission_repair(
            current_path,
            &backup_path,
            "기존 폴더를 백업 위치로 이동하지 못했습니다",
        )?;
    }

    if let Err(error) = rename_with_permission_repair(
        staged_path,
        current_path,
        "새 폴더를 현재 설치 위치로 이동하지 못했습니다",
    ) {
        if current_exists && !current_path.exists() {
            rename_with_permission_repair(
                &backup_path,
                current_path,
                "설치 백업을 복구하지 못했습니다",
            )
            .map_err(|rollback_error| format!("{error}\n{rollback_error}"))?;
        }

        return Err(error);
    }

    remove_path_if_exists_with_permission_repair(&backup_path)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum ChecksumAlgorithm {
    Sha1,
    Sha256,
}

impl ChecksumAlgorithm {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
        }
    }

    pub(crate) fn hash_file(self, path: &Path) -> Result<String, String> {
        match self {
            Self::Sha1 => sha1_file(path),
            Self::Sha256 => sha256_file(path),
        }
    }
}

enum DownloadDigest {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl DownloadDigest {
    fn new(algorithm: ChecksumAlgorithm) -> Self {
        match algorithm {
            ChecksumAlgorithm::Sha1 => Self::Sha1(Sha1::new()),
            ChecksumAlgorithm::Sha256 => Self::Sha256(Sha256::new()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(digest) => digest.update(bytes),
            Self::Sha256(digest) => digest.update(bytes),
        }
    }

    fn finish(self) -> String {
        match self {
            Self::Sha1(digest) => format!("{:x}", digest.finalize()),
            Self::Sha256(digest) => format!("{:x}", digest.finalize()),
        }
    }
}

struct DownloadWriter<W> {
    file: W,
    digest: Option<DownloadDigest>,
}

impl<W: Write> Write for DownloadWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        if let Some(digest) = self.digest.as_mut() {
            digest.update(&bytes[..written]);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub(crate) fn checksum_matches(
    path: &Path,
    expected_checksum: &str,
    algorithm: ChecksumAlgorithm,
) -> bool {
    algorithm
        .hash_file(path)
        .map(|actual_checksum| actual_checksum.eq_ignore_ascii_case(expected_checksum))
        .unwrap_or(false)
}

pub(crate) fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| io_error("상위 폴더를 만들지 못했습니다", parent, error))?;
    }

    Ok(())
}

pub(crate) fn partial_download_path(target_file_path: &Path) -> PathBuf {
    let file_name = target_file_path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("download");
    target_file_path.with_file_name(format!("{file_name}.partial"))
}

fn download_file_once(
    resource_url: &str,
    partial_file_path: &Path,
    maximum_size: u64,
    algorithm: Option<ChecksumAlgorithm>,
) -> Result<(u64, Option<String>), String> {
    ensure_parent_dir(partial_file_path)?;
    let requested_url = validate_download_url(resource_url)?;
    let client = download_client()?;

    let mut existing_size = fs::metadata(partial_file_path)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if existing_size > maximum_size {
        remove_path_if_exists(partial_file_path)?;
        existing_size = 0;
    }

    let send_request = |range_start: Option<u64>| {
        let mut request = client.get(requested_url.clone());
        if let Some(range_start) = range_start {
            request = request.header(reqwest::header::RANGE, format!("bytes={range_start}-"));
        }
        request
            .send()
            .map_err(|error| format!("다운로드 요청 실패 ({resource_url}): {error}"))
    };

    let mut response = send_request((existing_size > 0).then_some(existing_size))?;
    if existing_size > 0 && response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        remove_path_if_exists(partial_file_path)?;
        existing_size = 0;
        response = send_request(None)?;
    }

    let final_url = response.url().clone();
    validate_download_url(final_url.as_str()).map_err(|error| {
        format!("다운로드 redirect URL 검증 실패 ({resource_url} -> {final_url}): {error}")
    })?;

    let status = response.status();
    let append = existing_size > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !append && status == reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(format!(
            "요청하지 않은 부분 다운로드 응답입니다 ({resource_url})"
        ));
    }
    if existing_size > 0 && !append {
        existing_size = 0;
    }

    if append {
        let expected_prefix = format!("bytes {existing_size}-");
        let content_range_matches = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with(&expected_prefix));
        if !content_range_matches {
            remove_path_if_exists(partial_file_path)?;
            return Err(format!(
                "다운로드 이어받기 응답 범위가 올바르지 않습니다 ({resource_url})"
            ));
        }
    }

    let response = response
        .error_for_status()
        .map_err(|error| format!("다운로드 응답 오류 ({resource_url}): {error}"))?;
    if response
        .content_length()
        .is_some_and(|content_length| existing_size.saturating_add(content_length) > maximum_size)
    {
        return Err(format!(
            "다운로드 응답 크기가 제한을 초과했습니다 ({resource_url}): {}/{} bytes",
            existing_size.saturating_add(response.content_length().unwrap_or_default()),
            maximum_size
        ));
    }

    let (total_size, checksum) = write_download_body(
        response,
        partial_file_path,
        existing_size,
        maximum_size,
        algorithm,
    )
    .map_err(|error| {
        contextual_error(
            &format!(
                "다운로드 저장 실패 (url: {resource_url}, partial: {})",
                display_path(partial_file_path)
            ),
            error,
        )
    })?;
    if total_size > maximum_size {
        remove_path_if_exists(partial_file_path)?;
        return Err(format!(
            "다운로드 데이터가 크기 제한을 초과했습니다 ({resource_url}): {total_size}/{maximum_size} bytes"
        ));
    }

    Ok((total_size, checksum))
}

fn write_download_body(
    body: impl Read,
    partial_path: &Path,
    existing_size: u64,
    maximum_size: u64,
    algorithm: Option<ChecksumAlgorithm>,
) -> io::Result<(u64, Option<String>)> {
    let mut options = OpenOptions::new();
    options.read(existing_size > 0).write(true);
    if existing_size == 0 {
        options.create(true).truncate(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        options.share_mode(FILE_SHARE_READ);
    }
    let mut file = options.open(partial_path)?;
    let mut digest = algorithm.map(DownloadDigest::new);
    if existing_size > 0 {
        if file.metadata()?.len() != existing_size {
            return Err(io::Error::other("이어받기 파일 크기가 변경되었습니다."));
        }
        if let Some(digest) = digest.as_mut() {
            let mut reader = io::BufReader::with_capacity(FILE_HASH_BUFFER_SIZE, &mut file);
            let mut remaining = existing_size;
            while remaining > 0 {
                let bytes = reader.fill_buf()?;
                if bytes.is_empty() {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                }
                digest.update(bytes);
                let count = bytes.len();
                remaining -= count as u64;
                reader.consume(count);
            }
        } else {
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(existing_size))?;
        }
    }
    let mut writer = DownloadWriter { file, digest };
    let limit = maximum_size.saturating_sub(existing_size).saturating_add(1);
    let written = io::copy(&mut body.take(limit), &mut writer)?;
    Ok((
        existing_size.saturating_add(written),
        writer.digest.map(DownloadDigest::finish),
    ))
}

fn copy_or_download_file(
    resource_url: &str,
    target_file_path: &Path,
    expected_size: Option<u64>,
    checksum: Option<(&str, ChecksumAlgorithm)>,
) -> Result<(), String> {
    ensure_parent_dir(target_file_path)?;
    let partial_file_path = partial_download_path(target_file_path);
    validate_download_url(resource_url)?;

    if let (Some(expected_size), Ok(metadata)) = (expected_size, fs::metadata(&partial_file_path)) {
        if metadata.is_file()
            && metadata.len() == expected_size
            && checksum.is_none_or(|(expected, algorithm)| {
                checksum_matches(&partial_file_path, expected, algorithm)
            })
        {
            return promote_download(&partial_file_path, target_file_path);
        }

        if metadata.len() >= expected_size {
            remove_path_if_exists(&partial_file_path)?;
        }
    }

    let mut last_error = None;
    for attempt in 1..=3 {
        match download_file_once(
            resource_url,
            &partial_file_path,
            expected_size.unwrap_or(MAX_UNSIZED_DOWNLOAD_BYTES),
            checksum.map(|(_, algorithm)| algorithm),
        ) {
            Ok((downloaded_size, _))
                if expected_size.is_some_and(|expected| downloaded_size != expected) =>
            {
                last_error = Some(format!(
                    "다운로드가 아직 완료되지 않았습니다 ({resource_url}): {downloaded_size}/{} bytes",
                    expected_size.unwrap_or_default()
                ));
            }
            Ok((_, downloaded_checksum)) => {
                if let Some((expected, algorithm)) = checksum {
                    if !downloaded_checksum
                        .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
                    {
                        remove_file_if_exists(&partial_file_path)?;
                        last_error = Some(format!("{} checksum mismatch", algorithm.label()));
                        continue;
                    }
                }
                return promote_download(&partial_file_path, target_file_path);
            }
            Err(error) => {
                last_error = Some(error);
            }
        }

        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(500 * attempt));
        }
    }

    let error = last_error.unwrap_or_else(|| "다운로드를 완료하지 못했습니다.".to_string());
    if partial_file_path.is_file() {
        return Err(format!(
            "{error} 이어받기 파일을 보존했습니다: {}",
            display_path(&partial_file_path)
        ));
    }
    Err(error)
}

fn promote_download(partial_file_path: &Path, target_file_path: &Path) -> Result<(), String> {
    if target_file_path.exists() {
        remove_path_if_exists(target_file_path)?;
    }

    fs::rename(partial_file_path, target_file_path).map_err(|error| {
        contextual_error(
            &format!(
                "다운로드 임시 파일을 대상 위치로 이동하지 못했습니다 (from: {}, to: {})",
                display_path(partial_file_path),
                display_path(target_file_path)
            ),
            error,
        )
    })
}

pub(crate) fn ensure_cached_artifact(
    resource_url: &str,
    target_path: &Path,
    sha256: Option<&str>,
    size: Option<u64>,
    label: &str,
) -> Result<PathBuf, String> {
    ensure_cached_artifact_with_checksum(
        resource_url,
        target_path,
        sha256,
        ChecksumAlgorithm::Sha256,
        size,
        label,
    )
}

pub(crate) fn ensure_cached_artifact_with_checksum(
    resource_url: &str,
    target_path: &Path,
    checksum: Option<&str>,
    checksum_algorithm: ChecksumAlgorithm,
    size: Option<u64>,
    label: &str,
) -> Result<PathBuf, String> {
    if target_path.exists() {
        let metadata = fs::metadata(target_path)
            .map_err(|error| io_error("캐시 파일 정보를 읽지 못했습니다", target_path, error))?;

        if metadata.is_file()
            && size.is_none_or(|expected_size| metadata.len() == expected_size)
            && checksum
                .filter(|value| !value.trim().is_empty())
                .is_none_or(|expected_checksum| {
                    checksum_matches(target_path, expected_checksum, checksum_algorithm)
                })
        {
            return Ok(target_path.to_path_buf());
        }

        remove_path_if_exists(target_path)?;
    }

    let checksum = checksum
        .filter(|value| !value.trim().is_empty())
        .map(|value| (value, checksum_algorithm));
    copy_or_download_file(resource_url, target_path, size, checksum).map_err(|error| {
        format!(
            "{label} 다운로드/저장 실패 (url: {resource_url}, target: {}): {error}",
            display_path(target_path)
        )
    })?;
    Ok(target_path.to_path_buf())
}

#[cfg(test)]
mod launch_download_resume_tests {
    use super::*;

    fn write_zip_name_fixture(path: &Path, names: &[&str]) {
        let archive_file = File::create(path).expect("archive should be created");
        let mut archive = zip::ZipWriter::new(archive_file);
        for name in names {
            archive
                .start_file(name, zip::write::SimpleFileOptions::default())
                .expect("archive entry should start");
            archive
                .write_all(b"fixture")
                .expect("archive entry should be written");
        }
        archive.finish().expect("archive should finish");
    }

    #[test]
    fn zip_names_preserve_utf8_and_legacy_encoding_during_validation_and_extraction() {
        let directory = std::env::temp_dir().join(format!(
            "egoverse-zip-names-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&directory).expect("test directory should be created");
        let archive_path = directory.join("names.zip");
        let destination = directory.join("extracted");
        write_zip_name_fixture(&archive_path, &["config/설정.txt", "config/cafX.txt"]);
        // Replace the placeholder in both ZIP headers with the CP437 byte for é.
        let mut archive_bytes = fs::read(&archive_path).expect("archive should be readable");
        let placeholder = b"config/cafX.txt";
        let name_offsets: Vec<usize> = archive_bytes
            .windows(placeholder.len())
            .enumerate()
            .filter_map(|(index, bytes)| (bytes == placeholder).then_some(index))
            .collect();
        assert_eq!(name_offsets.len(), 2);
        for offset in name_offsets {
            archive_bytes[offset + b"config/caf".len()] = 0x82;
        }
        fs::write(&archive_path, archive_bytes).expect("legacy name fixture should be written");

        assert_eq!(
            validate_zip_archive_limits(&archive_path, CLIENT_ZIP_EXTRACTION_LIMITS)
                .expect("encoded names should pass preflight"),
            2
        );
        extract_zip_file_with_limits(&archive_path, &destination, CLIENT_ZIP_EXTRACTION_LIMITS)
            .expect("encoded names should extract");
        for name in ["config/설정.txt", "config/café.txt"] {
            assert_eq!(
                fs::read(destination.join(name)).expect("decoded file name should be preserved"),
                b"fixture"
            );
        }
        fs::remove_dir_all(directory).expect("test directory should be removed");
    }

    #[test]
    fn zip_validation_and_extraction_reject_parent_traversal() {
        let directory = std::env::temp_dir().join(format!(
            "egoverse-zip-traversal-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&directory).expect("test directory should be created");
        let archive_path = directory.join("traversal.zip");
        let destination = directory.join("extracted");
        write_zip_name_fixture(&archive_path, &["../outside.txt"]);

        let preflight_error =
            validate_zip_archive_limits(&archive_path, CLIENT_ZIP_EXTRACTION_LIMITS)
                .expect_err("parent traversal should fail preflight");
        let extraction_error =
            extract_zip_file_with_limits(&archive_path, &destination, CLIENT_ZIP_EXTRACTION_LIMITS)
                .expect_err("parent traversal should fail extraction");
        for error in [preflight_error, extraction_error] {
            assert!(error.contains("허용되지 않은 경로"));
            assert!(error.contains("../outside.txt"));
        }
        assert!(!directory.join("outside.txt").exists());
        fs::remove_dir_all(directory).expect("test directory should be removed");
    }

    #[test]
    fn file_hashes_cover_the_full_and_partial_buffer_reads() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("checksum.bin");
        let bytes: Vec<_> = (0..FILE_HASH_BUFFER_SIZE * 2 + 21)
            .map(|index| (index % 251) as u8)
            .collect();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            format!("{:x}", Sha256::digest(&bytes))
        );
        assert_eq!(
            sha1_file(&path).unwrap(),
            format!("{:x}", Sha1::digest(&bytes))
        );
    }

    #[test]
    fn a_burst_of_files_reports_the_first_last_and_spaced_updates() {
        let start = std::time::Instant::now();
        let mut previous = None;
        let reported: Vec<_> = (0..1000)
            .filter(|&ms| {
                should_report_file_progress(
                    &mut previous,
                    start + Duration::from_millis(ms),
                    ms == 999,
                )
            })
            .collect();
        assert_eq!(
            reported,
            [0, 100, 200, 300, 400, 500, 600, 700, 800, 900, 999]
        );
    }

    #[test]
    pub(crate) fn zip_budget_checks_depth_count_and_uncompressed_size() {
        let limits = ZipExtractionLimits {
            max_file_count: 1,
            max_entry_count: 2,
            max_path_depth: 2,
            max_uncompressed_size: 4,
        };
        let mut file_count = 0;
        let mut total_size = 0;

        account_zip_entry(
            Path::new("mods/a.jar"),
            "mods/a.jar",
            false,
            4,
            limits,
            &mut file_count,
            &mut total_size,
        )
        .expect("first bounded file should be accepted");
        assert!(account_zip_entry(
            Path::new("mods/deep/b.jar"),
            "mods/deep/b.jar",
            false,
            1,
            limits,
            &mut file_count,
            &mut total_size,
        )
        .is_err());
        assert_eq!(file_count, 1);
        assert_eq!(total_size, 4);

        assert!(account_zip_entry(
            Path::new("b.jar"),
            "b.jar",
            false,
            1,
            limits,
            &mut file_count,
            &mut total_size,
        )
        .is_err());

        let mut fresh_file_count = 0;
        let mut fresh_total_size = 0;
        assert!(account_zip_entry(
            Path::new("large.jar"),
            "large.jar",
            false,
            5,
            limits,
            &mut fresh_file_count,
            &mut fresh_total_size,
        )
        .is_err());
    }

    #[test]
    pub(crate) fn partial_download_path_preserves_original_file_name() {
        let target = Path::new("downloads").join("mods.zip");
        assert_eq!(
            partial_download_path(&target),
            Path::new("downloads").join("mods.zip.partial")
        );
    }

    #[test]
    pub(crate) fn completed_partial_file_is_promoted_without_redownload() {
        let directory = std::env::temp_dir().join(format!(
            "egoverse-download-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&directory).expect("test directory should be created");
        let target = directory.join("artifact.bin");
        let partial = partial_download_path(&target);
        fs::write(&partial, b"done").expect("partial file should be written");

        copy_or_download_file(
            "https://github.com/nobabo/Egoverse-Launcher",
            &target,
            Some(4),
            Some((&sha256_file(&partial).unwrap(), ChecksumAlgorithm::Sha256)),
        )
        .expect("completed partial should be promoted");

        assert_eq!(fs::read(&target).expect("target should exist"), b"done");
        assert!(!partial.exists());
        fs::remove_dir_all(directory).expect("test directory should be removed");
    }

    #[test]
    fn streamed_checksum_includes_the_existing_prefix_on_resume() {
        let directory = tempfile::tempdir().unwrap();
        let partial = directory.path().join("download.partial");
        for algorithm in [ChecksumAlgorithm::Sha1, ChecksumAlgorithm::Sha256] {
            let (size, _) =
                write_download_body(&b"first"[..], &partial, 0, 11, Some(algorithm)).unwrap();
            let (size, digest) =
                write_download_body(&b"second"[..], &partial, size, 11, Some(algorithm)).unwrap();
            assert_eq!(size, 11);
            assert_eq!(fs::read(&partial).unwrap(), b"firstsecond");
            assert_eq!(digest.unwrap(), algorithm.hash_file(&partial).unwrap());
        }
    }

    #[test]
    pub(crate) fn overlay_extraction_replaces_managed_files_and_preserves_user_files() {
        let directory = std::env::temp_dir().join(format!(
            "egoverse-overlay-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let destination = directory.join("shaderpacks");
        let archive_path = directory.join("shaderpacks.zip");
        fs::create_dir_all(&destination).expect("test directory should be created");
        fs::write(destination.join("managed.zip"), b"managed-old")
            .expect("managed fixture should be written");
        fs::write(destination.join("user-added.zip"), b"user-data")
            .expect("user fixture should be written");

        let archive_file = File::create(&archive_path).expect("archive should be created");
        let mut archive = zip::ZipWriter::new(archive_file);
        archive
            .start_file(
                "shaderpacks/managed.zip",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("archive entry should start");
        archive
            .write_all(b"managed-new")
            .expect("archive entry should be written");
        archive.finish().expect("archive should finish");

        extract_zip_file_with_limits_and_progress(
            &archive_path,
            &destination,
            ZipExtractionLimits {
                max_file_count: 4,
                max_entry_count: 4,
                max_path_depth: 4,
                max_uncompressed_size: 1024,
            },
            &["shaderpacks"],
            false,
            |_, _, _| {},
        )
        .expect("overlay extraction should succeed");

        assert_eq!(
            fs::read(destination.join("managed.zip")).expect("managed file should exist"),
            b"managed-new"
        );
        assert_eq!(
            fs::read(destination.join("user-added.zip")).expect("user file should exist"),
            b"user-data"
        );
        fs::remove_dir_all(directory).expect("test directory should be removed");
    }
}
