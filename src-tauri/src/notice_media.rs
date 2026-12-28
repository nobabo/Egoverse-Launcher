use crate::{command_error, local_webview_data_directory, CommandError};
use serde_json::json;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tempfile::TempDir;
use url::Url;
use windows::core::{Error, HSTRING};
use windows::Media::MediaProperties::{
    AudioEncodingProperties, MediaEncodingProfile, VideoEncodingQuality,
};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::StorageFile;
use windows::Win32::Foundation::{E_ABORT, E_FAIL};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

static NEXT_WINDOW_ID: AtomicU32 = AtomicU32::new(1);
const VIDEO_WINDOW_PREFIX: &str = "notice-video-";
const COMPATIBLE_VIDEO: &str = "compatible.mp4";
const MAX_NOTICE_VIDEO_BYTES: u64 = 512 * 1024 * 1024;

fn discord_media_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("cdn.discordapp.com" | "media.discordapp.net")
        )
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

#[tauri::command]
pub(crate) async fn open_notice_media(
    window: WebviewWindow,
    media_type: String,
    url: String,
    label: Option<String>,
) -> Result<(), CommandError> {
    if window.label() != "main" {
        return Err(command_error("런처에서 공지 첨부를 열어 주세요."));
    }

    let default_title = match media_type.as_str() {
        "image" => "공지 이미지",
        "video" => "공지 동영상",
        _ => return Err(command_error("지원하지 않는 공지 첨부 형식입니다.")),
    };
    let url = discord_media_url(&url)
        .ok_or_else(|| command_error("지원하지 않는 공지 첨부 주소입니다."))?;
    let title = label
        .as_deref()
        .map(str::trim)
        .and_then(|text| text.split(['\r', '\n', '\0']).next())
        .filter(|text| !text.is_empty())
        .unwrap_or(default_title);
    let data = json!({ "type": media_type, "url": url.as_str(), "label": title });
    let init = format!("window.__EGOVERSE_NOTICE_MEDIA__ = Object.freeze({data});");

    let app = window.app_handle();
    let prefix = if media_type == "video" {
        VIDEO_WINDOW_PREFIX
    } else {
        "notice-image-"
    };
    let label = format!("{prefix}{}", NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed));
    let dev_url = app.config().build.dev_url.clone();
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("notice-media.html".into()))
        .title(title)
        .inner_size(1040.0, 700.0)
        .min_inner_size(360.0, 260.0)
        .center()
        .decorations(true)
        .resizable(true)
        .minimizable(true)
        .maximizable(true)
        .data_directory(local_webview_data_directory().map_err(command_error)?)
        .on_navigation(move |target| {
            let local = matches!(
                (target.scheme(), target.host_str()),
                ("http" | "https", Some("tauri.localhost")) | ("tauri", Some("localhost"))
            ) && target.port().is_none();
            let dev = dev_url
                .as_ref()
                .is_some_and(|base| target.origin() == base.origin());
            (local || dev) && target.path() == "/notice-media.html"
        })
        .initialization_script(init)
        .build()
        .map_err(command_error)?;
    Ok(())
}

fn download_notice_video(url: Url, path: &Path) -> Result<(), CommandError> {
    let download_error = |_| command_error("원본 동영상을 내려받지 못했습니다.");
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(download_error)?;
    let response = client.get(url).send().map_err(download_error)?;
    if !response.status().is_success() {
        return Err(command_error("원본 동영상을 내려받지 못했습니다."));
    }

    if response
        .content_length()
        .is_some_and(|length| length > MAX_NOTICE_VIDEO_BYTES)
    {
        return Err(command_error(
            "동영상이 호환 재생 크기 한도를 초과했습니다.",
        ));
    }
    let mut file = File::create(path).map_err(command_error)?;
    let copied = io::copy(&mut response.take(MAX_NOTICE_VIDEO_BYTES + 1), &mut file)
        .map_err(|_| command_error("원본 동영상을 임시 파일로 저장하지 못했습니다."))?;
    if copied > MAX_NOTICE_VIDEO_BYTES {
        return Err(command_error(
            "동영상이 호환 재생 크기 한도를 초과했습니다.",
        ));
    }
    Ok(())
}

fn transcode_notice_video(
    input: &Path,
    output: &Path,
    window: &WebviewWindow,
    closed: &AtomicBool,
) -> windows::core::Result<()> {
    struct RuntimeApartment;
    impl Drop for RuntimeApartment {
        fn drop(&mut self) {
            // The guard stays on the blocking thread which initialized WinRT.
            unsafe { RoUninitialize() };
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = RuntimeApartment;

    let source = StorageFile::GetFileFromPathAsync(&HSTRING::from(input.as_os_str()))?.join()?;
    let target = StorageFile::GetFileFromPathAsync(&HSTRING::from(output.as_os_str()))?.join()?;
    let source_profile = MediaEncodingProfile::CreateFromFileAsync(&source)?.join()?;
    let source_video = source_profile.Video()?;
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
    let video = profile.Video()?;
    video.SetWidth(source_video.Width()?.max(2) & !1)?;
    video.SetHeight(source_video.Height()?.max(2) & !1)?;
    let source_rate = source_video.FrameRate()?;
    let (numerator, denominator) = (source_rate.Numerator()?, source_rate.Denominator()?);
    if numerator != 0 && denominator != 0 {
        let output_rate = video.FrameRate()?;
        output_rate.SetNumerator(numerator)?;
        output_rate.SetDenominator(denominator)?;
    }
    let source_bitrate = source_video.Bitrate()?;
    if source_bitrate > 0 {
        video.SetBitrate(source_bitrate.min(video.Bitrate()?))?;
    }
    if source_profile.Audio().is_err() {
        profile.SetAudio(None::<&AudioEncodingProperties>)?;
    }

    let transcoder = MediaTranscoder::new()?;
    let prepared = transcoder
        .PrepareFileTranscodeAsync(&source, &target, &profile)?
        .join()?;
    if !prepared.CanTranscode()? {
        return Err(Error::new(
            E_FAIL,
            "Windows does not support this conversion.",
        ));
    }

    let operation = prepared.TranscodeAsync()?;
    let running_operation = operation.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = running_operation.Cancel();
        }
    });
    if closed.load(Ordering::Acquire) {
        operation.Cancel()?;
        return Err(Error::new(E_ABORT, "The video window closed."));
    }
    operation.join()
}

#[tauri::command]
pub(crate) async fn prepare_notice_video(
    window: WebviewWindow,
    url: String,
) -> Result<PathBuf, CommandError> {
    if !window.label().starts_with(VIDEO_WINDOW_PREFIX) {
        return Err(command_error("공지 동영상 창에서 요청해 주세요."));
    }
    static ACTIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let permit = crate::WorkPermit::acquire(&ACTIVE, 2).ok_or_else(|| {
        command_error("다른 공지 동영상을 처리하고 있습니다. 잠시 후 다시 시도해 주세요.")
    })?;
    let url = discord_media_url(&url)
        .ok_or_else(|| command_error("지원하지 않는 공지 첨부 주소입니다."))?;

    let closed = Arc::new(AtomicBool::new(false));
    let retained = Arc::new(Mutex::new(None::<TempDir>));
    let window_closed = Arc::clone(&closed);
    let window_files = Arc::clone(&retained);
    let scope = window.asset_protocol_scope();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            window_closed.store(true, Ordering::Release);
            if let Some(files) = window_files.lock().ok().and_then(|mut files| files.take()) {
                let _ = scope.forbid_file(files.path().join(COMPATIBLE_VIDEO));
            }
        }
    });

    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        let files = tempfile::Builder::new()
            .prefix("egoverse-notice-")
            .tempdir()
            .map_err(command_error)?;
        let input = files.path().join("original.mp4");
        let output = files.path().join(COMPATIBLE_VIDEO);
        download_notice_video(url, &input)?;
        if closed.load(Ordering::Acquire) {
            return Err(command_error("공지 동영상 창이 닫혔습니다."));
        }
        File::create(&output).map_err(command_error)?;
        transcode_notice_video(&input, &output, &window, &closed)
            .map_err(|_| command_error("이 PC에서 동영상을 호환 형식으로 변환할 수 없습니다."))?;
        let _ = std::fs::remove_file(input);

        let mut lifetime = retained.lock().map_err(command_error)?;
        if closed.load(Ordering::Acquire) {
            return Err(command_error("공지 동영상 창이 닫혔습니다."));
        }
        window
            .asset_protocol_scope()
            .allow_file(&output)
            .map_err(command_error)?;
        *lifetime = Some(files);
        Ok(output)
    })
    .await
    .map_err(command_error)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_discord_media_is_kept_and_other_origins_are_rejected() {
        let signed = "https://media.discordapp.net/attachments/123/456/clip.mp4?ex=abc&hm=x%2By";
        assert_eq!(discord_media_url(signed).unwrap().as_str(), signed);
        for untrusted in [
            "https://cdn.discordapp.com.example.net/image.png",
            "https://user@cdn.discordapp.com/image.png",
            "https://cdn.discordapp.com:444/image.png",
            "http://cdn.discordapp.com/image.png",
            "file:///C:/image.png",
        ] {
            assert!(discord_media_url(untrusted).is_none());
        }
    }
}
