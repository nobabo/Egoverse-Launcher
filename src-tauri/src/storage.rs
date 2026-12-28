use crate::*;

pub(crate) const EMBEDDED_APP_CONFIG: &str = include_str!("../../config/app.config.json");
pub(crate) const EMBEDDED_CLIENT_CONFIG: &str = include_str!("../../config/client.config.json");
pub(crate) const EMBEDDED_DISTRIBUTION_CONFIG: &str =
    include_str!("../../config/distribution.json");
pub(crate) const EMBEDDED_SERVER_MANIFEST: &str = include_str!("../../config/server.manifest.json");
const APP_CONFIG_VERSION_KEY: &str = "configVersion";
const SERVER_MANIFEST_VERSION_KEY: &str = "configVersion";
const CLIENT_CONFIG_VERSION_KEY: &str = "schemaVersion";
const LEGACY_EGOVERSE_SERVER_ADDRESS: &str = "map.gomsv.kr:20002";

pub(crate) fn storage_root_path() -> PathBuf {
    if let Ok(app_data_path) = std::env::var("APPDATA") {
        return PathBuf::from(app_data_path).join(STORAGE_ROOT_DIR_NAME);
    }

    dirs::data_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(STORAGE_ROOT_DIR_NAME)
}

pub(crate) fn launcher_logs_directory_path() -> PathBuf {
    storage_root_path().join("logs")
}

pub(crate) fn local_webview_data_directory() -> Result<PathBuf, String> {
    let local_data_root = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(dirs::data_local_dir)
        .ok_or_else(|| "Windows Local AppData 경로를 찾지 못했습니다.".to_string())?;
    let current_path = local_data_root.join(LOCAL_WEBVIEW_DATA_DIR_NAME);
    let legacy_path = local_data_root.join(LEGACY_LOCAL_WEBVIEW_DATA_DIR_NAME);

    if !current_path.exists() && legacy_path.exists() {
        fs::rename(&legacy_path, &current_path).map_err(|error| {
            contextual_error(
                &format!(
                    "WebView Local AppData 폴더를 새 이름으로 이동하지 못했습니다 (from: {}, to: {})",
                    display_path(&legacy_path),
                    display_path(&current_path)
                ),
                error,
            )
        })?;
    }

    fs::create_dir_all(&current_path).map_err(|error| {
        io_error(
            "WebView Local AppData 폴더를 만들지 못했습니다",
            &current_path,
            error,
        )
    })?;
    Ok(current_path)
}

pub(crate) fn oauth_webview_data_directory(session_id: &str) -> Result<PathBuf, String> {
    if session_id.is_empty()
        || !session_id
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("OAuth WebView session ID가 올바르지 않습니다.".to_string());
    }

    let path = oauth_webview_data_root()?.join(session_id);
    fs::create_dir_all(&path)
        .map_err(|error| io_error("OAuth WebView 격리 폴더를 만들지 못했습니다", &path, error))?;
    Ok(path)
}

fn oauth_webview_data_root() -> Result<PathBuf, String> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(dirs::data_local_dir)
        .map(|root| root.join(OAUTH_WEBVIEW_DATA_DIR_NAME))
        .ok_or_else(|| "Windows Local AppData 경로를 찾지 못했습니다.".to_string())
}

fn child_directories(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

// Sign-in data that an earlier run could not delete, for example because the launcher closed.
// Call this before a new sign-in can create its own folder.
pub(crate) fn leftover_oauth_webview_data_directories() -> Vec<PathBuf> {
    oauth_webview_data_root()
        .map(|root| child_directories(&root))
        .unwrap_or_default()
}

// WebView2 releases its files a moment after the window closes, so sign-in must not wait here.
pub(crate) fn remove_oauth_webview_data_in_background(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        for path in paths {
            if remove_oauth_webview_data_directory(&path).is_err() {
                // The folder is named after the OAuth state. Keep the path out of the log.
                eprintln!("로그인 창 임시 폴더를 지우지 못했습니다. 다음 실행 때 다시 지웁니다.");
            }
        }
    });
}

fn remove_oauth_webview_data_directory(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err("OAuth WebView 격리 폴더의 상위 경로가 없습니다.".to_string());
    };
    if parent.file_name().and_then(|value| value.to_str()) != Some(OAUTH_WEBVIEW_DATA_DIR_NAME) {
        return Err("OAuth WebView 격리 폴더 경계 밖은 삭제할 수 없습니다.".to_string());
    }

    for attempt in 1..=10 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if attempt == 10 => {
                return Err(io_error(
                    "OAuth WebView 격리 폴더를 정리하지 못했습니다",
                    path,
                    error,
                ));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100 * attempt)),
        }
    }

    Ok(())
}

pub(crate) fn user_config_path() -> PathBuf {
    storage_root_path().join("user-config.json")
}

pub(crate) fn default_data_directory() -> PathBuf {
    storage_root_path().join("data")
}

pub(crate) fn embedded_config_for(relative_path: &str) -> Option<&'static str> {
    match relative_path {
        "config/app.config.json" => Some(EMBEDDED_APP_CONFIG),
        "config/client.config.json" => Some(EMBEDDED_CLIENT_CONFIG),
        "config/distribution.json" => Some(EMBEDDED_DISTRIBUTION_CONFIG),
        "config/server.manifest.json" => Some(EMBEDDED_SERVER_MANIFEST),
        _ => None,
    }
}

pub(crate) fn seed_embedded_project_file_if_missing(relative_path: &str) -> Result<(), String> {
    let content = embedded_config_for(relative_path)
        .ok_or_else(|| format!("Missing embedded project file: {relative_path}"))?;
    let path = storage_root_path().join(relative_path);

    ensure_local_path(&path)?;
    if path.exists() {
        return Ok(());
    }

    let temp = synced_config_temp(&path, content)?;
    ensure_local_path(&path)?;
    match temp.persist_noclobber(&path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(io_error("초기 설정 파일을 쓰지 못했습니다", &path, e.error)),
    }
}

pub(crate) fn seed_default_config_files_for_first_run() -> Result<(), String> {
    for relative_path in [
        "config/app.config.json",
        "config/client.config.json",
        "config/distribution.json",
        "config/server.manifest.json",
    ] {
        seed_embedded_project_file_if_missing(relative_path)?;
    }

    Ok(())
}

pub(crate) fn read_embedded_json_file(relative_path: &str) -> Result<Value, String> {
    let content = embedded_config_for(relative_path)
        .ok_or_else(|| format!("Missing embedded project file: {relative_path}"))?;
    serde_json::from_str(content)
        .map_err(|error| format!("내장 JSON 파일을 파싱하지 못했습니다 ({relative_path}): {error}"))
}

pub(crate) const TRUSTED_BROWSER_HOSTS: &[&str] = &[
    "login.microsoftonline.com",
    "microsoft.com",
    "www.microsoft.com",
    "minecraft.net",
    "www.minecraft.net",
    "mojang.com",
    "github.com",
    "modrinth.com",
];

pub(crate) const TRUSTED_DOWNLOAD_HOSTS: &[&str] = &[
    "piston-data.mojang.com",
    "piston-meta.mojang.com",
    "launcher.mojang.com",
    "libraries.minecraft.net",
    "resources.download.minecraft.net",
    "meta.fabricmc.net",
    "maven.fabricmc.net",
    "github.com",
    "githubusercontent.com",
    "github-releases.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
    "api.adoptium.net",
    "adoptium.net",
];

pub(crate) fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

pub(crate) fn url_host_matches_any(url: &Url, domains: &[&str]) -> bool {
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };

    domains.contains(&host.as_str())
}

pub(crate) fn is_trusted_browser_host(url: &Url) -> bool {
    url_host_matches_any(url, TRUSTED_BROWSER_HOSTS)
}

pub(crate) fn is_trusted_download_host(url: &Url) -> bool {
    url_host_matches_any(url, TRUSTED_DOWNLOAD_HOSTS)
}

pub(crate) fn validate_download_url(value: &str) -> Result<Url, String> {
    let parsed_url =
        Url::parse(value).map_err(|_| format!("다운로드 URL이 올바르지 않습니다: {value}"))?;

    if parsed_url.scheme() != "https" {
        return Err(format!("다운로드 URL은 HTTPS만 허용됩니다: {value}"));
    }

    if !parsed_url.username().is_empty()
        || parsed_url.password().is_some()
        || parsed_url.port_or_known_default() != Some(443)
    {
        return Err("다운로드 URL의 사용자 정보 또는 포트가 허용되지 않습니다.".to_string());
    }

    if !is_trusted_download_host(&parsed_url) {
        return Err(format!("허용되지 않은 다운로드 도메인입니다: {value}"));
    }

    Ok(parsed_url)
}

pub(crate) fn read_json_file(path: &Path) -> Result<Value, String> {
    ensure_local_path(path)?;
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut content = String::new();
    open_local_file(path, OpenOptions::new().read(true))
        .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut content))
        .map_err(|error| io_error("JSON 파일을 읽지 못했습니다", path, error))?;
    if content.len() as u64 > LIMIT {
        return Err("JSON 파일이 허용 크기를 초과했습니다.".into());
    }
    serde_json::from_str(&content).map_err(|error| {
        format!(
            "JSON 파일을 파싱하지 못했습니다: {} ({error})",
            display_path(path)
        )
    })
}

pub(crate) fn path_with_extra_extension(path: &Path, extension: &str) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("config");

    path.with_file_name(format!("{file_name}.{extension}"))
}

pub(crate) fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error("파일을 삭제하지 못했습니다", path, error)),
    }
}

pub(crate) fn sync_parent_directory_best_effort(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
    }
}

pub(crate) fn recover_interrupted_user_config_write(path: &Path) -> Result<(), String> {
    let temp_path = path_with_extra_extension(path, "tmp");
    let backup_path = path_with_extra_extension(path, "bak");

    for candidate in [path, &temp_path, &backup_path] {
        ensure_local_path(candidate)?;
    }

    if path.exists() {
        remove_file_if_exists(&temp_path)?;
        return Ok(());
    }

    if backup_path.exists() {
        fs::rename(&backup_path, path).map_err(|error| {
            contextual_error(
                &format!(
                    "사용자 설정 백업 파일을 복구하지 못했습니다 (from: {}, to: {})",
                    display_path(&backup_path),
                    display_path(path)
                ),
                error,
            )
        })?;
        sync_parent_directory_best_effort(path);
        remove_file_if_exists(&temp_path)?;
        return Ok(());
    }

    if temp_path.exists() {
        fs::rename(&temp_path, path).map_err(|error| {
            contextual_error(
                &format!(
                    "사용자 설정 임시 파일을 복구하지 못했습니다 (from: {}, to: {})",
                    display_path(&temp_path),
                    display_path(path)
                ),
                error,
            )
        })?;
        sync_parent_directory_best_effort(path);
    }

    Ok(())
}

fn app_config_version(config: &Value) -> u64 {
    config
        .get(APP_CONFIG_VERSION_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn migrate_legacy_server_address(config: &mut Value, embedded: &Value, key: &str) -> bool {
    let Some(address) = config.get_mut(key) else {
        return false;
    };
    let Some(default_address) = embedded.get(key).filter(|value| value.is_string()) else {
        return false;
    };
    if *address == *default_address
        || !address.as_str().is_some_and(|value| {
            value
                .trim()
                .eq_ignore_ascii_case(LEGACY_EGOVERSE_SERVER_ADDRESS)
        })
    {
        return false;
    }

    *address = default_address.clone();
    true
}

fn migrate_seeded_app_config(embedded: &Value, seeded: &Value) -> Result<(Value, bool), String> {
    let embedded_object = embedded
        .as_object()
        .ok_or_else(|| "내장 app config는 JSON object여야 합니다.".to_string())?;
    let seeded_object = seeded
        .as_object()
        .ok_or_else(|| "로컬 app config는 JSON object여야 합니다.".to_string())?;
    let embedded_version = app_config_version(embedded);
    let seeded_version = app_config_version(seeded);

    if embedded_version == 0 || seeded_version >= embedded_version {
        let mut migrated = seeded.clone();
        let changed = migrate_legacy_server_address(&mut migrated, embedded, "autoConnectServer");
        return Ok((migrated, changed));
    }

    let mut migrated = seeded_object.clone();

    for (key, value) in embedded_object {
        if key == "autoConnectServer" && seeded_object.contains_key(key) {
            continue;
        }
        migrated.insert(key.clone(), value.clone());
    }

    let mut migrated = Value::Object(migrated);
    migrate_legacy_server_address(&mut migrated, embedded, "autoConnectServer");
    Ok((migrated, true))
}

fn load_migrated_seeded_config(
    root: &Path,
    relative_path: &str,
    migrate: fn(&Value, &Value) -> Result<(Value, bool), String>,
) -> Result<Value, String> {
    let _guard = LAUNCHER_CONFIG_MIGRATION_LOCK
        .lock()
        .map_err(|_| "런처 설정 마이그레이션 잠금이 손상되었습니다.".to_string())?;
    let embedded = read_embedded_json_file(relative_path)?;
    let path = root.join(relative_path);

    if !path.exists() {
        return Ok(embedded);
    }

    let seeded = read_json_file(&path)?;
    let (migrated, needs_save) = migrate(&embedded, &seeded)?;

    if needs_save {
        let content = serde_json::to_string_pretty(&migrated).map_err(|error| error.to_string())?;
        write_config_file_atomically(&path, &format!("{content}\n"))?;
    }

    // Local seeds may customize display names, never executable or network policy.
    let mut effective = embedded;
    let display_key = match relative_path {
        "config/app.config.json" => "productName",
        "config/server.manifest.json" => "name",
        _ => return Ok(migrated),
    };
    if let Some(name) = migrated.get(display_key).and_then(Value::as_str) {
        effective[display_key] = json!(name);
    }
    Ok(effective)
}

pub(crate) fn load_app_config() -> Result<Value, String> {
    load_migrated_seeded_config(
        &storage_root_path(),
        "config/app.config.json",
        migrate_seeded_app_config,
    )
}

fn client_config_version(config: &Value) -> u64 {
    config
        .get(CLIENT_CONFIG_VERSION_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn migrate_seeded_client_config(embedded: &Value, seeded: &Value) -> Result<(Value, bool), String> {
    let embedded_version = client_config_version(embedded);
    let seeded_version = client_config_version(seeded);

    if embedded_version == 0 || seeded_version >= embedded_version {
        return Ok((seeded.clone(), false));
    }

    let mut migrated = seeded
        .as_object()
        .cloned()
        .ok_or_else(|| "로컬 client config는 JSON object여야 합니다.".to_string())?;
    migrated.insert(
        CLIENT_CONFIG_VERSION_KEY.to_string(),
        Value::Number(embedded_version.into()),
    );

    let options = migrated
        .entry("options".to_string())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| "로컬 client config의 options는 JSON object여야 합니다.".to_string())?;
    if seeded_version < 2 {
        if let Some(language) = embedded.pointer("/options/lang") {
            options.insert("lang".to_string(), language.clone());
        }
    }
    if seeded_version < 3 && embedded_version >= 3 {
        for (key, old_default) in [
            ("biomeBlendRadius", "2"),
            ("entityShadows", "true"),
            ("particles", "0"),
            ("cloudRange", "16"),
            ("renderDistance", "16"),
            ("simulationDistance", "12"),
            ("weatherRadius", "10"),
        ] {
            if options.get(key).and_then(Value::as_str) == Some(old_default) {
                if let Some(value) = embedded["options"].get(key) {
                    options.insert(key.to_string(), value.clone());
                }
            }
        }
    }

    Ok((Value::Object(migrated), true))
}

pub(crate) fn with_client_config(
    apply: impl FnOnce(&Value, Option<&Value>) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = CLIENT_CONFIG_MIGRATION_LOCK
        .lock()
        .map_err(|_| "클라이언트 설정 마이그레이션 잠금이 손상되었습니다.".to_string())?;
    let embedded = read_embedded_json_file("config/client.config.json")?;
    let path = storage_root_path().join("config/client.config.json");

    if !path.exists() {
        return apply(&embedded, None);
    }

    let seeded = read_json_file(&path)?;
    let (migrated, needs_save) = migrate_seeded_client_config(&embedded, &seeded)?;

    // Advance the seed version only after options.txt was successfully applied.
    apply(&migrated, needs_save.then_some(&seeded))?;
    if needs_save {
        let content = serde_json::to_string_pretty(&migrated).map_err(|error| error.to_string())?;
        write_config_file_atomically(&path, &format!("{content}\n"))?;
    }

    Ok(())
}

fn migrate_seeded_server_manifest(
    embedded: &Value,
    seeded: &Value,
) -> Result<(Value, bool), String> {
    let mut migrated = seeded.clone();
    let changed = migrate_legacy_server_address(&mut migrated, embedded, "address");
    let version = |config: &Value| {
        config
            .get(SERVER_MANIFEST_VERSION_KEY)
            .and_then(Value::as_u64)
            .unwrap_or_default()
    };
    let embedded_version = version(embedded);
    let seeded_version = version(seeded);
    if seeded_version >= embedded_version {
        return Ok((migrated, changed));
    }

    let config = migrated
        .as_object_mut()
        .ok_or_else(|| "로컬 server manifest는 JSON object여야 합니다.".to_string())?;
    config.insert(
        SERVER_MANIFEST_VERSION_KEY.to_string(),
        json!(embedded_version),
    );
    if seeded_version < 4 && embedded_version >= 4 {
        if let Some(recommended) = migrated.pointer_mut("/java/recommendedRamMb") {
            if recommended.as_u64() == Some(8192) {
                *recommended = embedded["java"]["recommendedRamMb"].clone();
            }
        }
    }
    if let Some(args) = migrated
        .pointer_mut("/launch/jvmArgs")
        .and_then(Value::as_array_mut)
    {
        if seeded_version < 2 {
            args.retain(|arg| {
                !matches!(
                    arg.as_str(),
                    Some("-XX:+AlwaysPreTouch" | "-XX:+UseStringDeduplication")
                )
            });
            for arg in args.iter_mut() {
                if arg.as_str() == Some("-Xms2G") {
                    *arg = json!("-Xms512M");
                }
            }
        }
        if seeded_version < 3
            && embedded_version >= 3
            && seeded
                .pointer("/java/requiredMajorVersion")
                .and_then(Value::as_u64)
                == Some(25)
            && args.iter().any(|arg| arg == "-XX:+UseG1GC")
        {
            for default in value_string_vec(embedded.pointer("/launch/jvmArgs")) {
                let mut configured = args.iter().filter_map(Value::as_str);
                let missing = match default.as_str() {
                    "-XX:+UseCompactObjectHeaders" => !configured.any(|arg| {
                        matches!(
                            arg,
                            "-XX:+UseCompactObjectHeaders"
                                | "-XX:-UseCompactObjectHeaders"
                                | "-XX:-UseCompressedClassPointers"
                        )
                    }),
                    arg if arg.starts_with("-XX:MetaspaceSize=") => !configured.any(|arg| {
                        arg.starts_with("-XX:MetaspaceSize=")
                            || arg.starts_with("-XX:MaxMetaspaceSize=")
                    }),
                    _ => false,
                };
                if missing {
                    args.push(json!(default));
                }
            }
        }
    }
    Ok((migrated, true))
}

pub(crate) fn load_server_manifest() -> Result<Value, String> {
    let manifest = load_migrated_seeded_config(
        &storage_root_path(),
        "config/server.manifest.json",
        migrate_seeded_server_manifest,
    )?;
    if !manifest_working_directory(&manifest)
        .split('/')
        .all(safe_path_component)
        || !manifest
            .get("minecraftVersion")
            .and_then(Value::as_str)
            .is_some_and(safe_path_component)
    {
        return Err("서버 설치 경로가 안전하지 않습니다.".into());
    }
    Ok(manifest)
}

pub(crate) fn default_user_config() -> Value {
    json!({
        "settings": {
            "dataDirectory": default_data_directory().to_string_lossy(),
            "allowPrerelease": false,
            "maxRamMb": 6144,
            "gameResolution": "default",
            "extraJvmArgs": [],
            "extraGameArgs": []
        },
        "authSession": null,
        "authAccounts": [],
        "lastDiagnostics": []
    })
}

pub(crate) fn migrate_argument_array_setting(settings: &mut Map<String, Value>, key: &str) -> bool {
    let Some(value) = settings.get(key).cloned() else {
        return false;
    };
    let migrated = match value {
        Value::String(value) => Value::Array(
            value
                .split_whitespace()
                .filter(|argument| !argument.is_empty())
                .map(|argument| Value::String(argument.to_string()))
                .collect(),
        ),
        Value::Array(values) => Value::Array(values),
        _ => Value::Array(Vec::new()),
    };
    if settings.get(key) == Some(&migrated) {
        return false;
    }
    settings.insert(key.to_string(), migrated);
    true
}

pub(crate) fn merge_defaults(defaults: &Value, current: &Value) -> Value {
    match (defaults, current) {
        (Value::Object(default_map), Value::Object(current_map)) => {
            let mut merged = default_map.clone();

            for (key, value) in current_map {
                let next_value = default_map
                    .get(key)
                    .map(|default_value| merge_defaults(default_value, value))
                    .unwrap_or_else(|| value.clone());
                merged.insert(key.clone(), next_value);
            }

            Value::Object(merged)
        }
        (_, Value::Null) => defaults.clone(),
        (_, value) => value.clone(),
    }
}

pub(crate) fn load_or_create_user_config() -> Result<Value, String> {
    let _io_guard = lock_user_config_io()?;
    let path = user_config_path();
    let defaults = default_user_config();

    recover_interrupted_user_config_write(&path)?;

    if !path.exists() {
        seed_default_config_files_for_first_run()?;
        write_user_config(&defaults)?;
        return Ok(defaults);
    }

    let backup_path = path_with_extra_extension(&path, "bak");
    let current = match read_json_file(&path) {
        Ok(current) => {
            remove_file_if_exists(&backup_path)?;
            current
        }
        Err(primary_error) => {
            if !backup_path.exists() {
                return Err(format!(
                    "사용자 설정 파일이 손상되어 읽지 못했습니다. 원본 파일은 보존했습니다: {} ({primary_error})",
                    display_path(&path)
                ));
            }

            let backup = read_json_file(&backup_path).map_err(|backup_error| {
                format!(
                    "사용자 설정과 백업 파일을 모두 읽지 못했습니다. 두 파일은 보존했습니다. primary: {primary_error}; backup: {backup_error}"
                )
            })?;
            let corrupt_path = path_with_extra_extension(&path, &format!("corrupt-{}", now_ms()));

            fs::rename(&path, &corrupt_path).map_err(|error| {
                contextual_error(
                    &format!(
                        "손상된 사용자 설정 파일을 보존 위치로 이동하지 못했습니다 (from: {}, to: {})",
                        display_path(&path),
                        display_path(&corrupt_path)
                    ),
                    error,
                )
            })?;

            if let Err(error) = fs::rename(&backup_path, &path) {
                let _ = fs::rename(&corrupt_path, &path);
                return Err(contextual_error(
                    &format!(
                        "유효한 사용자 설정 백업을 복구하지 못했습니다 (from: {}, to: {})",
                        display_path(&backup_path),
                        display_path(&path)
                    ),
                    error,
                ));
            }

            sync_parent_directory_best_effort(&path);
            backup
        }
    };
    let mut merged = merge_defaults(&defaults, &current);
    let mut needs_save = merged != current || has_plaintext_auth_tokens(&current);

    if unprotect_auth_session_from_storage(&mut merged).is_err()
        && clear_unrecoverable_auth_state(&mut merged)
    {
        needs_save = true;
    }

    if let Some(config) = merged.as_object_mut() {
        let has_saved_accounts = config
            .get("authAccounts")
            .and_then(Value::as_array)
            .is_some_and(|accounts| !accounts.is_empty());

        if !has_saved_accounts {
            if let Some(session) = config
                .get("authSession")
                .filter(|value| value.is_object())
                .cloned()
            {
                config.insert("authAccounts".to_string(), Value::Array(vec![session]));
                needs_save = true;
            }
        }

        needs_save |= config.remove("lastLaunchPlan").is_some();
    }

    if let Some(settings) = merged.get_mut("settings").and_then(Value::as_object_mut) {
        let needs_default_data_directory = settings
            .get("dataDirectory")
            .and_then(Value::as_str)
            .is_none_or(|path| path.trim().is_empty());

        if needs_default_data_directory {
            settings.insert(
                "dataDirectory".to_string(),
                Value::String(default_data_directory().to_string_lossy().into_owned()),
            );
            needs_save = true;
        }

        needs_save |= settings.remove("discordWebhookUrl").is_some();
        needs_save |= settings.remove("discordNoticesEnabled").is_some();
        needs_save |= migrate_argument_array_setting(settings, "extraJvmArgs");
        needs_save |= migrate_argument_array_setting(settings, "extraGameArgs");
    }

    if needs_save {
        write_user_config(&merged)?;
    }
    Ok(merged)
}

pub(crate) fn clear_unrecoverable_auth_state(config: &mut Value) -> bool {
    let Some(config) = config.as_object_mut() else {
        return false;
    };
    config.insert("authSession".to_string(), Value::Null);
    config.insert("authAccounts".to_string(), Value::Array(Vec::new()));
    true
}

fn synced_config_temp(path: &Path, content: &str) -> Result<tempfile::NamedTempFile, String> {
    ensure_local_path(path)?;
    ensure_parent_dir(path)?;
    let parent = path.parent().ok_or("설정 파일의 상위 폴더가 없습니다.")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| io_error("설정 임시 파일을 만들지 못했습니다", parent, e))?;
    temp.write_all(content.as_bytes())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| io_error("설정 임시 파일을 저장하지 못했습니다", temp.path(), e))?;
    Ok(temp)
}

pub(crate) fn write_config_file_atomically(path: &Path, content: &str) -> Result<(), String> {
    let temp = synced_config_temp(path, content)?;
    ensure_local_path(path)?;
    temp.persist(path)
        .map_err(|e| io_error("설정 파일을 교체하지 못했습니다", path, e.error))?;
    sync_parent_directory_best_effort(path);
    Ok(())
}

fn lock_user_config_io() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    USER_CONFIG_WRITE_LOCK
        .lock()
        .map_err(|_| "사용자 설정 파일 잠금이 손상되었습니다.".to_string())
}

fn write_user_config(config: &Value) -> Result<(), String> {
    let path = user_config_path();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| io_error("사용자 설정 폴더를 만들지 못했습니다", parent, error))?;
    }

    let protected_config = protect_auth_session_for_storage(config)?;
    let content =
        serde_json::to_string_pretty(&protected_config).map_err(|error| error.to_string())?;
    write_config_file_atomically(&path, &format!("{content}\n"))
}

pub(crate) fn save_user_config_if_changed(
    previous: &Value,
    current: &Value,
) -> Result<bool, String> {
    if previous == current {
        return Ok(false);
    }
    let _io_guard = lock_user_config_io()?;
    write_user_config(current)?;
    Ok(true)
}

pub(crate) fn lock_user_config_mutation() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    USER_CONFIG_MUTATION_LOCK
        .lock()
        .map_err(|_| "사용자 설정 변경 잠금이 손상되었습니다.".to_string())
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod oauth_webview_data_tests {
    use super::*;

    #[test]
    fn leftover_sign_in_data_is_removed_only_inside_the_oauth_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join(OAUTH_WEBVIEW_DATA_DIR_NAME);
        assert!(child_directories(&root).is_empty());
        let session = root.join("session-a");
        fs::create_dir_all(session.join("EBWebView")).unwrap();
        fs::write(session.join("EBWebView/Cookies"), b"cookies").unwrap();
        fs::write(root.join("note.txt"), b"keep").unwrap();
        let outside = directory.path().join("other/session-b");
        fs::create_dir_all(&outside).unwrap();

        assert_eq!(child_directories(&root), std::slice::from_ref(&session));
        remove_oauth_webview_data_directory(&session).unwrap();
        remove_oauth_webview_data_directory(&session).unwrap();
        assert!(remove_oauth_webview_data_directory(&outside).is_err());

        assert!(!session.exists());
        assert!(root.join("note.txt").is_file());
        assert!(outside.is_dir());
    }
}

#[cfg(test)]
mod user_config_migration_tests {
    use super::*;

    #[test]
    fn migrates_legacy_argument_strings_to_arrays() {
        let mut settings = Map::from_iter([(
            "extraJvmArgs".to_string(),
            Value::String("-Xmx2G -Ddemo=true".to_string()),
        )]);
        assert!(migrate_argument_array_setting(
            &mut settings,
            "extraJvmArgs"
        ));
        assert_eq!(settings["extraJvmArgs"], json!(["-Xmx2G", "-Ddemo=true"]));
        assert!(!migrate_argument_array_setting(
            &mut settings,
            "extraJvmArgs"
        ));
    }

    #[test]
    fn migrates_seeded_app_config_by_version_and_preserves_local_only_keys() {
        let embedded = json!({
            "configVersion": 2,
            "autoConnectServer": "play.example.com",
            "supportUrl": "https://example.com/new",
            "discordNotices": {
                "endpointUrl": "https://notices.example.com/notices"
            }
        });
        let seeded = json!({
            "autoConnectServer": "custom.example.com:25570",
            "supportUrl": "https://example.com/old",
            "discordNotices": {
                "endpointUrl": "https://old.example.com/notices"
            },
            "launcherCompanion": {
                "bearerToken": "local-only"
            }
        });

        let (migrated, changed) = migrate_seeded_app_config(&embedded, &seeded).unwrap();

        assert!(changed);
        assert_eq!(migrated["configVersion"], 2);
        assert_eq!(migrated["autoConnectServer"], "custom.example.com:25570");
        assert_eq!(migrated["supportUrl"], "https://example.com/new");
        assert_eq!(
            migrated["discordNotices"]["endpointUrl"],
            "https://notices.example.com/notices"
        );
        assert_eq!(migrated["launcherCompanion"]["bearerToken"], "local-only");
    }

    #[test]
    fn keeps_seeded_app_config_when_version_is_current() {
        let embedded = json!({
            "configVersion": 2,
            "supportUrl": "https://example.com/new"
        });
        let seeded = json!({
            "configVersion": 2,
            "supportUrl": "https://example.com/local"
        });

        let (migrated, changed) = migrate_seeded_app_config(&embedded, &seeded).unwrap();

        assert!(!changed);
        assert_eq!(migrated, seeded);
    }

    #[test]
    fn updates_the_retired_address_in_both_seeded_configs() {
        let root = std::env::temp_dir().join(format!(
            "egoverse-server-config-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("config")).unwrap();
        let configs = [
            (
                "config/app.config.json",
                "autoConnectServer",
                migrate_seeded_app_config as fn(&Value, &Value) -> _,
            ),
            (
                "config/server.manifest.json",
                "address",
                migrate_seeded_server_manifest,
            ),
        ];

        for (relative_path, key, migrate) in configs {
            let path = root.join(relative_path);
            let mut seeded = read_embedded_json_file(relative_path).unwrap();
            seeded["localOnly"] = json!(true);
            seeded[key] = json!("map.gomsv.kr:20002");
            fs::write(&path, serde_json::to_vec(&seeded).unwrap()).unwrap();

            let loaded = load_migrated_seeded_config(&root, relative_path, migrate).unwrap();
            seeded[key] = json!("gomsv.kr");
            assert_eq!(loaded, read_embedded_json_file(relative_path).unwrap());
            assert_eq!(read_json_file(&path).unwrap(), seeded);

            seeded[key] = json!("custom.example.com:25570");
            seeded["launch"] = json!({"jvmArgs": ["-jar"], "workingDirectory": "../outside"});
            seeded["microsoftClientId"] = json!("untrusted");
            seeded["discordNotices"] = json!({"endpointUrl": "https://example.invalid/notices"});
            let bytes = serde_json::to_vec(&seeded).unwrap();
            fs::write(&path, &bytes).unwrap();
            let loaded = load_migrated_seeded_config(&root, relative_path, migrate).unwrap();
            assert_eq!(loaded, read_embedded_json_file(relative_path).unwrap());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrates_client_language_without_resetting_other_options() {
        let embedded = json!({
            "schemaVersion": 2,
            "options": {
                "lang": "ko_kr",
                "renderDistance": "12"
            }
        });
        let seeded = json!({
            "schemaVersion": 1,
            "options": {
                "lang": "en_us",
                "renderDistance": "24"
            }
        });

        let (migrated, changed) = migrate_seeded_client_config(&embedded, &seeded).unwrap();

        assert!(changed);
        assert_eq!(migrated["schemaVersion"], 2);
        assert_eq!(migrated["options"]["lang"], "ko_kr");
        assert_eq!(migrated["options"]["renderDistance"], "24");
    }

    #[test]
    fn performance_defaults_migrate_once_without_replacing_player_edits() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("options.txt");
        let backup = root.path().join("options.txt.bak");
        fs::write(&backup, "manual backup").unwrap();
        let embedded = read_embedded_json_file("config/client.config.json").unwrap();
        let seeded = json!({
            "schemaVersion": 2,
            "options": {
                "renderDistance": "16", "simulationDistance": "12", "cloudRange": "22",
                "lang": "en_us", "particles": "0", "entityShadows": "true"
            }
        });
        fs::write(&path, "renderDistance:16\nsimulationDistance:10\ncloudRange:22\nlang:fr_fr\nparticles:0\nmod:custom:value\n").unwrap();
        let (current, changed) = migrate_seeded_client_config(&embedded, &seeded).unwrap();
        assert!(changed);
        assert_eq!(current["options"]["cloudRange"], "22");
        assert_eq!(current["options"]["lang"], "en_us");
        merge_client_options(root.path(), &current, Some(&seeded)).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "manual backup");
        let result = fs::read_to_string(&path).unwrap();
        assert_eq!(result, "renderDistance:12\nsimulationDistance:10\ncloudRange:22\nlang:fr_fr\nparticles:1\nmod:custom:value\nentityShadows:false\n");

        let edited = result.replace("renderDistance:12", "renderDistance:16");
        fs::write(&path, &edited).unwrap();
        assert!(!migrate_seeded_client_config(&embedded, &current).unwrap().1);
        merge_client_options(root.path(), &current, None).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }

    #[test]
    fn java_25_performance_defaults_respect_explicit_jvm_settings() {
        let embedded = read_embedded_json_file("config/server.manifest.json").unwrap();
        let mut seeded = json!({
            "configVersion": 2,
            "java": {"requiredMajorVersion": 25},
            "launch": {"jvmArgs": ["-Xms2G", "-XX:+UseG1GC", "-Dcustom=true"]}
        });
        let (migrated, changed) = migrate_seeded_server_manifest(&embedded, &seeded).unwrap();
        assert!(changed);
        assert_eq!(
            migrated["launch"]["jvmArgs"],
            json!([
                "-Xms2G",
                "-XX:+UseG1GC",
                "-Dcustom=true",
                "-XX:+UseCompactObjectHeaders",
                "-XX:MetaspaceSize=192M"
            ])
        );
        assert_eq!(
            migrate_seeded_server_manifest(&embedded, &migrated).unwrap(),
            (migrated, false)
        );
        for args in [
            json!([
                "-XX:+UseG1GC",
                "-XX:-UseCompactObjectHeaders",
                "-XX:MetaspaceSize=64M"
            ]),
            json!([
                "-XX:+UseG1GC",
                "-XX:-UseCompressedClassPointers",
                "-XX:MaxMetaspaceSize=512M"
            ]),
            json!(["-XX:+UseZGC"]),
        ] {
            seeded["launch"]["jvmArgs"] = args.clone();
            let (migrated, _) = migrate_seeded_server_manifest(&embedded, &seeded).unwrap();
            assert_eq!(migrated["launch"]["jvmArgs"], args);
        }
    }

    #[test]
    fn migrates_only_the_old_default_recommended_ram() {
        let embedded = read_embedded_json_file("config/server.manifest.json").unwrap();
        assert_eq!(embedded["java"]["recommendedRamMb"], 6144);
        assert_eq!(default_user_config()["settings"]["maxRamMb"], 6144);
        for (current, expected) in [(8192, 6144), (10240, 10240)] {
            let seeded = json!({"configVersion": 3, "java": {"recommendedRamMb": current}});
            let (migrated, changed) = migrate_seeded_server_manifest(&embedded, &seeded).unwrap();
            assert!(changed);
            assert_eq!(migrated["java"]["recommendedRamMb"], expected);
        }
    }

    #[test]
    fn migrates_only_legacy_server_jvm_defaults() {
        let embedded = read_embedded_json_file("config/server.manifest.json").unwrap();
        for old_version in [None, Some(1)] {
            let mut seeded = json!({
                "address": "my-server.example:25570",
                "launch": { "jvmArgs": ["-Xms2G", "-XX:+AlwaysPreTouch", "-XX:+UseStringDeduplication", "-Dcustom=one two", "-Xms4G"], "gameArgs": ["--debug"] },
                "custom": { "enabled": true }
            });
            if let Some(old_version) = old_version {
                seeded["configVersion"] = json!(old_version);
            }
            let (migrated, changed) = migrate_seeded_server_manifest(&embedded, &seeded).unwrap();
            assert!(changed);
            seeded["launch"]["jvmArgs"] = json!(["-Xms512M", "-Dcustom=one two", "-Xms4G"]);
            seeded["configVersion"] = json!(4);
            assert_eq!(migrated, seeded);
            assert_eq!(
                migrate_seeded_server_manifest(&embedded, &seeded).unwrap(),
                (seeded, false)
            );
        }

        let newer =
            json!({"configVersion": 4, "launch": {"jvmArgs": ["-Xms2G", "-XX:+AlwaysPreTouch"]}});
        assert_eq!(
            migrate_seeded_server_manifest(&embedded, &newer).unwrap(),
            (newer, false)
        );
    }

    #[test]
    fn dpapi_recovery_clears_only_accounts_and_preserves_settings() {
        let settings = json!({
            "dataDirectory": "D:/Egoverse",
            "maxRamMb": 6144,
            "customSetting": true
        });
        let mut config = json!({
            "settings": settings.clone(),
            "authSession": { "accessToken": "unreadable" },
            "authAccounts": [{ "accessToken": "unreadable" }],
            "lastDiagnostics": ["preserve"]
        });

        assert!(clear_unrecoverable_auth_state(&mut config));
        assert_eq!(config["authSession"], Value::Null);
        assert_eq!(config["authAccounts"], json!([]));
        assert_eq!(config["settings"], settings);
        assert_eq!(config["lastDiagnostics"], json!(["preserve"]));
    }
}
