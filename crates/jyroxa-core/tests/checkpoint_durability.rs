//! Checkpoint failures must stop a transfer without claiming completion.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use jyroxa_core::{
    Control, DownloadConfig, DownloadRequest, DownloadState, Downloader, HostStats, ProgressEvent,
};

const SIZE: usize = 1024 * 1024;
const SENTINEL: &[u8] = b"preserve an existing checkpoint temporary file";

#[derive(Clone)]
struct Fixture {
    temp: PathBuf,
    block_after_initial: bool,
    hold_worker: bool,
}

async fn serve(State(f): State<Fixture>, headers: HeaderMap) -> Response {
    let range = headers.get(header::RANGE).unwrap().to_str().unwrap();
    let (start, end) = range
        .strip_prefix("bytes=")
        .unwrap()
        .split_once('-')
        .unwrap();
    let start: usize = start.parse().unwrap();
    let end: usize = if end.is_empty() {
        SIZE - 1
    } else {
        end.parse().unwrap()
    };
    if f.block_after_initial && range != "bytes=0-" && !f.temp.exists() {
        std::fs::create_dir(&f.temp).unwrap();
        std::fs::write(f.temp.join("sentinel"), SENTINEL).unwrap();
    }
    let body = if f.hold_worker && range != "bytes=0-" {
        // Keep a worker pending until the periodic checkpoint fails. This
        // distinguishes supervisor failure handling from finalization.
        Body::from_stream(futures::stream::pending::<
            Result<bytes::Bytes, std::io::Error>,
        >())
    } else {
        Body::from(vec![71; end - start + 1])
    };
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::ETAG, "\"durability-fixture\"")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{SIZE}"))
        .body(body)
        .unwrap()
}

async fn blocked_checkpoint(initial: bool, periodic: bool) {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("payload.bin");
    let sidecar = DownloadState::state_path(&output);
    let temp = dir.path().join("payload.bin.jxstate.tmp");
    if initial {
        std::fs::create_dir(&temp).unwrap();
        std::fs::write(temp.join("sentinel"), SENTINEL).unwrap();
    }
    let app = Router::new()
        .route("/file", get(serve))
        .with_state(Fixture {
            temp: temp.clone(),
            block_after_initial: !initial,
            hold_worker: periodic,
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let engine = Downloader::new(DownloadConfig {
        autotune: false,
        ..DownloadConfig::default()
    })
    .unwrap()
    .with_host_stats(Arc::new(HostStats::with_file(
        dir.path().join("hosts.json"),
    )));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        engine.download(
            DownloadRequest::new(url, &output).connections(2),
            Some(tx),
            Control::new(),
            None,
        ),
    )
    .await
    .expect("checkpoint failure hung");
    server.abort();
    assert!(
        result.is_err(),
        "checkpoint failure reported success: {result:?}"
    );
    assert!(result.unwrap_err().to_string().contains("checkpoint"));
    assert_eq!(std::fs::read(temp.join("sentinel")).unwrap(), SENTINEL);
    while let Ok(event) = rx.try_recv() {
        assert!(!matches!(event, ProgressEvent::Completed { .. }));
    }
    if initial {
        assert!(!sidecar.exists());
        assert!(!output.exists());
    } else {
        // The previous generation survives; the blocked candidate never replaces it.
        let state = DownloadState::load(&sidecar).unwrap().unwrap();
        assert!(state.bytes_downloaded() <= SIZE as u64);
        if periodic {
            assert!(state.bytes_downloaded() < SIZE as u64);
        } else {
            assert_eq!(std::fs::read(output).unwrap(), vec![71; SIZE]);
        }
    }
}

#[tokio::test]
async fn initial_checkpoint_failure_stops_before_payload_writes() {
    blocked_checkpoint(true, false).await;
}

#[tokio::test]
async fn final_checkpoint_failure_preserves_previous_generation_and_never_completes() {
    blocked_checkpoint(false, false).await;
}

#[tokio::test]
async fn periodic_checkpoint_failure_stops_workers_and_preserves_previous_generation() {
    blocked_checkpoint(false, true).await;
}

#[test]
fn dropping_an_active_download_releases_checkpoint_and_disk_workers() {
    let (done, shutdown) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let app = Router::new().route("/file", get(serve)).with_state(Fixture {
                temp: dir.path().join("payload.bin.jxstate.tmp"),
                block_after_initial: false,
                hold_worker: true,
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/file", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let engine = Downloader::new(DownloadConfig::default())
                .unwrap()
                .with_host_stats(Arc::new(HostStats::in_memory()));
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut request =
                DownloadRequest::new(url, dir.path().join("payload.bin")).connections(2);
            request.autotune = false;
            let mut download = Box::pin(engine.download(request, Some(tx), Control::new(), None));
            tokio::select! {
                event = rx.recv() => assert!(matches!(event, Some(ProgressEvent::Started { .. }))),
                outcome = &mut download => panic!("download finished before cancellation: {outcome:?}"),
            }
            drop(download);
            tokio::time::timeout(Duration::from_secs(5), async {
                while rx.recv().await.is_some() {}
            })
            .await
            .expect("a worker kept the download context alive");
            server.abort();
        });
        drop(runtime);
        done.send(()).unwrap();
    });
    shutdown
        .recv_timeout(Duration::from_secs(10))
        .expect("runtime failed to shut down after dropping the download");
}
