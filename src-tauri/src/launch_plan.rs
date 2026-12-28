use crate::*;

pub(crate) fn minimize_launcher_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.minimize();
    }
}

pub(crate) fn focus_launcher_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        window_power::sync(app);
        let _ = window.set_focus();
    }

    emit_window_state(app);
}

pub(crate) fn selected_distribution_channel<'a>(
    distribution: &'a Value,
    user_config: &Value,
    app_config: &Value,
) -> Result<(&'a str, &'a Value), String> {
    let allow_prerelease = user_config
        .pointer("/settings/allowPrerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || app_config
            .get("allowPrerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let channel_name = if allow_prerelease {
        "prerelease"
    } else {
        "stable"
    };

    let (selected_name, channel) = distribution
        .pointer(&format!("/channels/{channel_name}"))
        .filter(|channel| !channel.is_null())
        .map(|channel| (channel_name, channel))
        .or_else(|| {
            distribution
                .pointer("/channels/stable")
                .filter(|channel| !channel.is_null())
                .map(|channel| ("stable", channel))
        })
        .ok_or_else(|| "배포 채널 정보를 찾지 못했습니다.".to_string())?;

    Ok((selected_name, channel))
}

pub(crate) fn manifest_working_directory(server_manifest: &Value) -> String {
    server_manifest
        .pointer("/launch/workingDirectory")
        .and_then(Value::as_str)
        .unwrap_or("instances/default")
        .to_string()
}
pub(crate) fn configured_auto_connect_server(
    app_config: &Value,
    server_manifest: &Value,
) -> Result<String, String> {
    app_config
        .get("autoConnectServer")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|address| !address.is_empty())
        .or_else(|| {
            server_manifest
                .get("address")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|address| !address.is_empty())
        })
        .map(str::to_string)
        .ok_or_else(|| "자동 접속 서버 주소가 설정되지 않았습니다.".to_string())
}

pub(crate) fn build_replacement_map(
    bundle_root: &Path,
    server_manifest: &Value,
    app_config: &Value,
    user_config: &Value,
    launch_plan: Option<&Value>,
) -> Result<Map<String, Value>, String> {
    let session = user_config
        .get("authSession")
        .and_then(Value::as_object)
        .ok_or_else(|| "저장된 Minecraft 세션을 찾지 못했습니다.".to_string())?;
    let mut variables = Map::new();
    let game_directory = launch_plan
        .and_then(|plan| plan.get("gameDirectory"))
        .and_then(Value::as_str)
        .map(|path| bundle_root.join(path))
        .unwrap_or_else(|| bundle_root.to_path_buf());
    let assets_directory = launch_plan
        .and_then(|plan| plan.get("assetsDirectory"))
        .and_then(Value::as_str)
        .map(|path| bundle_root.join(path))
        .unwrap_or_else(|| game_directory.join("assets"));
    let natives_directory = launch_plan
        .and_then(|plan| plan.get("nativesDirectory"))
        .or_else(|| launch_plan.and_then(|plan| plan.get("nativeDirectory")))
        .and_then(Value::as_str)
        .map(|path| bundle_root.join(path))
        .unwrap_or_else(|| game_directory.join("natives"));
    let logging_config_file = launch_plan
        .and_then(|plan| plan.get("loggingConfigFile"))
        .and_then(Value::as_str)
        .map(|path| bundle_root.join(path).to_string_lossy().into_owned())
        .unwrap_or_default();
    variables.insert(
        "auth_player_name".to_string(),
        session.get("playerName").cloned().unwrap_or(Value::Null),
    );
    variables.insert(
        "auth_uuid".to_string(),
        session.get("profileId").cloned().unwrap_or(Value::Null),
    );
    variables.insert(
        "version_name".to_string(),
        server_manifest
            .get("minecraftVersion")
            .cloned()
            .unwrap_or(Value::String("egoverse".to_string())),
    );
    variables.insert(
        "game_directory".to_string(),
        Value::String(game_directory.to_string_lossy().into_owned()),
    );
    variables.insert(
        "assets_root".to_string(),
        Value::String(assets_directory.to_string_lossy().into_owned()),
    );
    variables.insert(
        "assets_directory".to_string(),
        Value::String(assets_directory.to_string_lossy().into_owned()),
    );
    variables.insert(
        "assets_index_name".to_string(),
        server_manifest
            .get("minecraftVersion")
            .cloned()
            .unwrap_or(Value::String(String::new())),
    );
    variables.insert("user_type".to_string(), Value::String("msa".to_string()));
    variables.insert(
        "version_type".to_string(),
        Value::String("release".to_string()),
    );
    variables.insert(
        "launcher_name".to_string(),
        Value::String("egoverse-launcher".to_string()),
    );
    variables.insert(
        "launcher_version".to_string(),
        Value::String(current_launcher_version()),
    );
    variables.insert(
        "natives_directory".to_string(),
        Value::String(natives_directory.to_string_lossy().into_owned()),
    );
    variables.insert(
        "logging_config_file".to_string(),
        Value::String(logging_config_file),
    );
    variables.insert(
        "quick_play_path".to_string(),
        Value::String(
            game_directory
                .join("quickPlay")
                .join("launcher-quick-play.json")
                .to_string_lossy()
                .into_owned(),
        ),
    );
    variables.insert(
        "server_address".to_string(),
        Value::String(configured_auto_connect_server(app_config, server_manifest)?),
    );
    variables.insert(
        "classpath_separator".to_string(),
        Value::String(if cfg!(windows) { ";" } else { ":" }.to_string()),
    );
    Ok(variables)
}

pub(crate) fn expand_argument(value: &str, variables: &Map<String, Value>) -> String {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, token)) = rest.split_once("${") {
        let Some((key, after)) = token.split_once('}') else {
            break;
        };
        result.push_str(before);
        match variables.get(key) {
            Some(Value::String(text)) => result.push_str(text),
            Some(other) => result.push_str(&other.to_string()),
            None => result.push_str(&format!("${{{key}}}")),
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

pub(crate) fn expand_arguments(values: Vec<String>, variables: &Map<String, Value>) -> Vec<String> {
    values
        .iter()
        .map(|value| expand_argument(value, variables))
        .filter(|value| !value.trim().is_empty())
        .collect()
}

fn classpath_from_plan(plan: &Value, bundle_root: &Path) -> Result<String, String> {
    let entries = value_string_vec(plan.get("classpath"));
    if entries.is_empty() {
        return Err("검증된 클래스 경로가 비어 있습니다.".into());
    }
    let mut paths = Vec::with_capacity(entries.len());
    for entry in entries {
        let relative = validated_artifact_relative_path(&entry)?;
        paths.push(bundle_root.join(relative).to_string_lossy().into_owned());
    }
    Ok(paths.join(if cfg!(windows) { ";" } else { ":" }))
}

pub(crate) fn session_required_string(user_config: &Value, field: &str) -> Result<String, String> {
    user_config
        .get("authSession")
        .and_then(Value::as_object)
        .and_then(|session| session.get(field))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("저장된 Minecraft 세션에 {field} 값이 없습니다."))
}

pub(crate) fn is_managed_auth_arg(arg: &str) -> bool {
    arg == "--accessToken" || arg.starts_with("--accessToken=")
}

fn sanitize_game_args(args: Vec<String>) -> Vec<String> {
    let mut sanitized = Vec::with_capacity(args.len());
    let mut args = args.into_iter().peekable();

    while let Some(current) = args.next() {
        if is_managed_auth_arg(&current) {
            if current == "--accessToken" {
                args.next();
            }
            continue;
        }
        // Cached Mojang profiles can contain unresolved custom-resolution pairs.
        // The launcher appends the player's selected dimensions once, below.
        if matches!(
            (current.as_str(), args.peek().map(String::as_str)),
            ("--width", Some("${resolution_width}")) | ("--height", Some("${resolution_height}"))
        ) {
            args.next();
            continue;
        }
        sanitized.push(current);
    }

    sanitized
}

pub(crate) fn append_managed_auth_args(
    args: &mut Vec<String>,
    user_config: &Value,
) -> Result<(), String> {
    let access_token = session_required_string(user_config, "accessToken")?;

    args.push("--accessToken".to_string());
    args.push(access_token);
    Ok(())
}

pub(crate) fn selected_game_resolution(settings: &Map<String, Value>) -> Option<(&str, &str)> {
    let resolution = settings.get("gameResolution")?.as_str()?.trim();

    if !GAME_RESOLUTION_OPTIONS.contains(&resolution) {
        return None;
    }

    resolution.split_once('x')
}

pub(crate) fn append_game_resolution_args(args: &mut Vec<String>, settings: &Map<String, Value>) {
    if let Some((width, height)) = selected_game_resolution(settings) {
        args.push("--width".to_string());
        args.push(width.to_string());
        args.push("--height".to_string());
        args.push(height.to_string());
    }
}

pub(crate) struct LaunchArguments {
    pub(crate) values: Vec<String>,
    java_entry_end: usize,
}

impl LaunchArguments {
    pub(crate) fn java_entry(&self) -> &[String] {
        &self.values[..self.java_entry_end]
    }
}

pub(crate) fn build_launch_arguments(
    bundle_root: &Path,
    server_manifest: &Value,
    user_config: &Value,
    app_config: &Value,
    plan: &Value,
) -> Result<LaunchArguments, String> {
    let settings = user_config
        .get("settings")
        .and_then(Value::as_object)
        .ok_or_else(|| "사용자 설정을 찾지 못했습니다.".to_string())?;
    let launch_config = server_manifest
        .get("launch")
        .and_then(Value::as_object)
        .ok_or_else(|| "서버 manifest에 launch 설정이 없습니다.".to_string())?;
    let variables = build_replacement_map(
        bundle_root,
        server_manifest,
        app_config,
        user_config,
        Some(plan),
    )?;
    let max_ram_mb = settings
        .get("maxRamMb")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| {
            server_manifest
                .pointer("/java/recommendedRamMb")
                .and_then(Value::as_u64)
                .unwrap_or(6144)
        });
    let mut args = Vec::new();

    if bundle_root.to_string_lossy().contains(';') {
        return Err("게임 경로에 클래스 경로 구분자를 사용할 수 없습니다.".into());
    }
    args.push(format!("-Xmx{max_ram_mb}M"));
    args.extend(
        expand_arguments(value_string_vec(launch_config.get("jvmArgs")), &variables)
            .into_iter()
            .filter(|arg| !arg.starts_with("-Xmx")),
    );

    args.extend(
        expand_arguments(value_string_vec(plan.get("jvmArgs")), &variables)
            .into_iter()
            .filter(|arg| !arg.starts_with("-Xmx")),
    );
    args.extend(validated_user_args(
        "extraJvmArgs",
        settings.get("extraJvmArgs"),
    )?);
    args.push("-cp".to_string());
    args.push(classpath_from_plan(plan, bundle_root)?);
    let main_class = value_string(plan.get("mainClass"))
        .filter(|name| !name.is_empty() && !name.starts_with(['-', '@']))
        .ok_or("실행할 메인 클래스가 없습니다.")?;
    args.push(main_class);

    let java_entry_end = args.len();
    args.extend(sanitize_game_args(expand_arguments(
        value_string_vec(plan.get("gameArgs")),
        &variables,
    )));
    args.extend(sanitize_game_args(expand_arguments(
        value_string_vec(launch_config.get("gameArgs")),
        &variables,
    )));

    append_managed_auth_args(&mut args, user_config)?;

    if !args.iter().any(|arg| arg == "--quickPlayMultiplayer") {
        args.extend(expand_arguments(
            vec![
                "--quickPlayPath".to_string(),
                "${quick_play_path}".to_string(),
                "--quickPlayMultiplayer".to_string(),
                "${server_address}".to_string(),
            ],
            &variables,
        ));
    }

    args.extend(validated_user_args(
        "extraGameArgs",
        settings.get("extraGameArgs"),
    )?);
    append_game_resolution_args(&mut args, settings);

    Ok(LaunchArguments {
        values: args,
        java_entry_end,
    })
}

#[cfg(test)]
mod auto_connect_server_tests {
    use super::*;

    #[test]
    fn replacement_values_are_never_expanded_again() {
        let vars = json!({"path":"${token}", "token":"private"});
        assert_eq!(
            expand_argument("${path}/${unknown}/${path}", vars.as_object().unwrap()),
            "${token}/${unknown}/${token}"
        );
    }

    #[test]
    fn app_config_server_takes_precedence() {
        let app_config = json!({ "autoConnectServer": "play.example.com:25570" });
        let server_manifest = json!({ "address": "fallback.example.com" });

        assert_eq!(
            configured_auto_connect_server(&app_config, &server_manifest).unwrap(),
            "play.example.com:25570"
        );
    }

    #[test]
    fn server_manifest_is_used_as_a_backward_compatible_fallback() {
        let app_config = json!({});
        let server_manifest = json!({ "address": "fallback.example.com" });

        assert_eq!(
            configured_auto_connect_server(&app_config, &server_manifest).unwrap(),
            "fallback.example.com"
        );
    }

    #[test]
    fn missing_server_address_is_rejected() {
        assert!(configured_auto_connect_server(&json!({}), &json!({})).is_err());
    }
    #[test]
    fn launch_arguments_include_the_default_quick_play_server() {
        let server_manifest = read_embedded_json_file("config/server.manifest.json").unwrap();
        let app_config = read_embedded_json_file("config/app.config.json").unwrap();
        let user_config = json!({
            "authSession": {
                "playerName": "Player",
                "profileId": "00000000000000000000000000000000",
                "accessToken": "test-token"
            },
            "settings": {
                "maxRamMb": 8192,
                "gameResolution": "default",
                "extraJvmArgs": [],
                "extraGameArgs": []
            }
        });
        let launch_plan = json!({
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "classpath": ["versions/client.jar"],
            "gameArgs": [
                "--width", "${resolution_width}", "--height", "${resolution_height}",
                "--accessToken", "old-token", "--accessToken=stale"
            ]
        });

        let args = build_launch_arguments(
            Path::new("C:/game"),
            &server_manifest,
            &user_config,
            &app_config,
            &launch_plan,
        )
        .unwrap();

        assert!(args
            .values
            .windows(2)
            .any(|pair| pair == ["--quickPlayMultiplayer", "gomsv.kr"]));
        assert_eq!(
            configured_auto_connect_server(&json!({}), &server_manifest).unwrap(),
            "gomsv.kr"
        );
        assert!(!args.java_entry().iter().any(|arg| arg == "test-token"));
        let mut edited = user_config.clone();
        edited["settings"]["extraJvmArgs"] = json!(["-jar", "other.jar"]);
        assert!(build_launch_arguments(
            Path::new("C:/game"),
            &server_manifest,
            &edited,
            &app_config,
            &launch_plan
        )
        .is_err());
        let mut edited_plan = launch_plan.clone();
        edited_plan["mainClass"] = Value::Null;
        edited_plan["jar"] = json!("other.jar");
        assert!(build_launch_arguments(
            Path::new("C:/game"),
            &server_manifest,
            &user_config,
            &app_config,
            &edited_plan
        )
        .is_err());
        assert!(!args.values.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--width" | "--height" | "old-token" | "--accessToken=stale"
            ) || arg.starts_with("${resolution_")
        }));
        assert_eq!(
            args.values
                .iter()
                .filter(|arg| *arg == "--accessToken")
                .count(),
            1
        );
    }
}
