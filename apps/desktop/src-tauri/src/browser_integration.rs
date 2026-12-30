//! Browser extension native-messaging install + named-pipe handoff server.

use std::collections::HashMap;
use std::path::Path;

use jyroxa_core::torrent::is_torrent_source;
use jyroxa_native_host::handoff::{handoff_to_headers, BrowserHandoff, PipeEnvelope, PipeMessage};
pub use jyroxa_native_host::integration::BrowserIntegrationStatus;
use jyroxa_native_host::integration::{
    self, install_native_host, uninstall_native_host, BrowserOriginsConfig,
};
use tauri::{AppHandle, Emitter, Manager};

use crate::engine::{AddDownloadArgs, BrowserIntegrationSettings, EngineState};

#[cfg(windows)]
pub use integration::ensure_browser_token;

fn origins_config(settings: &BrowserIntegrationSettings) -> BrowserOriginsConfig {
    BrowserOriginsConfig {
        chrome_extension_id: settings.chrome_extension_id.clone(),
        edge_extension_id: settings.edge_extension_id.clone(),
    }
}

pub fn install_browser_integration(
    desktop_exe: &Path,
    settings: &BrowserIntegrationSettings,
) -> Result<(), String> {
    let installed = integration::installed_desktop_exe();
    install_native_host(
        installed.as_deref().unwrap_or(desktop_exe),
        &origins_config(settings),
    )
}

pub fn uninstall_browser_integration() -> Result<(), String> {
    uninstall_native_host()
}

#[cfg(windows)]
pub fn ensure_browser_integration_on_start(
    desktop_exe: &Path,
    settings: &BrowserIntegrationSettings,
) {
    let installed = integration::installed_desktop_exe();
    let desktop_exe = installed.as_deref().unwrap_or(desktop_exe);
    match install_native_host(desktop_exe, &origins_config(settings)) {
        Ok(()) => tracing::info!("browser native host registered"),
        Err(e) => tracing::warn!("browser native host registration skipped: {e}"),
    }
}

pub fn integration_status(desktop_exe: &Path) -> BrowserIntegrationStatus {
    integration::integration_status(desktop_exe)
}

fn headers_map(h: &BrowserHandoff) -> HashMap<String, String> {
    handoff_to_headers(h).into_iter().collect::<HashMap<_, _>>()
}

pub(crate) fn capture_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

async fn handle_pipe_message(app: &AppHandle, env: PipeEnvelope) -> serde_json::Value {
    let Some(expected) = integration::read_browser_token() else {
        return serde_json::json!({ "ok": false, "error": "token missing" });
    };
    if env.token != expected {
        return serde_json::json!({ "ok": false, "error": "invalid token" });
    }

    let Some(state) = app.try_state::<EngineState>() else {
        return serde_json::json!({ "ok": false, "error": "engine not ready" });
    };

    match env.message {
        PipeMessage::Ping => serde_json::json!({ "ok": true, "connected": true }),
        PipeMessage::GetSettings => {
            let settings = state.0.get_settings().await;
            let bi = settings.browser_integration.clone();
            serde_json::json!({
                "ok": true,
                "settings": bi,
                "capture_protocol": 1,
            })
        }
        PipeMessage::CaptureV1(request) => {
            let key = request.request_id.clone();
            match state.0.decide_capture(request, capture_time()).await {
                Ok((Some(decision), activated)) => {
                    if let Some(id) = activated {
                        let settings = state.0.get_settings().await;
                        if settings.browser_integration.silent_add {
                            state.0.schedule_captured_task(app.clone(), id).await;
                        } else {
                            crate::bring_main_window_to_front(app);
                            if let Some(payload) = state.0.captured_handoff_payload(id).await {
                                let _ = app.emit("browser-handoff", payload);
                            }
                            let _ = app.emit("downloads-changed", ());
                        }
                    }
                    decision.reply(&key)
                }
                Ok((None, _)) => serde_json::json!({
                    "ok": true,
                    "protocol": 1,
                    "request_id": key,
                    "state": "unknown",
                }),
                Err(_) => serde_json::json!({
                    "ok": false,
                    "protocol": 1,
                    "request_id": key,
                    "error": "capture request could not be saved or accepted",
                }),
            }
        }
        PipeMessage::GrabLinks { html, page_url } => {
            crate::bring_main_window_to_front(app);
            let _ = app.emit(
                "browser-link-grabber",
                serde_json::json!({ "html": html, "page_url": page_url }),
            );
            serde_json::json!({ "ok": true })
        }
        PipeMessage::ProbeVideoFormats { page_url } => {
            match crate::video_sidecar::probe_page_formats(&page_url).await {
                Ok(info) => {
                    let title = info.title.clone().unwrap_or_default();
                    let formats = crate::video_sidecar::formats_for_menu(&info);
                    serde_json::json!({
                        "ok": true,
                        "title": title,
                        "formats": formats,
                    })
                }
                Err(e) => serde_json::json!({ "ok": false, "error": e }),
            }
        }
        PipeMessage::SetSilentAdd { silent_add } => {
            let mut settings = state.0.get_settings().await;
            settings.browser_integration.silent_add = silent_add;
            let exe = std::env::current_exe().ok();
            match state
                .0
                .set_settings(settings, crate::LEGACY_PRODUCT_NAME, exe.as_deref())
                .await
            {
                Ok(()) => serde_json::json!({ "ok": true, "silent_add": silent_add }),
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
            }
        }
        PipeMessage::Handoff(handoff) => {
            if let Err(e) = handoff.validate() {
                return serde_json::json!({ "ok": false, "error": e.to_string() });
            }
            let settings = state.0.get_settings().await;
            if !settings.browser_integration.enabled {
                return serde_json::json!({ "ok": false, "error": "browser integration disabled" });
            }

            let mut handoff = handoff;
            let mut ytdlp_page = false;
            if jyroxa_core::video::is_youtube_page(&handoff.url)
                || handoff.video_page == Some(true)
                || handoff.format_id.is_some()
            {
                let page = if jyroxa_core::video::is_youtube_page(&handoff.url) {
                    handoff.url.clone()
                } else {
                    handoff
                        .page_url
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| handoff.url.clone())
                };
                let fid = handoff.format_id.as_deref();
                let force_ytdlp = jyroxa_core::video::is_youtube_page(&page)
                    || fid.is_some_and(|f| f.contains('+') || f.contains('*'));
                let mut resolved = false;
                if !force_ytdlp {
                    if let Ok((direct, name)) =
                        crate::video_sidecar::resolve_page_to_url(&page, fid).await
                    {
                        handoff.url = direct;
                        if handoff.filename.as_deref().unwrap_or("").is_empty() {
                            handoff.filename = Some(name);
                        }
                        resolved = true;
                    }
                }
                if !resolved {
                    handoff.url = page.clone();
                    ytdlp_page = true;
                    if handoff.filename.as_deref().unwrap_or("").is_empty() {
                        if let Ok(info) = crate::video_sidecar::probe_page_formats(&page).await {
                            let title = info.title.unwrap_or_else(|| "video".to_string());
                            handoff.filename =
                                Some(crate::video_sidecar::sanitize_filename_public(&format!(
                                    "{title}.mp4"
                                )));
                        }
                    }
                }
                handoff.video_page = None;
            }

            let mut headers = headers_map(&handoff);
            if ytdlp_page {
                headers.insert("X-Jyroxa-Ytdlp-Page".into(), "1".into());
                if let Some(fid) = handoff.format_id.clone() {
                    headers.insert("X-Jyroxa-Ytdlp-Format".into(), fid);
                }
            }
            let torrent_handoff = is_torrent_source(&handoff.url);
            let mut filename = handoff
                .filename
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "download".into());
            if !torrent_handoff {
                if let Ok(info) = state
                    .0
                    .probe_url_with_headers(&handoff.url, headers.clone())
                    .await
                {
                    if !info.suggested_name.is_empty() && info.suggested_name != "download" {
                        filename = info.suggested_name;
                    }
                }
            }

            if settings.browser_integration.silent_add {
                let args = AddDownloadArgs {
                    urls: vec![handoff.url.clone()],
                    output_dir: settings.download_dir.clone(),
                    filename: filename.clone(),
                    connections: settings.max_connections_per_download,
                    connections_auto: true,
                    sha256: None,
                    md5: None,
                    http_headers: Some(headers),
                    torrent_only_files: None,
                    torrent_info_hash: None,
                };
                match state.0.add_download(app.clone(), args).await {
                    Ok(id) => {
                        crate::bring_main_window_to_front(app);
                        if settings.notifications {
                            crate::engine::show_native_notification(
                                app,
                                "Added to Fetchlumo",
                                &filename,
                            );
                        }
                        serde_json::json!({ "ok": true, "download_id": id, "silent": true })
                    }
                    Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                }
            } else {
                crate::bring_main_window_to_front(app);
                let payload = serde_json::json!({
                    "url": handoff.url,
                    "referrer": handoff.referrer,
                    "cookies": handoff.cookies,
                    "user_agent": handoff.user_agent,
                    "filename": if filename == "download" { handoff.filename } else { Some(filename) },
                    "page_url": handoff.page_url,
                    "http_headers": headers,
                });
                let _ = app.emit("browser-handoff", payload);
                serde_json::json!({ "ok": true, "silent": false })
            }
        }
    }
}

#[cfg(windows)]
pub async fn run_browser_handoff_server(app: AppHandle) {
    use jyroxa_native_host::pipe_security::create_browser_pipe;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let pipe_name = jyroxa_native_host::handoff_pipe_name();
    let mut server = match create_browser_pipe(&pipe_name, true) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("browser handoff pipe server failed: {e}");
            return;
        }
    };

    loop {
        if server.connect().await.is_ok() {
            let mut line = Vec::new();
            let limit = jyroxa_native_host::framing::MAX_NATIVE_MESSAGE_BYTES;
            let mut reader = BufReader::new((&mut server).take(u64::from(limit) + 1));
            let read = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                reader.read_until(b'\n', &mut line),
            )
            .await;
            let envelope = if matches!(read, Ok(Ok(_))) && line.last() == Some(&b'\n') {
                serde_json::from_slice::<PipeEnvelope>(&line).ok()
            } else {
                None
            };
            let response = if let Some(env) = envelope {
                handle_pipe_message(&app, env).await
            } else {
                serde_json::json!({ "ok": false, "error": "bad json" })
            };

            let out = format!("{}\n", serde_json::to_string(&response).unwrap_or_default());
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                server.write_all(out.as_bytes()),
            )
            .await;
            server = match create_browser_pipe(&pipe_name, false) {
                Ok(s) => s,
                Err(_) => break,
            };
        }
    }
}
