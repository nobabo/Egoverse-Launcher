use crate::*;
use std::time::Instant;

pub(crate) fn resolve_game_directory(bundle_root: &Path, launch_plan: Option<&Value>) -> PathBuf {
    launch_plan
        .and_then(|plan| plan.get("gameDirectory"))
        .and_then(Value::as_str)
        .map(|path| bundle_root.join(path))
        .unwrap_or_else(|| bundle_root.to_path_buf())
}

pub(crate) fn current_launcher_version() -> String {
    serde_json::from_str::<Value>(include_str!("../../package.json"))
        .ok()
        .and_then(|package| {
            package
                .get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .expect("package.json version must be set")
}

pub(crate) fn installed_launcher_version(install_state: Option<&Value>) -> Option<&str> {
    install_state
        .and_then(|state| state.get("launcherVersion"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn launcher_content_reinstall_required(
    install_state: Option<&Value>,
    launcher_version: &str,
) -> bool {
    install_state
        .is_some_and(|state| installed_launcher_version(Some(state)) != Some(launcher_version))
}

pub(crate) fn runtime_install_signature(runtime: &Value) -> Value {
    json!({
        "id": runtime.get("id").cloned().unwrap_or(Value::Null),
        "version": runtime.get("version").cloned().unwrap_or(Value::Null),
        "url": runtime.get("url").cloned().unwrap_or(Value::Null),
        "size": runtime.get("size").cloned().unwrap_or(Value::Null),
        "sha256": runtime.get("sha256").cloned().unwrap_or(Value::Null),
        "executablePath": runtime.get("executablePath").cloned().unwrap_or(Value::Null)
    })
}

pub(crate) fn client_install_signature(
    server_manifest: &Value,
    channel: &Value,
) -> Result<Value, String> {
    let client_bundle = channel
        .get("clientBundle")
        .ok_or_else(|| "배포 manifest에 clientBundle 정보가 없습니다.".to_string())?;

    Ok(json!({
        "minecraftVersion": server_manifest.get("minecraftVersion").cloned().unwrap_or(Value::Null),
        "clientBundle": client_bundle
    }))
}

pub(crate) fn install_checkpoint_identity(
    channel_name: &str,
    launcher_version: &str,
    channel: &Value,
    runtime_signature: &Value,
    client_signature: &Value,
) -> Value {
    json!({
        "channel": channel_name,
        "launcherVersion": launcher_version,
        "distributionVersion": channel.get("version").cloned().unwrap_or(Value::Null),
        "runtimeSignature": runtime_signature,
        "clientSignature": client_signature
    })
}

pub(crate) fn install_signature_matches(
    install_state: Option<&Value>,
    field: &str,
    expected: &Value,
) -> bool {
    install_state
        .and_then(|state| state.get(field))
        .is_some_and(|actual| actual == expected)
}

fn install_state_has_same_content(previous: Option<&Value>, next: &Value) -> bool {
    let (Some(previous), Some(next)) = (previous.and_then(Value::as_object), next.as_object())
    else {
        return false;
    };
    let is_verification_timestamp = |key: &str| matches!(key, "verifiedAt" | "modpackVerifiedAt");
    previous
        .iter()
        .all(|(key, value)| is_verification_timestamp(key) || next.get(key) == Some(value))
        && next
            .keys()
            .all(|key| is_verification_timestamp(key) || previous.contains_key(key))
}

pub(crate) fn launcher_storage_relative_path(path: &Path) -> Option<String> {
    path.strip_prefix(storage_root_path())
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

pub(crate) fn minecraft_process_log_path() -> Result<PathBuf, String> {
    let logs_directory = launcher_logs_directory_path();
    ensure_local_path(&logs_directory)?;
    fs::create_dir_all(&logs_directory).map_err(|error| {
        io_error(
            "Minecraft 프로세스 로그 폴더를 만들지 못했습니다",
            &logs_directory,
            error,
        )
    })?;
    Ok(logs_directory.join(format!("minecraft-process-{}.log", now_ms())))
}

pub(crate) fn nbt_write_name(buffer: &mut Vec<u8>, name: &str) -> Result<(), String> {
    let bytes = name.as_bytes();
    let length =
        u16::try_from(bytes.len()).map_err(|_| format!("NBT 이름이 너무 깁니다: {name}"))?;
    buffer.extend_from_slice(&length.to_be_bytes());
    buffer.extend_from_slice(bytes);
    Ok(())
}

pub(crate) fn nbt_write_string_payload(buffer: &mut Vec<u8>, value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    let length =
        u16::try_from(bytes.len()).map_err(|_| "서버 목록 문자열이 너무 깁니다.".to_string())?;
    buffer.extend_from_slice(&length.to_be_bytes());
    buffer.extend_from_slice(bytes);
    Ok(())
}

pub(crate) fn nbt_write_string(
    buffer: &mut Vec<u8>,
    name: &str,
    value: &str,
) -> Result<(), String> {
    buffer.push(8);
    nbt_write_name(buffer, name)?;
    nbt_write_string_payload(buffer, value)
}

pub(crate) fn build_single_server_list_nbt(
    server_name: &str,
    server_address: &str,
) -> Result<Vec<u8>, String> {
    let mut buffer = Vec::new();

    buffer.push(10);
    nbt_write_name(&mut buffer, "")?;
    buffer.push(9);
    nbt_write_name(&mut buffer, "servers")?;
    buffer.push(10);
    buffer.extend_from_slice(&1_i32.to_be_bytes());
    nbt_write_string(&mut buffer, "name", server_name)?;
    nbt_write_string(&mut buffer, "ip", server_address)?;
    buffer.push(1);
    nbt_write_name(&mut buffer, "acceptTextures")?;
    buffer.push(1);
    buffer.push(0);
    buffer.push(0);

    Ok(buffer)
}

pub(crate) fn ensure_default_server_list(
    game_directory: &Path,
    server_manifest: &Value,
    app_config: &Value,
) -> Result<(), String> {
    let servers_dat_path = game_directory.join("servers.dat");
    let server_address = configured_auto_connect_server(app_config, server_manifest)?;
    let server_name = server_manifest
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Egoverse");
    let content = build_single_server_list_nbt(server_name, &server_address)?;
    if fs::symlink_metadata(&servers_dat_path).is_ok_and(|metadata| {
        metadata.is_file() && !is_profile_link(&metadata) && metadata.len() == content.len() as u64
    }) && fs::read(&servers_dat_path).is_ok_and(|existing| existing == content)
    {
        return Ok(());
    }
    let tmp_path = servers_dat_path.with_extension("dat.tmp");

    fs::write(&tmp_path, content).map_err(|error| {
        io_error(
            "Minecraft 서버 목록 임시 파일을 쓰지 못했습니다",
            &tmp_path,
            error,
        )
    })?;
    fs::rename(&tmp_path, &servers_dat_path).map_err(|error| {
        io_error(
            "Minecraft 서버 목록 파일을 적용하지 못했습니다",
            &servers_dat_path,
            error,
        )
    })?;

    Ok(())
}

fn game_data_directory(user_config: &Value) -> Result<PathBuf, String> {
    let path = user_config
        .pointer("/settings/dataDirectory")
        .and_then(Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_data_directory);
    validate_data_directory(&path)?;
    Ok(path)
}

pub(crate) fn preverify_installed_files() -> Result<(), String> {
    let state = read_json_file(&launcher_install_state_path())?;
    let checkpoint = read_json_file(&launcher_install_checkpoint_path())?;
    if !install_checkpoint_completed(&checkpoint, "complete") {
        return Ok(());
    }
    let distribution = read_cached_distribution_manifest()?;
    let distribution = apply_bundled_mod_policy(&distribution)?;
    let user_config = read_json_file(&user_config_path())?;
    let app_config = load_app_config()?;
    let server_manifest = load_server_manifest()?;
    let data_directory = game_data_directory(&user_config)?;
    let (name, channel) = selected_distribution_channel(&distribution, &user_config, &app_config)?;
    let runtime = channel
        .get("runtime")
        .ok_or_else(|| "배포 manifest에 Java runtime 정보가 없습니다.".to_string())?;
    let launcher_version = current_launcher_version();
    let runtime_signature = runtime_install_signature(runtime);
    let client_signature = client_install_signature(&server_manifest, channel)?;
    let identity = install_checkpoint_identity(
        name,
        &launcher_version,
        channel,
        &runtime_signature,
        &client_signature,
    );
    if checkpoint.get("identity") != Some(&identity)
        || !installed_signatures_match(Some(&state), &runtime_signature, &client_signature)
        || launcher_content_reinstall_required(Some(&state), &launcher_version)
    {
        return Ok(());
    }

    enum Inventory {
        Runtime,
        Client,
        Mods,
    }
    let verification = FileVerification::default();
    verify_files_in_parallel(
        &[Inventory::Runtime, Inventory::Client, Inventory::Mods],
        |group| {
            match group {
                Inventory::Runtime => {
                    let java =
                        verify_runtime_installation(&data_directory, runtime, &verification)?;
                    if std::env::var("EGOVERSE_ENABLE_AOT_CACHE").as_deref() == Ok("1") {
                        if let Ok(sha256) = descriptor_required_sha256(runtime, "Runtime archive") {
                            runtime_supports_aot(&java, sha256);
                        }
                    }
                }
                Inventory::Client => {
                    verify_profile_installation(&data_directory, channel, &verification)?;
                }
                Inventory::Mods => {
                    if let Some(manifest) = channel.get("modpackManifest") {
                        if !invalid_release_archive_keys(
                            &profile_root_path(),
                            manifest,
                            &verification,
                        )?
                        .is_empty()
                        {
                            return Err("설치된 모드에 다시 확인할 파일이 있습니다.".to_string());
                        }
                    }
                }
            }
            Ok(())
        },
    )?;
    verification.publish(verification_cache_key(&data_directory, &identity, channel));
    Ok(())
}

fn installed_signatures_match(state: Option<&Value>, runtime: &Value, client: &Value) -> bool {
    install_signature_matches(state, "runtimeSignature", runtime)
        && install_signature_matches(state, "clientSignature", client)
}

pub(crate) fn launch_minecraft(app: &tauri::AppHandle) -> Result<Value, String> {
    let launch_started_at = Instant::now();
    let _ = begin_launch_log(launch_started_at);
    let result = launch_minecraft_inner(app, launch_started_at);
    if let Err(ref error) = result {
        finish_launch_log(Some(error));
    }
    result
}

fn launch_minecraft_inner(
    app: &tauri::AppHandle,
    launch_started_at: Instant,
) -> Result<Value, String> {
    let profile_lock = lock_game_profile(&storage_root_path().join("profile.lock"))?;
    emit_launch_state(app, "앱 설정을 읽는 중", 0.10);

    let app_config = load_app_config()?;
    emit_launch_state(app, "서버 정보를 읽는 중", 0.14);
    let server_manifest = load_server_manifest()?;
    emit_launch_state(app, "배포 정보를 확인하는 중", 0.18);
    let manifests = read_distribution_manifest()?;
    let distribution = apply_bundled_mod_policy(&manifests.selected)?;
    let launcher_version = current_launcher_version();
    emit_launch_state(app, "사용자 설정을 읽는 중", 0.22);
    let (mut user_config, refresh_result) = {
        let _refresh_guard = lock_auth_refresh()?;
        let mut user_config = load_or_create_user_config()?;
        emit_launch_state(app, "로그인 세션 갱신 확인", 0.24);
        let refresh = refresh_auth_session_if_needed(&mut user_config, Some(&app_config));
        (user_config, refresh)
    };
    if let Err(error) = refresh_result {
        let classified_error = classify_auth_error(error);
        let recovery_message = if classified_error.code == "AUTH_REFRESH_EXPIRED" {
            "계정 탭에서 연결 해제 후 다시 로그인해 주세요."
        } else {
            "네트워크 상태를 확인한 뒤 다시 시작해 주세요. 문제가 계속되면 계정을 다시 연결해 주세요."
        };

        return Ok(json!({
            "ok": false,
            "mode": "blocked",
            "message": "로그인 세션을 갱신하지 못했습니다.",
            "code": classified_error.code,
            "errorDetail": classified_error.message,
            "preflight": {
                "ready": false,
                "blockingCount": 1,
                "diagnostics": [
                    {
                        "level": "warning",
                        "title": "계정 세션",
                        "message": recovery_message,
                        "blocking": true
                    }
                ]
            }
        }));
    }

    emit_launch_state(app, "계정 상태를 확인 중", 0.26);
    let auth_summary = auth_summary(&user_config);
    let preflight = run_preflight(&auth_summary);

    if preflight.blocking_count > 0 {
        return Ok(json!({
            "ok": false,
            "mode": "blocked",
            "message": "게임 시작 전에 필요한 항목을 확인해 주세요.",
            "preflight": preflight
        }));
    }

    emit_launch_state(app, "설치 폴더 확인", 0.30);
    let data_directory = game_data_directory(&user_config)?;
    let settings = user_config
        .get_mut("settings")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "사용자 설정을 찾지 못했습니다.".to_string())?;
    settings.insert(
        "dataDirectory".to_string(),
        Value::String(data_directory.to_string_lossy().into_owned()),
    );

    emit_launch_state(app, "배포 채널 선택", 0.42);
    let (channel_name, channel) =
        selected_distribution_channel(&distribution, &user_config, &app_config)?;
    if let Some(previous) = manifests.previous.as_ref() {
        let (_, previous_channel) =
            selected_distribution_channel(previous, &user_config, &app_config)?;
        if let Some(manifest) = previous_channel.get("modpackManifest") {
            seed_managed_mod_inventory(&profile_root_path(), manifest)?;
        }
    }
    let install_state = load_install_state(&data_directory)?;
    let should_reinstall_launcher_content =
        launcher_content_reinstall_required(install_state.as_ref(), &launcher_version);
    let runtime = channel
        .get("runtime")
        .ok_or_else(|| "배포 manifest에 Java runtime 정보가 없습니다.".to_string())?;
    let runtime_signature = runtime_install_signature(runtime);
    let client_signature = client_install_signature(&server_manifest, channel)?;
    let checkpoint_identity = install_checkpoint_identity(
        channel_name,
        &launcher_version,
        channel,
        &runtime_signature,
        &client_signature,
    );
    let (mut install_checkpoint, checkpoint_reset) =
        load_or_create_install_checkpoint(&checkpoint_identity)?;
    if checkpoint_reset {
        remove_path_if_exists(&profile_staged_root_path(&data_directory))?;
    }
    let verification_key = verification_cache_key(&data_directory, &checkpoint_identity, channel);
    let verification = FileVerification::for_launch(
        &verification_key,
        !checkpoint_reset
            && !should_reinstall_launcher_content
            && install_checkpoint_completed(&install_checkpoint, "complete")
            && installed_signatures_match(
                install_state.as_ref(),
                &runtime_signature,
                &client_signature,
            ),
    );

    let force_runtime_install = !install_signature_matches(
        install_state.as_ref(),
        "runtimeSignature",
        &runtime_signature,
    ) && !install_checkpoint_completed(&install_checkpoint, "runtime");
    let force_client_install =
        !install_signature_matches(install_state.as_ref(), "clientSignature", &client_signature)
            && !install_checkpoint_completed(&install_checkpoint, "client");
    let java_executable = ensure_runtime_installed(
        app,
        &data_directory,
        runtime,
        force_runtime_install,
        &verification,
    )
    .map_err(|install_error| {
        format!(
            "게임 실행용 Java 런타임을 설치하지 못했습니다.\n설치 대상: {}\n원인: {install_error}",
            display_path(&runtime_executable_path(&data_directory, runtime))
        )
    })?;
    mark_install_checkpoint(&mut install_checkpoint, "runtime")?;

    let (bundle_root, launch_plan) = ensure_client_bundle_installed(
        app,
        &data_directory,
        &server_manifest,
        channel,
        force_client_install,
        &mut install_checkpoint,
        &verification,
    )?;
    mark_install_checkpoint(&mut install_checkpoint, "client")?;

    let launch_plan_value = Some(&launch_plan);
    emit_launch_state(app, "게임 폴더 확인", 0.58);
    let game_directory = resolve_game_directory(&bundle_root, launch_plan_value);
    let quick_play_dir = game_directory.join("quickPlay");
    fs::create_dir_all(&quick_play_dir).map_err(|error| {
        io_error(
            "Minecraft quickPlay 폴더를 만들지 못했습니다",
            &quick_play_dir,
            error,
        )
    })?;
    emit_launch_state(app, "클라이언트 설정 적용", 0.60);
    apply_client_config_options(&game_directory)?;
    ensure_default_server_list(&game_directory, &server_manifest, &app_config)?;

    if should_reinstall_launcher_content {
        emit_launch_state(
            app,
            "런처 업데이트에 맞춰 모드와 셰이더 파일을 다시 확인하는 중",
            0.60,
        );
    }

    ensure_release_archives_synchronized(
        app,
        &data_directory,
        &bundle_root,
        channel,
        &mut install_checkpoint,
        &verification,
    )?;

    let (modpack_manifest, modpack_manifest_path, _modpack_changed_count) =
        ensure_modpack_synchronized(
            app,
            &data_directory,
            &bundle_root,
            &server_manifest,
            launch_plan_value,
            channel.get("modpackManifest"),
            &verification,
        )?;
    mark_install_checkpoint(&mut install_checkpoint, "modpack")?;
    seed_xaero_minimap_profile(&game_directory)?;

    emit_launch_state(app, "실행 인자값 확인", 0.62);
    let args = build_launch_arguments(
        &bundle_root,
        &server_manifest,
        &user_config,
        &app_config,
        &launch_plan,
    )?;
    emit_launch_state(app, "실행 정보 최종 저장", 0.80);
    let client_bundle = channel
        .get("clientBundle")
        .ok_or_else(|| "배포 manifest에 clientBundle 정보가 없습니다.".to_string())?;
    let aot_cache = plan_aot_cache(
        &data_directory,
        &game_directory,
        &java_executable,
        runtime,
        client_bundle,
        launch_plan_value,
        &args,
    );
    let next_install_state = json!({
        "schemaVersion": 1,
        "channel": channel_name,
        "launcherVersion": launcher_version,
        "runtimeId": runtime.get("id").cloned().unwrap_or(Value::Null),
        "runtimeVersion": runtime.get("version").cloned().unwrap_or(Value::Null),
        "runtimeSha256": runtime.get("sha256").cloned().unwrap_or(Value::Null),
        "runtimeExecutablePath": runtime.get("executablePath").cloned().unwrap_or(Value::Null),
        "runtimeSignature": runtime_signature,
        "currentVersion": channel.get("version").cloned().unwrap_or(Value::Null),
        "bundleId": client_bundle.get("bundleId").cloned().unwrap_or(Value::Null),
        "bundleSha256": client_bundle.get("sha256").cloned().unwrap_or(Value::Null),
        "clientSignature": client_signature,
        "installedAt": install_state
            .as_ref()
            .and_then(|state| state.get("installedAt"))
            .and_then(Value::as_str)
            .map(|value| Value::String(value.to_string()))
            .unwrap_or_else(|| Value::String(now_ms().to_string())),
        "verifiedAt": now_ms().to_string(),
        "launchProfilePath": launcher_storage_relative_path(&bundle_root.join("launch-profile.json"))
            .unwrap_or_default(),
        "modpackVersion": modpack_manifest
            .as_ref()
            .and_then(|manifest| manifest.get("version"))
            .cloned()
            .unwrap_or(Value::String(String::new())),
        "modpackManifestSha256": channel
            .get("modpackManifest")
            .and_then(|descriptor| descriptor.get("sha256"))
            .cloned()
            .unwrap_or(Value::String(String::new())),
        "modpackManifestPath": modpack_manifest_path
            .as_ref()
            .and_then(|path| path.strip_prefix(&data_directory).ok())
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        "modpackVerifiedAt": if modpack_manifest_path.is_some() {
            now_ms().to_string()
        } else {
            String::new()
        },
        "lastKnownGood": {
            "version": channel.get("version").cloned().unwrap_or(Value::Null),
            "bundleSha256": client_bundle.get("sha256").cloned().unwrap_or(Value::Null),
            "runtimeVersion": runtime.get("version").cloned().unwrap_or(Value::Null),
            "runtimeSha256": runtime.get("sha256").cloned().unwrap_or(Value::Null),
            "modpackVersion": modpack_manifest
                .as_ref()
                .and_then(|manifest| manifest.get("version"))
                .cloned()
                .unwrap_or(Value::String(String::new())),
            "modpackManifestSha256": channel
                .get("modpackManifest")
                .and_then(|descriptor| descriptor.get("sha256"))
                .cloned()
                .unwrap_or(Value::String(String::new()))
        }
    });
    if !install_state_has_same_content(install_state.as_ref(), &next_install_state) {
        save_install_state(&data_directory, &next_install_state)?;
    }
    mark_install_checkpoint(&mut install_checkpoint, "complete")?;
    verification.publish(verification_key);

    emit_launch_state(app, "자바 실행 명령 구성", 0.86);
    let secrets = ["accessToken", "refreshToken"]
        .iter()
        .filter_map(|key| user_config.get("authSession")?.get(key)?.as_str())
        .filter(|secret| !secret.is_empty())
        .map(str::to_string)
        .collect();
    emit_launch_state(app, "자바 프로세스 실행", 0.92);
    start_minecraft_process(
        app,
        MinecraftCommand {
            java_executable,
            args,
            game_directory,
            secrets,
        },
        aot_cache,
        profile_lock,
        launch_started_at,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_server_list_is_kept_and_changed_bytes_are_applied() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("servers.dat");
        let manifest = json!({ "name": "Egoverse" });
        let mut app = json!({ "autoConnectServer": "one.example.com" });
        ensure_default_server_list(root.path(), &manifest, &app).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))
            .unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();

        ensure_default_server_list(root.path(), &manifest, &app).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);

        app["autoConnectServer"] = json!("two.example.com");
        ensure_default_server_list(root.path(), &manifest, &app).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            build_single_server_list_nbt("Egoverse", "two.example.com").unwrap()
        );
    }

    #[test]
    fn only_verification_timestamps_are_ignored_for_install_state_writes() {
        let previous = json!({
            "bundleId": "bundle",
            "verifiedAt": "1",
            "modpackVerifiedAt": "2"
        });
        let mut next = json!({
            "bundleId": "bundle",
            "verifiedAt": "3",
            "modpackVerifiedAt": "4"
        });
        assert!(install_state_has_same_content(Some(&previous), &next));
        next["bundleId"] = json!("updated");
        assert!(!install_state_has_same_content(Some(&previous), &next));
        assert!(!install_state_has_same_content(None, &next));
    }
}
