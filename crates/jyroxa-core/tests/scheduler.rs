//! Scheduler tests against a loopback server without range support.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Method};
use axum::{routing::get, Router};
use jyroxa_core::queue::TaskOutcome;
use jyroxa_core::{
    DownloadConfig, DownloadRequest, Downloader, Error, HostStats, ProgressEvent, QueueConfig,
    Scheduler, TaskId, TaskPriority, TaskSpec,
};
use tokio::sync::{mpsc, Notify};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);
const CONTENT: &str = "scheduler fixture";

#[derive(Default)]
struct ServerState {
    requests: Mutex<Vec<String>>,
    blocking_started: Notify,
    release_blocking: Notify,
}

async fn serve_file(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> &'static str {
    let blocking =
        name == "blocking.bin" && method == Method::GET && !headers.contains_key(header::RANGE);
    state.requests.lock().unwrap().push(name);
    if blocking {
        state.blocking_started.notify_one();
        state.release_blocking.notified().await;
    }
    CONTENT
}

struct TestQueue {
    scheduler: Scheduler,
    server: Arc<ServerState>,
    addr: SocketAddr,
    dir: tempfile::TempDir,
}

impl TestQueue {
    async fn new() -> Self {
        let server = Arc::new(ServerState::default());
        let app = Router::new()
            .route("/:name", get(serve_file))
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let downloader = Downloader::new(DownloadConfig::default())
            .unwrap()
            .with_host_stats(Arc::new(HostStats::in_memory()));
        Self {
            scheduler: Scheduler::new(Arc::new(downloader), QueueConfig { max_concurrent: 1 }),
            server,
            addr,
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn task(&self, name: &str) -> TaskSpec {
        TaskSpec::new(DownloadRequest::new(
            format!("http://{}/{name}", self.addr),
            self.dir.path().join(name),
        ))
    }

    fn assert_unstarted(&self, name: &str) {
        assert!(!self
            .server
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|request| request == name));
        assert!(!self.dir.path().join(name).exists());
    }

    fn assert_downloaded(&self, name: &str) {
        assert_eq!(
            std::fs::read(self.dir.path().join(name)).unwrap(),
            CONTENT.as_bytes()
        );
    }

    fn assert_outcomes(&self, outcomes: &[TaskOutcome], ids: &[TaskId]) {
        assert_eq!(outcomes.iter().map(|task| task.id).collect::<Vec<_>>(), ids);
        for &id in ids {
            assert!(self.scheduler.control(id).is_none());
        }
    }
}

async fn wait_for_ready_download(events: &mut mpsc::UnboundedReceiver<(TaskId, ProgressEvent)>) {
    timeout(WAIT, async {
        while let Some((id, event)) = events.recv().await {
            assert_eq!(id, 2, "only the ready task may emit events");
            if matches!(event, ProgressEvent::Completed { .. }) {
                return;
            }
        }
        panic!("progress channel closed before the ready task completed");
    })
    .await
    .expect("the ready task should complete while the first task waits");
}

#[tokio::test]
async fn future_task_leaves_slot_free_and_can_be_cancelled_before_start_at() {
    let queue = TestQueue::new().await;
    let start_at = SystemTime::now() + Duration::from_secs(120);
    let specs = vec![
        queue.task("scheduled.bin").start_at(start_at),
        queue.task("ready.bin"),
    ];
    let (tx, mut events) = mpsc::unbounded_channel();
    let run = queue.scheduler.run(specs, Some(tx));
    tokio::pin!(run);
    assert!(futures::poll!(&mut run).is_pending());

    wait_for_ready_download(&mut events).await;
    queue.assert_downloaded("ready.bin");
    assert!(SystemTime::now() < start_at);
    queue.assert_unstarted("scheduled.bin");

    queue.scheduler.control(1).unwrap().cancel();
    let outcomes = timeout(WAIT, run)
        .await
        .expect("cancel should interrupt the start-at wait");
    queue.assert_outcomes(&outcomes, &[1, 2]);
    assert!(matches!(outcomes[0].result, Err(Error::Cancelled)));
    assert!(outcomes[1].result.is_ok());
    queue.assert_unstarted("scheduled.bin");
    while let Some((id, _)) = timeout(WAIT, events.recv()).await.unwrap() {
        assert_eq!(id, 2);
    }
}

#[tokio::test]
async fn cancelling_a_task_queued_for_a_slot_does_not_start_it() {
    let queue = TestQueue::new().await;
    let specs = vec![
        queue.task("blocking.bin").priority(TaskPriority::High),
        queue.task("cancelled.bin"),
        queue.task("ready.bin").priority(TaskPriority::Low),
    ];
    let (tx, mut events) = mpsc::unbounded_channel();
    let run = queue.scheduler.run(specs, Some(tx));
    tokio::pin!(run);
    assert!(futures::poll!(&mut run).is_pending());

    timeout(WAIT, queue.server.blocking_started.notified())
        .await
        .expect("the first download should hold the slot");
    queue.assert_unstarted("cancelled.bin");
    queue.scheduler.control(2).unwrap().cancel();
    queue.server.release_blocking.notify_one();

    let outcomes = timeout(WAIT, run)
        .await
        .expect("other downloads should complete");
    queue.assert_outcomes(&outcomes, &[1, 2, 3]);
    assert!(outcomes[0].result.is_ok());
    assert!(matches!(outcomes[1].result, Err(Error::Cancelled)));
    assert!(outcomes[2].result.is_ok());
    queue.assert_unstarted("cancelled.bin");
    queue.assert_downloaded("ready.bin");
    while let Some((id, _)) = timeout(WAIT, events.recv()).await.unwrap() {
        assert_ne!(id, 2);
    }
}

#[tokio::test]
async fn task_paused_before_start_leaves_slot_free_until_resumed() {
    let queue = TestQueue::new().await;
    let specs = vec![queue.task("paused.bin"), queue.task("ready.bin")];
    let (tx, mut events) = mpsc::unbounded_channel();
    let run = queue.scheduler.run(specs, Some(tx));
    tokio::pin!(run);
    // Register controls before the spawned workers are polled on this runtime.
    assert!(futures::poll!(&mut run).is_pending());
    let control = queue.scheduler.control(1).unwrap();
    control.pause();

    wait_for_ready_download(&mut events).await;
    queue.assert_unstarted("paused.bin");
    control.resume();

    let outcomes = timeout(WAIT, run)
        .await
        .expect("the resumed task should complete");
    queue.assert_outcomes(&outcomes, &[1, 2]);
    assert!(outcomes.iter().all(|task| task.result.is_ok()));
    queue.assert_downloaded("paused.bin");
}
