use crate::{
    command_error, disabled_mod_path, ensure_parent_dir, ensure_safe_profile_path, io_error,
    local_webview_data_directory, managed_file_allowed_root, open_game_profile_lock,
    profile_root_path, read_fabric_metadata, storage_root_path, CommandError,
};
use percent_encoding::percent_decode_str;
use serde_json::{json, Value};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tempfile::NamedTempFile;
use url::Url;

const WINDOW_LABEL: &str = "modrinth-browser";
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
static ACTIVE_DOWNLOADS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const WINDOW_TITLE: &str = "모드린스";
const DOWNLOAD_HELP: &str = "개별 모드, 셰이더 또는 리소스팩 파일을 다운로드해 주세요.";

fn is_https_host(url: &Url, host: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn is_modrinth_site(url: &Url) -> bool {
    is_https_host(url, "modrinth.com")
}

fn cdn_file_segment(url: &Url) -> Option<&str> {
    if !is_https_host(url, "cdn.modrinth.com") {
        return None;
    }
    let mut segments = url.path_segments()?;
    match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some("data"), Some(project), Some("versions"), Some(version), Some(name), None)
            if !project.is_empty() && !version.is_empty() =>
        {
            Some(name)
        }
        _ => None,
    }
}

fn download_file_name(url: &Url) -> Option<String> {
    let name = percent_decode_str(cdn_file_segment(url)?)
        .decode_utf8()
        .ok()?;
    let stem = name.split('.').next()?.trim_end().to_ascii_uppercase();
    let numbered_device = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || numbered_device
        || name.starts_with('.')
        || name.encode_utf16().count() > 255
        || name.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                || "/\\:<>\"|?*".contains(c)
        })
    {
        return None;
    }
    let (stem, extension) = name.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    matches!(extension.as_str(), "jar" | "zip").then(|| format!("{stem}.{extension}"))
}

fn classify_download(file: &File, file_name: &str) -> Result<&'static str, String> {
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|_| "다운로드한 파일을 압축 파일로 열 수 없습니다.".to_string())?;
    if archive.len() > 65_536 || archive.file_names().any(|name| name.is_err()) {
        return Err("압축 파일의 항목 수 또는 이름이 올바르지 않습니다.".to_string());
    }
    if file_name.ends_with(".jar") {
        return read_fabric_metadata(&mut archive)
            .filter(|metadata| {
                metadata
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
            })
            .map(|_| "mod")
            .ok_or_else(|| "Fabric 모드 정보를 찾지 못했습니다.".to_string());
    }
    if archive
        .file_names()
        .flatten()
        .any(|name| name.starts_with("shaders/") && !name.ends_with('/'))
    {
        return Ok("shaderpack");
    }
    let pack: Option<Value> = archive
        .by_name("pack.mcmeta")
        .ok()
        .filter(|entry| !entry.is_dir() && entry.size() <= 1024 * 1024)
        .and_then(|entry| {
            serde_json::from_reader(io::BufReader::new(entry.take(1024 * 1024))).ok()
        });
    if let Some(pack) = pack.filter(|value| value.get("pack").is_some_and(Value::is_object)) {
        let overlays = pack.pointer("/overlays/entries").and_then(Value::as_array);
        let assets = archive
            .file_names()
            .flatten()
            .filter(|name| !name.ends_with('/'))
            .any(|name| {
                name.starts_with("assets/")
                    || overlays.into_iter().flatten().any(|overlay| {
                        overlay
                            .get("directory")
                            .and_then(Value::as_str)
                            .is_some_and(|directory| {
                                name.strip_prefix(directory)
                                    .is_some_and(|path| path.starts_with("/assets/"))
                            })
                    })
            });
        if assets {
            return Ok("resourcepack");
        }
    } else if archive.file_names().flatten().any(|name| {
        name.rsplit_once('/').is_some_and(|(directories, file)| {
            !file.is_empty()
                && directories
                    .split('/')
                    .any(|directory| directory == "shaders")
        })
    }) {
        return Ok("shaderpack");
    }
    Err("다운로드한 ZIP에서 셰이더 또는 리소스팩 정보를 찾지 못했습니다.".to_string())
}

fn install_download(
    pending: NamedTempFile,
    root: &Path,
    kind: &str,
    file_name: &str,
) -> Result<bool, String> {
    let target = managed_file_allowed_root(root, kind).join(file_name);
    ensure_safe_profile_path(root, &target)?;
    if kind == "mod" {
        let disabled = disabled_mod_path(&target);
        ensure_safe_profile_path(root, &disabled)?;
        if disabled.exists() {
            return Ok(false);
        }
    }
    ensure_parent_dir(&target)?;
    match pending.into_temp_path().persist_noclobber(&target) {
        Ok(()) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(io_error(
            "게임 폴더에 저장하지 못했습니다",
            &target,
            error.error,
        )),
    }
}

fn report_download(app: &AppHandle, status: &str, message: &str, folder: Option<&str>) {
    if let Some(browser) = app.get_webview_window(WINDOW_LABEL) {
        let _ = browser.set_title(&format!("{WINDOW_TITLE} · {message}"));
    }
    let _ = app.emit_to(
        "main",
        "mods:download-status",
        json!({ "status": status, "message": message, "folder": folder }),
    );
}

fn copy_download(
    body: impl Read,
    output: &mut impl io::Write,
    declared: Option<u64>,
    limit: u64,
) -> Result<(), String> {
    let too_large = "파일 크기가 다운로드 한도(128MB)를 초과합니다.";
    if declared.is_some_and(|n| n > limit) {
        return Err(too_large.into());
    }
    let size = io::copy(&mut body.take(limit + 1), output)
        .map_err(|_| "모드린스에서 파일을 내려받지 못했습니다.".to_string())?;
    if size > limit {
        return Err(too_large.into());
    }
    if size == 0 || declared.is_some_and(|n| n != size) {
        return Err("다운로드한 파일의 크기가 올바르지 않습니다.".into());
    }
    Ok(())
}

fn download_to_profile(app: &AppHandle, url: Url, file_name: &str) -> Result<(), String> {
    let storage = storage_root_path();
    let staging = storage.join("modrinth-downloads");
    ensure_safe_profile_path(&storage, &staging)?;
    fs::create_dir_all(&staging)
        .map_err(|error| io_error("임시 다운로드 폴더를 만들지 못했습니다", &staging, error))?;
    let mut pending = NamedTempFile::new_in(&staging)
        .map_err(|error| io_error("임시 다운로드 파일을 만들지 못했습니다", &staging, error))?;
    let network_error = |_| "모드린스에서 파일을 내려받지 못했습니다.".to_string();
    let response = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(network_error)?
        .get(url)
        .send()
        .map_err(network_error)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "모드린스 다운로드 응답이 올바르지 않습니다 ({})",
            response.status()
        ));
    }
    let declared = response.content_length();
    copy_download(
        response,
        pending.as_file_mut(),
        declared,
        MAX_DOWNLOAD_BYTES,
    )?;
    let kind = classify_download(pending.as_file(), file_name)?;

    let lock_path = storage.join("profile.lock");
    ensure_safe_profile_path(&storage, &lock_path)?;
    let profile_lock = open_game_profile_lock(&lock_path)?;
    match profile_lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            report_download(
                app,
                "waiting",
                &format!("게임이나 프로필 작업이 끝나면 {file_name} 파일을 추가합니다."),
                None,
            );
            profile_lock.lock().map_err(|error| error.to_string())?;
        }
        Err(TryLockError::Error(error)) => return Err(error.to_string()),
    }
    let profile = profile_root_path();
    let directory = managed_file_allowed_root(&profile, kind);
    let folder = directory.file_name().unwrap_or_default().to_string_lossy();
    let installed = install_download(pending, &profile, kind, file_name)?;
    drop(profile_lock);
    if installed {
        report_download(
            app,
            "installed",
            &format!("{file_name} 파일을 {folder} 폴더에 추가했습니다."),
            Some(&folder),
        );
    } else {
        report_download(
            app,
            "existing",
            &format!("{folder} 폴더에 {file_name} 파일이 이미 있습니다."),
            Some(&folder),
        );
    }
    Ok(())
}

fn handle_download(app: &AppHandle, url: Url) {
    let Some(file_name) = download_file_name(&url) else {
        report_download(app, "error", DOWNLOAD_HELP, None);
        return;
    };
    let Some(permit) = crate::WorkPermit::acquire(&ACTIVE_DOWNLOADS, 2) else {
        report_download(
            app,
            "error",
            "두 파일을 처리하고 있습니다. 완료 후 다시 시도해 주세요.",
            None,
        );
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        // All WebView download routes, including popups, go through this prompt.
        let Some(browser) = app.get_webview_window(WINDOW_LABEL) else {
            return;
        };
        let warning = if file_name.ends_with(".jar") {
            "모드는 게임 실행 시 내 계정 권한으로 코드를 실행합니다. 출처를 신뢰할 때만 설치하세요."
        } else {
            "이 파일을 게임 폴더에 추가하시겠습니까?"
        };
        let approved = rfd::MessageDialog::new()
            .set_parent(&browser)
            .set_title("모드린스 파일 설치 확인")
            .set_description(format!("{file_name}\n출처: cdn.modrinth.com\n\n{warning}"))
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if approved != rfd::MessageDialogResult::Yes {
            report_download(&app, "cancelled", "설치를 취소했습니다.", None);
            return;
        }
        report_download(
            &app,
            "downloading",
            &format!("{file_name} 다운로드 중"),
            None,
        );
        if let Err(error) = download_to_profile(&app, url, &file_name) {
            report_download(
                &app,
                "error",
                &format!("{file_name} 파일 추가 실패. {error}"),
                None,
            );
        }
    });
}

#[tauri::command]
pub(crate) async fn open_modrinth(window: WebviewWindow, url: String) -> Result<(), CommandError> {
    let url = Url::parse(&url).map_err(command_error)?;
    if window.label() != "main" || !is_modrinth_site(&url) || url.path() != "/discover/mods" {
        return Err(command_error("런처에서 모드린스 검색을 열어 주세요."));
    }
    let app = window.app_handle();
    if let Some(browser) = app.get_webview_window(WINDOW_LABEL) {
        browser.navigate(url).map_err(command_error)?;
        browser.unminimize().map_err(command_error)?;
        return browser.set_focus().map_err(command_error);
    }
    let navigation_app = app.clone();
    let popup_app = app.clone();
    WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::External(url))
        .title(WINDOW_TITLE)
        .inner_size(1160.0, 820.0)
        .min_inner_size(550.0, 480.0)
        .center()
        .parent(&window)
        .map_err(command_error)?
        .data_directory(
            local_webview_data_directory()
                .map_err(command_error)?
                .join("modrinth"),
        )
        .incognito(true)
        .devtools(false)
        .on_navigation(move |target| {
            if cdn_file_segment(target).is_some() {
                handle_download(&navigation_app, target.clone());
            }
            is_modrinth_site(target)
        })
        .on_new_window(move |target, _| {
            if cdn_file_segment(&target).is_some() {
                handle_download(&popup_app, target);
            } else if is_modrinth_site(&target) {
                let app = popup_app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(browser) = app.get_webview_window(WINDOW_LABEL) {
                        let _ = browser.navigate(target);
                    }
                });
            }
            NewWindowResponse::Deny
        })
        .on_download(|webview, event| {
            if let DownloadEvent::Requested { url, .. } = event {
                handle_download(webview.app_handle(), url);
                return false;
            }
            true
        })
        .build()
        .map_err(command_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_limit_is_checked_even_without_a_length_header() {
        let mut output = Vec::new();
        assert!(copy_download(&b"12345"[..], &mut output, Some(5), 4).is_err());
        assert!(output.is_empty());
        assert!(copy_download(&b"123456"[..], &mut output, None, 4).is_err());
        assert_eq!(output.len(), 5);
        assert!(copy_download(&b"123"[..], &mut Vec::new(), Some(4), 4).is_err());
        assert!(copy_download(&b"1234"[..], &mut Vec::new(), None, 4).is_ok());
    }
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zipped_download(directory: &Path, entries: &[(&str, &str)]) -> NamedTempFile {
        let mut download = NamedTempFile::new_in(directory).unwrap();
        let mut zip = zip::ZipWriter::new(download.as_file_mut());
        for &(name, contents) in entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(contents.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        download
    }

    #[test]
    fn official_file_urls_keep_the_original_name_and_reject_unsafe_paths() {
        let url = Url::parse(
            "https://cdn.modrinth.com/data/project/versions/version/Fabric%20Mod%2B26.3.jar?loader=fabric",
        )
        .unwrap();
        assert_eq!(
            download_file_name(&url).as_deref(),
            Some("Fabric Mod+26.3.jar")
        );
        for url in [
            "http://cdn.modrinth.com/data/p/versions/v/mod.jar",
            "https://cdn.modrinth.com.example.test/data/p/versions/v/mod.jar",
            "https://cdn.modrinth.com:444/data/p/versions/v/mod.jar",
            "https://cdn.modrinth.com/data/p/versions/v/sub/mod.jar",
            "https://cdn.modrinth.com/data/p/versions/v/..%2Fmod.jar",
            "https://cdn.modrinth.com/data/p/versions/v/mod.jar%3Asecondary.zip",
            "https://cdn.modrinth.com/data/p/versions/v/COM1.jar",
            "https://cdn.modrinth.com/data/p/versions/v/pack.mrpack",
        ] {
            assert!(
                download_file_name(&Url::parse(url).unwrap()).is_none(),
                "{url}"
            );
        }
    }

    #[test]
    fn completed_downloads_go_to_the_matching_game_folder() {
        let staging = tempfile::tempdir().unwrap();
        let root = staging.path().join("profile");
        for (name, entries, folder) in [
            (
                "mod.jar",
                [("fabric.mod.json", r#"{"id":"fixture"}"#)].as_slice(),
                "mods",
            ),
            (
                "shader.zip",
                [("shaders/composite.fsh", "shader fixture")].as_slice(),
                "shaderpacks",
            ),
            (
                "nested-shader.zip",
                [("example/shaders/world0/composite.fsh", "shader fixture")].as_slice(),
                "shaderpacks",
            ),
            (
                "pack.zip",
                [
                    ("pack.mcmeta", r#"{"pack":{}}"#),
                    (
                        "assets/minecraft/shaders/core/example.fsh",
                        "resource fixture",
                    ),
                ]
                .as_slice(),
                "resourcepacks",
            ),
            (
                "overlay.zip",
                [
                    (
                        "pack.mcmeta",
                        r#"{"pack":{},"overlays":{"entries":[{"directory":"overlay"}]}}"#,
                    ),
                    ("overlay/assets/minecraft/font/default.json", "{}"),
                ]
                .as_slice(),
                "resourcepacks",
            ),
        ] {
            let file = zipped_download(staging.path(), entries);
            let kind = classify_download(file.as_file(), name).unwrap();
            assert!(install_download(file, &root, kind, name).unwrap());
            assert!(root.join(folder).join(name).is_file());
        }
    }

    #[test]
    fn unrelated_archives_and_existing_mod_files_are_left_out_of_installation() {
        let staging = tempfile::tempdir().unwrap();
        for (name, entries) in [
            ("forge.jar", [("META-INF/mods.toml", "")].as_slice()),
            (
                "bundle.zip",
                [("example.jar", ""), ("example.zip", "")].as_slice(),
            ),
            (
                "data.zip",
                [
                    ("pack.mcmeta", r#"{"pack":{}}"#),
                    ("data/fixture/tags/test.json", "{}"),
                ]
                .as_slice(),
            ),
        ] {
            let download = zipped_download(staging.path(), entries);
            assert!(classify_download(download.as_file(), name).is_err());
        }

        let root = staging.path().join("profile");
        fs::create_dir_all(root.join("mods")).unwrap();
        let active = root.join("mods/active.jar");
        let disabled = root.join("mods/disabled.jar.disabled");
        fs::write(&active, "existing active").unwrap();
        fs::write(&disabled, "existing disabled").unwrap();
        for name in ["active.jar", "disabled.jar"] {
            let file = zipped_download(
                staging.path(),
                &[("fabric.mod.json", r#"{"id":"fixture"}"#)],
            );
            assert!(!install_download(file, &root, "mod", name).unwrap());
        }
        assert_eq!(fs::read(&active).unwrap(), b"existing active");
        assert_eq!(fs::read(&disabled).unwrap(), b"existing disabled");
        assert!(!root.join("mods/disabled.jar").exists());
    }
}
