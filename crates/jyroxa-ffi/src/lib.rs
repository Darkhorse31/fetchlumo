//! C ABI + JNI bindings for Jyroxa.
//!
//! This crate exposes a minimal but working control surface for embedding the
//! engine in other runtimes — in particular Android via JNI. Downloads run on a
//! shared Tokio runtime; each is identified by an `i64` handle and can be
//! started, paused, resumed, cancelled and polled for status (as JSON).
//!
//! Two parallel surfaces are provided over the same core:
//!   * a plain C ABI (`jyroxa_*`) for generic embedding / `dlopen`, and
//!   * JNI entry points (`Java_com_jyroxa_app_JyroxaFfi_*`) for Android.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use once_cell::sync::Lazy;
use tokio::runtime::Runtime;

use jyroxa_core::download::{Control, DownloadConfig, DownloadRequest, Downloader};
use jyroxa_core::events::{self, ProgressEvent};

static RUNTIME: Lazy<Runtime> = Lazy::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime")
});

static ENGINE: Lazy<Arc<Downloader>> = Lazy::new(|| {
    Arc::new(Downloader::new(DownloadConfig::default()).expect("failed to build Downloader"))
});

static REGISTRY: Lazy<Mutex<HashMap<i64, Handle>>> = Lazy::new(|| Mutex::new(HashMap::new()));
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

#[derive(Clone)]
struct Handle {
    control: Control,
    status: Arc<Mutex<TransferStatus>>,
}

#[derive(Default)]
struct TransferStatus {
    downloaded: u64,
    total: u64,
    speed: f64,
    state: String,
    terminal: bool,
}

impl TransferStatus {
    fn observe(&mut self, ev: ProgressEvent) {
        if self.terminal {
            return;
        }
        match ev {
            ProgressEvent::Started { total_size, .. } => {
                if let Some(total) = total_size {
                    self.total = total;
                }
                if self.state == "starting" {
                    self.state = "running".into();
                }
            }
            ProgressEvent::Progress {
                downloaded,
                total,
                speed_bps,
                ..
            } => {
                self.downloaded = downloaded;
                if let Some(total) = total {
                    self.total = total;
                }
                self.speed = speed_bps;
            }
            _ => {}
        }
    }

    fn finish(&mut self, result: jyroxa_core::Result<jyroxa_core::DownloadOutcome>) {
        self.terminal = true;
        self.speed = 0.0;
        self.state = match result {
            Ok(outcome) => {
                self.downloaded = outcome.total_size;
                self.total = outcome.total_size;
                "completed".into()
            }
            Err(jyroxa_core::Error::Cancelled) => "cancelled".into(),
            Err(err) => format!("failed: {err}"),
        };
    }
}

/// Start a download. Returns a handle id (>0) or 0 on bad input.
fn start_impl(urls: Vec<String>, output: String, connections: usize) -> i64 {
    if urls.is_empty() || output.is_empty() {
        return 0;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);

    let handle = Handle {
        control: Control::new(),
        status: Arc::new(Mutex::new(TransferStatus {
            state: "starting".into(),
            ..TransferStatus::default()
        })),
    };
    REGISTRY.lock().unwrap().insert(id, handle.clone());

    let (tx, mut rx) = events::channel();

    // Event consumer: translate progress events into the shared status fields.
    {
        let status = handle.status.clone();
        RUNTIME.spawn(async move {
            while let Some(ev) = rx.recv().await {
                status.lock().unwrap().observe(ev);
            }
        });
    }

    // The download task.
    {
        let engine = ENGINE.clone();
        let control = handle.control.clone();
        let status = handle.status.clone();
        RUNTIME.spawn(async move {
            let req = DownloadRequest {
                urls,
                output: output.into(),
                connections: connections.clamp(1, jyroxa_core::MAX_CONNECTIONS),
                speed_limit: None,
                sha256: None,
                md5: None,
                autotune: true,
                extra_headers: None,
            };
            let result = engine.download(req, Some(tx), control, None).await;
            status.lock().unwrap().finish(result);
        });
    }

    id
}

fn pause_impl(id: i64) -> bool {
    if let Some(h) = REGISTRY.lock().unwrap().get(&id) {
        let mut status = h.status.lock().unwrap();
        if status.terminal || h.control.is_cancelled() {
            return false;
        }
        h.control.pause();
        status.state = "paused".into();
        status.speed = 0.0;
        true
    } else {
        false
    }
}

fn resume_impl(id: i64) -> bool {
    if let Some(h) = REGISTRY.lock().unwrap().get(&id) {
        let mut status = h.status.lock().unwrap();
        if status.terminal || h.control.is_cancelled() {
            return false;
        }
        h.control.resume();
        status.state = "running".into();
        true
    } else {
        false
    }
}

fn cancel_impl(id: i64) -> bool {
    if let Some(h) = REGISTRY.lock().unwrap().get(&id) {
        let status = h.status.lock().unwrap();
        if status.terminal {
            return false;
        }
        h.control.cancel();
        true
    } else {
        false
    }
}

fn status_impl(id: i64) -> String {
    let reg = REGISTRY.lock().unwrap();
    match reg.get(&id) {
        Some(h) => {
            let status = h.status.lock().unwrap();
            let downloaded = status.downloaded;
            let total = status.total;
            let progress = if total > 0 {
                (downloaded as f64 / total as f64 * 100.0).min(100.0)
            } else {
                0.0
            };
            serde_json::json!({
                "id": id,
                "state": status.state,
                "downloaded": downloaded,
                "total": total,
                "speed_bps": status.speed,
                "progress_pct": progress,
            })
            .to_string()
        }
        None => serde_json::json!({ "id": id, "state": "unknown" }).to_string(),
    }
}

// ---------------------------------------------------------------------------
// C ABI
// ---------------------------------------------------------------------------

unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok().map(|s| s.to_string())
}

/// Start a single-URL download. Returns a handle id, or 0 on error.
///
/// # Safety
/// `url` and `output` must be valid, NUL-terminated C strings.
#[no_mangle]
pub unsafe extern "C" fn jyroxa_start(
    url: *const c_char,
    output: *const c_char,
    connections: c_int,
) -> i64 {
    std::panic::catch_unwind(|| {
        let (Some(url), Some(output)) = (cstr_to_string(url), cstr_to_string(output)) else {
            return 0;
        };
        start_impl(vec![url], output, connections.max(1) as usize)
    })
    .unwrap_or(0)
}

/// Pause a download. Returns 1 on success, 0 if the id is unknown.
#[no_mangle]
pub extern "C" fn jyroxa_pause(id: i64) -> c_int {
    std::panic::catch_unwind(|| pause_impl(id) as c_int).unwrap_or(0)
}

/// Resume a paused download. Returns 1 on success, 0 if the id is unknown.
#[no_mangle]
pub extern "C" fn jyroxa_resume(id: i64) -> c_int {
    std::panic::catch_unwind(|| resume_impl(id) as c_int).unwrap_or(0)
}

/// Cancel a download. Returns 1 on success, 0 if the id is unknown.
#[no_mangle]
pub extern "C" fn jyroxa_cancel(id: i64) -> c_int {
    std::panic::catch_unwind(|| cancel_impl(id) as c_int).unwrap_or(0)
}

/// Return a JSON status string. The caller must free it with
/// [`jyroxa_free_string`].
#[no_mangle]
pub extern "C" fn jyroxa_status(id: i64) -> *mut c_char {
    let json = std::panic::catch_unwind(|| status_impl(id))
        .unwrap_or_else(|_| "{\"state\":\"error\"}".to_string());
    match CString::new(json) {
        Ok(c) => c.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Free a string returned by [`jyroxa_status`].
///
/// # Safety
/// `ptr` must have been returned by [`jyroxa_status`] and not freed already.
#[no_mangle]
pub unsafe extern "C" fn jyroxa_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

// ---------------------------------------------------------------------------
// JNI (Android) — class com.jyroxa.app.JyroxaFfi
// ---------------------------------------------------------------------------

use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use jni::JNIEnv;

/// `long nativeStart(String url, String output, int connections)`
#[no_mangle]
pub extern "system" fn Java_com_jyroxa_app_JyroxaFfi_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
    output: JString,
    connections: jint,
) -> jlong {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let url: String = match env.get_string(&url) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        let output: String = match env.get_string(&output) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        start_impl(vec![url], output, connections.max(1) as usize)
    }))
    .unwrap_or(0)
}

/// `boolean nativePause(long id)`
#[no_mangle]
pub extern "system" fn Java_com_jyroxa_app_JyroxaFfi_nativePause(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    std::panic::catch_unwind(|| pause_impl(id) as jboolean).unwrap_or(0)
}

/// `boolean nativeResume(long id)`
#[no_mangle]
pub extern "system" fn Java_com_jyroxa_app_JyroxaFfi_nativeResume(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    std::panic::catch_unwind(|| resume_impl(id) as jboolean).unwrap_or(0)
}

/// `boolean nativeCancel(long id)`
#[no_mangle]
pub extern "system" fn Java_com_jyroxa_app_JyroxaFfi_nativeCancel(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    std::panic::catch_unwind(|| cancel_impl(id) as jboolean).unwrap_or(0)
}

/// `String nativeStatus(long id)` — returns a JSON string.
#[no_mangle]
pub extern "system" fn Java_com_jyroxa_app_JyroxaFfi_nativeStatus<'local>(
    env: JNIEnv<'local>,
    _class: JClass<'local>,
    id: jlong,
) -> jstring {
    let json = std::panic::catch_unwind(|| status_impl(id))
        .unwrap_or_else(|_| "{\"state\":\"error\"}".to_string());
    match env.new_string(json) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_of_unknown_id() {
        let json = status_impl(999_999);
        assert!(json.contains("\"state\":\"unknown\""));
    }

    #[test]
    fn controls_unknown_id_return_false() {
        assert!(!pause_impl(123_456));
        assert!(!resume_impl(123_456));
        assert!(!cancel_impl(123_456));
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(start_impl(vec![], "out".into(), 4), 0);
        assert_eq!(start_impl(vec!["http://x".into()], "".into(), 4), 0);
    }

    #[test]
    fn transfer_result_publishes_completion_with_final_size() {
        let mut status = TransferStatus::default();
        status.finish(Ok(jyroxa_core::DownloadOutcome {
            output: "payload.bin".into(),
            total_size: 10,
            elapsed: std::time::Duration::ZERO,
            average_bps: 0.0,
            connections_used: 1,
            resumed: false,
        }));
        // A progress event queued before the transfer ended cannot roll back the
        // counts or state observed by an Android poll.
        status.observe(ProgressEvent::Started {
            total_size: Some(5),
            connections: 1,
            resumed_from: 0,
            supports_ranges: false,
        });
        assert_eq!(
            (status.state.as_str(), status.downloaded, status.total),
            ("completed", 10, 10)
        );
    }

    #[test]
    fn tentative_completion_cannot_override_a_transfer_error() {
        let mut status = TransferStatus {
            state: "running".into(),
            downloaded: 10,
            total: 10,
            ..TransferStatus::default()
        };
        let event = || ProgressEvent::Completed {
            total_size: 10,
            elapsed_secs: 1.0,
            average_bps: 10.0,
        };
        status.observe(event());
        assert_eq!(status.state, "running");
        status.finish(Err(jyroxa_core::Error::other(
            "fixture finalization failed",
        )));
        status.observe(event());
        assert_eq!(status.state, "failed: fixture finalization failed");
        assert!(status.terminal);
    }
}
