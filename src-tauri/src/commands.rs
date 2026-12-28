use crate::*;

pub(crate) fn window_state(app: &tauri::AppHandle) -> WindowState {
    let maximized = app
        .get_webview_window("main")
        .and_then(|window| window.is_maximized().ok())
        .unwrap_or(false);

    WindowState { maximized }
}

pub(crate) fn emit_window_state(app: &tauri::AppHandle) {
    let _ = app.emit("window:state-changed", window_state(app));
}

// Commands that are not async run on the main thread, where waiting for a lock or a disk
// freezes the window.
async fn run_blocking(
    task: impl FnOnce() -> Result<Value, CommandError> + Send + 'static,
) -> Result<Value, CommandError> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(command_error)?
}

#[tauri::command]
pub(crate) fn get_bootstrap() -> Result<Value, CommandError> {
    build_bootstrap_payload().map_err(command_error)
}

#[tauri::command]
pub(crate) async fn sign_in(app: tauri::AppHandle) -> Result<Value, CommandError> {
    let Some(attempt) = SignInAttempt::begin() else {
        return Ok(json!({
            "ok": false,
            "code": "AUTH_ALREADY_RUNNING",
            "message": "Microsoft 로그인이 이미 진행 중입니다.",
            "bootstrap": build_bootstrap_payload().map_err(command_error)?
        }));
    };

    let sign_in_result = run_sign_in(&app, &attempt).await;

    match sign_in_result {
        Ok(mut result) => {
            if let Some(object) = result.as_object_mut() {
                object.insert(
                    "bootstrap".to_string(),
                    build_bootstrap_payload().map_err(command_error)?,
                );
            }

            Ok(result)
        }
        Err(error) => {
            let classified_error = classify_auth_error(error);

            Ok(json!({
                "ok": false,
                "code": classified_error.code,
                "message": classified_error.message,
                "bootstrap": build_bootstrap_payload().map_err(command_error)?
            }))
        }
    }
}

#[tauri::command]
pub(crate) fn cancel_sign_in() {
    SignInAttempt::cancel();
}

fn remove_auth_account(
    user_config: &mut Value,
    requested_profile_id: Option<&str>,
) -> Result<(), String> {
    let active_profile_id = user_config
        .get("authSession")
        .and_then(Value::as_object)
        .and_then(|session| session.get("profileId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let requested_profile_id = requested_profile_id
        .map(str::trim)
        .filter(|profile_id| !profile_id.is_empty())
        .map(str::to_string);
    let target_profile_id = requested_profile_id
        .as_deref()
        .or(active_profile_id.as_deref());

    let Some(config) = user_config.as_object_mut() else {
        return Err("계정 설정을 읽지 못했습니다.".to_string());
    };

    let Some(target_profile_id) = target_profile_id else {
        config.insert("authSession".to_string(), Value::Null);
        return Ok(());
    };

    let removing_active_account = active_profile_id.as_deref() == Some(target_profile_id);

    if let Some(accounts) = config.get_mut("authAccounts").and_then(Value::as_array_mut) {
        let account_count = accounts.len();
        accounts.retain(|account| {
            account.get("profileId").and_then(Value::as_str) != Some(target_profile_id)
        });

        if requested_profile_id.is_some() && accounts.len() == account_count {
            return Err("저장된 계정을 찾지 못했습니다.".to_string());
        }

        if removing_active_account {
            let next_session = accounts.first().cloned().unwrap_or(Value::Null);
            config.insert("authSession".to_string(), next_session);
        }
    } else if removing_active_account {
        config.insert("authSession".to_string(), Value::Null);
    } else {
        return Err("저장된 계정을 찾지 못했습니다.".to_string());
    }

    Ok(())
}

#[tauri::command]
pub(crate) async fn sign_out(profile_id: Option<String>) -> Result<Value, CommandError> {
    run_blocking(move || sign_out_blocking(profile_id)).await
}

fn sign_out_blocking(profile_id: Option<String>) -> Result<Value, CommandError> {
    let _mutation_guard = lock_user_config_mutation().map_err(command_error)?;
    let mut user_config = load_or_create_user_config().map_err(command_error)?;
    let previous = user_config.clone();

    remove_auth_account(&mut user_config, profile_id.as_deref()).map_err(command_error)?;

    save_user_config_if_changed(&previous, &user_config).map_err(command_error)?;

    Ok(json!({
        "ok": true,
        "bootstrap": build_bootstrap_payload().map_err(command_error)?
    }))
}

#[cfg(test)]
mod account_command_tests {
    use super::*;

    fn account(profile_id: &str, player_name: &str) -> Value {
        json!({
            "profileId": profile_id,
            "playerName": player_name,
            "accessToken": format!("token-{profile_id}")
        })
    }

    #[test]
    fn removing_inactive_account_preserves_active_session() {
        let active = account("profile-a", "Alpha");
        let mut config = json!({
            "authSession": active.clone(),
            "authAccounts": [active.clone(), account("profile-b", "Bravo")]
        });

        remove_auth_account(&mut config, Some("profile-b")).unwrap();

        assert_eq!(config["authSession"]["profileId"], "profile-a");
        assert_eq!(config["authAccounts"].as_array().unwrap().len(), 1);
        assert_eq!(config["authAccounts"][0]["profileId"], "profile-a");
    }

    #[test]
    fn removing_active_account_promotes_next_saved_account() {
        let active = account("profile-a", "Alpha");
        let mut config = json!({
            "authSession": active.clone(),
            "authAccounts": [active, account("profile-b", "Bravo")]
        });

        remove_auth_account(&mut config, Some("profile-a")).unwrap();

        assert_eq!(config["authSession"]["profileId"], "profile-b");
        assert_eq!(config["authAccounts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn removing_unknown_account_is_rejected() {
        let active = account("profile-a", "Alpha");
        let mut config = json!({
            "authSession": active.clone(),
            "authAccounts": [active]
        });

        assert!(remove_auth_account(&mut config, Some("missing")).is_err());
        assert_eq!(config["authSession"]["profileId"], "profile-a");
    }
}

#[tauri::command]
pub(crate) async fn select_account(profile_id: String) -> Result<Value, CommandError> {
    run_blocking(move || select_account_blocking(profile_id)).await
}

fn select_account_blocking(profile_id: String) -> Result<Value, CommandError> {
    let requested_profile_id = profile_id.trim();

    if requested_profile_id.is_empty() {
        return Err(command_error("선택할 계정 정보가 비어 있습니다."));
    }

    let _mutation_guard = lock_user_config_mutation().map_err(command_error)?;
    let mut user_config = load_or_create_user_config().map_err(command_error)?;
    let previous = user_config.clone();
    let session = user_config
        .get("authAccounts")
        .and_then(Value::as_array)
        .and_then(|accounts| {
            accounts.iter().find(|account| {
                account.get("profileId").and_then(Value::as_str) == Some(requested_profile_id)
            })
        })
        .cloned()
        .ok_or_else(|| command_error("저장된 계정을 찾지 못했습니다. 다시 로그인해 주세요."))?;

    if let Some(config) = user_config.as_object_mut() {
        config.insert("authSession".to_string(), session);
    }

    save_user_config_if_changed(&previous, &user_config).map_err(command_error)?;

    Ok(json!({
        "ok": true,
        "bootstrap": build_bootstrap_payload().map_err(command_error)?
    }))
}

#[tauri::command]
pub(crate) fn select_data_directory(current_path: Option<String>) -> SelectDirectoryResult {
    let mut dialog = rfd::FileDialog::new().set_title("게임 저장 폴더 선택");

    if let Some(path) = current_path.filter(|path| validate_data_directory(Path::new(path)).is_ok())
    {
        dialog = dialog.set_directory(path);
    }

    match dialog.pick_folder() {
        Some(path) if validate_data_directory(&path).is_ok() => SelectDirectoryResult {
            canceled: false,
            path: Some(path.to_string_lossy().into_owned()),
        },
        _ => SelectDirectoryResult {
            canceled: true,
            path: None,
        },
    }
}

pub(crate) fn managed_minecraft_profile_dir() -> Result<PathBuf, String> {
    Ok(profile_root_path())
}

pub(crate) fn managed_directory_path(kind: &str) -> Result<PathBuf, String> {
    match kind {
        "profile" => managed_minecraft_profile_dir(),
        "logs" => Ok(launcher_logs_directory_path()),
        "screenshots" => Ok(managed_minecraft_profile_dir()?.join("screenshots")),
        "mods" => Ok(managed_minecraft_profile_dir()?.join("mods")),
        _ => Err("알 수 없는 폴더 종류입니다.".to_string()),
    }
}

pub(crate) fn open_directory(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut directory = [0u16; 32768];
        let len = unsafe {
            windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(
                directory.as_mut_ptr(),
                directory.len() as u32,
            )
        } as usize;
        if len == 0 || len >= directory.len() {
            return Err("Windows 설치 경로를 확인하지 못했습니다.".into());
        }
        let windows = PathBuf::from(std::ffi::OsString::from_wide(&directory[..len]));
        Command::new(windows.join("explorer.exe"))
            .arg(path)
            .spawn()
            .map_err(|error| io_error("폴더를 열지 못했습니다", path, error))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|error| io_error("폴더를 열지 못했습니다", path, error))?;
        return Ok(());
    }

    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|error| io_error("폴더를 열지 못했습니다", path, error))?;
        Ok(())
    }
}

#[tauri::command]
pub(crate) fn open_managed_directory(kind: String) -> Result<Value, CommandError> {
    let path = managed_directory_path(kind.trim()).map_err(command_error)?;
    ensure_safe_profile_path(&storage_root_path(), &path).map_err(command_error)?;
    fs::create_dir_all(&path)
        .map_err(|error| command_error(io_error("폴더를 만들지 못했습니다", &path, error)))?;
    open_directory(&path).map_err(command_error)?;

    Ok(json!({
        "ok": true,
        "path": path
    }))
}

#[tauri::command]
pub(crate) async fn get_mods() -> Result<Value, CommandError> {
    tauri::async_runtime::spawn_blocking(|| {
        let manifest = load_mod_policy()?;
        installed_mods_catalog(
            &profile_root_path(),
            &manifest,
            !LAUNCH_PENDING.load(Ordering::SeqCst)
                && !MODS_PENDING.load(Ordering::SeqCst)
                && GAME_PROCESS_ID.load(Ordering::SeqCst) == 0,
        )
    })
    .await
    .map_err(command_error)?
    .map_err(command_error)
}

#[tauri::command]
pub(crate) async fn set_mod_enabled(
    file_name: String,
    enabled: bool,
) -> Result<Value, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = acquire_mod_change_permit(&MODS_PENDING, &LAUNCH_PENDING, &GAME_PROCESS_ID)?;
        let _profile_lock = lock_game_profile(&storage_root_path().join("profile.lock"))?;
        let manifest = load_mod_policy()?;
        let root = profile_root_path();
        set_installed_mod_enabled(&root, &manifest, &file_name, enabled)?;
        installed_mods_catalog(&root, &manifest, true)
    })
    .await
    .map_err(command_error)?
    .map_err(command_error)
}

fn allowed_jvm_arg(arg: &str) -> bool {
    if matches!(
        arg,
        "-XX:+UseG1GC"
            | "-XX:+ParallelRefProcEnabled"
            | "-XX:-ParallelRefProcEnabled"
            | "-XX:+UseStringDeduplication"
            | "-XX:-UseStringDeduplication"
            | "-XX:+AlwaysPreTouch"
            | "-XX:-AlwaysPreTouch"
            | "-XX:+DisableExplicitGC"
            | "-XX:-DisableExplicitGC"
            | "-XX:+UseCompactObjectHeaders"
            | "-XX:-UseCompactObjectHeaders"
    ) {
        return true;
    }
    let number = |s: &str| {
        !s.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u32>().is_ok_and(|n| n > 0)
    };
    for prefix in [
        "-Xms",
        "-Xss",
        "-XX:MetaspaceSize=",
        "-XX:MaxMetaspaceSize=",
        "-XX:MaxDirectMemorySize=",
        "-XX:G1HeapRegionSize=",
    ] {
        if let Some(value) = arg.strip_prefix(prefix) {
            return number(
                value
                    .strip_suffix(['k', 'K', 'm', 'M', 'g', 'G'])
                    .unwrap_or(value),
            );
        }
    }
    [
        "-XX:MaxGCPauseMillis=",
        "-XX:ParallelGCThreads=",
        "-XX:ConcGCThreads=",
        "-XX:InitiatingHeapOccupancyPercent=",
        "-XX:G1ReservePercent=",
    ]
    .iter()
    .any(|prefix| arg.strip_prefix(prefix).is_some_and(number))
}

pub(crate) fn validated_user_args(key: &str, value: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let args = value
        .as_array()
        .ok_or_else(|| format!("{key} 설정은 문자열 배열이어야 합니다."))?;
    if args.len() > 128 {
        return Err(format!("{key} 인자 수가 너무 많습니다."));
    }
    let mut validated = Vec::new();
    for value in args {
        let arg = value
            .as_str()
            .ok_or_else(|| format!("{key} 인자는 문자열이어야 합니다."))?
            .trim();
        if arg.is_empty() {
            continue;
        }
        let allowed = arg.len() <= 128
            && match key {
                "extraJvmArgs" => allowed_jvm_arg(arg),
                "extraGameArgs" => matches!(
                    arg,
                    "--fullscreen" | "--disableMultiplayer" | "--disableChat"
                ),
                _ => false,
            };
        if !allowed {
            return Err(format!(
                "{key}에 허용되지 않는 실행 인자가 있습니다. 설정에서 해당 인자를 제거해 주세요."
            ));
        }
        validated.push(arg.to_owned());
    }
    Ok(validated)
}

pub(crate) fn validate_setting_string(
    key: &str,
    value: Value,
    max_len: usize,
) -> Result<Value, String> {
    let Some(text) = value.as_str() else {
        return Err(format!("{key} 설정은 문자열이어야 합니다."));
    };

    if text.len() > max_len {
        return Err(format!("{key} 설정이 너무 깁니다."));
    }

    Ok(Value::String(text.to_string()))
}

pub(crate) fn validate_setting_bool(key: &str, value: Value) -> Result<Value, String> {
    if !value.is_boolean() {
        return Err(format!("{key} 설정은 true/false 값이어야 합니다."));
    }

    Ok(value)
}

pub(crate) fn validate_max_ram_mb(value: Value, minimum_ram_mb: u64) -> Result<Value, String> {
    let Some(max_ram_mb) = value.as_u64() else {
        return Err("maxRamMb 설정은 숫자여야 합니다.".to_string());
    };

    if max_ram_mb < minimum_ram_mb || max_ram_mb > 131_072 {
        return Err(format!(
            "maxRamMb 설정은 {minimum_ram_mb}MB 이상 131072MB 이하이어야 합니다."
        ));
    }

    Ok(Value::Number(max_ram_mb.into()))
}

pub(crate) fn validate_game_resolution(value: Value) -> Result<Value, String> {
    let Some(text) = value.as_str() else {
        return Err("gameResolution 설정은 문자열이어야 합니다.".to_string());
    };
    let resolution = text.trim();

    if !GAME_RESOLUTION_OPTIONS.contains(&resolution) {
        return Err("gameResolution 설정은 드롭다운의 허용된 화면 크기여야 합니다.".to_string());
    }

    Ok(Value::String(resolution.to_string()))
}

pub(crate) fn validate_settings_patch(
    patch: Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let minimum_ram_mb = load_server_manifest()?
        .pointer("/java/minimumRamMb")
        .and_then(Value::as_u64)
        .unwrap_or(1024);

    let mut sanitized = Map::new();

    for (key, value) in patch {
        let sanitized_value = match key.as_str() {
            "dataDirectory" => {
                let value = validate_setting_string(&key, value, 4096)?;
                validate_data_directory(Path::new(value.as_str().unwrap_or_default()))?;
                value
            }
            "extraJvmArgs" | "extraGameArgs" => json!(validated_user_args(&key, Some(&value))?),
            "allowPrerelease" => validate_setting_bool(&key, value)?,
            "maxRamMb" => validate_max_ram_mb(value, minimum_ram_mb)?,
            "gameResolution" => validate_game_resolution(value)?,
            _ => return Err(format!("허용되지 않은 설정 항목입니다: {key}")),
        };

        sanitized.insert(key, sanitized_value);
    }

    Ok(sanitized)
}

#[tauri::command]
pub(crate) async fn save_settings(patch: Map<String, Value>) -> Result<Value, CommandError> {
    run_blocking(move || save_settings_blocking(patch)).await
}

fn save_settings_blocking(patch: Map<String, Value>) -> Result<Value, CommandError> {
    let patch = validate_settings_patch(patch).map_err(command_error)?;
    let _mutation_guard = lock_user_config_mutation().map_err(command_error)?;
    let mut user_config = load_or_create_user_config().map_err(command_error)?;
    let previous = user_config.clone();

    if let Some(settings) = user_config
        .get_mut("settings")
        .and_then(Value::as_object_mut)
    {
        for (key, value) in patch {
            settings.insert(key, value);
        }
    }

    save_user_config_if_changed(&previous, &user_config).map_err(command_error)?;
    Ok(json!({
        "ok": true,
        "bootstrap": build_bootstrap_payload().map_err(command_error)?
    }))
}

pub(crate) fn launch_blocking(app: tauri::AppHandle) -> Result<Value, CommandError> {
    let Some(_permit) = LaunchPermit::acquire(&LAUNCH_PENDING) else {
        return Ok(json!({ "ok": true, "mode": "ignored" }));
    };
    if let Some(launch_state) = running_minecraft_launch_state() {
        return Ok(json!({
            "ok": true,
            "mode": "already-running",
            "processId": launch_state["processId"],
            "launchState": launch_state,
            "message": "Minecraft가 이미 실행 중입니다."
        }));
    }
    let result = launch_minecraft(&app);
    if GAME_PROCESS_ID.load(Ordering::SeqCst) == 0 {
        focus_launcher_window(&app);
    }
    match result {
        Ok(result) => Ok(result),
        Err(error) => Ok(json!({
            "ok": false,
            "mode": "failed",
            "message": "Minecraft 실행을 시작하지 못했습니다.",
            "errorDetail": error
        })),
    }
}

#[tauri::command]
pub(crate) async fn launch(app: tauri::AppHandle) -> Result<Value, CommandError> {
    tauri::async_runtime::spawn_blocking(move || launch_blocking(app))
        .await
        .map_err(command_error)?
}

#[tauri::command]
pub(crate) async fn terminate_minecraft() -> Result<Value, CommandError> {
    tauri::async_runtime::spawn_blocking(terminate_launched_minecraft)
        .await
        .map_err(command_error)?
        .map_err(command_error)
}

#[tauri::command]
pub(crate) fn open_external(url: String) -> Result<Value, CommandError> {
    let url = validate_external_url(&url).map_err(command_error)?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(command_error)?;
    Ok(json!({ "ok": true }))
}

pub(crate) fn validate_external_url(value: &str) -> Result<Url, String> {
    let parsed_url = Url::parse(value).map_err(|_| "허용되지 않은 외부 URL입니다.".to_string())?;

    if parsed_url.scheme() != "https"
        || !parsed_url.username().is_empty()
        || parsed_url.password().is_some()
        || parsed_url.port().is_some()
        || !matches!(parsed_url.host(), Some(url::Host::Domain(_)))
    {
        return Err("허용되지 않은 외부 URL입니다.".to_string());
    }

    let app_config = load_app_config()?;
    let server_manifest = load_server_manifest()?;

    if is_configured_support_url(&parsed_url, &app_config)
        || is_configured_server_host(&parsed_url, &server_manifest)
        || is_trusted_browser_host(&parsed_url)
    {
        return Ok(parsed_url);
    }

    Err("허용되지 않은 외부 도메인입니다.".to_string())
}

pub(crate) fn is_configured_support_url(parsed_url: &Url, app_config: &Value) -> bool {
    let Some(support_url) = app_config
        .get("supportUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return false;
    };
    let Ok(configured_url) = Url::parse(support_url) else {
        return false;
    };

    if configured_url.scheme() != "https" {
        return false;
    }

    if parsed_url.host_str() != configured_url.host_str()
        || parsed_url.port_or_known_default() != configured_url.port_or_known_default()
    {
        return false;
    }

    path_is_at_or_below(parsed_url.path(), configured_url.path())
}

pub(crate) fn is_configured_server_host(parsed_url: &Url, server_manifest: &Value) -> bool {
    let Some(url::Host::Domain(host)) = parsed_url.host() else {
        return false;
    };
    if host_matches(host.trim_end_matches('.'), "localhost") {
        return false;
    }
    let Some(server_host) = server_manifest
        .get("address")
        .and_then(Value::as_str)
        .and_then(normalize_server_host)
    else {
        return false;
    };
    let Some(url_host) = parsed_url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };

    url_host == server_host
}

pub(crate) fn path_is_at_or_below(path: &str, allowed_path: &str) -> bool {
    let normalized_allowed_path = if allowed_path.is_empty() {
        "/"
    } else {
        allowed_path
    };

    normalized_allowed_path == "/"
        || path == normalized_allowed_path
        || path
            .strip_prefix(normalized_allowed_path)
            .is_some_and(|remainder| remainder.starts_with('/'))
}

pub(crate) fn normalize_server_host(value: &str) -> Option<String> {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        return None;
    }

    let url_like = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let parsed_url = Url::parse(&url_like).ok()?;

    parsed_url.host_str().map(str::to_ascii_lowercase)
}

#[tauri::command]
pub(crate) fn get_window_state(app: tauri::AppHandle) -> WindowState {
    window_state(&app)
}

#[tauri::command]
pub(crate) fn minimize_window(app: tauri::AppHandle) -> WindowState {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.minimize();
    }

    emit_window_state(&app);
    window_state(&app)
}

#[tauri::command]
pub(crate) fn toggle_maximize_window(app: tauri::AppHandle) -> WindowState {
    if let Some(window) = app.get_webview_window("main") {
        let is_maximized = window.is_maximized().unwrap_or(false);
        let _ = if is_maximized {
            window.unmaximize()
        } else {
            window.maximize()
        };
    }

    emit_window_state(&app);
    window_state(&app)
}

#[tauri::command]
pub(crate) fn close_window(app: tauri::AppHandle) -> Result<Value, CommandError> {
    if let Some(window) = app.get_webview_window("main") {
        window.close().map_err(command_error)?;
    }

    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod settings_validation_tests {
    use super::*;

    #[test]
    fn external_urls_reject_credentials_nonstandard_ports_and_ip_literals() {
        for url in [
            "https://example@github.com/",
            "https://github.com:8443/",
            "https://192.168.1.1/",
            "https://[::1]/",
            "http://github.com/",
        ] {
            assert!(validate_external_url(url).is_err(), "{url}");
        }
        assert!(!is_trusted_browser_host(
            &Url::parse("https://other.github.com/").unwrap()
        ));
    }

    #[test]
    fn local_game_servers_do_not_expand_the_browser_allowlist() {
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            let manifest = json!({"address": format!("{host}:25569")});
            let url = Url::parse(&format!("https://{host}:8443/")).unwrap();
            assert!(!is_configured_server_host(&url, &manifest));
        }
        assert!(is_configured_server_host(
            &Url::parse("https://play.example.com/").unwrap(),
            &json!({"address": "play.example.com:25569"})
        ));
    }

    #[test]
    fn only_supported_arguments_can_be_saved() {
        for arg in [
            "-jar",
            "Main",
            "@file",
            "-cp",
            "-javaagent:agent.jar",
            "-XX:OnError=cmd",
            "-XX:+UseBASE64Intrinsics",
            "-Dfabric.addMods=x",
            "-Xms1G -jar",
            "-XX:MaxGCPauseMillis=1x",
        ] {
            let patch = Map::from_iter([("extraJvmArgs".into(), json!([arg]))]);
            assert!(validate_settings_patch(patch).is_err(), "{arg}");
        }
        for arg in [
            "--gameDir",
            "--assetsDir=/",
            "--quickPlayRealms",
            "--accessToken=x",
            "@file",
        ] {
            assert!(validated_user_args("extraGameArgs", Some(&json!([arg]))).is_err());
        }
        assert!(validated_user_args("extraJvmArgs", Some(&json!("-Xms1G"))).is_err());
        assert!(validated_user_args(
            "extraJvmArgs",
            Some(&json!(["-Xms1G", "-XX:MaxGCPauseMillis=200"]))
        )
        .is_ok());
        assert!(validated_user_args("extraGameArgs", Some(&json!(["--fullscreen"]))).is_ok());
    }
}
