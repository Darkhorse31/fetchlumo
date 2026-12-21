//! Resume state persisted next to each download as `<output>.jxstate` JSON
//! (legacy `.sgstate` is still read for resume).
//!
//! The state records the server validators (ETag / Last-Modified / size) so a
//! resumed download can detect that the remote file changed, plus the byte
//! ranges and per-segment progress so work can continue exactly where it
//! stopped after a restart or crash.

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

    /// Load resume state for an output file (`.jxstate`, then `.sgstate`).
    pub fn load_for_output(output: &Path) -> Result<Option<Self>> {
        match Self::load(&Self::state_path(output))? {
            Some(st) => Ok(Some(st)),
            None => Self::load(&Self::legacy_state_path(output)),
        }
    }

    /// Load state from a path, returning `Ok(None)` if the file does not exist.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let state: Self = serde_json::from_slice(&bytes)?;
                state.validate()?;
                Ok(Some(state))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Validate persisted version-1 topology before any cursor arithmetic or
    /// worker construction. Keep creation order intact: splits append tails,
    /// so checkpoint order need not match byte order.
    fn validate(&self) -> Result<()> {
        if self.version != STATE_VERSION {
            return Err(Error::InvalidState("unsupported state version"));
        }
        let total = self
            .total_size
            .filter(|&size| size > 0)
            .ok_or(Error::InvalidState("missing or zero file size"))?;
        if self.segments.is_empty() {
            return Err(Error::InvalidState("no saved segments"));
        }

        let mut ranges: Vec<_> = self.segments.iter().collect();
        ranges.sort_unstable_by_key(|segment| segment.start);
        // Version 1 keeps every created segment, including completed ones.
        // Its creation indices must therefore be a permutation of 0..len.
        let mut seen_indices = vec![false; ranges.len()];
        let mut next = 0;
        for segment in ranges {
            if segment.start > segment.end || segment.end >= total {
                return Err(Error::InvalidState("invalid segment range"));
            }
            if segment.start != next {
                return Err(Error::InvalidState(
                    "segment ranges do not cover the complete file",
                ));
            }
            if segment.downloaded > segment.end - segment.start + 1 {
                return Err(Error::InvalidState("segment byte count exceeds its range"));
            }
            if segment.index >= seen_indices.len() || seen_indices[segment.index] {
                return Err(Error::InvalidState("duplicate or invalid segment index"));
            }
            seen_indices[segment.index] = true;
            // end < total guarantees end + 1 and every validated cursor fit.
            next = segment.end + 1;
        }
        if next != total {
            return Err(Error::InvalidState(
                "segment ranges do not cover the complete file",
            ));
        }
        Ok(())
    }

    /// Sync a new temporary record before replacing the sidecar. The caller
    /// must persist the payload represented by this snapshot first.
    /// An existing temporary record is preserved unless it is byte-identical
    /// to a valid committed checkpoint and the checkpoint writer is held.
    /// Unix also syncs the parent directory; Windows rename metadata durability
    /// across power loss is not qualified by this operation.
    pub fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        #[cfg(any(unix, windows))]
        let _writer = checkpoint_writer(path)?;
        let tmp = companion_path(path, ".tmp");
        // Exclusive creation also refuses symlinks and concurrent writers of
        // this candidate. It is not a lease on the download payload itself.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = match options.open(&tmp) {
            #[cfg(any(unix, windows))]
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Self::clear_duplicate_candidate(path, &tmp)?;
                options.open(&tmp)?
            }
            other => other?,
        };
        let mut replaced = false;
        let result = (|| -> Result<()> {
            file.write_all(&json)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)?;
            replaced = true;
            #[cfg(unix)]
            {
                let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
                std::fs::File::open(parent.unwrap_or_else(|| Path::new(".")))?.sync_all()?;
            }
            Ok(())
        })();
        if result.is_err() && !replaced {
            // Only this call's successfully created candidate is disposable.
            // Never remove a pre-existing candidate or the previous sidecar.
            let _ = std::fs::remove_file(&tmp);
        }
        result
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
        let Ok(record) = serde_json::from_slice::<Self>(&committed) else {
            return Ok(false);
        };
        Ok(record.validate().is_ok() && fs::read(candidate)? == committed)
    }

    /// Remove the state file (ignoring "not found").
    pub fn remove(path: &Path) -> Result<()> {
        #[cfg(any(unix, windows))]
        let _writer = {
            match fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                other => other?,
            };
            checkpoint_writer(path)?
        };
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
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

        let mut damaged: serde_json::Value = serde_json::from_str(&protected).unwrap();
        damaged["urls"][0] = serde_json::json!("fetchlumo:dpapi:v1:00");
        let bytes = serde_json::to_vec(&damaged).unwrap();
        std::fs::write(&path, &bytes).unwrap();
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
        // NTFS allows 255 UTF-16 code units per component. Both companions
        // must fit when the existing .tmp name reaches that limit.
        let path = dir.path().join("a".repeat(251));
        let state = saved_fixture();
        state.save(&path).unwrap();
        assert_eq!(DownloadState::load(&path).unwrap(), Some(state));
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
