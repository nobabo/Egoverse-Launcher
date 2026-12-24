//! Run on a Windows desktop with cargo run --example check_window_power.
#[path = "../src/window_power.rs"]
mod window_power;

use std::{sync::mpsc, thread, time::Duration};
use tauri::{WebviewUrl, WebviewWindow, WebviewWindowBuilder};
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

fn main() {
    let profile = tempfile::tempdir().unwrap();
    tauri::Builder::default()
        .setup(move |app| {
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External("about:blank".parse()?))
                .data_directory(profile.path().to_owned())
                .title("WebView2 절전 테스트")
                .inner_size(320., 160.)
                .build()?;
            window_power::install(&window);
            thread::spawn(move || {
                let _profile = profile;
                thread::sleep(Duration::from_secs(1));
                for sleeping in [true, false, true, false] {
                    let result = if sleeping { window.minimize() } else { window.unminimize() };
                    if result.is_err() || !(0..50).any(|_| {
                        thread::sleep(Duration::from_millis(100));
                        matches_state(&window, sleeping)
                    }) {
                        eprintln!("WebView2 state mismatch: sleeping={sleeping}");
                        std::process::exit(1);
                    }
                    println!("Verified WebView2 visibility, suspension and memory target: sleeping={sleeping}");
                }
                let _ = window.close();
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap();
}
