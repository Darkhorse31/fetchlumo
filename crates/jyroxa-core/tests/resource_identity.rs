//! Representation identity must be established before reusing downloaded bytes.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, path::Path};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use jyroxa_core::{
    Control, DownloadConfig, DownloadRequest, DownloadState, Downloader, Error, HostStats,
    ProgressEvent,
};
use sha2::{Digest, Sha256};

const SIZE: usize = 1024 * 1024;
const TAG: &str = "\"fixture-v1\"";

#[derive(Clone, Copy)]
enum Mode {
    Stable,
    NoRanges,
    ChangedTag,
    FullResponse,
    WrongEnd,
    Encoded,
    EncodedLead,
    Redirect,
    Expired,
    BadMirror,
    GoodMirror,
    Interrupted,
}

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    range: Option<String>,
    if_range: Option<String>,
}

#[derive(Clone)]
struct Fixture {
    mode: Mode,
    etag: Option<&'static str>,
    count: Arc<AtomicUsize>,
    recovered: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn serve(State(f): State<Fixture>, uri: Uri, headers: HeaderMap) -> Response {
    let n = f.count.fetch_add(1, Ordering::Relaxed);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    f.seen.lock().unwrap().push(Seen {
        path: uri.path().into(),
        range: range.map(str::to_owned),
        if_range: headers
            .get(header::IF_RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
    });
    let other = uri.path() == "/other";
    if other && matches!(f.mode, Mode::BadMirror | Mode::GoodMirror) && range == Some("bytes=0-") {
        // Pin the primary as metadata reference, while still serving actual
        // closed worker ranges from this independently scoped mirror.
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
    if n > 0 && !other {
        if matches!(f.mode, Mode::Expired) {
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .body(Body::empty())
                .unwrap();
        }
        if matches!(f.mode, Mode::Redirect) {
            return Response::builder()
                .status(StatusCode::TEMPORARY_REDIRECT)
                .header(header::LOCATION, "/other")
                .body(Body::empty())
                .unwrap();
        }
    }
    let ranged = range.is_some()
        && !matches!(f.mode, Mode::NoRanges)
        && !(n > 0 && matches!(f.mode, Mode::FullResponse));
    let (start, end) = if ranged {
        let (a, b) = range
            .unwrap()
            .strip_prefix("bytes=")
            .unwrap()
            .split_once('-')
            .unwrap();
        (
            a.parse::<usize>().unwrap(),
            if b.is_empty() {
                SIZE - 1
            } else {
                b.parse().unwrap()
            },
        )
    } else {
        (0, SIZE - 1)
    };
    let changed = (other && !matches!(f.mode, Mode::GoodMirror))
        || (n > 0 && matches!(f.mode, Mode::ChangedTag | Mode::FullResponse));
    let mut response = Response::builder().status(if ranged {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    });
    if let Some(tag) = f.etag {
        let tag = if n > 0 && matches!(f.mode, Mode::ChangedTag) {
            "\"fixture-v2\""
        } else {
            tag
        };
        response = response.header(header::ETAG, tag);
    }
    if ranged {
        let advertised_end = if n > 0 && matches!(f.mode, Mode::WrongEnd) {
            end - 1
        } else {
            end
        };
        response = response.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{advertised_end}/{SIZE}"),
        );
    }
    if matches!(f.mode, Mode::EncodedLead) || (n > 0 && matches!(f.mode, Mode::Encoded)) {
        response = response.header(header::CONTENT_ENCODING, "gzip");
    }
    if matches!(f.mode, Mode::Interrupted) && !f.recovered.load(Ordering::Relaxed) {
        let available = (SIZE / 2).saturating_sub(start).min(end - start + 1);
        return response
            .body(Body::from_stream(futures::stream::once(async move {
                Ok::<_, std::io::Error>(bytes::Bytes::from(vec![71; available]))
            })))
            .unwrap();
    }
    response
        .body(Body::from(vec![
            if changed { 73 } else { 71 };
            end - start + 1
        ]))
        .unwrap()
}

async fn fixture(
    mode: Mode,
    etag: Option<&'static str>,
) -> (String, Fixture, tokio::task::JoinHandle<()>) {
    let f = Fixture {
        mode,
        etag,
        count: Arc::new(AtomicUsize::new(0)),
        recovered: Arc::new(AtomicBool::new(false)),
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/file", get(serve))
        .route("/other", get(serve))
        .with_state(f.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, f, task)
}

fn engine(dir: &std::path::Path) -> Downloader {
    Downloader::new(DownloadConfig {
        autotune: false,
        max_retries: 1,
        tune_interval: Duration::from_millis(50),
        ..DownloadConfig::default()
    })
    .unwrap()
    .with_host_stats(Arc::new(HostStats::with_file(dir.join("hosts.json"))))
}

fn scope(url: &str) -> String {
    let mut url = url::Url::parse(url).unwrap();
    url.set_fragment(None);
    hex::encode(Sha256::digest(url.as_str().as_bytes()))
}

fn saved(
    output: &std::path::Path,
    url: &str,
    tag: Option<&str>,
    bound_url: Option<&str>,
    old_size: usize,
) -> Vec<u8> {
    let mut bytes = vec![0; old_size];
    bytes[..old_size / 2].fill(71);
    std::fs::write(output, &bytes).unwrap();
    let state = serde_json::json!({
        "version": 1, "urls": [url], "output": output, "total_size": old_size,
        "etag": tag, "last_modified": null, "supports_ranges": true, "connections": 2,
        "resource_scope": bound_url.map(scope),
        "segments": [{"index":0,"start":0,"end":old_size-1,"downloaded":old_size/2}]
    });
    std::fs::write(
        jyroxa_core::DownloadState::state_path(output),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    bytes
}

async fn run(
    dir: &std::path::Path,
    mut request: DownloadRequest,
    refresher: Option<jyroxa_core::RefreshFn>,
) -> (
    jyroxa_core::Result<jyroxa_core::DownloadOutcome>,
    Vec<ProgressEvent>,
) {
    request.autotune = false;
    let (tx, mut rx) = jyroxa_core::events::channel();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        engine(dir).download(request, Some(tx), Control::new(), refresher),
    )
    .await
    .expect("identity check hung");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    (result, events)
}

fn no_completion(events: &[ProgressEvent]) {
    assert!(!events
        .iter()
        .any(|e| matches!(e, ProgressEvent::Completed { .. })));
}

#[tokio::test]
async fn resume_without_validators_preserves_partial() {
    let (url, _, server) = fixture(Mode::Stable, None).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    let mut original = saved(&output, &url, None, None, SIZE);
    original[..SIZE / 2].fill(12);
    std::fs::write(&output, &original).unwrap();
    let sidecar = jyroxa_core::DownloadState::state_path(&output);
    let journal = std::fs::read(&sidecar).unwrap();
    let (result, events) = run(
        dir.path(),
        DownloadRequest::new(url, &output).connections(2),
        None,
    )
    .await;
    assert!(result.is_err(), "unproven resume accepted: {result:?}");
    assert_eq!(std::fs::read(output).unwrap(), original);
    assert_eq!(std::fs::read(sidecar).unwrap(), journal);
    no_completion(&events);
    server.abort();
}

#[tokio::test]
async fn changed_missing_weak_or_unscoped_identity_preserves_partial() {
    let cases = [
        (Some(TAG), None, true, SIZE, Mode::Stable),
        (None, Some(TAG), true, SIZE, Mode::Stable),
        (
            Some("W/\"weak\""),
            Some("W/\"weak\""),
            true,
            SIZE,
            Mode::Stable,
        ),
        (Some(TAG), Some("\"new\""), true, SIZE, Mode::Stable),
        (Some(TAG), Some(TAG), false, SIZE, Mode::Stable),
        (Some(TAG), Some(TAG), true, SIZE / 2, Mode::Stable),
        (Some(TAG), Some(TAG), true, SIZE, Mode::NoRanges),
    ];
    for (old, fresh, bound, size, mode) in cases {
        let (url, _, server) = fixture(mode, fresh).await;
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("partial.bin");
        let original = saved(&output, &url, old, bound.then_some(url.as_str()), size);
        let sidecar = jyroxa_core::DownloadState::state_path(&output);
        let journal = std::fs::read(&sidecar).unwrap();
        let (result, events) = run(
            dir.path(),
            DownloadRequest::new(url, &output).connections(2),
            None,
        )
        .await;
        assert!(result.is_err(), "unsafe resume accepted: {result:?}");
        assert_eq!(std::fs::read(&output).unwrap(), original);
        assert_eq!(std::fs::read(sidecar).unwrap(), journal);
        no_completion(&events);
        server.abort();
    }
}

#[tokio::test]
async fn same_etag_on_different_resource_is_not_identity_proof() {
    let (url, _, server) = fixture(Mode::Stable, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    let other = url.replace("/file", "/other");
    let original = saved(&output, &url, Some(TAG), Some(&other), SIZE);
    let (result, events) = run(
        dir.path(),
        DownloadRequest::new(url, &output).connections(2),
        None,
    )
    .await;
    assert!(result.is_err());
    assert_eq!(std::fs::read(output).unwrap(), original);
    no_completion(&events);
    server.abort();
}

#[tokio::test]
async fn strong_scoped_resume_uses_conditional_ranges() {
    let (url, f, server) = fixture(Mode::Stable, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    saved(&output, &url, Some(TAG), Some(&url), SIZE);
    let (result, _) = run(
        dir.path(),
        DownloadRequest::new(url, &output).connections(2),
        None,
    )
    .await;
    assert!(result.unwrap().resumed);
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    let seen = f.seen.lock().unwrap();
    assert!(seen
        .iter()
        .any(|r| r.range.is_some() && r.if_range.as_deref() == Some(TAG)));
    server.abort();
}

#[tokio::test]
async fn engine_written_checkpoint_resumes_after_interruption() {
    let (url, f, server) = fixture(Mode::Interrupted, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("interrupted.bin");
    let request = DownloadRequest::new(url.clone(), &output).connections(1);
    let (first, events) = run(dir.path(), request.clone(), None).await;
    assert!(first.is_err());
    no_completion(&events);
    let state = jyroxa_core::DownloadState::load_for_output(&output)
        .unwrap()
        .unwrap();
    assert_eq!(state.resource_scope.as_deref(), Some(scope(&url).as_str()));
    assert_eq!(state.etag.as_deref(), Some(TAG));
    assert!(state.bytes_downloaded() > 0 && state.bytes_downloaded() < SIZE as u64);
    f.recovered.store(true, Ordering::Relaxed);
    let (second, _) = run(dir.path(), request, None).await;
    assert!(second.unwrap().resumed);
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    server.abort();
}

async fn interrupt_with_backup(dir: &Path, request: &DownloadRequest) {
    // The first failure checkpoints received bytes. Keep the server cut off
    // for one more attempt so its initial save rotates that nonzero generation
    // into the backup, independent of the periodic writer's timing.
    for _ in 0..2 {
        let (result, events) = run(dir, request.clone(), None).await;
        assert!(result.is_err());
        no_completion(&events);
        let state = DownloadState::load_for_output(&request.output)
            .unwrap()
            .unwrap();
        assert!(state.bytes_downloaded() > 0 && state.bytes_downloaded() < SIZE as u64);
    }
}

#[tokio::test]
async fn truncated_primary_resumes_interrupted_download_from_backup() {
    let (url, f, server) = fixture(Mode::Interrupted, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("interrupted.bin");
    let request = DownloadRequest::new(url.clone(), &output).connections(1);
    interrupt_with_backup(dir.path(), &request).await;

    let primary = DownloadState::state_path(&output);
    let backup = dir.path().join("interrupted.bin.jxstate.bak");
    let previous = DownloadState::load(&backup).unwrap().unwrap();
    let saved = previous.bytes_downloaded();
    assert!(saved > 0 && saved < SIZE as u64);
    let original = fs::read(&output).unwrap();
    assert_eq!(&original[..saved as usize], vec![71; saved as usize]);
    let committed = fs::read(&primary).unwrap();
    let truncated = &committed[..committed.len() / 2];
    fs::write(&primary, truncated).unwrap();
    let backup_bytes = fs::read(&backup).unwrap();
    f.recovered.store(true, Ordering::Relaxed);

    // The same ETag on a different resource cannot authorize recovered bytes.
    let unrelated = DownloadRequest::new(url.replace("/file", "/other"), &output).connections(1);
    let (wrong_source, events) = run(dir.path(), unrelated, None).await;
    assert!(matches!(wrong_source, Err(Error::UnsafeResume(_))));
    no_completion(&events);
    assert_eq!(fs::read(&output).unwrap(), original);
    assert_eq!(fs::read(&primary).unwrap(), truncated);
    assert_eq!(fs::read(&backup).unwrap(), backup_bytes);

    f.seen.lock().unwrap().clear();
    let (result, events) = run(dir.path(), request, None).await;
    assert!(result.unwrap().resumed);
    assert!(events.iter().any(|event| matches!(event,
        ProgressEvent::Started { resumed_from, .. } if *resumed_from == saved
    )));
    assert_eq!(fs::read(&output).unwrap(), vec![71; SIZE]);
    let expected_range = format!("bytes={saved}-{}", SIZE - 1);
    assert!(f.seen.lock().unwrap().iter().any(|request| {
        request.if_range.as_deref() == Some(TAG)
            && request.range.as_deref() == Some(expected_range.as_str())
    }));
    assert!(!primary.exists());
    assert!(!backup.exists());
    assert!(!dir.path().join("interrupted.bin.jxstate.bkt").exists());
    server.abort();
}

#[tokio::test]
async fn two_corrupt_checkpoints_preserve_an_interrupted_download() {
    let (url, f, server) = fixture(Mode::Interrupted, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("interrupted.bin");
    let request = DownloadRequest::new(url, &output).connections(1);
    interrupt_with_backup(dir.path(), &request).await;

    let primary = DownloadState::state_path(&output);
    let backup = dir.path().join("interrupted.bin.jxstate.bak");
    let original = fs::read(&output).unwrap();
    assert!(backup.is_file());
    fs::write(&primary, b"{").unwrap();
    fs::write(&backup, b"corrupt backup").unwrap();
    f.recovered.store(true, Ordering::Relaxed);

    let (result, events) = run(dir.path(), request, None).await;
    let error = result.unwrap_err();
    assert!(matches!(error, Error::Json(_)));
    let message = error.to_string();
    assert!(message.contains("primary checkpoint failed to parse"));
    assert!(message.contains("backup checkpoint failed to load"));
    no_completion(&events);
    assert_eq!(fs::read(&output).unwrap(), original);
    assert_eq!(fs::read(&primary).unwrap(), b"{");
    assert_eq!(fs::read(&backup).unwrap(), b"corrupt backup");
    server.abort();
}

#[tokio::test]
async fn cancelling_a_resumed_download_removes_both_generations() {
    let (url, _, server) = fixture(Mode::Interrupted, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("interrupted.bin");
    let mut request = DownloadRequest::new(url, &output).connections(1);
    request.autotune = false;
    interrupt_with_backup(dir.path(), &request).await;

    let primary = DownloadState::state_path(&output);
    let backup = dir.path().join("interrupted.bin.jxstate.bak");
    let backup_tmp = dir.path().join("interrupted.bin.jxstate.bkt");
    let engine = engine(dir.path());
    let (tx, mut rx) = jyroxa_core::events::channel();
    let control = Control::new();
    let download = engine.download(request, Some(tx), control.clone(), None);
    let cancel = async {
        assert!(matches!(rx.recv().await,
            Some(ProgressEvent::Started { resumed_from, .. }) if resumed_from > 0
        ));
        assert!(primary.is_file());
        assert!(backup.is_file());
        fs::write(&backup_tmp, b"interrupted backup staging").unwrap();
        control.cancel();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(download, cancel)
    })
    .await
    .expect("cancellation hung");
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(!output.exists());
    assert!(!primary.exists());
    assert!(!backup.exists());
    assert!(!backup_tmp.exists());
    assert!(DownloadState::load_for_output(&output).unwrap().is_none());
    server.abort();
}

#[tokio::test]
async fn strong_resume_rejects_changed_or_malformed_segment_response() {
    for mode in [
        Mode::ChangedTag,
        Mode::FullResponse,
        Mode::WrongEnd,
        Mode::Encoded,
        Mode::Redirect,
    ] {
        let (url, _, server) = fixture(mode, Some(TAG)).await;
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("partial.bin");
        let original = saved(&output, &url, Some(TAG), Some(&url), SIZE);
        let (result, events) = run(
            dir.path(),
            DownloadRequest::new(url, &output).connections(1),
            None,
        )
        .await;
        assert!(result.is_err(), "unsafe response accepted: {result:?}");
        assert_eq!(std::fs::read(output).unwrap(), original);
        no_completion(&events);
        server.abort();
    }
}

#[tokio::test]
async fn unvalidated_fresh_source_uses_one_stream() {
    let (url, f, server) = fixture(Mode::Stable, None).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("fresh.bin");
    let (result, _) = run(
        dir.path(),
        DownloadRequest::new(url, &output).connections(4),
        None,
    )
    .await;
    assert_eq!(result.unwrap().connections_used, 1);
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    assert!(f.seen.lock().unwrap().iter().any(|r| r.range.is_none()));
    server.abort();
}

#[tokio::test]
async fn shared_client_rejects_encoded_metadata_before_reusing_bytes() {
    let (url, _, server) = fixture(Mode::EncodedLead, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    let original = saved(&output, &url, Some(TAG), Some(&url), SIZE);
    let sidecar = jyroxa_core::DownloadState::state_path(&output);
    let journal = std::fs::read(&sidecar).unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        engine(dir.path())
            .with_client(jyroxa_core::build_client().unwrap())
            .download(
                DownloadRequest::new(url, &output).connections(1),
                None,
                Control::new(),
                None,
            ),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert_eq!(std::fs::read(output).unwrap(), original);
    assert_eq!(std::fs::read(sidecar).unwrap(), journal);
    server.abort();
}

#[tokio::test]
async fn trusted_sha256_allows_legacy_validatorless_resume() {
    let (url, _, server) = fixture(Mode::Stable, None).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    saved(&output, &url, None, None, SIZE);
    let mut request = DownloadRequest::new(url, &output).connections(2);
    request.sha256 = Some(hex::encode(Sha256::digest(vec![71; SIZE])));
    let (result, _) = run(dir.path(), request, None).await;
    assert!(result.unwrap().resumed);
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    server.abort();
}

#[tokio::test]
async fn refreshed_url_cannot_reuse_unrelated_etag_scope() {
    let (url, f, server) = fixture(Mode::Expired, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("partial.bin");
    let original = saved(&output, &url, Some(TAG), Some(&url), SIZE);
    let other = url.replace("/file", "/other");
    let refresh: jyroxa_core::RefreshFn = Arc::new(move |_| {
        let candidate = other.clone();
        Box::pin(async move { Some(candidate) })
    });
    let (result, events) = run(
        dir.path(),
        DownloadRequest::new(url, &output).connections(1),
        Some(refresh),
    )
    .await;
    assert!(result.is_err());
    assert_eq!(std::fs::read(output).unwrap(), original);
    assert!(!f.seen.lock().unwrap().iter().any(|r| r.path == "/other"));
    no_completion(&events);
    server.abort();
}

#[tokio::test]
async fn unrelated_mirrors_with_identical_etags_do_not_mix_bytes() {
    let (url, f, server) = fixture(Mode::BadMirror, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("fresh.bin");
    let request = DownloadRequest::new(url.clone(), &output)
        .mirror(url.replace("/file", "/other"))
        .connections(2);
    let (result, _) = run(dir.path(), request, None).await;
    result.unwrap();
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    assert!(!f
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|r| { r.path == "/other" && r.range.as_deref() != Some("bytes=0-") }));
    server.abort();
}

#[tokio::test]
async fn trusted_digest_keeps_verified_multi_mirror_transfers_available() {
    let (url, f, server) = fixture(Mode::GoodMirror, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("fresh.bin");
    let mut request = DownloadRequest::new(url.clone(), &output)
        .mirror(url.replace("/file", "/other"))
        .connections(2);
    request.sha256 = Some(hex::encode(Sha256::digest(vec![71; SIZE])));
    let (result, _) = run(dir.path(), request, None).await;
    result.unwrap();
    assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
    assert!(f
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|r| { r.path == "/other" && r.range.as_deref() != Some("bytes=0-") }));
    server.abort();
}

#[tokio::test]
async fn failed_digest_cannot_be_downgraded_to_a_hashless_resume() {
    let (url, _, server) = fixture(Mode::BadMirror, Some(TAG)).await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("fresh.bin");
    let mut request = DownloadRequest::new(url.clone(), &output)
        .mirror(url.replace("/file", "/other"))
        .connections(2);
    request.sha256 = Some(hex::encode(Sha256::digest(vec![71; SIZE])));
    let (result, events) = run(dir.path(), request.clone(), None).await;
    assert!(matches!(result, Err(jyroxa_core::Error::Checksum { .. })));
    no_completion(&events);
    let quarantine = dir.path().join("fresh.bin.checksum-mismatch");
    let bytes_after_failure = std::fs::read(&quarantine).unwrap();
    assert!(!output.exists());
    request.sha256 = None;
    let (retry, events) = run(dir.path(), request, None).await;
    assert!(
        matches!(retry, Err(Error::UnsafeResume(_))),
        "unverified bytes were accepted without a digest"
    );
    assert!(!output.exists());
    assert_eq!(std::fs::read(quarantine).unwrap(), bytes_after_failure);
    no_completion(&events);
    server.abort();
}
