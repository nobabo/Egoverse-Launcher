use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, WebviewWindow, WindowEvent};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    },
    TrySuspendCompletedHandler,
};
use windows::core::Interface;

struct MainWindowSleeping(AtomicBool);

pub(super) fn install(main: &WebviewWindow) {
    let app = main.app_handle().clone();
    app.manage(MainWindowSleeping(AtomicBool::new(false)));
    main.on_window_event(move |event| {
        // Windows sends WM_SIZE on minimize and restore, including taskbar actions.
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(true)) {
            sync(&app);
        }
    });
}

// Hiding and showing the launcher during a game need not resize or focus it.
pub(super) fn sync(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let Some(sleeping) = app.try_state::<MainWindowSleeping>() else {
        return;
    };
    let (Ok(minimized), Ok(visible)) = (window.is_minimized(), window.is_visible()) else {
        return;
    };
    let next = minimized || !visible;
    if sleeping.0.load(Ordering::Relaxed) != next && set_sleeping(&window, next).is_ok() {
        sleeping.0.store(next, Ordering::Relaxed);
    }
}

fn set_sleeping(window: &WebviewWindow, sleeping: bool) -> tauri::Result<()> {
    // WebView2 COM interfaces must stay on the UI thread. Older runtimes can
    // still stop composition even when the newer memory/suspend APIs are absent.
    window.with_webview(move |view| unsafe {
        let controller = view.controller();
        if sleeping {
            let _ = controller.SetIsVisible(false);
        }
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(memory) = core.cast::<ICoreWebView2_19>() {
                let _ = memory.SetMemoryUsageTargetLevel(if sleeping {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                });
            }
            if let Ok(page) = core.cast::<ICoreWebView2_3>() {
                if sleeping {
                    let callback = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                    let _ = page.TrySuspend(&callback);
                } else {
                    // Resume also cancels a pending TrySuspend on rapid restores.
                    let _ = page.Resume();
                }
            }
        }
        if !sleeping {
            let _ = controller.SetIsVisible(true);
        }
    })
}
