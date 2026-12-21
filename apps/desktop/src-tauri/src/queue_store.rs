use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;

use jyroxa_core::{Error, Result};
use serde::{Deserialize, Serialize};

const LEGACY_FILE: &str = "queue.json";
const FILE: &str = "queue.v2.json";
const VERSION: u32 = 2;
// Tauri sends these IDs as JavaScript numbers.
pub(crate) const MAX_TASK_ID: u64 = (1 << 53) - 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Queued,
    Starting,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub(crate) fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    version: u32,
    #[serde(default)]
    pub next_id: u64,
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub captures: BTreeMap<String, CaptureRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Item {
    #[serde(default)]
    pub id: u64,
    #[cfg_attr(windows, serde(with = "jyroxa_core::protected_source"))]
    pub urls: Vec<String>,
    pub output: String,
    #[serde(default)]
    pub filename: String,
    pub connections: usize,
    pub connections_auto: bool,
    pub sha256: Option<String>,
    pub md5: Option<String>,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<HistoryProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_only_files: Option<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_info_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct HistoryProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CaptureRecord {
    pub fingerprint: String,
    #[serde(flatten)]
    pub decision: CaptureDecision,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum CaptureDecision {
    Prepared {
        expires_at: Option<u64>,
        item: Box<Item>,
    },
    Committed {
        task_id: u64,
    },
    Aborted,
    Expired,
}

impl CaptureDecision {
    pub fn reply(&self, request_id: &str) -> serde_json::Value {
        let (state, task_id) = match self {
            Self::Prepared {
                expires_at: Some(_),
                ..
            } => ("prepared", None),
            Self::Prepared {
                expires_at: None, ..
            } => ("armed", None),
            Self::Committed { task_id } => ("committed", Some(*task_id)),
            Self::Aborted => ("aborted", None),
            Self::Expired => ("expired", None),
        };
        serde_json::json!({
            "ok": true,
            "protocol": 1,
            "request_id": request_id,
            "state": state,
            "task_id": task_id,
        })
    }
}

#[cfg(windows)]
pub(crate) fn acquire_writer(dir: &Path) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;

    std::fs::create_dir_all(dir)?;
    // The OS releases this handle on exit, including process crashes. Open the
    // lease before reading the snapshot so a second process cannot load stale state.
    Ok(std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join("queue.writer.lock"))?)
}

impl Snapshot {
    pub fn new(next_id: u64, items: Vec<Item>) -> Self {
        Self {
            version: VERSION,
            next_id,
            items,
            captures: BTreeMap::new(),
        }
    }

    pub fn load(dir: &Path) -> Result<Self> {
        match std::fs::read(dir.join(FILE)) {
            Ok(bytes) => {
                let snapshot: Self = serde_json::from_slice(&bytes)?;
                snapshot.validate()?;
                Ok(snapshot)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Self::migrate(dir),
            Err(e) => Err(e.into()),
        }
    }

    fn migrate(dir: &Path) -> Result<Self> {
        let bytes = match std::fs::read(dir.join(LEGACY_FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::new(1, Vec::new())),
            Err(e) => return Err(e.into()),
        };
        let mut snapshot: Self = serde_json::from_slice(&bytes)?;
        if snapshot.version != 1 {
            return Err(Error::other("unsupported legacy queue version"));
        }
        for (index, item) in snapshot.items.iter_mut().enumerate() {
            item.id = index as u64 + 1;
        }
        snapshot.next_id = snapshot.items.len() as u64 + 1;
        snapshot.version = VERSION;
        snapshot.save(dir)?;
        Ok(snapshot)
    }

    fn validate(&self) -> Result<()> {
        if self.version != VERSION {
            return Err(Error::other("unsupported queue version"));
        }
        if self.next_id == 0 || self.next_id > MAX_TASK_ID + 1 {
            return Err(Error::other("queue has an invalid next task ID"));
        }
        let mut ids = HashSet::with_capacity(self.items.len());
        if self
            .items
            .iter()
            .any(|item| item.id == 0 || item.id >= self.next_id || !ids.insert(item.id))
        {
            return Err(Error::other("queue has invalid or duplicate task IDs"));
        }
        let valid_id = jyroxa_native_host::handoff::is_capture_id;
        let mut committed = HashSet::new();
        for (request_id, capture) in &self.captures {
            if !valid_id(request_id) || !valid_id(&capture.fingerprint) {
                return Err(Error::other(
                    "queue has an invalid browser capture identity",
                ));
            }
            match &capture.decision {
                CaptureDecision::Prepared { item, .. } if item.id != 0 => {
                    return Err(Error::other("prepared capture already has a task ID"));
                }
                CaptureDecision::Committed { task_id }
                    if *task_id == 0 || *task_id >= self.next_id || !committed.insert(*task_id) =>
                {
                    return Err(Error::other("queue has an invalid browser task mapping"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        self.validate()?;
        std::fs::create_dir_all(dir)?;
        let mut candidate = tempfile::Builder::new()
            .prefix(".queue-")
            .tempfile_in(dir)?;
        serde_json::to_writer_pretty(&mut candidate, self)?;
        candidate.as_file().sync_all()?;
        candidate.persist(dir.join(FILE)).map_err(|e| e.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = r#"{
        "version": 1,
        "items": [
            {"urls":["https://example.invalid/a"],"output":"a.bin","connections":4,"connections_auto":false},
            {"urls":["https://example.invalid/b"],"output":"b.bin","connections":8,"connections_auto":true,"status":"paused"}
        ]
    }"#;

    #[test]
    fn migration_assigns_ids_once_and_preserves_legacy_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join(LEGACY_FILE), LEGACY).unwrap();
        let mut snapshot = Snapshot::load(path).unwrap();
        assert_eq!(snapshot.next_id, 3);
        assert_eq!(snapshot.items[0].id, 1);
        assert_eq!(snapshot.items[0].status, TaskStatus::Queued);
        assert_eq!(snapshot.items[1].id, 2);
        assert_eq!(snapshot.items[1].status, TaskStatus::Paused);
        snapshot.items.remove(0);
        snapshot.next_id = 5;
        snapshot.save(path).unwrap();
        let reopened = Snapshot::load(path).unwrap();
        assert_eq!(reopened.items.len(), 1);
        assert_eq!(reopened.items[0].id, 2);
        assert_eq!(reopened.next_id, 5);
        assert_eq!(
            std::fs::read_to_string(path.join(LEGACY_FILE)).unwrap(),
            LEGACY
        );
    }

    #[cfg(windows)]
    #[test]
    fn saved_queue_protects_signed_sources_including_prepared_captures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join(LEGACY_FILE), LEGACY).unwrap();
        let mut snapshot = Snapshot::load(path).unwrap();
        let source = "https://example.invalid/file?token=fixture-secret";
        snapshot.items[0].urls = vec![source.into()];
        let mut prepared = snapshot.items[0].clone();
        prepared.id = 0;
        // A prepared browser capture also stores an Item.
        snapshot.captures.insert(
            "a".repeat(64),
            CaptureRecord {
                fingerprint: "b".repeat(64),
                decision: CaptureDecision::Prepared {
                    expires_at: None,
                    item: Box::new(prepared),
                },
            },
        );
        snapshot.save(path).unwrap();
        let serialized = std::fs::read_to_string(path.join(FILE)).unwrap();
        assert_eq!(serialized.matches("fetchlumo:dpapi:v1:").count(), 2);
        assert!(!serialized.contains("fixture-secret"));
        let restored = Snapshot::load(path).unwrap();
        assert_eq!(restored.items[0].urls, vec![source]);
        match &restored.captures[&"a".repeat(64)].decision {
            CaptureDecision::Prepared { item, .. } => assert_eq!(item.urls, vec![source]),
            _ => panic!("prepared capture was not restored"),
        }
    }

    #[test]
    fn corrupt_current_queue_does_not_replay_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join(LEGACY_FILE), LEGACY).unwrap();
        std::fs::write(path.join(FILE), b"{ \"version\": 2,").unwrap();
        assert!(Snapshot::load(path).is_err());
        assert_eq!(
            std::fs::read(path.join(FILE)).unwrap(),
            b"{ \"version\": 2,"
        );
    }

    #[test]
    fn duplicate_ids_are_rejected_without_replacing_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join(LEGACY_FILE), LEGACY).unwrap();
        let mut snapshot = Snapshot::load(path).unwrap();
        let saved = std::fs::read(path.join(FILE)).unwrap();
        snapshot.items[1].id = snapshot.items[0].id;
        assert!(snapshot.save(path).is_err());
        assert_eq!(std::fs::read(path.join(FILE)).unwrap(), saved);
    }

    #[test]
    fn failed_replacement_preserves_destination_and_cleans_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::create_dir(path.join(FILE)).unwrap();
        std::fs::write(path.join(FILE).join("keep"), b"existing data").unwrap();
        assert!(Snapshot::new(1, Vec::new()).save(path).is_err());
        assert_eq!(
            std::fs::read(path.join(FILE).join("keep")).unwrap(),
            b"existing data"
        );
        assert_eq!(std::fs::read_dir(path).unwrap().count(), 1);
    }
}
