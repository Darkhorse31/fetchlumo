//! Resume state persisted next to each download as `<output>.jxstate` JSON
//! (legacy `.sgstate` is still read for resume).
//!
//! The state records the server validators (ETag / Last-Modified / size) so a
//! resumed download can detect that the remote file changed, plus the byte
//! ranges and per-segment progress so work can continue exactly where it
//! stopped after a restart or crash.
//!
//! The previous valid checkpoint is kept in `<output>.jxstate.bak`. Recovery
//! leaves the corrupt primary in place until a save replaces it. A missing
//! primary never authorizes recovery from its backup.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::error::{Error, Result};

/// Current on-disk format version.
pub const STATE_VERSION: u32 = 1;

fn companion_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

// Keep both names within the component length limit of the primary .tmp.
const BACKUP_SUFFIX: &str = ".bak";
const BACKUP_TEMP_SUFFIX: &str = ".bkt";

fn is_legacy(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "sgstate")
}

fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        File::open(parent.unwrap_or_else(|| Path::new(".")))?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn remove_if_present(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn commit_checkpoint(bytes: &[u8], tmp: &Path, path: &Path) -> io::Result<()> {
    // Exclusive creation refuses symlinks and pre-existing candidates.
    let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(error);
    }
    sync_parent(path)
}

// Keep the lock file in place so successive writers always lock the same
// object. The operating system releases the handle on process exit.
#[cfg(any(unix, windows))]
fn checkpoint_writer(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(companion_path(path, ".lck"))?;
    #[cfg(all(unix, not(target_os = "android")))]
    {
        use std::os::fd::AsRawFd;
        // The descriptor remains valid until the returned file is dropped.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        // Android's emulated shared storage can reject flock with ENOSYS.
        // Open-file-description record locks also conflict between independent
        // opens in one process and are released when the descriptor closes.
        // Bionic uses the flock64 layout for these commands on 32-bit Android.
        let lock = libc::flock64 {
            l_type: libc::F_WRLCK as _,
            l_whence: libc::SEEK_SET as _,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(file)
}

/// ETags are resource-scoped validators, not globally unique content hashes.
pub(crate) fn resource_scope(value: &str) -> Option<String> {
    let mut url = url::Url::parse(value).ok()?;
    url.set_fragment(None);
    Some(hex::encode(sha2::Sha256::digest(url.as_str().as_bytes())))
}

pub(crate) fn strong_etag(value: Option<&str>) -> Option<&str> {
    let value = value?;
    let bytes = value.as_bytes();
    (bytes.len() >= 2
        && bytes[0] == b'"'
        && bytes[bytes.len() - 1] == b'"'
        && bytes[1..bytes.len() - 1]
            .iter()
            .all(|&b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80))
    .then_some(value)
}

/// Per-segment persisted progress. `start`..=`end` is inclusive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SegmentState {
    pub index: usize,
    pub start: u64,
    pub end: u64,
    /// Number of bytes of this segment already written.
    pub downloaded: u64,
}

impl SegmentState {
    /// The absolute offset of the next byte to fetch for this segment.
    pub fn cursor(&self) -> u64 {
        self.start + self.downloaded
    }

    /// Whether this segment is fully downloaded.
    pub fn is_complete(&self) -> bool {
        self.downloaded >= self.len()
    }

    /// Total length of the segment in bytes.
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start) + 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Full persisted download state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadState {
    pub version: u32,
    #[cfg_attr(windows, serde(with = "crate::protected_source"))]
    pub urls: Vec<String>,
    pub output: PathBuf,
    pub total_size: Option<u64>,
    pub etag: Option<String>,
    /// Fingerprint of the final response URI; contains no additional raw URL.
    /// Legacy checkpoints lack this binding and need a trusted SHA-256 to reuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_scope: Option<String>,
    pub last_modified: Option<String>,
    pub supports_ranges: bool,
    pub connections: usize,
    pub segments: Vec<SegmentState>,
}

impl DownloadState {
    /// Compute the sidecar state-file path for an output path.
    pub fn state_path(output: &Path) -> PathBuf {
        companion_path(output, ".jxstate")
    }

    /// Legacy sidecar path (pre-rename).
    pub fn legacy_state_path(output: &Path) -> PathBuf {
        companion_path(output, ".sgstate")
    }

    /// Load the current checkpoint, with legacy fallback only if it is absent.
    pub fn load_for_output(output: &Path) -> Result<Option<Self>> {
        match Self::load(&Self::state_path(output))? {
            Some(st) => Ok(Some(st)),
            None => Self::load(&Self::legacy_state_path(output)),
        }
    }

    /// Load state from a path. A corrupt current checkpoint can recover from
    /// its validated backup. Absence returns `Ok(None)` even with a backup.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let primary = Self::load_committed(path);
        if is_legacy(path) || !matches!(primary, Err(Error::Json(_) | Error::InvalidState(_))) {
            return primary;
        }

        let failure = match Self::load_committed(&companion_path(path, BACKUP_SUFFIX)) {
            Ok(Some(state)) => return Ok(Some(state)),
            Ok(None) => "backup checkpoint is missing".into(),
            Err(error) => format!("backup checkpoint failed to load ({error})"),
        };
        primary.map_err(|error| match error {
            Error::InvalidState(reason) => Error::InvalidState(
                format!("primary checkpoint is invalid ({reason}), and {failure}").into(),
            ),
            Error::Json(error) => Error::Json(serde::de::Error::custom(format!(
                "primary checkpoint failed to parse ({error}), and {failure}"
            ))),
            other => other,
        })
    }

    fn load_committed(path: &Path) -> Result<Option<Self>> {
        match fs::read(path) {
            Ok(bytes) => Self::parse_validated(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn parse_validated(bytes: &[u8]) -> Result<Self> {
        let state: Self = serde_json::from_slice(bytes)?;
        state.validate()?;
        Ok(state)
    }

    /// Validate persisted version-1 topology before any cursor arithmetic or
    /// worker construction. Keep creation order intact: splits append tails,
    /// so checkpoint order need not match byte order.
    fn validate(&self) -> Result<()> {
        if self.version != STATE_VERSION {
            return Err(Error::InvalidState("unsupported state version".into()));
        }
        let total = self
            .total_size
            .filter(|&size| size > 0)
            .ok_or(Error::InvalidState("missing or zero file size".into()))?;
        if self.segments.is_empty() {
            return Err(Error::InvalidState("no saved segments".into()));
        }

        let mut ranges: Vec<_> = self.segments.iter().collect();
        ranges.sort_unstable_by_key(|segment| segment.start);
        // Version 1 keeps every created segment, including completed ones.
        // Its creation indices must therefore be a permutation of 0..len.
        let mut seen_indices = vec![false; ranges.len()];
        let mut next = 0;
        for segment in ranges {
            if segment.start > segment.end || segment.end >= total {
                return Err(Error::InvalidState("invalid segment range".into()));
            }
            if segment.start != next {
                return Err(Error::InvalidState(
                    "segment ranges do not cover the complete file".into(),
                ));
            }
            if segment.downloaded > segment.end - segment.start + 1 {
                return Err(Error::InvalidState(
                    "segment byte count exceeds its range".into(),
                ));
            }
            if segment.index >= seen_indices.len() || seen_indices[segment.index] {
                return Err(Error::InvalidState(
                    "duplicate or invalid segment index".into(),
                ));
            }
            seen_indices[segment.index] = true;
            // end < total guarantees end + 1 and every validated cursor fit.
            next = segment.end + 1;
        }
        if next != total {
            return Err(Error::InvalidState(
                "segment ranges do not cover the complete file".into(),
            ));
        }
        Ok(())
    }

    /// Preserve the previous valid generation, then sync a new temporary
    /// record before replacing the sidecar. The caller must persist the
    /// payload represented by this snapshot first.
    /// An existing primary `.tmp` is preserved unless it is byte-identical to
    /// a valid committed checkpoint and the checkpoint writer is held.
    /// Unix also syncs the parent directory; Windows rename metadata durability
    /// across power loss is not qualified by this operation.
    pub fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        #[cfg(any(unix, windows))]
        let _writer = checkpoint_writer(path)?;
        let tmp = companion_path(path, ".tmp");
        #[cfg(any(unix, windows))]
        match fs::symlink_metadata(&tmp) {
            Ok(_) => Self::clear_duplicate_candidate(path, &tmp)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }

        if !is_legacy(path) {
            Self::preserve_previous(path)?;
        }
        Ok(commit_checkpoint(&json, &tmp, path)?)
    }

    fn preserve_previous(path: &Path) -> Result<()> {
        let backup = companion_path(path, BACKUP_SUFFIX);
        let tmp = companion_path(path, BACKUP_TEMP_SUFFIX);
        match Self::load_committed(path) {
            Ok(Some(previous)) => {
                // Re-encode so a legacy plaintext source URL gets the same
                // protection on Windows as the new primary.
                let bytes = serde_json::to_vec_pretty(&previous)?;
                #[cfg(any(unix, windows))]
                if fs::symlink_metadata(&tmp).is_ok_and(|metadata| metadata.is_file()) {
                    // This staging file can be rebuilt from the valid primary
                    // while holding the writer lock.
                    remove_if_present(&tmp)?;
                }
                commit_checkpoint(&bytes, &tmp, &backup)?;
            }
            Ok(None) => {
                // An orphan belongs to an earlier transfer. Clear it before
                // publishing a fresh primary that would make it eligible again.
                let removed_temp = remove_if_present(&tmp)?;
                let removed_backup = remove_if_present(&backup)?;
                if removed_temp || removed_backup {
                    sync_parent(path)?;
                }
            }
            Err(Error::Json(_) | Error::InvalidState(_)) => (),
            Err(error) => return Err(error),
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn recover_interrupted_save(path: &Path) -> Result<()> {
        let candidate = companion_path(path, ".tmp");
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other?,
        };
        let _writer = checkpoint_writer(path)?;
        match fs::symlink_metadata(&candidate) {
            Ok(_) => Self::clear_duplicate_candidate(path, &candidate),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(any(unix, windows))]
    fn clear_duplicate_candidate(path: &Path, candidate: &Path) -> Result<()> {
        if !Self::is_committed_duplicate(path, candidate)? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "an interrupted checkpoint needs recovery; the candidate was preserved",
            )
            .into());
        }
        fs::remove_file(candidate)?;
        Ok(())
    }

    #[cfg(any(unix, windows))]
    fn is_committed_duplicate(path: &Path, candidate: &Path) -> Result<bool> {
        let committed_info = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let candidate_info = fs::symlink_metadata(candidate)?;
        if !committed_info.is_file()
            || !candidate_info.is_file()
            || committed_info.len() != candidate_info.len()
        {
            return Ok(false);
        }
        let committed = fs::read(path)?;
        Ok(Self::parse_validated(&committed).is_ok() && fs::read(candidate)? == committed)
    }

    /// Remove the committed generations and backup staging file. The writer
    /// lock and any interrupted primary candidate are kept.
    pub fn remove(path: &Path) -> Result<()> {
        let backup = companion_path(path, BACKUP_SUFFIX);
        let tmp = companion_path(path, BACKUP_TEMP_SUFFIX);
        #[cfg(any(unix, windows))]
        let _writer = {
            let mut exists = false;
            for entry in [path, &backup, &tmp] {
                match fs::symlink_metadata(entry) {
                    Ok(_) => {
                        exists = true;
                        break;
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error.into()),
                }
            }
            if !exists {
                return Ok(());
            }
            checkpoint_writer(path)?
        };
        let removed_temp = remove_if_present(&tmp)?;
        let removed_backup = remove_if_present(&backup)?;
        let removed_primary = remove_if_present(path)?;
        if removed_temp || removed_backup || removed_primary {
            sync_parent(path)?;
        }
        Ok(())
    }

    /// Total number of bytes downloaded across all segments.
    pub fn bytes_downloaded(&self) -> u64 {
        self.segments.iter().map(|s| s.downloaded).sum()
    }

    /// Whether every segment is complete.
    pub fn is_complete(&self) -> bool {
        !self.segments.is_empty() && self.segments.iter().all(|s| s.is_complete())
    }

    /// Compare known length and strong validators. The caller must separately
    /// establish that both observations refer to the same resource scope.
    pub fn validators_match(
        &self,
        total_size: Option<u64>,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> bool {
        if self.total_size.is_none() || self.total_size != total_size {
            return false;
        }
        match (strong_etag(self.etag.as_deref()), strong_etag(etag)) {
            (Some(a), Some(b)) if a == b => {}
            _ => return false,
        }
        if let (Some(a), Some(b)) = (self.last_modified.as_deref(), last_modified) {
            if a != b {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("file.bin");
        let sp = DownloadState::state_path(&out);
        assert!(sp.to_string_lossy().ends_with("file.bin.jxstate"));

        let st = DownloadState {
            version: STATE_VERSION,
            urls: vec!["http://example.com/file.bin".into()],
            output: out.clone(),
            total_size: Some(1000),
            etag: Some("\"abc\"".into()),
            resource_scope: None,
            last_modified: None,
            supports_ranges: true,
            connections: 4,
            segments: vec![
                SegmentState {
                    index: 0,
                    start: 0,
                    end: 499,
                    downloaded: 100,
                },
                SegmentState {
                    index: 1,
                    start: 500,
                    end: 999,
                    downloaded: 500,
                },
            ],
        };
        assert_eq!(st.bytes_downloaded(), 600);
        assert!(!st.is_complete());

        st.save(&sp).unwrap();
        let loaded = DownloadState::load(&sp).unwrap().unwrap();
        assert_eq!(st, loaded);
    }

    #[cfg(windows)]
    #[test]
    fn signed_source_is_protected_and_legacy_plain_source_is_readable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("signed.jxstate");
        let source = "https://user:password@example.invalid/file?signature=fixture-secret";
        let legacy = serde_json::json!({
            "version": STATE_VERSION, "urls": [source], "output": "file.bin",
            "total_size": 2, "etag": null, "last_modified": null,
            "supports_ranges": true, "connections": 1,
            "segments": [{"index":0,"start":0,"end":1,"downloaded":1}]
        });
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let state = DownloadState::load(&path).unwrap().unwrap();
        assert_eq!(state.urls, vec![source]);
        state.save(&path).unwrap();
        let protected = std::fs::read_to_string(&path).unwrap();
        assert!(protected.contains("fetchlumo:dpapi:v1:"));
        assert!(!protected.contains("fixture-secret"));
        assert!(!protected.contains("password"));
        assert_eq!(DownloadState::load(&path).unwrap().unwrap(), state);

        let backup = companion_path(&path, BACKUP_SUFFIX);
        let previous = fs::read_to_string(&backup).unwrap();
        assert!(previous.contains("fetchlumo:dpapi:v1:"));
        assert!(!previous.contains("fixture-secret"));
        assert!(!previous.contains("password"));

        let mut damaged: serde_json::Value = serde_json::from_str(&protected).unwrap();
        damaged["urls"][0] = serde_json::json!("fetchlumo:dpapi:v1:00");
        let bytes = serde_json::to_vec(&damaged).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(state));
        fs::remove_file(backup).unwrap();
        assert!(DownloadState::load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn load_missing_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let sp = dir.path().join("nope.sgstate");
        assert!(DownloadState::load(&sp).unwrap().is_none());
    }

    #[test]
    fn validator_mismatch_detected() {
        let st = DownloadState {
            version: STATE_VERSION,
            urls: vec![],
            output: PathBuf::from("x"),
            total_size: Some(1000),
            etag: Some("\"abc\"".into()),
            resource_scope: None,
            last_modified: None,
            supports_ranges: true,
            connections: 4,
            segments: vec![],
        };
        assert!(st.validators_match(Some(1000), Some("\"abc\""), None));
        assert!(!st.validators_match(Some(2000), Some("\"abc\""), None));
        assert!(!st.validators_match(Some(1000), Some("\"zzz\""), None));
        assert!(!st.validators_match(None, None, None));
    }

    #[test]
    fn completeness() {
        let seg = SegmentState {
            index: 0,
            start: 0,
            end: 9,
            downloaded: 10,
        };
        assert!(seg.is_complete());
        assert_eq!(seg.len(), 10);
        assert_eq!(seg.cursor(), 10);
    }

    #[test]
    fn strong_validators_reject_weak_unquoted_or_malformed_tags() {
        for value in [
            None,
            Some("W/\"v1\""),
            Some("v1"),
            Some("\"unterminated"),
            Some("\"a\"b\""),
            Some("\"a\nb\""),
        ] {
            assert!(strong_etag(value).is_none());
        }
        assert_eq!(strong_etag(Some("\"v1\"")), Some("\"v1\""));
        assert_eq!(strong_etag(Some("\"\"")), Some("\"\""));
    }

    #[test]
    fn resource_scope_preserves_path_query_and_origin_but_ignores_fragment() {
        let base = resource_scope("https://example.invalid/file?token=one").unwrap();
        assert_eq!(
            Some(base.clone()),
            resource_scope("https://example.invalid/file?token=one#fragment")
        );
        for different in [
            "https://example.invalid/other?token=one",
            "https://other.invalid/file?token=one",
            "https://example.invalid/file?token=two",
        ] {
            assert_ne!(Some(base.clone()), resource_scope(different));
        }
    }

    fn saved_fixture() -> DownloadState {
        serde_json::from_value(serde_json::json!({
            "version": 1, "urls": [], "output": "payload.bin",
            "total_size": 100, "etag": null, "last_modified": null,
            "supports_ranges": true, "connections": 1,
            "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": 20}]
        }))
        .unwrap()
    }

    #[test]
    fn corrupt_primary_recovers_previous_generation_without_rewriting_either_file() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        let path = DownloadState::state_path(&output);
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let previous = saved_fixture();
        previous.save(&path).unwrap();
        assert!(!backup.exists());
        let mut current = previous.clone();
        current.segments[0].downloaded = 80;
        current.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(current.clone()));
        let committed = fs::read(&path).unwrap();
        let backed_up = fs::read(&backup).unwrap();
        current.segments[0].downloaded = 101;
        let invalid = serde_json::to_vec(&current).unwrap();

        for damage in [&committed[..committed.len() / 2], b"garbage", &invalid] {
            fs::write(&path, damage).unwrap();
            assert_eq!(DownloadState::load(&path).unwrap(), Some(previous.clone()));
            assert_eq!(
                DownloadState::load_for_output(&output).unwrap(),
                Some(previous.clone())
            );
            assert_eq!(fs::read(&path).unwrap(), damage);
            assert_eq!(fs::read(&backup).unwrap(), backed_up);
        }

        current.segments[0].downloaded = 90;
        current.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(current.clone()));
        assert_eq!(fs::read(&backup).unwrap(), backed_up);

        // Once the primary is valid again, an ordinary save rotates it.
        previous.save(&path).unwrap();
        assert_eq!(DownloadState::load(&backup).unwrap(), Some(current));
    }

    #[test]
    fn invalid_or_missing_backup_reports_both_outcomes_with_the_primary_error_kind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let mut malformed = saved_fixture();
        malformed.segments.clear();
        let invalid = serde_json::to_vec(&malformed).unwrap();

        fs::write(&path, b"{").unwrap();
        let error = DownloadState::load(&path).unwrap_err();
        assert!(matches!(error, Error::Json(_)));
        assert!(error
            .to_string()
            .contains("primary checkpoint failed to parse"));
        assert!(error.to_string().contains("backup checkpoint is missing"));
        assert_eq!(fs::read(&path).unwrap(), b"{");

        fs::write(&backup, &invalid).unwrap();
        let error = DownloadState::load(&path).unwrap_err();
        assert!(matches!(error, Error::Json(_)));
        assert!(error
            .to_string()
            .contains("primary checkpoint failed to parse"));
        assert!(error
            .to_string()
            .contains("backup checkpoint failed to load"));
        assert!(error.to_string().contains("no saved segments"));
        assert_eq!(fs::read(&path).unwrap(), b"{");
        assert_eq!(fs::read(&backup).unwrap(), invalid);

        fs::write(&path, &invalid).unwrap();
        fs::write(&backup, b"{").unwrap();
        let error = DownloadState::load(&path).unwrap_err();
        assert!(matches!(error, Error::InvalidState(_)));
        assert!(error
            .to_string()
            .contains("primary checkpoint is invalid (no saved segments)"));
        assert!(error
            .to_string()
            .contains("backup checkpoint failed to load (JSON error:"));
        assert_eq!(fs::read(&path).unwrap(), invalid);
        assert_eq!(fs::read(&backup).unwrap(), b"{");
    }

    #[test]
    fn missing_primary_ignores_backup_and_a_fresh_save_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        let path = DownloadState::state_path(&output);
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let backup_tmp = companion_path(&path, BACKUP_TEMP_SUFFIX);
        let state = saved_fixture();
        state.save(&path).unwrap();
        state.save(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&backup_tmp, b"old staging file").unwrap();

        assert!(DownloadState::load(&path).unwrap().is_none());
        assert!(DownloadState::load_for_output(&output).unwrap().is_none());
        assert_eq!(DownloadState::load(&backup).unwrap(), Some(state.clone()));

        state.save(&path).unwrap();
        assert!(!backup.exists());
        assert!(!backup_tmp.exists());
        fs::write(&path, b"corrupt replacement").unwrap();
        assert!(matches!(DownloadState::load(&path), Err(Error::Json(_))));
    }

    #[test]
    fn remove_cleans_up_backup_files_even_without_a_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let backup_tmp = companion_path(&path, BACKUP_TEMP_SUFFIX);
        let tmp = companion_path(&path, ".tmp");
        let state = saved_fixture();
        for remove_primary in [false, true] {
            state.save(&path).unwrap();
            state.save(&path).unwrap();
            if remove_primary {
                fs::remove_file(&path).unwrap();
            }
            fs::write(&backup_tmp, b"backup staging").unwrap();
            fs::write(&tmp, b"interrupted candidate").unwrap();

            DownloadState::remove(&path).unwrap();
            assert!(!path.exists());
            assert!(!backup.exists());
            assert!(!backup_tmp.exists());
            assert_eq!(fs::read(&tmp).unwrap(), b"interrupted candidate");
            fs::remove_file(&tmp).unwrap();
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn interrupted_backup_write_is_rebuilt_from_the_valid_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let backup_tmp = companion_path(&path, BACKUP_TEMP_SUFFIX);
        let previous = saved_fixture();
        previous.save(&path).unwrap();
        fs::write(&backup_tmp, b"{").unwrap();
        let mut current = previous.clone();
        current.segments[0].downloaded = 80;

        current.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(current));
        assert_eq!(DownloadState::load(&backup).unwrap(), Some(previous));
        assert!(!backup_tmp.exists());
    }

    #[test]
    fn failed_backup_replace_preserves_the_primary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let backup = companion_path(&path, BACKUP_SUFFIX);
        let mut state = saved_fixture();
        state.save(&path).unwrap();
        let committed = fs::read(&path).unwrap();
        fs::create_dir(&backup).unwrap();
        fs::write(backup.join("sentinel"), b"preserved").unwrap();
        state.segments[0].downloaded = 80;

        assert!(state.save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), committed);
        assert_eq!(fs::read(backup.join("sentinel")).unwrap(), b"preserved");
        assert!(!companion_path(&path, BACKUP_TEMP_SUFFIX).exists());
        assert!(!companion_path(&path, ".tmp").exists());
    }

    #[test]
    fn existing_temp_and_previous_checkpoint_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let temp = dir.path().join("payload.jxstate.tmp");
        let mut st = saved_fixture();
        st.save(&path).unwrap();
        let previous = std::fs::read(&path).unwrap();
        std::fs::write(&temp, b"interrupted candidate").unwrap();
        st.segments[0].downloaded = 80;
        assert!(
            matches!(st.save(&path), Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
        );
        assert_eq!(std::fs::read(&path).unwrap(), previous);
        assert_eq!(std::fs::read(&temp).unwrap(), b"interrupted candidate");
        // Simulate explicit recovery by preserving the candidate separately.
        std::fs::rename(&temp, dir.path().join("candidate.backup")).unwrap();
        st.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(st));
        assert!(!temp.exists());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn checkpoint_owner_blocks_recovery_save_and_remove_until_released() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let temp = companion_path(&path, ".tmp");
        let state = saved_fixture();
        state.save(&path).unwrap();
        fs::copy(&path, &temp).unwrap();
        let original = fs::read(&path).unwrap();
        let writer = checkpoint_writer(&path).unwrap();

        assert!(DownloadState::recover_interrupted_save(&path).is_err());
        assert!(state.save(&path).is_err());
        assert!(DownloadState::remove(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(&temp).unwrap(), original);

        drop(writer);
        state.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(state));
        assert!(!temp.exists());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn identical_but_invalid_checkpoint_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let temp = companion_path(&path, ".tmp");
        let bytes = b"unusable checkpoint";
        fs::write(&path, bytes).unwrap();
        fs::write(&temp, bytes).unwrap();

        assert!(DownloadState::recover_interrupted_save(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&temp).unwrap(), bytes);
    }

    #[cfg(windows)]
    #[test]
    fn writer_lock_fits_every_name_the_temporary_checkpoint_fits() {
        let dir = tempfile::tempdir().unwrap();
        // NTFS allows 255 UTF-16 code units per component. All companions
        // must fit when the existing .tmp name reaches that limit.
        let path = dir.path().join("a".repeat(251));
        let state = saved_fixture();
        state.save(&path).unwrap();
        state.save(&path).unwrap();
        assert!(companion_path(&path, BACKUP_SUFFIX).is_file());
        assert_eq!(DownloadState::load(&path).unwrap(), Some(state));
        DownloadState::remove(&path).unwrap();
    }

    #[test]
    fn failed_replace_cleans_only_the_owned_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.jxstate");
        let temp = dir.path().join("payload.jxstate.tmp");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("sentinel"), b"preserved").unwrap();
        assert!(saved_fixture().save(&path).is_err());
        assert!(!temp.exists());
        assert_eq!(std::fs::read(path.join("sentinel")).unwrap(), b"preserved");
    }
}
