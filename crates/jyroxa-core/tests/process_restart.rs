//! Kill a live download process and prove that a new process reuses its checkpoint.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::{routing::get, Router};
use bytes::Bytes;
use futures::StreamExt;
use jyroxa_core::{
    Control, DownloadConfig, DownloadRequest, DownloadState, Downloader, HostStats, ProgressEvent,
};
use sha2::{Digest, Sha256};

const SIZE: usize = 8 * 1024 * 1024;
const PREFIX: usize = SIZE / 2;
const ETAG: &str = "\"restart-fixture\"";
const CHILD_DIR: &str = "JYROXA_TEST_PROCESS_RESTART_DIR";
const CHILD_URL: &str = "JYROXA_TEST_PROCESS_RESTART_URL";

#[derive(Debug, PartialEq, Eq)]
struct RecordedRequest {
    range: String,
    if_range: Option<String>,
}

#[derive(Clone)]
struct Fixture {
    payload: Bytes,
    interrupted: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

async fn serve(State(fixture): State<Fixture>, headers: HeaderMap) -> Response {
    let range = headers[header::RANGE].to_str().unwrap();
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
    fixture.requests.lock().unwrap().push(RecordedRequest {
        range: range.to_owned(),
        if_range: headers
            .get(header::IF_RANGE)
            .map(|tag| tag.to_str().unwrap().to_owned()),
    });
    let body = if fixture.interrupted.load(Ordering::Acquire) {
        let first = fixture
            .payload
            .slice(start..(end + 1).min(PREFIX).max(start));
        Body::from_stream(
            futures::stream::iter([Ok::<_, std::io::Error>(first)])
                .chain(futures::stream::pending()),
        )
    } else {
        Body::from(fixture.payload.slice(start..end + 1))
    };
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::ETAG, ETAG)
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{SIZE}"))
        .body(body)
        .unwrap()
}

struct DownloadChild {
    process: Child,
    log: PathBuf,
}

impl DownloadChild {
    fn start(dir: &Path, url: &str, label: &str) -> Self {
        let log = dir.join(format!("{label}.log"));
        let sink = File::create(&log).unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--ignored", "--exact", "download_child", "--nocapture"])
            .env(CHILD_DIR, dir)
            .env(CHILD_URL, url)
            .stdin(Stdio::null())
            .stdout(sink.try_clone().unwrap())
            .stderr(sink);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        Self {
            process: command.spawn().unwrap(),
            log,
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for DownloadChild {
    fn drop(&mut self) {
        // This handle is for the fixture spawned by this test alone.
        if self.process.try_wait().ok().flatten().is_none() {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}

#[test]
#[ignore = "invoked in an isolated child process by the restart trial"]
fn download_child() {
    let Some(dir) = std::env::var_os(CHILD_DIR).map(PathBuf::from) else {
        return;
    };
    let url = std::env::var(CHILD_URL).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let engine = Downloader::new(DownloadConfig {
            autotune: false,
            read_timeout: Duration::from_secs(30),
            tune_interval: Duration::from_millis(50),
            ..DownloadConfig::default()
        })
        .unwrap()
        .with_host_stats(Arc::new(HostStats::with_file(dir.join("hosts.json"))));
        let mut req = DownloadRequest::new(url, dir.join("payload.bin")).connections(1);
        req.autotune = false;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let outcome = engine
            .download(req, Some(tx), Control::new(), None)
            .await
            .unwrap();
        while let Ok(event) = rx.try_recv() {
            match event {
                ProgressEvent::Started { resumed_from, .. } => {
                    println!("resumed_from={resumed_from}")
                }
                ProgressEvent::Completed { .. } => println!("completed_event"),
                _ => {}
            }
        }
        println!("resumed={}", outcome.resumed);
    });
}

#[tokio::test]
async fn process_kill_preserves_committed_bytes_and_resumes_in_a_new_process() {
    let payload = Bytes::from(
        (0..SIZE)
            .map(|i| ((i ^ (i >> 8) ^ (i >> 21)) % 251) as u8)
            .collect::<Vec<_>>(),
    );
    let expected = Sha256::digest(&payload);
    let fixture = Fixture {
        payload,
        interrupted: Arc::new(AtomicBool::new(false)),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/file", get(serve))
        .with_state(fixture.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    for trial in 1..=10 {
        fixture.interrupted.store(true, Ordering::Release);
        fixture.requests.lock().unwrap().clear();
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        let path = DownloadState::state_path(&output);
        let mut first = DownloadChild::start(dir.path(), &url, "interrupted");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                assert!(
                    first.process.try_wait().unwrap().is_none(),
                    "trial {trial}: child exited early: {}",
                    first.log()
                );
                if let Some(state) = DownloadState::load(&path).unwrap() {
                    if state.bytes_downloaded() > 0 {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "trial {trial}: stalled before nonzero checkpoint: {}",
                first.log()
            )
        });
        first.process.kill().unwrap();
        assert!(!first.process.wait().unwrap().success());
        assert!(!first.log().contains("completed_event"));
        let committed = DownloadState::load(&path).unwrap().unwrap();
        let saved = committed.bytes_downloaded() as usize;
        assert!((1..=PREFIX).contains(&saved));
        assert!(!committed.is_complete());
        assert_eq!(
            &std::fs::read(&output).unwrap()[..saved],
            &fixture.payload[..saved]
        );
        // Recreate the byte-identical candidate observed on Android after
        // reboot. Both paths belong to this fixture and its writer has exited.
        let candidate = dir.path().join("payload.bin.jxstate.tmp");
        std::fs::copy(&path, &candidate).unwrap();

        fixture.interrupted.store(false, Ordering::Release);
        fixture.requests.lock().unwrap().clear();
        let mut second = DownloadChild::start(dir.path(), &url, "restarted");
        let status = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(status) = second.process.try_wait().unwrap() {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("trial {trial}: restart hung: {}", second.log()));
        let log = second.log();
        assert!(status.success(), "trial {trial}: {log}");
        assert!(
            log.lines()
                .any(|line| line == format!("resumed_from={saved}")),
            "{log}"
        );
        assert!(log.lines().any(|line| line == "resumed=true"), "{log}");
        assert_eq!(
            log.lines()
                .filter(|&line| line == "completed_event")
                .count(),
            1,
            "{log}"
        );
        assert_eq!(Sha256::digest(std::fs::read(&output).unwrap()), expected);
        assert!(!path.exists());
        assert!(!candidate.exists());
        let requests = fixture.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.if_range.is_some())
                .collect::<Vec<_>>(),
            vec![&RecordedRequest {
                range: format!("bytes={saved}-{}", SIZE - 1),
                if_range: Some(ETAG.to_owned()),
            }],
        );
        println!(
            "trial={trial} committed_bytes={saved} restarted_payload_bytes={} sha256={expected:x}",
            SIZE - saved
        );
    }
    server.abort();
}
