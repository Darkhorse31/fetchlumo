//! Download queue and scheduler.
//!
//! Runs multiple downloads with a cap on concurrency, honouring per-task
//! priority and an optional "start at" wall-clock time. Every task gets a
//! [`Control`] handle (pause/resume/cancel) and progress events are forwarded
//! tagged with the originating [`TaskId`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::download::{Cmd, Control, DownloadOutcome, DownloadRequest, Downloader, RefreshFn};
use crate::error::{Error, Result};
use crate::events::ProgressEvent;

/// Identifier assigned to each queued task.
pub type TaskId = u64;

/// Task priority. Higher priority tasks start first when slots free up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskPriority {
    Low,
    #[default]
    Normal,
    High,
}

/// A single unit of scheduled work.
pub struct TaskSpec {
    pub request: DownloadRequest,
    pub priority: TaskPriority,
    /// Do not start before this wall-clock time.
    pub start_at: Option<SystemTime>,
    /// Optional per-task link refresher.
    pub refresher: Option<RefreshFn>,
}

impl TaskSpec {
    pub fn new(request: DownloadRequest) -> Self {
        TaskSpec {
            request,
            priority: TaskPriority::Normal,
            start_at: None,
            refresher: None,
        }
    }
    pub fn priority(mut self, p: TaskPriority) -> Self {
        self.priority = p;
        self
    }
    pub fn start_at(mut self, t: SystemTime) -> Self {
        self.start_at = Some(t);
        self
    }
}

/// Scheduler configuration.
#[derive(Debug, Clone)]
pub struct QueueConfig {
    pub max_concurrent: usize,
}

impl Default for QueueConfig {
    fn default() -> Self {
        QueueConfig { max_concurrent: 3 }
    }
}

/// Outcome of a single scheduled task.
pub struct TaskOutcome {
    pub id: TaskId,
    pub result: Result<DownloadOutcome>,
}

/// The scheduler. Shares one [`Downloader`] (and thus its client, global limiter
/// and host-tuning memory) across every task.
pub struct Scheduler {
    downloader: Arc<Downloader>,
    config: QueueConfig,
    next_id: AtomicU64,
    controls: Mutex<HashMap<TaskId, Control>>,
}

/// Decide execution order: highest priority first, stable within a priority.
pub fn order_indices(specs: &[TaskSpec]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..specs.len()).collect();
    idx.sort_by(|&a, &b| specs[b].priority.cmp(&specs[a].priority).then(a.cmp(&b)));
    idx
}

async fn acquire_download_slot<'a>(
    semaphore: &'a Semaphore,
    control: &Control,
    start_at: Option<SystemTime>,
) -> Result<SemaphorePermit<'a>> {
    let mut changes = control.subscribe();
    let start_delay = || {
        start_at
            .and_then(|when| when.duration_since(SystemTime::now()).ok())
            .filter(|delay| !delay.is_zero())
    };

    loop {
        let command = *changes.borrow_and_update();
        match command {
            Cmd::Cancelled => return Err(Error::Cancelled),
            Cmd::Paused => {
                let _ = changes.changed().await;
                continue;
            }
            Cmd::Run => {}
        }

        if let Some(delay) = start_delay() {
            tokio::select! {
                _ = changes.changed() => {},
                _ = tokio::time::sleep(delay) => {},
            }
            continue;
        }

        let permit = tokio::select! {
            biased;
            _ = changes.wait_for(|cmd| *cmd != Cmd::Run) => continue,
            permit = semaphore.acquire() => permit.expect("semaphore not closed"),
        };

        // Recheck eligibility after acquiring the slot. The control or wall clock
        // may have changed while the task was waiting for a permit.
        match *changes.borrow() {
            Cmd::Cancelled => return Err(Error::Cancelled),
            Cmd::Run if start_delay().is_none() => return Ok(permit),
            _ => {}
        }
    }
}

impl Scheduler {
    pub fn new(downloader: Arc<Downloader>, config: QueueConfig) -> Self {
        Scheduler {
            downloader,
            config,
            next_id: AtomicU64::new(1),
            controls: Mutex::new(HashMap::new()),
        }
    }

    /// Fetch the control handle for a task (for pause/resume/cancel from a UI).
    pub fn control(&self, id: TaskId) -> Option<Control> {
        self.controls.lock().unwrap().get(&id).cloned()
    }

    /// Run all tasks to completion, returning per-task outcomes ordered by id.
    ///
    /// `events`, if provided, receives every [`ProgressEvent`] tagged with the
    /// task id that produced it.
    pub async fn run(
        &self,
        specs: Vec<TaskSpec>,
        events: Option<tokio::sync::mpsc::UnboundedSender<(TaskId, ProgressEvent)>>,
    ) -> Vec<TaskOutcome> {
        let order = order_indices(&specs);
        let semaphore = Arc::new(Semaphore::new(self.config.max_concurrent.max(1)));

        // Assign ids in submission order for stable reporting.
        let ids: Vec<TaskId> = specs
            .iter()
            .map(|_| self.next_id.fetch_add(1, Ordering::Relaxed))
            .collect();

        // Register controls up front so a UI can act on a queued (not-yet-started) task.
        {
            let mut map = self.controls.lock().unwrap();
            for id in &ids {
                map.insert(*id, Control::new());
            }
        }

        let mut specs: Vec<Option<TaskSpec>> = specs.into_iter().map(Some).collect();
        let mut set = tokio::task::JoinSet::new();

        for pos in order {
            let id = ids[pos];
            let spec = specs[pos].take().unwrap();
            let control = self.control(id).unwrap();
            let downloader = self.downloader.clone();
            let sem = semaphore.clone();
            let events = events.clone();

            set.spawn(async move {
                let _permit = match acquire_download_slot(&sem, &control, spec.start_at).await {
                    Ok(permit) => permit,
                    Err(error) => {
                        return TaskOutcome {
                            id,
                            result: Err(error),
                        }
                    }
                };

                // Forward per-task events tagged with the id.
                let per_task_tx = events.as_ref().map(|agg| {
                    let (tx, mut rx) = crate::events::channel();
                    let agg = agg.clone();
                    tokio::spawn(async move {
                        while let Some(ev) = rx.recv().await {
                            let _ = agg.send((id, ev));
                        }
                    });
                    tx
                });

                let result = downloader
                    .download(spec.request, per_task_tx, control, spec.refresher)
                    .await;
                TaskOutcome { id, result }
            });
        }

        let mut outcomes = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok(outcome) = joined {
                outcomes.push(outcome);
            }
        }

        // Clean up controls.
        {
            let mut map = self.controls.lock().unwrap();
            for id in &ids {
                map.remove(id);
            }
        }

        outcomes.sort_by_key(|o| o.id);
        outcomes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(p: TaskPriority) -> TaskSpec {
        TaskSpec::new(DownloadRequest::new("https://x.test/f.bin", "f.bin")).priority(p)
    }

    #[test]
    fn priority_ordering_high_first_stable() {
        let specs = vec![
            spec(TaskPriority::Normal),
            spec(TaskPriority::High),
            spec(TaskPriority::Low),
            spec(TaskPriority::High),
        ];
        // High tasks (indices 1 and 3) first in submission order, then normal, then low.
        assert_eq!(order_indices(&specs), vec![1, 3, 0, 2]);
    }

    #[test]
    fn priority_enum_order() {
        assert!(TaskPriority::High > TaskPriority::Normal);
        assert!(TaskPriority::Normal > TaskPriority::Low);
    }

    #[tokio::test]
    async fn cancelling_a_permit_waiter_finishes_before_the_permit_is_released() {
        let semaphore = Semaphore::new(1);
        let _held_permit = semaphore.try_acquire().unwrap();
        let control = Control::new();
        let waiting = acquire_download_slot(&semaphore, &control, None);
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());

        control.cancel();
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await;
        assert!(matches!(result, Ok(Err(Error::Cancelled))));
    }
}
