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
mod window_power;
use startup_context::*;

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
                    let _ = window.hide();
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
                .on_navigation(|url| {
                    matches!(
                        (url.scheme(), url.host_str()),
                        ("http" | "https", Some("tauri.localhost")) | ("tauri", Some("localhost"))
                    ) && url.port().is_none()
                        && url.path() == "/landing.html"
                })
                .initialization_script(startup_context_script())
                .build()?;
            main_window.show()?;
            window_power::install(&main_window);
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
        commands::select_data_directory,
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
