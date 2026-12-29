use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use librqbit::ManagedTorrentHandle;
use serde::{Deserialize, Serialize};

use super::config::TorrentTuning;
use crate::error::{Error, Result};

const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(5);

pub(super) fn should_stop_seeding(
    tuning: &TorrentTuning,
    finished: bool,
    uploaded: u64,
    downloaded: u64,
    elapsed_secs: u64,
) -> bool {
    finished
        && (!tuning.allow_seeding
            || (tuning.ratio_limit > 0.0
                && downloaded > 0
                && uploaded as f64 / downloaded as f64 >= tuning.ratio_limit)
            || (tuning.seed_time_limit_secs > 0 && elapsed_secs >= tuning.seed_time_limit_secs))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SeedTotals {
    uploaded_bytes: u64,
    started_at_unix_ms: Option<u64>,
}

impl SeedTotals {
    fn load(path: &Path) -> Self {
        File::open(path)
            .ok()
            .and_then(|file| serde_json::from_reader(file.take(1024)).ok())
            .unwrap_or_default()
    }

    fn save(self, path: &Path) -> io::Result<()> {
        let temp = path.with_extension(format!("{:016x}.tmp", rand::random::<u64>()));
        let bytes = serde_json::to_vec(&self)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let written = file.write_all(&bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = written.and_then(|()| fs::rename(&temp, path)) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        #[cfg(unix)]
        File::open(path.parent().expect("ledger has a session directory"))?.sync_all()?;
        Ok(())
    }
}

struct SeedEntry {
    totals: SeedTotals,
    persisted: SeedTotals,
    // The managed handle's counter spans live states, but a re-add creates a new handle.
    handle: Option<Weak<dyn Send + Sync>>,
    last_uploaded: u64,
    last_checkpoint: Instant,
}

impl SeedEntry {
    fn load(path: &Path) -> Self {
        let totals = SeedTotals::load(path);
        Self {
            totals,
            persisted: totals,
            handle: None,
            last_uploaded: 0,
            last_checkpoint: Instant::now(),
        }
    }

    fn account(&mut self, handle: Weak<dyn Send + Sync>, uploaded: u64) {
        if !self
            .handle
            .as_ref()
            .is_some_and(|previous| previous.ptr_eq(&handle))
        {
            self.last_uploaded = 0;
            self.handle = Some(handle);
        }
        self.totals.uploaded_bytes = self
            .totals
            .uploaded_bytes
            .saturating_add(uploaded.saturating_sub(self.last_uploaded));
        self.last_uploaded = uploaded;
    }
}

pub(super) struct SeedingLedger {
    directory: PathBuf,
    entries: Mutex<HashMap<String, SeedEntry>>,
    pub(super) pause_lock: tokio::sync::Mutex<()>,
}

impl SeedingLedger {
    pub(super) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            entries: Mutex::default(),
            pause_lock: tokio::sync::Mutex::default(),
        }
    }

    /// Keep checkpoint writes off the async runtime workers used by downloads.
    pub(super) async fn observe(
        self: &Arc<Self>,
        handle: &ManagedTorrentHandle,
        seeding: bool,
        checkpoint: bool,
    ) -> Result<(u64, u64)> {
        let ledger = Arc::clone(self);
        let handle = Arc::clone(handle);
        tokio::task::spawn_blocking(move || ledger.sample(&handle, seeding, checkpoint))
            .await
            .map_err(Error::other)
    }

    // Sample each managed counter once even when the runner and session monitor overlap.
    fn sample(&self, handle: &ManagedTorrentHandle, seeding: bool, checkpoint: bool) -> (u64, u64) {
        let hash = handle.info_hash().as_string();
        let path = self.directory.join(format!("{hash}.seed.json"));
        let mut entries = self.entries.lock().expect("seeding ledger lock poisoned");
        let entry = entries
            .entry(hash)
            .or_insert_with(|| SeedEntry::load(&path));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let identity: Arc<dyn Send + Sync> = handle.clone();
        entry.account(Arc::downgrade(&identity), handle.session_uploaded_bytes());
        let started = seeding && entry.totals.started_at_unix_ms.is_none();
        if started {
            entry.totals.started_at_unix_ms = Some(now);
        }
        if entry.totals != entry.persisted
            && (checkpoint || started || entry.last_checkpoint.elapsed() >= CHECKPOINT_INTERVAL)
        {
            entry.last_checkpoint = Instant::now();
            match entry.totals.save(&path) {
                Ok(()) => entry.persisted = entry.totals,
                Err(error) => {
                    tracing::warn!(?path, %error, "could not save torrent seeding ledger")
                }
            }
        }

        let elapsed = entry
            .totals
            .started_at_unix_ms
            .map_or(0, |start| now.saturating_sub(start) / 1000);
        (entry.totals.uploaded_bytes, elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeding_policy_table() {
        // finished, allowed, ratio cap, time cap, uploaded, downloaded, elapsed, stop
        for (
            finished,
            allow_seeding,
            ratio_limit,
            seed_time_limit_secs,
            uploaded,
            downloaded,
            elapsed,
            stop,
        ) in [
            (false, false, 1.0, 5, 200, 100, 10, false),
            (false, true, 1.0, 5, 200, 100, 10, false),
            (true, false, 0.0, 0, 0, 100, 0, true),
            (true, true, 0.0, 0, 1000, 100, 100, false),
            (true, true, 1.0, 5, 99, 100, 4, false),
            (true, true, 1.0, 5, 100, 100, 4, true),
            (true, true, 1.0, 5, 99, 100, 5, true),
            (true, true, 0.0, 5, 0, 100, 5, true),
            (true, true, 1.0, 0, 100, 0, 5, false),
        ] {
            let tuning = TorrentTuning {
                allow_seeding,
                ratio_limit,
                seed_time_limit_secs,
                ..Default::default()
            };
            assert_eq!(
                should_stop_seeding(&tuning, finished, uploaded, downloaded, elapsed),
                stop
            );
        }
    }

    #[test]
    fn ledger_resumes_without_counting_previous_samples_twice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("torrent.seed.json");
        fs::write(&path, b"invalid JSON").unwrap();
        let mut entry = SeedEntry::load(&path);
        assert_eq!(entry.totals, SeedTotals::default());

        let first: Arc<dyn Send + Sync> = Arc::new(());
        entry.account(Arc::downgrade(&first), 40);
        entry.account(Arc::downgrade(&first), 80);
        entry.account(Arc::downgrade(&first), 80);
        entry.totals.started_at_unix_ms = Some(100);
        entry.totals.save(&path).unwrap();

        let mut resumed = SeedEntry::load(&path);
        let second: Arc<dyn Send + Sync> = Arc::new(());
        resumed.account(Arc::downgrade(&second), 10);
        resumed.account(Arc::downgrade(&second), 22);
        resumed.account(Arc::downgrade(&second), 22);
        resumed.totals.save(&path).unwrap();
        assert_eq!(
            SeedTotals::load(&path),
            SeedTotals {
                uploaded_bytes: 102,
                started_at_unix_ms: Some(100)
            }
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
