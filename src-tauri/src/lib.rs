use base64::Engine;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use url::Url;

mod types;
use types::*;
mod protected_storage;
use protected_storage::*;
mod storage;
use storage::*;
mod distribution;
use distribution::*;
mod bootstrap;
use bootstrap::*;
mod auth;
use auth::*;
mod launch_utils;
use launch_utils::*;
mod download_policy;
use download_policy::*;
mod install_paths;
use install_paths::*;
mod install_state;
use install_state::*;
mod verification_cache;
use verification_cache::*;
mod installation;
use installation::*;
mod modpack;
use modpack::*;
mod mods;
use mods::*;
mod launch_plan;
mod modrinth;
use launch_plan::*;
mod aot_cache;
use aot_cache::*;
mod minecraft_process;
use minecraft_process::*;
mod launch_guard;
use launch_guard::*;
mod minecraft;
use minecraft::*;
mod commands;
use commands::*;
mod notice_media;
mod startup_context;
mod webview_recovery;
mod window_power;
use startup_context::*;

fn app_page_navigation(
    page: &'static str,
    dev_url: Option<&Url>,
) -> impl Fn(&Url) -> bool + 'static {
    // Tauri serves frontendDist on a per-run loopback port during development.
    let dev_origin = dev_url
        .filter(|base| {
            tauri::is_dev()
                && matches!(base.scheme(), "http" | "https")
                && matches!(base.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        })
        .map(Url::origin);

    move |target| {
        if target.path() != page || !target.username().is_empty() || target.password().is_some() {
            return false;
        }
        let bundled = matches!(
            (target.scheme(), target.host_str()),
            ("http" | "https", Some("tauri.localhost")) | ("tauri", Some("localhost"))
        ) && target.port().is_none();
        bundled
            || dev_origin
                .as_ref()
                .is_some_and(|origin| *origin == target.origin())
    }
}

#[test]
fn main_navigation_accepts_only_the_configured_dev_server_and_page() {
    let base = Url::parse("http://127.0.0.1:1430").unwrap();
    let allow = app_page_navigation("/landing.html", Some(&base));
    assert_eq!(allow(&base.join("landing.html").unwrap()), tauri::is_dev());
    for url in [
        "http://127.0.0.1:1431/landing.html",
        "https://127.0.0.1:1430/landing.html",
        "http://localhost:1430/landing.html",
        "http://127.0.0.1:1430/notice-media.html",
        "http://user@127.0.0.1:1430/landing.html",
    ] {
        assert!(!allow(&Url::parse(url).unwrap()), "{url}");
    }

    let remote = Url::parse("https://example.org/").unwrap();
    let allow = app_page_navigation("/landing.html", Some(&remote));
    assert!(!allow(&remote.join("landing.html").unwrap()));
}

#[test]
fn bundled_navigation_keeps_launcher_pages_separate() {
    let main = app_page_navigation("/landing.html", None);
    let media = app_page_navigation("/notice-media.html", None);
    for base in [
        "http://tauri.localhost",
        "https://tauri.localhost",
        "tauri://localhost",
    ] {
        let base = Url::parse(base).unwrap();
        let landing = base.join("landing.html").unwrap();
        let notice = base.join("notice-media.html").unwrap();
        assert!(main(&landing) && !media(&landing));
        assert!(media(&notice) && !main(&notice));
    }
    assert!(!main(
        &Url::parse("http://127.0.0.1:1430/landing.html").unwrap()
    ));
    assert!(!main(
        &Url::parse("http://tauri.localhost:1430/landing.html").unwrap()
    ));
}

fn command_allowed(label: &str, command: &str) -> bool {
    match command {
        "prepare_notice_video" => label.starts_with("notice-video-"),
        _ => label == "main",
    }
}

#[test]
fn only_main_can_run_launcher_commands() {
    for command in ["save_settings", "launch_minecraft", "future_command"] {
        assert!(command_allowed("main", command));
        assert!(!command_allowed("notice-video-1", command));
        assert!(!command_allowed("modrinth", command));
    }
    assert!(command_allowed("notice-video-1", "prepare_notice_video"));
    assert!(!command_allowed("modrinth", "prepare_notice_video"));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let commands = launcher_commands();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            focus_launcher_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if window.label() == "main"
                && (LAUNCH_PENDING.load(Ordering::SeqCst)
                    || GAME_PROCESS_ID.load(Ordering::SeqCst) != 0)
            {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if window.hide().is_ok() {
                        window_power::sync(window.app_handle());
                    }
                }
            }
        })
        .setup(|app| {
            let window_config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == "main")
                .cloned()
                .ok_or_else(|| io::Error::other("main window configuration is missing"))?;
            let data_directory = local_webview_data_directory().map_err(io::Error::other)?;
            remove_oauth_webview_data_in_background(leftover_oauth_webview_data_directories());

            let main_window = WebviewWindowBuilder::from_config(app.handle(), &window_config)?
                .data_directory(data_directory)
                .on_navigation(app_page_navigation(
                    "/landing.html",
                    app.config().build.dev_url.as_ref(),
                ))
                .initialization_script(startup_context_script())
                .build()?;
            main_window.show()?;
            window_power::install(&main_window);
            webview_recovery::install(&main_window)?;
            if !cfg!(debug_assertions) {
                if let Err(error) = prefetch_distribution_manifest() {
                    eprintln!("배포 manifest 사전 확인 실패: {error}");
                }
            }
            tauri::async_runtime::spawn_blocking(|| {
                if let Err(error) = prefetch_auth_session() {
                    eprintln!("인증 세션 사전 갱신 실패 ({})", error.code);
                }
            });
            tauri::async_runtime::spawn_blocking(|| {
                let _ = preverify_installed_files();
            });
            Ok(())
        })
        .invoke_handler(move |invoke| {
            if !command_allowed(invoke.message.webview().label(), invoke.message.command()) {
                invoke
                    .resolver
                    .reject("이 창에서는 실행할 수 없는 명령입니다.");
                return true;
            }
            commands(invoke)
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn launcher_commands() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        commands::get_bootstrap,
        commands::sign_in,
        commands::cancel_sign_in,
        commands::sign_out,
        commands::select_account,
        commands::open_managed_directory,
        commands::get_mods,
        commands::set_mod_enabled,
        modrinth::open_modrinth,
        commands::save_settings,
        commands::launch,
        minecraft_process::get_minecraft_launch_state,
        commands::terminate_minecraft,
        commands::open_external,
        notice_media::open_notice_media,
        notice_media::prepare_notice_video,
        commands::get_window_state,
        commands::minimize_window,
        commands::toggle_maximize_window,
        commands::close_window
    ]
}
