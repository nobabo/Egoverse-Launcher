use std::cell::Cell;
use std::time::{Duration, Instant};
use tauri::WebviewWindow;
use webview2_com::{
    GetProcessExtendedInfosCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2, ICoreWebView2Environment13, ICoreWebView2FrameInfo2,
        ICoreWebView2ProcessExtendedInfo, ICoreWebView2_2, ICoreWebView2_20,
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_PROCESS_KIND,
        COREWEBVIEW2_PROCESS_KIND_RENDERER,
    },
    ProcessFailedEventHandler,
};
use windows::core::{Interface, Result, BOOL};

const RELOAD_LIMIT: u32 = 3;
const RELOAD_WINDOW: Duration = Duration::from_secs(60);

// A page that crashes on every load must not reload forever.
#[derive(Clone, Copy, Default)]
struct Reloads {
    since: Option<Instant>,
    count: u32,
}

impl Reloads {
    fn next(self, now: Instant) -> Option<Self> {
        match self.since {
            Some(since) if now.duration_since(since) < RELOAD_WINDOW => (self.count < RELOAD_LIMIT)
                .then_some(Self {
                    count: self.count + 1,
                    ..self
                }),
            _ => Some(Self {
                since: Some(now),
                count: 1,
            }),
        }
    }
}

// A stuck or crashed page leaves the window open but ignores every click. The page restores
// its game state from the backend on load, so reloading it does not affect a running game.
pub(super) fn install(main: &WebviewWindow) -> tauri::Result<()> {
    main.with_webview(|view| unsafe {
        let Ok(core) = view.controller().CoreWebView2() else {
            return;
        };
        let reloads = Cell::new(Reloads::default());
        let handler = ProcessFailedEventHandler::create(Box::new(move |core, args| {
            let (Some(core), Some(args)) = (core, args) else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
                // Reload waits for the stuck process, so end it first. Its exit comes back here.
                eprintln!("런처 화면이 응답하지 않아 화면 프로세스를 끝냅니다.");
                end_page_process(&core)?;
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                if let Some(next) = reloads.get().next(Instant::now()) {
                    reloads.set(next);
                    eprintln!("런처 화면 프로세스가 끝나 화면을 다시 불러옵니다.");
                    core.Reload()?;
                }
            }
            Ok(())
        }));
        let mut token = 0;
        if let Err(error) = core.add_ProcessFailed(&handler, &mut token) {
            eprintln!("런처 화면 복구 등록 실패: {error}");
        }
    })
}

unsafe fn end_page_process(core: &ICoreWebView2) -> Result<()> {
    let mut page_frame = 0;
    core.cast::<ICoreWebView2_20>()?.FrameId(&mut page_frame)?;
    let environment = core
        .cast::<ICoreWebView2_2>()?
        .Environment()?
        .cast::<ICoreWebView2Environment13>()?;
    // Other launcher windows share the browser process, so match the page by its frame.
    environment.GetProcessExtendedInfos(&GetProcessExtendedInfosCompletedHandler::create(Box::new(
        move |result, processes| {
            result?;
            let Some(processes) = processes else {
                return Ok(());
            };
            let mut count = 0;
            processes.Count(&mut count)?;
            for index in 0..count {
                if let Some(process_id) =
                    renderer_of_frame(&processes.GetValueAtIndex(index)?, page_frame)?
                {
                    terminate(process_id);
                }
            }
            Ok(())
        },
    )))
}

unsafe fn renderer_of_frame(
    process: &ICoreWebView2ProcessExtendedInfo,
    frame: u32,
) -> Result<Option<u32>> {
    let info = process.ProcessInfo()?;
    let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
    info.Kind(&mut kind)?;
    if kind != COREWEBVIEW2_PROCESS_KIND_RENDERER {
        return Ok(None);
    }
    let frames = process.AssociatedFrameInfos()?.GetIterator()?;
    let mut more = BOOL::default();
    frames.HasCurrent(&mut more)?;
    while more.as_bool() {
        let mut id = 0;
        frames
            .GetCurrent()?
            .cast::<ICoreWebView2FrameInfo2>()?
            .FrameId(&mut id)?;
        if id == frame {
            let mut process_id = 0;
            info.ProcessId(&mut process_id)?;
            return Ok(u32::try_from(process_id).ok());
        }
        frames.MoveNext(&mut more)?;
    }
    Ok(None)
}

fn terminate(process_id: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, process_id);
        if process.is_null() || TerminateProcess(process, 1) == 0 {
            eprintln!(
                "멈춘 런처 화면 프로세스 종료 실패: {}",
                std::io::Error::last_os_error()
            );
        }
        if !process.is_null() {
            CloseHandle(process);
        }
    }
}

#[test]
fn repeated_page_crashes_stop_reloading_until_the_window_passes() {
    let start = Instant::now();
    let mut reloads = Reloads::default();
    for _ in 0..RELOAD_LIMIT {
        reloads = reloads.next(start).unwrap();
    }
    assert!(reloads.next(start).is_none());
    assert_eq!(reloads.next(start + RELOAD_WINDOW).unwrap().count, 1);
}
