//! Speed-oriented defaults for the BitTorrent session.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TorrentTuning {
    /// Max concurrently connected peers per torrent.
    pub peer_limit: usize,
    /// Use [`super::trackers::builtin_trackers`] for known public torrents.
    pub merge_builtin_trackers: bool,
    /// Disable all tracker traffic (DHT / peer exchange / LSD only).
    pub disable_trackers: bool,
    /// UPnP port mapping (slow / can hang on some NATs). Off for meta probes.
    pub enable_upnp: bool,
    /// Prefer TCP-only listen (faster session start than TCP+uTP).
    pub tcp_listen_only: bool,
    /// Persist session state for resume across restarts.
    pub fastresume: bool,
    /// Verify every piece on restart, even when a saved bitfield exists.
    pub full_recheck_on_resume: bool,
    /// Stop seeding when uploaded/downloaded ratio reaches this (0 = disabled).
    pub ratio_limit: f64,
    /// Stop this many seconds after first completing the selected download (0 = disabled).
    /// Elapsed wall-clock time includes time spent paused or offline.
    pub seed_time_limit_secs: u64,
    /// Allow upload/seeding after download completes.
    pub allow_seeding: bool,
    /// Optional download cap in bytes/s (0 = unlimited).
    pub download_limit_bps: u64,
    /// Optional upload cap in bytes/s (0 = unlimited).
    pub upload_limit_bps: u64,
    /// Folder for session state, DHT routing and seeding checkpoints.
    /// Use a separate directory for each concurrently running session.
    pub session_data_dir: Option<PathBuf>,
}

impl Default for TorrentTuning {
    fn default() -> Self {
        Self {
            peer_limit: 200,
            merge_builtin_trackers: true,
            disable_trackers: false,
            enable_upnp: true,
            tcp_listen_only: false,
            fastresume: true,
            full_recheck_on_resume: true,
            ratio_limit: 1.0,
            seed_time_limit_secs: 0,
            allow_seeding: false,
            download_limit_bps: 0,
            upload_limit_bps: 0,
            session_data_dir: None,
        }
    }
}

impl TorrentTuning {
    pub fn with_output_root(mut self, root: PathBuf) -> Self {
        self.session_data_dir = Some(root.join(".jyroxa-torrent-session"));
        self
    }
}
