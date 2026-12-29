use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode, Uri};
use axum::response::Response;
use axum::Router;
use tokio::sync::{oneshot, Notify, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use jyroxa_core::events::EventSender;
use jyroxa_core::{stream_download, Control, Error, ProgressEvent, StreamDownloadResult};

const TEST_TIMEOUT: Duration = Duration::from_secs(8);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(4);

struct Reply {
    status: StatusCode,
    body: String,
    gate: Option<Arc<Semaphore>>,
    retry_after: Option<&'static str>,
}

impl Reply {
    fn body(body: impl Into<String>) -> Self {
        Self {
            status: StatusCode::OK,
            body: body.into(),
            gate: None,
            retry_after: None,
        }
    }

    fn status(status: StatusCode) -> Self {
        Self {
            status,
            ..Self::body("")
        }
    }

    fn gated(mut self, gate: &Arc<Semaphore>) -> Self {
        self.gate = Some(gate.clone());
        self
    }
}

#[derive(Default)]
struct Routes {
    replies: HashMap<String, VecDeque<Arc<Reply>>>,
    requests: HashMap<String, usize>,
}

#[derive(Default)]
struct Fixture {
    routes: Mutex<Routes>,
    requested: Notify,
}

async fn serve(State(fixture): State<Arc<Fixture>>, uri: Uri) -> Response {
    let reply = {
        let mut routes = fixture.routes.lock().unwrap();
        *routes.requests.entry(uri.path().to_owned()).or_default() += 1;
        routes.replies.get_mut(uri.path()).and_then(|replies| {
            if replies.len() > 1 {
                replies.pop_front()
            } else {
                replies.front().cloned()
            }
        })
    };
    fixture.requested.notify_one();
    let Some(reply) = reply else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap();
    };
    if let Some(gate) = &reply.gate {
        timeout(TEST_TIMEOUT, gate.acquire())
            .await
            .expect("fixture response gate timed out")
            .unwrap()
            .forget();
    }
    let mut response = Response::builder().status(reply.status);
    if let Some(delay) = reply.retry_after {
        response = response.header(header::RETRY_AFTER, delay);
    }
    response.body(Body::from(reply.body.clone())).unwrap()
}

struct Server {
    base: String,
    fixture: Arc<Fixture>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl Server {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Arc::new(Fixture::default());
        let router = Router::new().fallback(serve).with_state(fixture.clone());
        let (shutdown, signal) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = signal.await;
                })
                .await
                .unwrap();
        });
        Self {
            base,
            fixture,
            shutdown: Some(shutdown),
            task,
        }
    }

    fn set(&self, path: &str, replies: impl IntoIterator<Item = Reply>) {
        self.fixture
            .routes
            .lock()
            .unwrap()
            .replies
            .insert(path.to_owned(), replies.into_iter().map(Arc::new).collect());
    }

    fn playlist(&self, paths: &[&str]) {
        let mut body = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
        for path in paths {
            body.push_str(&format!("#EXTINF:1,\n{path}\n"));
        }
        body.push_str("#EXT-X-ENDLIST\n");
        self.set("/stream.m3u8", [Reply::body(body)]);
    }

    fn requests(&self, path: &str) -> usize {
        self.fixture
            .routes
            .lock()
            .unwrap()
            .requests
            .get(path)
            .copied()
            .unwrap_or_default()
    }

    async fn wait_for_request(&self, path: &str) {
        timeout(PROMPT_TIMEOUT, async {
            while self.requests(path) == 0 {
                self.fixture.requested.notified().await;
            }
        })
        .await
        .expect("expected segment request");
    }

    async fn download(
        &self,
        manifest: &str,
        output: &Path,
        connections: usize,
        events: Option<EventSender>,
        control: Control,
    ) -> Result<StreamDownloadResult, Error> {
        timeout(
            TEST_TIMEOUT,
            stream_download(
                &format!("{}{manifest}", self.base),
                output,
                HashMap::from([("Cookie".to_owned(), "fixture-cookie-secret".to_owned())]),
                connections,
                events,
                control,
            ),
        )
        .await
        .expect("stream download timed out")
    }

    async fn hls(&self, output: &Path) -> Result<StreamDownloadResult, Error> {
        self.download("/stream.m3u8", output, 1, None, Control::new())
            .await
    }

    async fn stop(mut self) {
        self.shutdown.take().unwrap().send(()).unwrap();
        timeout(TEST_TIMEOUT, &mut self.task)
            .await
            .expect("fixture shutdown timed out")
            .unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn cache_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_os_string();
    name.push(".jxstream");
    name.into()
}

fn lock_path(output: &Path) -> PathBuf {
    let mut lock = cache_path(output).into_os_string();
    lock.push(".lock");
    lock.into()
}

fn assert_lock_removed(output: &Path) {
    assert_eq!(
        fs::symlink_metadata(lock_path(output)).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

fn cache_generation(output: &Path) -> PathBuf {
    let entries: Vec<_> = fs::read_dir(cache_path(output))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 1);
    entries.into_iter().next().unwrap()
}

#[tokio::test]
async fn hls_merges_in_playlist_order_and_replaces_output() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    fs::write(&output, b"previous output").unwrap();
    fs::write(lock_path(&output), b"").unwrap();
    let first = Arc::new(Semaphore::new(0));
    server.playlist(&["/a", "/b", "/c"]);
    server.set("/a", [Reply::body("first").gated(&first)]);
    server.set("/b", [Reply::body("second")]);
    server.set("/c", [Reply::body("third")]);

    let (result, ()) = tokio::join!(
        server.download("/stream.m3u8", &output, 2, None, Control::new()),
        async {
            // Segment C only starts after B has finished while A is gated.
            server.wait_for_request("/c").await;
            first.add_permits(1);
        },
    );
    server.stop().await;

    let result = result.unwrap();
    assert_eq!(result.output, output);
    assert_eq!(result.total_size, 16);
    assert_eq!(fs::read(&output).unwrap(), b"firstsecondthird");
    assert!(!cache_path(&output).exists());
    assert_lock_removed(&output);
}

#[cfg(unix)]
#[tokio::test]
async fn release_preserves_a_replacement_lock_file() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    let lock = lock_path(&output);
    let gate = Arc::new(Semaphore::new(0));
    server.playlist(&["/a"]);
    server.set("/a", [Reply::body("stream").gated(&gate)]);

    let (result, ()) = tokio::join!(server.hls(&output), async {
        server.wait_for_request("/a").await;
        fs::remove_file(&lock).unwrap();
        fs::write(&lock, b"").unwrap();
        gate.add_permits(1);
    });
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 6);
    assert_eq!(fs::read(&lock).unwrap(), b"");
    assert!(!cache_path(&output).exists());
}

#[tokio::test]
async fn published_stream_succeeds_if_cache_cleanup_fails() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    let gate = Arc::new(Semaphore::new(0));
    server.playlist(&["/a"]);
    server.set("/a", [Reply::body("stream").gated(&gate)]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let (result, unrelated) = tokio::join!(
        server.download("/stream.m3u8", &output, 1, Some(tx), Control::new()),
        async {
            server.wait_for_request("/a").await;
            let unrelated = cache_generation(&output).join("keep.txt");
            fs::write(&unrelated, b"keep").unwrap();
            gate.add_permits(1);
            unrelated
        },
    );
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 6);
    assert_eq!(fs::read(&output).unwrap(), b"stream");
    assert_eq!(fs::read(unrelated).unwrap(), b"keep");
    assert!(matches!(
        std::iter::from_fn(|| rx.try_recv().ok()).last(),
        Some(ProgressEvent::Progress {
            downloaded: 6,
            status,
            ..
        }) if status.as_deref() == Some("completed")
    ));
}

#[tokio::test]
async fn failed_hls_preserves_output_and_resumes_only_missing_segments() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    fs::write(&output, b"existing").unwrap();
    server.playlist(&["/prefix?token=fixture-url-secret", "/tail", "/last"]);
    server.set("/prefix", [Reply::body("prefix")]);
    server.set("/last", [Reply::body("last")]);

    let result = server.hls(&output).await;
    assert!(matches!(result, Err(Error::Status(404))));
    assert_eq!(server.requests("/tail"), 1);
    assert_eq!(server.requests("/last"), 0);
    assert_eq!(fs::read(&output).unwrap(), b"existing");
    assert_lock_removed(&output);
    let generation = cache_generation(&output);
    let record = fs::read(generation.join("0.seg")).unwrap();
    assert!(record.ends_with(b"prefix"));
    for secret in ["fixture-url-secret", "fixture-cookie-secret"] {
        assert!(!generation.to_string_lossy().contains(secret));
        assert!(!String::from_utf8_lossy(&record).contains(secret));
    }

    server.set("/tail", [Reply::body("tail")]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let result = server
        .download("/stream.m3u8", &output, 1, Some(tx), Control::new())
        .await;
    assert_eq!(server.requests("/prefix"), 1);
    assert_eq!(server.requests("/tail"), 2);
    assert_eq!(server.requests("/last"), 1);
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 14);
    assert_eq!(fs::read(&output).unwrap(), b"prefixtaillast");
    assert!(matches!(
        rx.try_recv().unwrap(),
        ProgressEvent::Started {
            resumed_from: 6,
            ..
        }
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ProgressEvent::Progress { downloaded: 6, .. }
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ProgressEvent::Progress { downloaded: 10, .. }
    ));
    assert!(!cache_path(&output).exists());
}

#[tokio::test]
async fn resume_refetches_corrupt_and_truncated_records() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    server.playlist(&["/a", "/b", "/c", "/d"]);
    server.set("/a", [Reply::body("aaaa")]);
    server.set("/b", [Reply::body("bbbb")]);
    server.set("/c", [Reply::body("cccc")]);
    assert!(matches!(server.hls(&output).await, Err(Error::Status(404))));

    let generation = cache_generation(&output);
    let corrupt = generation.join("0.seg");
    let mut bytes = fs::read(&corrupt).unwrap();
    *bytes.last_mut().unwrap() = b'x';
    fs::write(corrupt, bytes).unwrap();
    let truncated = generation.join("1.seg");
    let mut bytes = fs::read(&truncated).unwrap();
    bytes.pop();
    fs::write(truncated, bytes).unwrap();

    server.set("/d", [Reply::body("dddd")]);
    let result = server.hls(&output).await;
    assert_eq!(server.requests("/a"), 2);
    assert_eq!(server.requests("/b"), 2);
    assert_eq!(server.requests("/c"), 1);
    assert_eq!(server.requests("/d"), 2);
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 16);
    assert_eq!(fs::read(&output).unwrap(), b"aaaabbbbccccdddd");
    assert!(!cache_path(&output).exists());
}

#[tokio::test]
async fn changed_manifest_refetches_even_an_unchanged_segment_url() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    server.playlist(&["/a", "/old"]);
    server.set("/a", [Reply::body("old-a")]);
    assert!(matches!(server.hls(&output).await, Err(Error::Status(404))));

    server.playlist(&["/a", "/new"]);
    server.set("/a", [Reply::body("new-a")]);
    server.set("/new", [Reply::body("new-b")]);
    let result = server.hls(&output).await;
    assert_eq!(server.requests("/a"), 2);
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 10);
    assert_eq!(fs::read(&output).unwrap(), b"new-anew-b");
    assert!(!cache_path(&output).exists());
}

#[tokio::test]
async fn retries_transient_statuses_and_honors_retry_after() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    server.playlist(&["/busy"]);
    server.set(
        "/busy",
        [
            Reply::status(StatusCode::REQUEST_TIMEOUT),
            Reply::status(StatusCode::SERVICE_UNAVAILABLE),
            Reply::body("ready"),
        ],
    );
    server.hls(&output).await.unwrap();
    assert_eq!(server.requests("/busy"), 3);

    let second = dir.path().join("next.ts");
    server.playlist(&["/throttled"]);
    server.set(
        "/throttled",
        [
            Reply {
                retry_after: Some("1"),
                ..Reply::status(StatusCode::TOO_MANY_REQUESTS)
            },
            Reply::body("ready"),
        ],
    );
    let start = std::time::Instant::now();
    let result = server.hls(&second).await;
    assert!(start.elapsed() >= Duration::from_secs(1));
    assert_eq!(server.requests("/throttled"), 2);
    server.stop().await;
    assert_eq!(result.unwrap().total_size, 5);
}

#[tokio::test]
async fn long_retry_after_stops_without_retrying_and_preserves_cache() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    server.playlist(&["/saved", "/throttled"]);
    server.set("/saved", [Reply::body("saved")]);
    server.set(
        "/throttled",
        [Reply {
            retry_after: Some("120"),
            ..Reply::status(StatusCode::TOO_MANY_REQUESTS)
        }],
    );

    let result = timeout(PROMPT_TIMEOUT, server.hls(&output))
        .await
        .expect("long Retry-After should return promptly");
    assert_eq!(server.requests("/saved"), 1);
    assert_eq!(server.requests("/throttled"), 1);
    server.stop().await;

    assert!(matches!(result, Err(Error::Status(429))));
    let record = fs::read(cache_generation(&output).join("0.seg")).unwrap();
    assert!(record.ends_with(b"saved"));
    assert!(!output.exists());
}

#[tokio::test]
async fn failure_stops_other_workers_and_keeps_saved_segments() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    let stalled = Arc::new(Semaphore::new(0));
    let failing = Arc::new(Semaphore::new(0));
    server.playlist(&["/saved", "/stalled", "/missing", "/queued"]);
    server.set("/saved", [Reply::body("saved")]);
    server.set("/stalled", [Reply::body("slow").gated(&stalled)]);
    server.set(
        "/missing",
        [Reply::status(StatusCode::NOT_FOUND).gated(&failing)],
    );

    let (result, ()) = tokio::join!(
        timeout(
            PROMPT_TIMEOUT,
            server.download("/stream.m3u8", &output, 2, None, Control::new())
        ),
        async {
            server.wait_for_request("/missing").await;
            failing.add_permits(1);
        },
    );
    stalled.add_permits(1);
    assert_eq!(server.requests("/missing"), 1);
    assert_eq!(server.requests("/queued"), 0);
    server.stop().await;

    assert!(matches!(result.unwrap(), Err(Error::Status(404))));
    assert!(cache_generation(&output).join("0.seg").exists());
    assert!(!output.exists());
}

#[tokio::test]
async fn cancellation_stops_workers_and_cleans_only_its_cache() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    let sibling = output.with_extension("mkv");
    fs::write(&output, b"existing").unwrap();
    let stalled = Arc::new(Semaphore::new(0));
    server.playlist(&["/saved", "/stalled", "/queued"]);
    server.set("/saved", [Reply::body("saved")]);
    server.set("/stalled", [Reply::body("slow").gated(&stalled)]);
    server.set("/other.m3u8", [Reply::body("#EXTM3U\n/other\n")]);
    server.set("/other", [Reply::body("other")]);

    let control = Control::new();
    let (result, ()) = tokio::join!(
        timeout(
            PROMPT_TIMEOUT,
            server.download("/stream.m3u8", &output, 1, None, control.clone())
        ),
        async {
            server.wait_for_request("/stalled").await;
            let generation = cache_generation(&output);
            assert!(matches!(server.hls(&output).await, Err(Error::Io(_))));
            server
                .download("/other.m3u8", &sibling, 1, None, Control::new())
                .await
                .unwrap();
            assert!(generation.join("0.seg").exists());
            control.pause();
            control.cancel();
        },
    );
    stalled.add_permits(1);
    assert_eq!(server.requests("/stream.m3u8"), 1);
    assert_eq!(server.requests("/queued"), 0);
    server.stop().await;

    assert!(matches!(result.unwrap(), Err(Error::Cancelled)));
    assert_eq!(fs::read(&output).unwrap(), b"existing");
    assert_eq!(fs::read(&sibling).unwrap(), b"other");
    assert!(!cache_path(&output).exists());
    assert_lock_removed(&output);
    assert_lock_removed(&sibling);
}

#[tokio::test]
async fn failed_publication_preserves_the_cache_and_destination() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    fs::create_dir(&output).unwrap();
    fs::write(output.join("keep.txt"), b"keep").unwrap();
    server.playlist(&["/a"]);
    server.set("/a", [Reply::body("stream")]);
    assert!(matches!(server.hls(&output).await, Err(Error::Io(_))));
    assert_eq!(fs::read(output.join("keep.txt")).unwrap(), b"keep");
    assert!(cache_generation(&output).join("0.seg").exists());

    fs::rename(&output, dir.path().join("original-output")).unwrap();
    server.hls(&output).await.unwrap();
    assert_eq!(server.requests("/a"), 1);
    server.stop().await;
    assert_eq!(fs::read(&output).unwrap(), b"stream");
    assert!(!cache_path(&output).exists());
}

#[tokio::test]
async fn unrelated_cache_content_is_preserved() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    server.playlist(&["/a", "/missing"]);
    server.set("/a", [Reply::body("a")]);
    assert!(matches!(server.hls(&output).await, Err(Error::Status(404))));
    let unrelated = cache_generation(&output).join("keep.txt");
    fs::write(&unrelated, b"unrelated file").unwrap();

    server.playlist(&["/a"]);
    assert!(matches!(
        server.hls(&output).await,
        Err(Error::UnsafeResume(_))
    ));
    assert_eq!(server.requests("/a"), 1);
    server.stop().await;
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated file");
    assert!(!output.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_symlinked_cache_entries() {
    use std::os::unix::fs::symlink;

    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.ts");
    let outside = dir.path().join("outside");
    fs::write(&outside, b"outside cache").unwrap();
    server.playlist(&["/a", "/missing"]);
    server.set("/a", [Reply::body("a")]);
    assert!(matches!(server.hls(&output).await, Err(Error::Status(404))));
    let cached = cache_generation(&output).join("0.seg");
    fs::remove_file(&cached).unwrap();
    symlink(&outside, &cached).unwrap();

    assert!(matches!(
        server.hls(&output).await,
        Err(Error::UnsafeResume(_))
    ));
    assert_eq!(server.requests("/a"), 1);
    server.stop().await;
    assert_eq!(fs::read(&outside).unwrap(), b"outside cache");
    assert!(fs::symlink_metadata(&cached).unwrap().is_symlink());
}

#[tokio::test]
async fn dash_download_includes_initialization_before_media() {
    let server = Server::start().await;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out.m4s");
    server.set(
        "/stream.mpd",
        [Reply::body(
            r#"<MPD><Period><AdaptationSet mimeType="video/mp4">
<Representation id="video" bandwidth="1000">
<SegmentTemplate media="/seg-$Number$.m4s" initialization="/init.m4s" startNumber="3"/>
</Representation></AdaptationSet></Period></MPD>"#,
        )],
    );
    server.set("/init.m4s", [Reply::body("init")]);
    server.set("/seg-3.m4s", [Reply::body("media")]);
    let result = server
        .download("/stream.mpd", &output, 2, None, Control::new())
        .await;
    server.stop().await;

    assert_eq!(result.unwrap().total_size, 9);
    assert_eq!(fs::read(&output).unwrap(), b"initmedia");
    assert!(!cache_path(&output).exists());
    assert_lock_removed(&output);
}
