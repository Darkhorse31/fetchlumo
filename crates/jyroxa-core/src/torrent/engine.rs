//! librqbit session wrapper tuned for throughput.

use std::collections::HashSet;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use librqbit::api::TorrentIdOrHash;
use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::ManagedTorrentHandle;
use librqbit::{
    AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode, ListenerOptions,
    PeerConnectionOptions, Session, SessionOptions, SessionPersistenceConfig, TorrentStats,
};
use tokio::sync::watch;

use crate::error::{Error, Result};
use crate::torrent::config::TorrentTuning;
use crate::torrent::magnet::parse_info_hash_hex;
use crate::torrent::metadata::bounded_source;
use crate::torrent::seeding::{should_stop_seeding, SeedingLedger};
use crate::torrent::sidecar_proto::METADATA_TIMEOUT_SECS;
use crate::torrent::trackers::builtin_trackers;

/// User-visible torrent job progress.
#[derive(Clone, Debug, Default)]
pub struct TorrentSnapshot {
    pub downloaded: u64,
    pub total: u64,
    pub speed_bps: f64,
    pub uploaded: u64,
    pub live_peers: u32,
    pub live_seeders: u32,
    pub finished: bool,
    pub state: String,
    pub error: Option<String>,
}

impl From<&TorrentStats> for TorrentSnapshot {
    fn from(s: &TorrentStats) -> Self {
        let speed_bps = s
            .live
            .as_ref()
            .map(|l| l.download_speed.as_bytes() as f64)
            .unwrap_or(0.0);
        let (live_peers, live_seeders) = s
            .live
            .as_ref()
            .map(|l| {
                (
                    l.snapshot.peer_stats.live,
                    l.snapshot.peer_stats.live_seeders,
                )
            })
            .unwrap_or((0, 0));
        Self {
            downloaded: s.progress_bytes,
            total: s.total_bytes,
            speed_bps,
            uploaded: s.uploaded_bytes,
            live_peers,
            live_seeders,
            finished: s.finished,
            state: format!("{}", s.state),
            error: s.error.clone(),
        }
    }
}

pub enum TorrentSource<'a> {
    /// An HTTP(S) .torrent URL or magnet. An unresolved magnet can query
    /// DHT/LSD and its explicit trackers before its private flag is known.
    Url(&'a str),
    FileBytes(Bytes),
}

/// Opaque torrent job handle for UIs (avoids linking librqbit in cdylibs).
#[derive(Clone)]
pub struct TorrentHandle(pub Arc<ManagedTorrentHandle>);

impl TorrentHandle {
    pub fn inner(&self) -> &Arc<ManagedTorrentHandle> {
        &self.0
    }

    pub fn is_private(&self) -> Option<bool> {
        self.0
            .with_metadata(|metadata| metadata.info.info().private)
            .ok()
    }
}

pub struct TorrentJobOptions {
    pub output_folder: Option<PathBuf>,
    pub only_files: Option<Vec<usize>>,
    pub overwrite: bool,
    /// Additional trackers for public torrents. For magnets, these become available
    /// after metadata confirms the torrent is public.
    pub extra_trackers: Vec<String>,
}

impl Default for TorrentJobOptions {
    fn default() -> Self {
        Self {
            output_folder: None,
            only_files: None,
            overwrite: true,
            extra_trackers: Vec::new(),
        }
    }
}

pub struct TorrentSession {
    inner: Arc<Session>,
    tuning: TorrentTuning,
    output_root: PathBuf,
    seeding: Arc<SeedingLedger>,
}

fn clear_resume_bitfields(directory: &Path) -> Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        // librqbit's JSON persistence uses the lowercase hex Id20 debug format.
        let is_bitfield = path
            .extension()
            .is_some_and(|extension| extension == "bitv")
            && path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| {
                    stem.len() == 40 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())
                });
        if is_bitfield {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(Error::other(format!(
                        "could not clear torrent bitfield {}: {error}",
                        path.display()
                    )))
                }
            }
        }
    }
    Ok(())
}

fn validate_only_files(indices: &[usize], file_count: usize) -> Result<()> {
    if let Some(index) = indices.iter().find(|&&index| index >= file_count) {
        return Err(Error::other(format!(
            "torrent file index {index} is out of range ({file_count} files)"
        )));
    }
    Ok(())
}

fn dht_routing_store(session_data_dir: &Path) -> PathBuf {
    session_data_dir.join("dht-routing.json")
}

/// Well-known public DHT bootstrap nodes (host:port). Explicit list beats relying on
/// librqbit's two-node default when DNS or a single bootstrap is flaky.
const PUBLIC_DHT_BOOTSTRAP: &[&str] = &[
    "dht.transmissionbt.com:6881",
    "dht.libtorrent.org:25401",
    "router.bittorrent.com:6881",
    "router.utorrent.com:6881",
    "router.bitcomet.com:6881",
    "dht.aelitis.com:6881",
    "router.silotis.us:6881",
];

fn public_dht_bootstrap_addrs() -> Vec<String> {
    PUBLIC_DHT_BOOTSTRAP
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// DHT routing table persisted per torrent session folder so parallel sidecars do not
/// share the global rqbit cache file (which serializes writes and stalls cold bootstrap).
fn dht_session_config(session_data_dir: &Path) -> DhtSessionConfig {
    DhtSessionConfig {
        bootstrap_addrs: Some(public_dht_bootstrap_addrs()),
        persistence: Some(DhtPersistenceConfig {
            config_filename: Some(dht_routing_store(session_data_dir)),
            dump_interval: Some(Duration::from_secs(30)),
        }),
        ..Default::default()
    }
}

impl TorrentSession {
    #[allow(clippy::field_reassign_with_default)]
    pub async fn open(output_root: PathBuf, tuning: TorrentTuning) -> Result<Self> {
        let mut opts = SessionOptions::default();
        opts.peer_limit = Some(tuning.peer_limit);
        opts.client_name_and_version = Some(format!("Jyroxa {}", env!("CARGO_PKG_VERSION")));
        opts.disable_local_service_discovery = false;
        let session_data_dir = session_data_dir(&output_root, &tuning);
        opts.dht = Some(dht_session_config(&session_data_dir));
        opts.disable_trackers = tuning.disable_trackers;

        if !tuning.disable_trackers && tuning.merge_builtin_trackers {
            for tr in builtin_trackers() {
                if let Ok(url) = url::Url::parse(&tr) {
                    opts.trackers.insert(url);
                }
            }
        }

        let mut listen = ListenerOptions::default();
        listen.mode = if tuning.tcp_listen_only {
            ListenerMode::TcpOnly
        } else {
            ListenerMode::TcpAndUtp
        };
        listen.enable_upnp_port_forwarding = tuning.enable_upnp;
        listen.max_pending_incoming_handshake_checks = 256;
        opts.listen = Some(listen);

        let mut limits = LimitsConfig::default();
        if tuning.download_limit_bps > 0 {
            limits.download_bps =
                NonZeroU32::new(tuning.download_limit_bps.min(u32::MAX as u64) as u32);
        }
        if tuning.upload_limit_bps > 0 {
            limits.upload_bps =
                NonZeroU32::new(tuning.upload_limit_bps.min(u32::MAX as u64) as u32);
        }
        opts.ratelimits = limits;

        Self::open_with_options(output_root, tuning, opts).await
    }

    async fn open_with_options(
        output_root: PathBuf,
        tuning: TorrentTuning,
        mut opts: SessionOptions,
    ) -> Result<Self> {
        let session_data_dir = session_data_dir(&output_root, &tuning);
        std::fs::create_dir_all(&session_data_dir)?;
        opts.fastresume = tuning.fastresume;
        if tuning.fastresume {
            if tuning.full_recheck_on_resume {
                // librqbit restores session.json inside new_with_opts, before any call to add.
                // Clear cached bitfields before that happens, including ones added from HTTP URLs.
                // The session directory must be exclusive to this process while it is open.
                clear_resume_bitfields(&session_data_dir)?;
            }
            opts.persistence = Some(SessionPersistenceConfig::Json {
                folder: Some(session_data_dir.clone()),
            });
        }

        let session = Session::new_with_opts(output_root.clone(), opts)
            .await
            .map_err(|e| Error::other(e.to_string()))?;

        let seeding = Arc::new(SeedingLedger::new(session_data_dir));
        monitor_seeding(&session, &seeding, &tuning);
        Ok(Self {
            inner: session,
            tuning,
            output_root,
            seeding,
        })
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.inner
    }

    pub async fn add(
        &self,
        source: TorrentSource<'_>,
        job: TorrentJobOptions,
    ) -> Result<TorrentHandle> {
        self.add_with_file_priorities(source, job, Vec::new()).await
    }

    /// Add a torrent with selected file indices ordered ahead of the default queue.
    /// The priority order is saved with the session when the torrent is first added.
    pub async fn add_with_file_priorities(
        &self,
        source: TorrentSource<'_>,
        job: TorrentJobOptions,
        file_priorities: Vec<usize>,
    ) -> Result<TorrentHandle> {
        let managed = match &source {
            TorrentSource::Url(url) => parse_info_hash_hex(url)
                .ok()
                .and_then(|hash| hash.parse().ok())
                .and_then(|hash| self.inner.get(TorrentIdOrHash::Hash(hash))),
            TorrentSource::FileBytes(_) => None,
        };
        if let Some(handle) = managed {
            let count = handle
                .with_metadata(|metadata| metadata.file_infos.len())
                .map_err(|error| Error::other(error.to_string()))?;
            validate_only_files(&file_priorities, count)?;
            return self.apply_managed_selection(handle, job.only_files).await;
        }
        let metadata_timeout = Duration::from_secs(METADATA_TIMEOUT_SECS);
        let add = tokio::time::timeout(metadata_timeout, bounded_source(source))
            .await
            .map_err(|_| Error::other("torrent metadata timeout"))??;

        let mut peer_opts = PeerConnectionOptions::default();
        peer_opts.connect_timeout = Some(Duration::from_secs(15));
        peer_opts.read_write_timeout = Some(Duration::from_secs(60));
        peer_opts.keep_alive_interval = Some(Duration::from_secs(30));

        let trackers = if self.tuning.disable_trackers || job.extra_trackers.is_empty() {
            None
        } else {
            Some(job.extra_trackers)
        };
        let add_opts = AddTorrentOptions {
            overwrite: job.overwrite,
            only_files: job.only_files.clone(),
            file_priorities: (!file_priorities.is_empty()).then_some(file_priorities),
            output_folder: job
                .output_folder
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            peer_opts: Some(peer_opts),
            peer_limit: Some(self.tuning.peer_limit),
            trackers,
            disable_trackers: self.tuning.disable_trackers,
            force_tracker_interval: Some(Duration::from_secs(120)),
            metadata_timeout: Some(metadata_timeout),
            ..Default::default()
        };

        let resp = self
            .inner
            .add_torrent(add, Some(add_opts))
            .await
            .map_err(|e| Error::other(format!("{e:#}")))?;

        match resp {
            AddTorrentResponse::Added(_, handle) => Ok(TorrentHandle(Arc::new(handle))),
            AddTorrentResponse::AlreadyManaged(_, handle) => {
                self.apply_managed_selection(handle, job.only_files).await
            }
            AddTorrentResponse::ListOnly(_) => {
                Err(Error::other("torrent list-only response unexpected"))
            }
        }
    }

    async fn apply_managed_selection(
        &self,
        handle: ManagedTorrentHandle,
        only_files: Option<Vec<usize>>,
    ) -> Result<TorrentHandle> {
        let handle = TorrentHandle(Arc::new(handle));
        if let Some(mut indices) = only_files {
            indices.sort_unstable();
            indices.dedup();
            let current = handle.inner().only_files().map(|mut current| {
                current.sort_unstable();
                current.dedup();
                current
            });
            if current.as_deref() != Some(indices.as_slice()) {
                handle
                    .inner()
                    .wait_until_initialized()
                    .await
                    .map_err(Error::other)?;
                self.update_only_files(&handle, &indices).await?;
            }
        }
        Ok(handle)
    }

    pub async fn pause(&self, handle: &TorrentHandle) -> Result<()> {
        pause_and_checkpoint(&self.inner, &self.seeding, handle.inner()).await
    }

    pub async fn unpause(&self, handle: &TorrentHandle) -> Result<()> {
        let snapshot = Self::stats(handle);
        if self.check_seeding(handle, &snapshot).await? {
            return Ok(());
        }
        self.inner
            .unpause(handle.inner())
            .await
            .map_err(|e| Error::other(e.to_string()))
    }

    pub fn stats(handle: &TorrentHandle) -> TorrentSnapshot {
        TorrentSnapshot::from(&handle.0.stats())
    }

    /// Change the selected files without changing their metadata indices.
    pub async fn update_only_files(&self, handle: &TorrentHandle, indices: &[usize]) -> Result<()> {
        let count = handle
            .0
            .with_metadata(|metadata| metadata.file_infos.len())
            .map_err(|error| Error::other(error.to_string()))?;
        validate_only_files(indices, count)?;
        self.inner
            .update_only_files(
                handle.inner(),
                &indices.iter().copied().collect::<HashSet<_>>(),
            )
            .await
            .map_err(|error| Error::other(error.to_string()))
    }

    pub(super) async fn check_seeding(
        &self,
        handle: &TorrentHandle,
        snapshot: &TorrentSnapshot,
    ) -> Result<bool> {
        check_seeding(
            &self.inner,
            &self.seeding,
            &self.tuning,
            handle.inner(),
            snapshot,
        )
        .await
    }

    /// Poll until completed, seeding limit hit, or `cancel` becomes true.
    pub async fn run_until_done(
        &self,
        handle: TorrentHandle,
        mut cancel: watch::Receiver<bool>,
        on_tick: impl Fn(TorrentSnapshot) + Send + Sync + 'static,
    ) -> Result<()> {
        loop {
            if *cancel.borrow() {
                let _ = self.pause(&handle).await;
                return Err(Error::Cancelled);
            }
            let snap = Self::stats(&handle);
            on_tick(snap.clone());

            if let Some(error) = &snap.error {
                return Err(Error::other(error));
            }
            if self.check_seeding(&handle, &snap).await? {
                return Ok(());
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                _ = cancel.changed(), if cancel.has_changed().is_ok() => {}
            }
        }
    }

    pub async fn wait_completed(&self, handle: &TorrentHandle) -> Result<()> {
        loop {
            let snap = Self::stats(handle);
            if let Some(error) = snap.error {
                return Err(Error::other(error));
            }
            if snap.finished {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn output_root(&self) -> &PathBuf {
        &self.output_root
    }

    pub fn tuning(&self) -> &TorrentTuning {
        &self.tuning
    }

    /// Cancel DHT/listeners so teardown cannot hang past a metadata timeout.
    pub async fn stop(&self) {
        let torrents = managed_torrents(&self.inner)
            .into_iter()
            .map(|handle| {
                let seeding =
                    self.tuning.allow_seeding && !handle.is_paused() && handle.stats().finished;
                (handle, seeding)
            })
            .collect::<Vec<_>>();
        self.inner.stop().await;
        for (handle, seeding) in torrents {
            if let Err(error) = self.seeding.observe(&handle, seeding, true).await {
                tracing::warn!(%error, "could not checkpoint torrent at shutdown");
            }
        }
    }
}

fn session_data_dir(root: &Path, tuning: &TorrentTuning) -> PathBuf {
    tuning
        .session_data_dir
        .clone()
        .unwrap_or_else(|| root.join(".jyroxa-torrent-session"))
}

fn managed_torrents(session: &Session) -> Vec<ManagedTorrentHandle> {
    session.with_torrents(|torrents| torrents.map(|(_, handle)| handle.clone()).collect())
}

async fn pause_and_checkpoint(
    session: &Session,
    ledger: &Arc<SeedingLedger>,
    handle: &ManagedTorrentHandle,
) -> Result<()> {
    let _pause = ledger.pause_lock.lock().await;
    if !handle.is_paused() {
        if let Err(error) = session.pause(handle).await {
            if !handle.is_paused() {
                return Err(Error::other(error.to_string()));
            }
        }
    }
    ledger.observe(handle, false, true).await?;
    Ok(())
}

async fn check_seeding(
    session: &Session,
    ledger: &Arc<SeedingLedger>,
    tuning: &TorrentTuning,
    handle: &ManagedTorrentHandle,
    snap: &TorrentSnapshot,
) -> Result<bool> {
    if snap.finished && !tuning.allow_seeding {
        pause_and_checkpoint(session, ledger, handle).await?;
        return Ok(true);
    }
    let (uploaded, elapsed) = ledger
        .observe(handle, snap.finished && !handle.is_paused(), false)
        .await?;
    let stop = should_stop_seeding(tuning, snap.finished, uploaded, snap.downloaded, elapsed);
    if stop {
        pause_and_checkpoint(session, ledger, handle).await?;
    }
    Ok(stop)
}

fn monitor_seeding(session: &Arc<Session>, ledger: &Arc<SeedingLedger>, tuning: &TorrentTuning) {
    let weak_session = Arc::downgrade(session);
    let ledger = Arc::clone(ledger);
    let tuning = tuning.clone();
    session.spawn(
        tracing::debug_span!("torrent_seeding"),
        "torrent seeding monitor",
        async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let Some(session) = weak_session.upgrade() else {
                    return Ok(());
                };
                for handle in managed_torrents(&session) {
                    let snap = TorrentSnapshot::from(&handle.stats());
                    if let Err(error) =
                        check_seeding(&session, &ledger, &tuning, &handle, &snap).await
                    {
                        tracing::warn!(%error, "could not pause torrent at seeding limit");
                    }
                }
            }
        },
    );
}

#[cfg(test)]
mod tests;
