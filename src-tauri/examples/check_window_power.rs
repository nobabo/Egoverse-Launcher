//! Run on a Windows desktop with cargo run --example check_window_power.
#[path = "../src/window_power.rs"]
mod window_power;

use std::{sync::mpsc, thread, time::Duration};
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Interface, BOOL};

fn matches_state(window: &WebviewWindow, sleeping: bool) -> bool {
    let (tx, rx) = mpsc::channel();
    window
        .with_webview(move |view| unsafe {
            let controller = view.controller();
            let core = controller.CoreWebView2().unwrap();
            let mut visible = BOOL::default();
            let mut suspended = BOOL::default();
            let mut target = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL::default();
            controller.IsVisible(&mut visible).unwrap();
            core.cast::<ICoreWebView2_3>()
                .unwrap()
                .IsSuspended(&mut suspended)
                .unwrap();
            core.cast::<ICoreWebView2_19>()
                .unwrap()
                .MemoryUsageTargetLevel(&mut target)
                .unwrap();
            let _ = tx.send((visible.as_bool(), suspended.as_bool(), target));
        })
        .unwrap();
    let expected = if sleeping {
        (false, true, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
    } else {
        (true, false, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)
    };
    rx.recv_timeout(Duration::from_secs(2)).ok() == Some(expected)
}

fn check(window: &WebviewWindow, action: &str, sleeping: bool) {
    if !(0..50).any(|_| {
        thread::sleep(Duration::from_millis(100));
        matches_state(window, sleeping)
    }) {
        eprintln!("WebView2 state mismatch after {action}");
        std::process::exit(1);
    }
    println!("Verified WebView2 visibility, suspension and memory target after {action}");
}

fn verify_power_changes(window: &WebviewWindow) -> tauri::Result<()> {
    for _ in 0..2 {
        window.minimize()?;
        check(window, "minimize", true);
        window.unminimize()?;
        check(window, "unminimize", false);
        window.hide()?;
        window_power::sync(window.app_handle());
        check(window, "hide", true);
        window.show()?;
        window_power::sync(window.app_handle());
        check(window, "show", false);
    }
    window.close()
}

fn main() {
    let profile = tempfile::tempdir().unwrap();
    tauri::Builder::default()
        .setup(move |app| {
            let window = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::External("about:blank".parse()?),
            )
            .data_directory(profile.path().to_owned())
            .title("WebView2 절전 테스트")
            .inner_size(320., 160.)
            .position(-7000., -7000.)
            .focused(false)
            .skip_taskbar(true)
            .build()?;
            window_power::install(&window);
            thread::spawn(move || {
                let _profile = profile;
                thread::sleep(Duration::from_secs(1));
                if let Err(error) = verify_power_changes(&window) {
                    eprintln!("WebView2 power check failed: {error}");
                    std::process::exit(1);
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap();
}
