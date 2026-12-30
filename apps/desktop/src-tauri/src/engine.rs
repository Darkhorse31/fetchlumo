//! Persistent download queue and jyroxa-core bridge for the desktop shell.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use jyroxa_core::download::{Control, DownloadConfig, DownloadRequest, Downloader};
use jyroxa_core::events::ProgressEvent;
use jyroxa_core::linkgrabber::{GrabOptions, LinkGrabber, LinkInfo, Package};
use jyroxa_core::state::SegmentState;
use jyroxa_core::{build_client, HostStats, Result as CoreResult};
use jyroxa_native_host::handoff::{
    capture_source_to_headers, is_capture_id, CaptureAction, CaptureRequest, CaptureSource,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tokio::sync::{Mutex, RwLock};

pub use crate::queue_store::TaskStatus;
use crate::queue_store::{
    CaptureDecision, CaptureRecord, HistoryProgress, Item as PersistedItem, Snapshot, MAX_TASK_ID,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserFileTypes {
    pub archives: bool,
    pub programs: bool,
    pub video: bool,
    pub audio: bool,
    pub documents: bool,
    pub iso: bool,
}

impl Default for BrowserFileTypes {
    fn default() -> Self {
        Self {
            archives: true,
            programs: true,
            video: true,
            audio: true,
            documents: true,
            iso: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserIntegrationSettings {
    pub enabled: bool,
    pub min_size_bytes: u64,
    pub file_types: BrowserFileTypes,
    pub silent_add: bool,
    pub disabled_hosts: Vec<String>,
    pub chrome_extension_id: String,
    pub edge_extension_id: String,
    #[serde(default = "default_true")]
    pub video_grab_enabled: bool,
}

impl Default for BrowserIntegrationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            min_size_bytes: 0,
            file_types: BrowserFileTypes::default(),
            silent_add: false,
            disabled_hosts: Vec::new(),
            chrome_extension_id: String::new(),
            edge_extension_id: String::new(),
            video_grab_enabled: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub max_concurrent: usize,
    pub max_connections_per_download: usize,
    pub per_host_cap: usize,
    pub global_speed_limit: Option<u64>,
    #[serde(alias = "default_folder")]
    pub download_dir: String,
    pub category_dirs: std::collections::HashMap<String, String>,
    pub clipboard_monitor: bool,
    pub autotune: bool,
    pub start_minimized: bool,
    pub notifications: bool,
    pub close_to_tray: bool,
    pub start_with_windows: bool,
    pub prevent_sleep: bool,
    pub auto_resume: bool,
    pub theme: String,
    pub scheduler_start: Option<String>,
    pub scheduler_stop: Option<String>,
    pub scheduler_days: Vec<u8>,
    pub browser_integration: BrowserIntegrationSettings,
    #[serde(default = "default_torrent_peer_limit")]
    pub torrent_peer_limit: usize,
    #[serde(default = "default_true")]
    pub torrent_merge_trackers: bool,
    #[serde(default)]
    pub torrent_seeding: bool,
    #[serde(default = "default_ratio_limit")]
    pub torrent_ratio_limit: f64,
}

fn default_torrent_peer_limit() -> usize {
    200
}
fn default_ratio_limit() -> f64 {
    1.0
}
fn default_true() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            max_concurrent: 3,
            max_connections_per_download: 8,
            per_host_cap: 16,
            global_speed_limit: None,
            download_dir: default_download_dir(),
            category_dirs: std::collections::HashMap::new(),
            clipboard_monitor: true,
            autotune: true,
            start_minimized: false,
            notifications: true,
            close_to_tray: true,
            start_with_windows: false,
            prevent_sleep: true,
            auto_resume: true,
            theme: "light".into(),
            scheduler_start: None,
            scheduler_stop: None,
            scheduler_days: vec![0, 1, 2, 3, 4, 5, 6],
            browser_integration: BrowserIntegrationSettings::default(),
            torrent_peer_limit: default_torrent_peer_limit(),
            torrent_merge_trackers: true,
            torrent_seeding: false,
            torrent_ratio_limit: default_ratio_limit(),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn default_download_dir() -> String {
    std::env::var("USERPROFILE")
        .map(|h| format!(r"{h}\Downloads"))
        .unwrap_or_else(|_| ".".into())
}

#[cfg(target_os = "linux")]
fn default_download_dir() -> String {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| home.join("Downloads").to_string_lossy().into_owned())
        .unwrap_or_else(|| ".".into())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadView {
    pub id: u64,
    pub urls: Vec<String>,
    pub filename: String,
    pub output: String,
    pub connections: usize,
    pub connections_auto: bool,
    pub sha256: Option<String>,
    pub md5: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_headers: Option<std::collections::HashMap<String, String>>,
    pub status: TaskStatus,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: f64,
    pub segments: Vec<SegmentState>,
    pub error: Option<String>,
    #[serde(default)]
    pub telegram_chat_id: Option<i64>,
    #[serde(default)]
    pub telegram_message_id: Option<u32>,
    #[serde(default = "default_http_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_peers: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_seeds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_progress: Option<jyroxa_core::events::VideoProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torrent_info_hash: Option<String>,
}

fn default_http_kind() -> String {
    "http".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddDownloadArgs {
    pub urls: Vec<String>,
    pub output_dir: String,
    pub filename: String,
    pub connections: usize,
    pub connections_auto: bool,
    pub sha256: Option<String>,
    pub md5: Option<String>,
    pub http_headers: Option<std::collections::HashMap<String, String>>,
    #[serde(default)]
    pub torrent_only_files: Option<Vec<usize>>,
    #[serde(default)]
    pub torrent_info_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GrabOptionsDto {
    pub deep: bool,
    pub include_ext: Option<Vec<String>>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub host_filter: Option<String>,
    pub no_probe: bool,
}

impl From<&GrabOptionsDto> for GrabOptions {
    fn from(d: &GrabOptionsDto) -> Self {
        GrabOptions {
            deep: d.deep,
            include_ext: d.include_ext.clone(),
            min_size: d.min_size,
            max_size: d.max_size,
            host_filter: d.host_filter.clone(),
            concurrency: 16,
            no_probe: d.no_probe,
        }
    }
}

struct InnerItem {
    view: DownloadView,
    control: Option<Control>,
    torrent_cancel: Option<tokio::sync::watch::Sender<bool>>,
    torrent_only_files: Option<Vec<usize>>,
}

enum ResumeAction {
    Live,
    Respawn,
}

pub struct DesktopEngine {
    downloader: Arc<RwLock<Downloader>>,
    linkgrabber: Arc<LinkGrabber>,
    items: Arc<Mutex<HashMap<u64, InnerItem>>>,
    // All access that changes this ledger holds the items lock first.
    captures: std::sync::Mutex<BTreeMap<String, CaptureRecord>>,
    // Request headers for an in-flight capture stay in memory only.
    capture_headers: std::sync::Mutex<BTreeMap<String, std::collections::HashMap<String, String>>>,
    // Paused tasks created by a non-silent browser capture, waiting for Add Download confirm.
    pending_capture_confirms: std::sync::Mutex<HashSet<u64>>,
    #[cfg(windows)]
    _queue_writer: std::fs::File,
    pending: Arc<Mutex<VecDeque<u64>>>,
    active_count: Arc<Mutex<usize>>,
    next_id: AtomicU64,
    settings: Arc<Mutex<AppSettings>>,
    /// Cached `close_to_tray` for synchronous window close handling (no async lock).
    close_to_tray_cached: AtomicBool,
    data_dir: PathBuf,
    telegram: Arc<jyroxa_core::TelegramClientPool>,
    weak: Weak<Self>,
}

impl DesktopEngine {
    pub fn build(data_dir: PathBuf) -> CoreResult<Arc<Self>> {
        let client = build_client()?;
        let host_stats = Arc::new(HostStats::with_file(data_dir.join("hoststats.json")));
        let config = DownloadConfig {
            autotune: true,
            ..DownloadConfig::default()
        };

        let downloader = Arc::new(RwLock::new(
            Downloader::new(config)?
                .with_client(client.clone())
                .with_host_stats(host_stats),
        ));
        let telegram = Arc::new(jyroxa_core::TelegramClientPool::new(&data_dir));
        let linkgrabber =
            Arc::new(LinkGrabber::new(client.clone()).with_telegram_pool(Arc::clone(&telegram)));

        let mut settings = AppSettings::default();
        let settings_path = data_dir.join("settings.json");
        if let Ok(text) = std::fs::read_to_string(&settings_path) {
            if let Ok(s) = serde_json::from_str(&text) {
                settings = s;
            }
        }
        #[cfg(windows)]
        let queue_writer = crate::queue_store::acquire_writer(&data_dir)?;
        let snapshot = Snapshot::load(&data_dir)?;
        let next_id = snapshot.next_id;
        let items = snapshot
            .items
            .into_iter()
            .map(|item| {
                let restored = Self::restore_item(item, settings.auto_resume);
                (restored.view.id, restored)
            })
            .collect();

        let close_to_tray = settings.close_to_tray;
        crate::platform::set_close_to_tray(close_to_tray);
        let engine = Arc::new_cyclic(|weak| DesktopEngine {
            downloader,
            linkgrabber,
            items: Arc::new(Mutex::new(items)),
            captures: std::sync::Mutex::new(snapshot.captures),
            capture_headers: std::sync::Mutex::new(BTreeMap::new()),
            pending_capture_confirms: std::sync::Mutex::new(HashSet::new()),
            #[cfg(windows)]
            _queue_writer: queue_writer,
            pending: Arc::new(Mutex::new(VecDeque::new())),
            active_count: Arc::new(Mutex::new(0)),
            next_id: AtomicU64::new(next_id),
            settings: Arc::new(Mutex::new(settings)),
            close_to_tray_cached: AtomicBool::new(close_to_tray),
            data_dir,
            telegram,
            weak: weak.clone(),
        });
        Ok(engine)
    }

    #[allow(dead_code)]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    #[allow(dead_code)]
    pub fn close_to_tray(&self) -> bool {
        self.close_to_tray_cached.load(Ordering::Relaxed)
    }

    pub async fn get_settings(&self) -> AppSettings {
        self.settings.lock().await.clone()
    }

    pub async fn set_settings(
        &self,
        s: AppSettings,
        app_name: &str,
        exe: Option<&Path>,
    ) -> CoreResult<()> {
        {
            let mut settings = self.settings.lock().await;
            *settings = s.clone();
        }
        self.close_to_tray_cached
            .store(s.close_to_tray, Ordering::Release);
        crate::platform::set_close_to_tray(s.close_to_tray);
        {
            let mut dl = self.downloader.write().await;
            dl.set_global_limit(s.global_speed_limit);
            let mut cfg = dl.config().clone();
            cfg.max_connections = s.per_host_cap.min(jyroxa_core::MAX_CONNECTIONS);
            cfg.autotune = s.autotune;
            dl.set_config(cfg);
        }
        #[cfg(windows)]
        if let Some(exe) = exe {
            crate::platform::set_run_at_startup(
                app_name,
                exe,
                s.start_with_windows,
                s.start_minimized,
            );
        }
        #[cfg(not(windows))]
        let _ = (app_name, exe);
        self.save_settings(&s)?;
        Ok(())
    }

    pub async fn default_category_dirs(
        &self,
        product_label: &str,
    ) -> std::collections::HashMap<String, String> {
        let download_dir = self.settings.lock().await.download_dir.clone();
        let base = PathBuf::from(download_dir);
        let root = base.join(product_label);
        let mut map = std::collections::HashMap::new();
        for (key, folder) in [
            ("Video", "Video"),
            ("Music", "Music"),
            ("Documents", "Documents"),
            ("Compressed", "Compressed"),
            ("Programs", "Programs"),
            ("Other", "Other"),
        ] {
            map.insert(key.into(), root.join(folder).to_string_lossy().into_owned());
        }
        map
    }

    pub fn suggest_save_path(&self, dir: &str, name: &str) -> String {
        jyroxa_core::dedupe_path(dir, name)
            .to_string_lossy()
            .into_owned()
    }

    pub async fn probe_url(&self, url: &str) -> CoreResult<jyroxa_core::ProbeInfo> {
        let normalized = normalize_user_url(url);
        if jyroxa_core::video::is_youtube_page(&normalized) {
            return crate::video_sidecar::probe_video(
                &normalized,
                &std::collections::HashMap::new(),
            )
            .await
            .map_err(jyroxa_core::Error::other);
        }
        if jyroxa_core::is_telegram_post_url(&normalized) {
            let client = build_client()?;
            let pool = self.telegram.as_ref();
            match jyroxa_core::probe_post_with_pool(&client, Some(pool), &normalized).await {
                Ok(item) => return Ok(telegram_item_to_probe(&item, &normalized)),
                Err(jyroxa_core::TelegramError::MediaNeedsAccount) => {
                    return Ok(jyroxa_core::ProbeInfo {
                        video_formats: None,
                        final_url: normalized.clone(),
                        suggested_name: "telegram_post".into(),
                        size: None,
                        mime: None,
                        resumable: true,
                        category: jyroxa_core::Category::Other,
                        server: "Telegram".into(),
                        protocol: "MTProto".into(),
                        telegram_login_required: true,
                    });
                }
                Err(e) => {
                    return Err(jyroxa_core::Error::other(e.to_string()));
                }
            }
        }
        let client = build_client()?;
        jyroxa_core::probe_url(&client, &normalized, std::time::Duration::from_secs(10)).await
    }

    pub async fn probe_torrent(
        &self,
        source: &str,
    ) -> CoreResult<jyroxa_core::torrent::TorrentProbeInfo> {
        crate::torrent_host::probe_torrent_via_sidecar(source).await
    }

    pub async fn probe_url_with_headers(
        &self,
        url: &str,
        headers: std::collections::HashMap<String, String>,
    ) -> CoreResult<jyroxa_core::ProbeInfo> {
        let normalized = normalize_user_url(url);
        if jyroxa_core::video::is_youtube_page(&normalized) {
            return crate::video_sidecar::probe_video(&normalized, &headers)
                .await
                .map_err(jyroxa_core::Error::other);
        }
        let client = build_client()?;
        jyroxa_core::probe_url_with_headers(
            &client,
            &normalized,
            &headers,
            std::time::Duration::from_secs(10),
        )
        .await
    }

    pub fn telegram(&self) -> Arc<jyroxa_core::TelegramClientPool> {
        Arc::clone(&self.telegram)
    }

    pub async fn pause_many(&self, app: AppHandle, ids: &[u64]) -> usize {
        let mut n = 0usize;
        for &id in ids {
            if self.pause_and_mark(app.clone(), id).await {
                n += 1;
            }
        }
        n
    }

    pub async fn resume_many(&self, app: AppHandle, ids: &[u64]) -> usize {
        let mut n = 0usize;
        for &id in ids {
            if self.resume(app.clone(), id).await {
                n += 1;
            }
        }
        n
    }

    pub async fn cancel_many(&self, app: AppHandle, ids: &[u64]) -> usize {
        let mut n = 0usize;
        for &id in ids {
            if self.cancel(app.clone(), id).await {
                n += 1;
            }
        }
        n
    }

    pub async fn remove_download(&self, app: AppHandle, id: u64, delete_file: bool) -> bool {
        if delete_file {
            let items = self.items.lock().await;
            let Some(inner) = items.get(&id) else {
                return false;
            };
            if Self::active_file_destination(&items, &inner.view.output, id) {
                return false;
            }
        }
        let _ = self.cancel(app.clone(), id).await;
        {
            let mut items = self.items.lock().await;
            if delete_file
                && items.get(&id).is_some_and(|inner| {
                    Self::active_file_destination(&items, &inner.view.output, id)
                })
            {
                return false;
            }
            let Some(inner) = items.remove(&id) else {
                return false;
            };
            if self.write_queue_snapshot(&items).is_err() {
                items.insert(id, inner);
                return false;
            }
            if delete_file {
                // Hold queue ownership while removing the selected file so a
                // new task cannot claim the destination between the two steps.
                let path = PathBuf::from(&inner.view.output);
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_file(path.with_extension("part"));
                let state = path.with_extension("state.json");
                let _ = std::fs::remove_file(state);
            }
        }
        let _ = app.emit("downloads-changed", ());
        true
    }

    pub async fn remove_many(&self, app: AppHandle, ids: &[u64], delete_file: bool) -> usize {
        let mut n = 0usize;
        for &id in ids {
            if self.remove_download(app.clone(), id, delete_file).await {
                n += 1;
            }
        }
        n
    }

    pub async fn retry_download(&self, app: AppHandle, id: u64) -> bool {
        {
            let mut items = self.items.lock().await;
            let Some(inner) = items.get(&id) else {
                return false;
            };
            if !matches!(
                inner.view.status,
                TaskStatus::Failed | TaskStatus::Cancelled
            ) || inner.control.is_some()
                || inner.torrent_cancel.is_some()
                || (inner.view.kind != "torrent"
                    && Self::active_file_destination(&items, &inner.view.output, id))
            {
                return false;
            }
            let previous = inner.view.clone();
            let inner = items.get_mut(&id).expect("retry item is locked");
            inner.view.status = TaskStatus::Queued;
            inner.view.error = None;
            inner.view.video_progress = None;
            // Torrents resume from the on-disk session; keep progress for HTTP retries only reset.
            if inner.view.kind != "torrent" {
                inner.view.downloaded = 0;
            }
            inner.view.speed_bps = 0.0;
            if self.write_queue_snapshot(&items).is_err() {
                items.get_mut(&id).expect("retry item is locked").view = previous;
                return false;
            }
        }
        let settings = self.settings.lock().await.clone();
        self.enqueue(id).await;
        self.pump_queue(app.clone(), settings.max_concurrent).await;
        let _ = app.emit("downloads-changed", ());
        true
    }

    pub async fn pause_all(&self, app: AppHandle) -> usize {
        let ids: Vec<u64> = {
            let items = self.items.lock().await;
            items
                .values()
                .filter(|i| matches!(i.view.status, TaskStatus::Running | TaskStatus::Starting))
                .map(|i| i.view.id)
                .collect()
        };
        self.pause_many(app, &ids).await
    }

    pub async fn resume_all(&self, app: AppHandle) -> usize {
        let ids: Vec<u64> = {
            let items = self.items.lock().await;
            items
                .values()
                .filter(|i| i.view.status == TaskStatus::Paused)
                .map(|i| i.view.id)
                .collect()
        };
        self.resume_many(app, &ids).await
    }

    pub async fn tray_snapshot(&self) -> (usize, f64, f64) {
        let items = self.items.lock().await;
        let mut active = 0usize;
        let mut pct_sum = 0.0f64;
        let mut pct_count = 0usize;
        let mut speed = 0.0f64;
        for inner in items.values() {
            if matches!(
                inner.view.status,
                TaskStatus::Running | TaskStatus::Starting
            ) {
                active += 1;
                speed += inner.view.speed_bps;
                if let Some(total) = inner.view.total.filter(|&t| t > 0) {
                    pct_sum += (inner.view.downloaded as f64 / total as f64) * 100.0;
                    pct_count += 1;
                }
            }
        }
        let pct = if pct_count > 0 {
            pct_sum / pct_count as f64
        } else {
            0.0
        };
        (active, pct, speed)
    }

    fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    fn schedule_queue_persist(engine: Arc<Self>) {
        tauri::async_runtime::spawn(async move {
            let _ = engine.save_queue_snapshot().await;
        });
    }

    fn delete_download_artifacts(output: &str) {
        let path = PathBuf::from(output);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("part"));
        let _ = std::fs::remove_file(jyroxa_core::state::DownloadState::state_path(&path));
        let _ = std::fs::remove_file(jyroxa_core::state::DownloadState::legacy_state_path(&path));
    }

    fn progress_from_state(output: &Path) -> (u64, Option<u64>, Vec<SegmentState>) {
        match jyroxa_core::state::DownloadState::load_for_output(output) {
            Ok(Some(st)) => {
                let downloaded = st.segments.iter().map(|s| s.downloaded).sum();
                (downloaded, st.total_size, st.segments)
            }
            _ => (0, None, Vec::new()),
        }
    }

    fn save_settings(&self, s: &AppSettings) -> CoreResult<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        let text = serde_json::to_string_pretty(s)?;
        std::fs::write(self.settings_path(), text)?;
        Ok(())
    }

    pub async fn save_queue_snapshot(&self) -> CoreResult<()> {
        let items = self.items.lock().await;
        self.write_queue_snapshot(&items)
    }

    fn write_queue_snapshot(&self, items: &HashMap<u64, InnerItem>) -> CoreResult<()> {
        let captures = self.captures.lock().expect("capture ledger lock");
        self.write_queue_and_captures(items, &captures)
    }

    fn write_queue_and_captures(
        &self,
        items: &HashMap<u64, InnerItem>,
        captures: &BTreeMap<String, CaptureRecord>,
    ) -> CoreResult<()> {
        let mut persisted = Vec::new();
        for inner in items.values() {
            let v = &inner.view;
            persisted.push(PersistedItem {
                id: v.id,
                urls: v.urls.clone(),
                output: v.output.clone(),
                filename: v.filename.clone(),
                connections: v.connections,
                connections_auto: v.connections_auto,
                sha256: v.sha256.clone(),
                md5: v.md5.clone(),
                status: v.status.clone(),
                kind: v.kind.clone(),
                history: v.status.is_terminal().then_some(HistoryProgress {
                    downloaded: v.downloaded,
                    total: v.total,
                }),
                torrent_only_files: inner.torrent_only_files.clone(),
                torrent_info_hash: v.torrent_info_hash.clone(),
            });
        }
        persisted.sort_unstable_by_key(|item| item.id);
        let mut snapshot = Snapshot::new(self.next_id.load(Ordering::Relaxed), persisted);
        snapshot.captures = captures.clone();
        snapshot.save(&self.data_dir)
    }

    async fn commit_queued(&self, item: InnerItem) -> CoreResult<()> {
        let id = item.view.id;
        let mut items = self.items.lock().await;
        if item.view.kind != "torrent"
            && Self::active_file_destination(&items, &item.view.output, id)
        {
            return Err(jyroxa_core::Error::other(
                "another download already uses this destination",
            ));
        }
        let captures = self.captures.lock().expect("capture ledger lock");
        let now = crate::browser_integration::capture_time();
        if captures.values().any(|capture| match &capture.decision {
            CaptureDecision::Prepared {
                expires_at,
                item: reserved,
            } => {
                expires_at.map_or(true, |deadline| now < deadline)
                    && Self::same_output(&item.view.output, &reserved.output)
            }
            CaptureDecision::Committed { task_id } => items
                .get(task_id)
                .is_some_and(|active| Self::same_output(&item.view.output, &active.view.output)),
            _ => false,
        }) {
            return Err(jyroxa_core::Error::other(
                "destination is reserved by a browser capture",
            ));
        }
        items.insert(id, item);
        if let Err(error) = self.write_queue_and_captures(&items, &captures) {
            items.remove(&id);
            return Err(error);
        }
        Ok(())
    }

    fn active_file_destination(items: &HashMap<u64, InnerItem>, output: &str, except: u64) -> bool {
        items.values().any(|existing| {
            let view = &existing.view;
            view.id != except
                && view.kind != "torrent"
                && !view.status.is_terminal()
                && Self::same_output(output, &view.output)
        })
    }

    fn same_output(first: &str, second: &str) -> bool {
        #[cfg(windows)]
        {
            fn windows_path(value: &str) -> String {
                let normalized = value.replace('/', "\\").to_lowercase();
                if let Some(unc) = normalized.strip_prefix(r"\\?\unc\") {
                    format!(r"\\{unc}")
                } else {
                    normalized
                        .strip_prefix(r"\\?\")
                        .unwrap_or(&normalized)
                        .to_owned()
                }
            }
            Path::new(&windows_path(first)) == Path::new(&windows_path(second))
        }
        #[cfg(not(windows))]
        {
            Path::new(first) == Path::new(second)
        }
    }

    fn valid_filename(filename: &str) -> bool {
        if filename.is_empty()
            || filename.ends_with([' ', '.'])
            || filename.encode_utf16().count() > 255
            || filename.chars().any(|c| {
                c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            })
        {
            return false;
        }
        let stem = filename
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let port = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"));
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !port.is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }

    fn file_output(directory: &Path, filename: &str) -> CoreResult<PathBuf> {
        if directory.as_os_str().is_empty() {
            return Err(jyroxa_core::Error::other("select a download folder"));
        }
        if !Self::valid_filename(filename) {
            return Err(jyroxa_core::Error::other("invalid destination filename"));
        }

        let output = directory.join(filename);
        match std::fs::symlink_metadata(&output) {
            Ok(metadata) if Self::is_regular_destination(&metadata) => {}
            Ok(_) => {
                return Err(jyroxa_core::Error::other(
                    "destination is not a regular file",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(output)
    }

    fn is_regular_destination(metadata: &std::fs::Metadata) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return false;
            }
        }
        metadata.is_file()
    }

    fn url_has_credentials(raw: &str) -> bool {
        url::Url::parse(raw)
            .ok()
            .is_some_and(|parsed| !parsed.username().is_empty() || parsed.password().is_some())
    }

    fn capture_download_url(source: &CaptureSource) -> &str {
        source
            .final_url
            .as_deref()
            .map(str::trim)
            .filter(|value| {
                url::Url::parse(value)
                    .ok()
                    .is_some_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
            })
            .unwrap_or(source.url.as_str())
    }

    fn capture_item(source: &CaptureSource, settings: &AppSettings) -> CoreResult<PersistedItem> {
        let integration = &settings.browser_integration;
        let invalid_source = || jyroxa_core::Error::other("source requires a browser download");
        if Self::url_has_credentials(&source.url)
            || source
                .final_url
                .as_deref()
                .is_some_and(Self::url_has_credentials)
        {
            return Err(invalid_source());
        }
        let chosen = Self::capture_download_url(source);
        let url = url::Url::parse(chosen).map_err(|_| invalid_source())?;
        if !integration.enabled
            || !is_capture_id(&source.browser_key)
            || chosen.len() > 8192
            || !matches!(url.scheme(), "http" | "https")
            || url.host_str().map_or(true, |host| {
                integration
                    .disabled_hosts
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(host))
            })
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || jyroxa_core::torrent::is_torrent_source(url.as_str())
            || jyroxa_core::video::is_youtube_page(url.as_str())
            || jyroxa_core::is_telegram_post_url(url.as_str())
        {
            return Err(invalid_source());
        }

        let filename = &source.filename;
        if !Self::valid_filename(filename) || filename.len() > 200 || filename.starts_with('.') {
            return Err(jyroxa_core::Error::other("invalid capture filename"));
        }
        let directory = Path::new(&settings.download_dir);
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(jyroxa_core::Error::other(
                "capture download directory is unavailable",
            ));
        }
        let directory = directory.canonicalize()?;
        tempfile::Builder::new()
            .prefix(".capture-")
            .tempfile_in(&directory)?;
        let output = directory.join(filename);
        Ok(PersistedItem {
            id: 0,
            urls: vec![url.into()],
            output: output.to_string_lossy().into_owned(),
            filename: filename.clone(),
            connections: settings.max_connections_per_download,
            connections_auto: true,
            sha256: None,
            md5: None,
            status: TaskStatus::Queued,
            kind: "http".into(),
            history: None,
            torrent_only_files: None,
            torrent_info_hash: None,
        })
    }

    fn capture_destination_available(items: &HashMap<u64, InnerItem>, output: &str) -> bool {
        matches!(
            std::fs::symlink_metadata(output),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) && !items
            .values()
            .any(|item| Self::same_output(output, &item.view.output))
    }

    pub(crate) async fn decide_capture(
        &self,
        request: CaptureRequest,
        now: u64,
    ) -> CoreResult<(Option<CaptureDecision>, Option<u64>)> {
        if !is_capture_id(&request.request_id) {
            return Err(jyroxa_core::Error::other("invalid capture request ID"));
        }
        let settings = self.settings.lock().await.clone();
        let mut items = self.items.lock().await;
        let mut captures = self.captures.lock().expect("capture ledger lock");
        let key = request.request_id;
        let old = captures.get(&key).cloned();

        let prepare = match &request.action {
            CaptureAction::Prepare { source } => {
                let digest = Sha256::digest(serde_json::to_vec(source)?);
                Some((format!("{digest:x}"), source))
            }
            _ => None,
        };
        if let (Some(existing), Some((fingerprint, _))) = (&old, &prepare) {
            if existing.fingerprint != *fingerprint {
                return Err(jyroxa_core::Error::other("conflicting capture request"));
            }
        }

        let mut new_task_id = None;
        let record = match (&old, &request.action) {
            (Some(existing), _)
                if matches!(
                    existing.decision,
                    CaptureDecision::Prepared { expires_at: Some(deadline), .. } if now >= deadline
                ) =>
            {
                self.capture_headers
                    .lock()
                    .expect("capture headers lock")
                    .remove(&key);
                CaptureRecord {
                    fingerprint: existing.fingerprint.clone(),
                    decision: CaptureDecision::Expired,
                }
            }
            (Some(existing), action) => {
                let decision = match (&existing.decision, action) {
                    (CaptureDecision::Prepared { .. }, CaptureAction::Abort) => {
                        self.capture_headers
                            .lock()
                            .expect("capture headers lock")
                            .remove(&key);
                        CaptureDecision::Aborted
                    }
                    (
                        CaptureDecision::Prepared {
                            expires_at: Some(_),
                            item,
                        },
                        CaptureAction::Arm,
                    ) => {
                        if !settings.browser_integration.enabled
                            || !Self::capture_destination_available(&items, &item.output)
                        {
                            return Err(jyroxa_core::Error::other(
                                "capture can no longer be armed",
                            ));
                        }
                        CaptureDecision::Prepared {
                            expires_at: None,
                            item: item.clone(),
                        }
                    }
                    (
                        CaptureDecision::Prepared {
                            expires_at: None,
                            item,
                        },
                        CaptureAction::Commit,
                    ) => {
                        if !Self::capture_destination_available(&items, &item.output) {
                            return Err(jyroxa_core::Error::other(
                                "capture destination is occupied",
                            ));
                        }
                        let id = self.allocate_task_id()?;
                        let mut item = *item.clone();
                        item.id = id;
                        let mut restored = Self::restore_item(item, true);
                        if let Some(headers) = self
                            .capture_headers
                            .lock()
                            .expect("capture headers lock")
                            .get(&key)
                            .cloned()
                        {
                            if !headers.is_empty() {
                                restored.view.http_headers = Some(headers);
                            }
                        }
                        if !settings.browser_integration.silent_add {
                            restored.view.status = TaskStatus::Paused;
                        }
                        items.insert(id, restored);
                        new_task_id = Some(id);
                        CaptureDecision::Committed { task_id: id }
                    }
                    _ => return Ok((Some(existing.decision.clone()), None)),
                };
                CaptureRecord {
                    fingerprint: existing.fingerprint.clone(),
                    decision,
                }
            }
            (None, CaptureAction::Prepare { .. }) => {
                let (fingerprint, source) = prepare.expect("prepare source");
                let item = Self::capture_item(source, &settings)?;
                let headers: std::collections::HashMap<String, String> =
                    capture_source_to_headers(source).into_iter().collect();
                if !headers.is_empty() {
                    self.capture_headers
                        .lock()
                        .expect("capture headers lock")
                        .insert(key.clone(), headers);
                }
                let reserved = captures.values().any(|capture| match &capture.decision {
                    CaptureDecision::Prepared {
                        expires_at,
                        item: other,
                    } => {
                        expires_at.map_or(true, |deadline| now < deadline)
                            && Self::same_output(&other.output, &item.output)
                    }
                    _ => false,
                });
                if reserved || !Self::capture_destination_available(&items, &item.output) {
                    self.capture_headers
                        .lock()
                        .expect("capture headers lock")
                        .remove(&key);
                    return Err(jyroxa_core::Error::other("capture destination is occupied"));
                }
                CaptureRecord {
                    fingerprint,
                    decision: CaptureDecision::Prepared {
                        expires_at: Some(now.saturating_add(120)),
                        item: Box::new(item),
                    },
                }
            }
            (None, _) => return Ok((None, None)),
        };

        let decision = record.decision.clone();
        captures.insert(key.clone(), record);
        if let Err(error) = self.write_queue_and_captures(&items, &captures) {
            if let Some(id) = new_task_id {
                items.remove(&id);
            }
            match old {
                Some(previous) => {
                    captures.insert(key.clone(), previous);
                }
                None => {
                    captures.remove(&key);
                    self.capture_headers
                        .lock()
                        .expect("capture headers lock")
                        .remove(&key);
                }
            };
            return Err(error);
        }
        if new_task_id.is_some() {
            self.capture_headers
                .lock()
                .expect("capture headers lock")
                .remove(&key);
        }
        if let Some(id) = new_task_id {
            if !settings.browser_integration.silent_add {
                self.pending_capture_confirms
                    .lock()
                    .expect("pending capture confirms")
                    .insert(id);
            }
        }
        Ok((Some(decision), new_task_id))
    }

    fn destination_available_for(
        items: &HashMap<u64, InnerItem>,
        output: &str,
        except: u64,
    ) -> bool {
        matches!(
            std::fs::symlink_metadata(output),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        ) && !Self::active_file_destination(items, output, except)
    }

    /// Confirm a paused non-silent capture when Add Download is submitted.
    /// Returns true when the caller should resume that task.
    async fn confirm_paused_browser_capture(
        &self,
        existing: u64,
        args: &AddDownloadArgs,
    ) -> CoreResult<bool> {
        let pending = self
            .pending_capture_confirms
            .lock()
            .expect("pending capture confirms")
            .contains(&existing);
        if !pending {
            return Ok(false);
        }

        let mut items = self.items.lock().await;
        let Some(inner) = items.get(&existing) else {
            self.pending_capture_confirms
                .lock()
                .expect("pending capture confirms")
                .remove(&existing);
            return Ok(false);
        };
        if inner.view.status != TaskStatus::Paused {
            drop(items);
            self.pending_capture_confirms
                .lock()
                .expect("pending capture confirms")
                .remove(&existing);
            return Ok(false);
        }

        let current_filename = inner.view.filename.clone();
        let current_output = inner.view.output.clone();
        let current_headers = inner.view.http_headers.clone();
        let edited_filename = args.filename.trim();
        let filename = if edited_filename.is_empty() {
            current_filename.clone()
        } else {
            edited_filename.to_string()
        };
        let directory = if args.output_dir.trim().is_empty() {
            Path::new(&current_output)
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        } else {
            PathBuf::from(args.output_dir.trim())
        };

        let mut next_filename = current_filename.clone();
        let mut next_output = current_output.clone();
        if let Ok(candidate) = Self::file_output(&directory, &filename) {
            let candidate = candidate.to_string_lossy().into_owned();
            if Self::same_output(&candidate, &current_output)
                || Self::destination_available_for(&items, &candidate, existing)
            {
                next_filename = filename;
                next_output = candidate;
            }
        }

        if let Some(inner) = items.get_mut(&existing) {
            if args.http_headers.is_some() {
                inner.view.http_headers = args.http_headers.clone();
            }
            inner.view.filename = next_filename;
            inner.view.output = next_output;
        }
        if let Err(error) = self.write_queue_snapshot(&items) {
            if let Some(inner) = items.get_mut(&existing) {
                inner.view.filename = current_filename;
                inner.view.output = current_output;
                inner.view.http_headers = current_headers;
            }
            return Err(error);
        }
        drop(items);
        self.pending_capture_confirms
            .lock()
            .expect("pending capture confirms")
            .remove(&existing);
        Ok(true)
    }

    pub(crate) async fn schedule_captured_task(&self, app: AppHandle, id: u64) {
        let _ = app.emit("downloads-changed", ());
        self.enqueue(id).await;
        let max_concurrent = self.settings.lock().await.max_concurrent;
        self.pump_queue(app, max_concurrent).await;
    }

    pub(crate) async fn captured_handoff_payload(&self, id: u64) -> Option<serde_json::Value> {
        let items = self.items.lock().await;
        let inner = items.get(&id)?;
        let headers = inner.view.http_headers.clone().unwrap_or_default();
        Some(serde_json::json!({
            "url": inner.view.urls.first(),
            "filename": inner.view.filename,
            "referrer": headers.get("Referer"),
            "cookies": headers.get("Cookie"),
            "user_agent": headers.get("User-Agent"),
            "http_headers": headers,
        }))
    }

    fn allocate_task_id(&self) -> CoreResult<u64> {
        let mut id = self.next_id.load(Ordering::Relaxed);
        loop {
            if id > MAX_TASK_ID {
                return Err(jyroxa_core::Error::other("download task IDs exhausted"));
            }
            match self.next_id.compare_exchange_weak(
                id,
                id + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(id),
                Err(current) => id = current,
            }
        }
    }

    fn restore_item(item: PersistedItem, auto_resume: bool) -> InnerItem {
        let urls: Vec<String> = item
            .urls
            .iter()
            .map(|u| jyroxa_core::torrent::normalize_torrent_input(u))
            .collect();
        let output = PathBuf::from(&item.output);
        let filename = if item.filename.is_empty() {
            output
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("download.bin")
                .to_string()
        } else {
            item.filename.clone()
        };
        let status = match item.status {
            TaskStatus::Queued | TaskStatus::Running | TaskStatus::Starting if !auto_resume => {
                TaskStatus::Paused
            }
            TaskStatus::Running | TaskStatus::Starting => TaskStatus::Queued,
            other => other,
        };
        let is_torrent = item.kind == "torrent" || crate::torrent_host::primary_is_torrent(&urls);
        let (downloaded, total, segments) = if status.is_terminal() {
            item.history
                .as_ref()
                .map_or((0, None, Vec::new()), |history| {
                    (history.downloaded, history.total, Vec::new())
                })
        } else if is_torrent {
            (
                crate::torrent_host::torrent_bytes_on_disk(&output),
                None,
                Vec::new(),
            )
        } else if status == TaskStatus::Paused {
            Self::progress_from_state(&output)
        } else {
            (0, None, Vec::new())
        };
        let connections = if item.connections_auto {
            // Auto: let the tuner use up to the engine maximum; it starts
            // wide for big files and only climbs when that is faster.
            jyroxa_core::MAX_CONNECTIONS
        } else {
            item.connections.clamp(1, jyroxa_core::MAX_CONNECTIONS)
        };
        // Error strings from network providers can contain sensitive request
        // details. Retain the failure status without storing those strings.
        let error = (status == TaskStatus::Failed)
            .then(|| "The previous transfer failed. Review the download and retry.".into());
        let view = DownloadView {
            id: item.id,
            urls: urls.clone(),
            filename: filename.clone(),
            output: item.output.clone(),
            connections,
            connections_auto: item.connections_auto,
            sha256: item.sha256.clone(),
            md5: item.md5.clone(),
            http_headers: None,
            status,
            downloaded,
            total,
            speed_bps: 0.0,
            segments,
            error,
            kind: if is_torrent {
                "torrent".into()
            } else {
                default_http_kind()
            },
            torrent_peers: None,
            torrent_seeds: None,
            torrent_ratio: None,
            status_note: None,
            video_progress: None,
            torrent_info_hash: item.torrent_info_hash.clone(),
            telegram_chat_id: None,
            telegram_message_id: None,
        };
        InnerItem {
            view,
            control: None,
            torrent_cancel: None,
            torrent_only_files: item.torrent_only_files,
        }
    }

    pub async fn restore_queue(&self, app: AppHandle) -> CoreResult<()> {
        let settings = self.settings.lock().await.clone();
        let mut queued: Vec<_> = self
            .items
            .lock()
            .await
            .values()
            .filter(|item| item.view.status == TaskStatus::Queued)
            .map(|item| item.view.id)
            .collect();
        queued.sort_unstable();
        for id in queued {
            self.enqueue(id).await;
        }
        let _ = app.emit("downloads-changed", ());
        self.pump_queue(app, settings.max_concurrent).await;
        Ok(())
    }

    pub async fn list_downloads(&self) -> Vec<DownloadView> {
        let items = self.items.lock().await;
        let mut out: Vec<_> = items
            .values()
            .map(|i| {
                let mut view = i.view.clone();
                // Authenticated request headers are used only by the transfer worker.
                view.http_headers = None;
                view
            })
            .collect();
        out.sort_by_key(|v| v.id);
        out
    }

    async fn queue_telegram_item(
        &self,
        app: AppHandle,
        args: AddDownloadArgs,
        telegram_mtproto: Option<(i64, u32)>,
        settings: &AppSettings,
    ) -> CoreResult<u64> {
        let output = Self::file_output(Path::new(&args.output_dir), &args.filename)?;
        let id = self.allocate_task_id()?;
        let connections = if args.connections_auto {
            jyroxa_core::MAX_CONNECTIONS
        } else {
            args.connections.clamp(1, jyroxa_core::MAX_CONNECTIONS)
        };
        let (telegram_chat_id, telegram_message_id) = match telegram_mtproto {
            Some((c, m)) => (Some(c), Some(m)),
            None => (None, None),
        };
        let view = DownloadView {
            id,
            urls: args.urls.clone(),
            filename: args.filename.clone(),
            output: output.to_string_lossy().into_owned(),
            connections,
            connections_auto: args.connections_auto,
            sha256: args.sha256.clone(),
            md5: args.md5.clone(),
            http_headers: args.http_headers.clone(),
            status: TaskStatus::Queued,
            downloaded: 0,
            total: None,
            speed_bps: 0.0,
            segments: Vec::new(),
            error: None,
            kind: default_http_kind(),
            torrent_peers: None,
            torrent_seeds: None,
            torrent_ratio: None,
            status_note: None,
            video_progress: None,
            torrent_info_hash: None,
            telegram_chat_id,
            telegram_message_id,
        };
        self.commit_queued(InnerItem {
            view,
            control: None,
            torrent_cancel: None,
            torrent_only_files: None,
        })
        .await?;
        let _ = app.emit("downloads-changed", ());
        self.enqueue(id).await;
        self.pump_queue(app, settings.max_concurrent).await;
        Ok(id)
    }

    async fn find_existing_download(
        &self,
        urls: &[String],
        info_hash: Option<&str>,
        is_torrent: bool,
    ) -> Option<u64> {
        let items = self.items.lock().await;
        let first = urls.first().map(String::as_str);
        for inner in items.values() {
            let v = &inner.view;
            if is_torrent && v.kind != "torrent" {
                continue;
            }
            if !is_torrent && v.kind == "torrent" {
                continue;
            }
            if let Some(h) = info_hash {
                if v.torrent_info_hash.as_deref() == Some(h) {
                    return Some(v.id);
                }
            }
            if first.is_some() && v.urls.first().map(String::as_str) == first {
                return Some(v.id);
            }
        }
        None
    }

    pub async fn add_download(&self, app: AppHandle, mut args: AddDownloadArgs) -> CoreResult<u64> {
        if args.urls.is_empty() {
            return Err(jyroxa_core::Error::other("at least one URL required"));
        }
        args.urls = args
            .urls
            .iter()
            .map(|u| jyroxa_core::torrent::normalize_torrent_input(u))
            .collect();
        let first = normalize_user_url(&args.urls[0]);
        if jyroxa_core::video::is_youtube_page(&first) {
            args.http_headers
                .get_or_insert_with(Default::default)
                .insert("X-Jyroxa-Ytdlp-Page".into(), "1".into());
            if args.filename.is_empty()
                || args.filename == "download"
                || !args.filename.contains('.')
            {
                let info =
                    crate::video_sidecar::probe_video(&first, args.http_headers.as_ref().unwrap())
                        .await
                        .map_err(jyroxa_core::Error::other)?;
                args.filename = info.suggested_name;
            }
        }
        let mut telegram_mtproto: Option<(i64, u32)> = None;
        if jyroxa_core::is_telegram_post_url(&first) {
            let client = build_client()?;
            let items =
                jyroxa_core::resolve_post_with_pool(&client, Some(self.telegram.as_ref()), &first)
                    .await
                    .map_err(|e| jyroxa_core::Error::other(e.to_string()))?;
            if items.len() > 1 {
                let settings = self.settings.lock().await.clone();
                let mut first_id = None;
                for item in &items {
                    let mut per_args = args.clone();
                    per_args.urls = if item.needs_login {
                        vec![first.clone()]
                    } else {
                        vec![item.download_url.clone()]
                    };
                    if per_args.filename.is_empty() {
                        per_args.filename = item.filename.clone();
                    }
                    let id = self
                        .queue_telegram_item(
                            app.clone(),
                            per_args,
                            item.private_chat_id.zip(item.private_message_id),
                            &settings,
                        )
                        .await?;
                    if first_id.is_none() {
                        first_id = Some(id);
                    }
                }
                return Ok(first_id.expect("album"));
            }
            let item = items
                .into_iter()
                .next()
                .ok_or_else(|| jyroxa_core::Error::other("no media in telegram post"))?;
            if item.needs_login {
                args.urls = vec![first];
                if args.filename.is_empty() {
                    args.filename = item.filename;
                }
                telegram_mtproto = item.private_chat_id.zip(item.private_message_id);
            } else {
                args.urls = vec![item.download_url];
                if args.filename.is_empty() {
                    args.filename = item.filename;
                }
            }
        }
        let settings = self.settings.lock().await.clone();
        let is_torrent = crate::torrent_host::primary_is_torrent(&args.urls);
        let torrent_info_hash = args.torrent_info_hash.clone().or_else(|| {
            args.urls
                .first()
                .and_then(|u| jyroxa_core::parse_info_hash_hex(u).ok())
        });
        if is_torrent {
            if let Some(existing) = self
                .find_existing_download(&args.urls, torrent_info_hash.as_deref(), true)
                .await
            {
                let _ = app.emit("focus-download", existing);
                return Ok(existing);
            }
            let cli = crate::sidecar_paths::jyroxa_cli_exe();
            if !cli.is_file() {
                return Err(jyroxa_core::Error::other(format!(
                    "jyroxa CLI not found at {} (reinstall or set JYROXA_CLI)",
                    cli.display()
                )));
            }
        } else if let Some(existing) = self.find_existing_download(&args.urls, None, false).await {
            if self.confirm_paused_browser_capture(existing, &args).await? {
                let _ = self.resume(app.clone(), existing).await;
            }
            let _ = app.emit("focus-download", existing);
            return Ok(existing);
        }
        let mut filename = args.filename.clone();
        if is_torrent && (filename.is_empty() || filename == "download") {
            filename = crate::torrent_host::torrent_filename_hint(&args.urls);
        }
        let output = if is_torrent {
            PathBuf::from(&args.output_dir)
        } else {
            Self::file_output(Path::new(&args.output_dir), &filename)?
        };
        let id = self.allocate_task_id()?;
        let connections = if args.connections_auto {
            jyroxa_core::MAX_CONNECTIONS
        } else {
            args.connections.clamp(1, jyroxa_core::MAX_CONNECTIONS)
        };

        let (telegram_chat_id, telegram_message_id) = match telegram_mtproto {
            Some((c, m)) => (Some(c), Some(m)),
            None => (None, None),
        };
        let view = DownloadView {
            id,
            urls: args.urls.clone(),
            filename,
            output: output.to_string_lossy().into_owned(),
            connections,
            connections_auto: args.connections_auto,
            sha256: args.sha256.clone(),
            md5: args.md5.clone(),
            http_headers: args.http_headers.clone(),
            status: TaskStatus::Queued,
            downloaded: 0,
            total: None,
            speed_bps: 0.0,
            segments: Vec::new(),
            error: None,
            kind: if is_torrent {
                "torrent".into()
            } else {
                default_http_kind()
            },
            torrent_peers: None,
            torrent_seeds: None,
            torrent_ratio: None,
            status_note: None,
            video_progress: None,
            torrent_info_hash: torrent_info_hash.clone(),
            telegram_chat_id,
            telegram_message_id,
        };

        self.commit_queued(InnerItem {
            view,
            control: None,
            torrent_cancel: None,
            torrent_only_files: args.torrent_only_files,
        })
        .await?;

        let _ = app.emit("downloads-changed", ());
        self.enqueue(id).await;
        self.pump_queue(app, settings.max_concurrent).await;
        Ok(id)
    }

    async fn enqueue(&self, id: u64) {
        let mut pending = self.pending.lock().await;
        if pending.contains(&id) {
            return;
        }
        pending.push_back(id);
    }

    async fn pump_queue(&self, app: AppHandle, max_concurrent: usize) {
        let Some(engine) = self.weak.upgrade() else {
            return;
        };
        loop {
            let slot_free = {
                let active = *engine.active_count.lock().await;
                active < max_concurrent.max(1)
            };
            if !slot_free {
                break;
            }
            let next_id = {
                let mut pending = engine.pending.lock().await;
                pending.pop_front()
            };
            let Some(id) = next_id else { break };

            let already_running = {
                let items = engine.items.lock().await;
                items
                    .get(&id)
                    .map(|i| matches!(i.view.status, TaskStatus::Running | TaskStatus::Starting))
                    .unwrap_or(false)
            };
            if already_running {
                continue;
            }

            let is_torrent = {
                let mut items = engine.items.lock().await;
                let Some(inner) = items.get_mut(&id) else {
                    continue;
                };
                let torrent = inner.view.kind == "torrent"
                    || crate::torrent_host::primary_is_torrent(&inner.view.urls);
                if torrent && inner.view.kind != "torrent" {
                    inner.view.kind = "torrent".into();
                }
                if inner.view.status == TaskStatus::Queued {
                    inner.view.status = TaskStatus::Starting;
                }
                torrent
            };
            let _ = app.emit("downloads-changed", ());
            if is_torrent {
                engine.spawn_torrent_download(app.clone(), id);
            } else {
                engine.spawn_download(app.clone(), id);
            }
        }
    }

    fn spawn_torrent_download(self: &Arc<Self>, app: AppHandle, id: u64) {
        let engine = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let cli = crate::sidecar_paths::jyroxa_cli_exe();
            if !cli.is_file() {
                {
                    let mut items = engine.items.lock().await;
                    if let Some(inner) = items.get_mut(&id) {
                        inner.view.status = TaskStatus::Failed;
                        inner.view.error = Some(format!(
                            "jyroxa CLI not found at {} (set JYROXA_CLI or reinstall)",
                            cli.display()
                        ));
                    }
                }
                let _ = app.emit("downloads-changed", ());
                let _ = engine.save_queue_snapshot().await;
                return;
            }
            let settings = engine.settings.lock().await.clone();
            let (urls, output_dir, only_files) = {
                let mut items = engine.items.lock().await;
                let Some(inner) = items.get_mut(&id) else {
                    return;
                };
                inner.view.status = TaskStatus::Starting;
                (
                    inner.view.urls.clone(),
                    PathBuf::from(&inner.view.output),
                    inner.torrent_only_files.clone(),
                )
            };
            {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    inner.view.output = output_dir.to_string_lossy().into_owned();
                }
            }
            let _ = app.emit("downloads-changed", ());
            {
                let mut active = engine.active_count.lock().await;
                *active += 1;
            }
            let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
            {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    inner.torrent_cancel = Some(cancel_tx.clone());
                    inner.view.status = TaskStatus::Running;
                }
            }
            let items_ref = Arc::clone(&engine.items);
            let app_poll = app.clone();
            let result = crate::torrent_host::spawn_torrent_sidecar(
                &urls,
                output_dir,
                only_files,
                &settings,
                cancel_rx,
                move |progress| {
                    let items_ref = items_ref.clone();
                    let app_poll = app_poll.clone();
                    tauri::async_runtime::spawn(async move {
                        let mut items = items_ref.lock().await;
                        if let Some(inner) = items.get_mut(&id) {
                            crate::torrent_host::apply_torrent_progress(&mut inner.view, &progress);
                        }
                        let _ = app_poll.emit("downloads-changed", ());
                    });
                },
            )
            .await;
            if *cancel_tx.borrow() {
                let _ = result;
            } else if let Err(e) = result {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    if !matches!(e, jyroxa_core::Error::Cancelled) {
                        inner.view.status = TaskStatus::Failed;
                        inner.view.error = Some(e.to_string());
                    }
                }
            } else {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    crate::torrent_host::mark_torrent_completed(&mut inner.view);
                }
            }
            {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    inner.torrent_cancel = None;
                }
            }
            {
                let mut active = engine.active_count.lock().await;
                *active = active.saturating_sub(1);
            }
            let _ = engine.save_queue_snapshot().await;
            let _ = app.emit("downloads-changed", ());
            let max = engine.settings.lock().await.max_concurrent;
            engine.pump_queue(app.clone(), max).await;
        });
    }

    fn spawn_download(self: &Arc<Self>, app: AppHandle, id: u64) {
        let engine = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let control = Control::new();
            let global_autotune = engine.settings.lock().await.autotune;
            let speed_limit = engine.settings.lock().await.global_speed_limit;
            let request = {
                let mut items = engine.items.lock().await;
                let Some(inner) = items.get_mut(&id) else {
                    return;
                };
                inner.control = Some(control.clone());
                inner.view.status = TaskStatus::Starting;
                let v = &inner.view;
                DownloadRequest {
                    urls: v.urls.clone(),
                    output: PathBuf::from(&v.output),
                    connections: v.connections,
                    speed_limit,
                    sha256: v.sha256.clone(),
                    md5: v.md5.clone(),
                    autotune: request_autotune(v.connections_auto, global_autotune),
                    extra_headers: v.http_headers.clone(),
                }
            };

            let ytdlp_page = request
                .extra_headers
                .as_ref()
                .and_then(|h| h.get("X-Jyroxa-Ytdlp-Page"))
                .is_some_and(|v| v == "1");
            if ytdlp_page
                || request
                    .urls
                    .first()
                    .is_some_and(|u| jyroxa_core::video::is_youtube_page(u))
            {
                let page_url = request.urls.first().cloned().unwrap_or_default();
                let format_id = request
                    .extra_headers
                    .as_ref()
                    .and_then(|h| h.get("X-Jyroxa-Ytdlp-Format"))
                    .map(|s| s.as_str());
                {
                    let mut items = engine.items.lock().await;
                    if let Some(inner) = items.get_mut(&id) {
                        inner.view.status = TaskStatus::Running;
                    }
                }
                let _ = app.emit("downloads-changed", ());
                {
                    let mut active = engine.active_count.lock().await;
                    *active += 1;
                }
                let (tx, mut rx) = jyroxa_core::events::channel();
                let progress_items = Arc::clone(&engine.items);
                let progress_app = app.clone();
                let consumer = tauri::async_runtime::spawn(async move {
                    while let Some(event) = rx.recv().await {
                        apply_event(&progress_items, id, &event).await;
                        let _ =
                            progress_app.emit("download-progress", ProgressPayload { id, event });
                    }
                });
                let dl_result = crate::video_sidecar::download_via_ytdlp_with_headers(
                    &page_url,
                    &request.output,
                    format_id,
                    request
                        .extra_headers
                        .as_ref()
                        .unwrap_or(&Default::default()),
                    tx,
                )
                .await;
                let _ = consumer.await;
                let notifications_on = engine.settings.lock().await.notifications;
                let mut native_toast: Option<(String, String)> = None;
                {
                    let mut items = engine.items.lock().await;
                    if let Some(inner) = items.get_mut(&id) {
                        inner.view.video_progress = None;
                        inner.view.speed_bps = 0.0;
                        match dl_result {
                            Ok(total) => {
                                inner.view.status = TaskStatus::Completed;
                                inner.view.downloaded = total;
                                inner.view.total = Some(total);
                                inner.view.speed_bps = 0.0;
                                let finished = DownloadFinishedPayload {
                                    id,
                                    path: inner.view.output.clone(),
                                    filename: inner.view.filename.clone(),
                                    total,
                                };
                                let _ = app.emit("download-finished", finished);
                                if notifications_on {
                                    native_toast = Some((
                                        "Download complete".into(),
                                        inner.view.filename.clone(),
                                    ));
                                }
                            }
                            Err(e) => {
                                inner.view.status = TaskStatus::Failed;
                                inner.view.error = Some(e.clone());
                                if notifications_on {
                                    native_toast = Some((
                                        format!("Download failed: {}", inner.view.filename),
                                        e,
                                    ));
                                }
                            }
                        }
                        inner.control = None;
                    }
                }
                if let Some((title, body)) = native_toast {
                    show_native_notification(&app, &title, &body);
                }
                {
                    let mut active = engine.active_count.lock().await;
                    *active = active.saturating_sub(1);
                }
                let _ = app.emit("downloads-changed", ());
                let max = engine.settings.lock().await.max_concurrent;
                let _ = engine.save_queue_snapshot().await;
                engine.pump_queue(app.clone(), max).await;
                return;
            }

            let _ = app.emit("downloads-changed", ());
            {
                let mut active = engine.active_count.lock().await;
                *active += 1;
            }

            let downloader = engine.downloader.clone();
            let engine_items = Arc::clone(&engine.items);
            let active_count = Arc::clone(&engine.active_count);
            let settings_lock = Arc::clone(&engine.settings);
            let engine_weak = engine.weak.clone();

            let (tx, mut rx) = jyroxa_core::events::channel();
            let app_ev = app.clone();
            let id_ev = id;

            let consumer = tauri::async_runtime::spawn(async move {
                while let Some(ev) = rx.recv().await {
                    apply_event(&engine_items, id_ev, &ev).await;
                    let _ = app_ev.emit(
                        "download-progress",
                        ProgressPayload {
                            id: id_ev,
                            event: ev,
                        },
                    );
                }
            });

            // Snapshot the downloader so the read lock is not held for the whole
            // transfer; set_settings needs the write lock and would otherwise hang
            // until every running download finished.
            let telegram_mtproto = {
                let items = engine.items.lock().await;
                items.get(&id).and_then(|inner| {
                    match (inner.view.telegram_chat_id, inner.view.telegram_message_id) {
                        (Some(c), Some(m)) => Some((c, m)),
                        _ => None,
                    }
                })
            }
            .or_else(|| {
                request.urls.first().and_then(|u| {
                    jyroxa_core::parse_telegram_link(u)
                        .ok()
                        .and_then(|p| match p {
                            jyroxa_core::TelegramPostRef::Private {
                                chat_id,
                                message_id,
                                ..
                            } => Some((chat_id, message_id)),
                            _ => None,
                        })
                })
            });

            let stream_manifest = request
                .urls
                .first()
                .map(|u| jyroxa_core::is_stream_manifest_url(u))
                .unwrap_or(false);

            let result = if let Some((chat_id, message_id)) = telegram_mtproto {
                engine
                    .run_telegram_mtproto_download(
                        chat_id,
                        message_id,
                        &request.output,
                        &tx,
                        control.clone(),
                    )
                    .await
            } else if stream_manifest {
                let url = request.urls[0].clone();
                let headers = request.extra_headers.clone().unwrap_or_default();
                jyroxa_core::stream_download(
                    &url,
                    &request.output,
                    headers,
                    request.connections,
                    Some(tx.clone()),
                    control.clone(),
                )
                .await
                .map(|out| jyroxa_core::DownloadOutcome {
                    output: out.output,
                    total_size: out.total_size,
                    elapsed: std::time::Duration::ZERO,
                    average_bps: 0.0,
                    connections_used: request.connections,
                    resumed: false,
                })
            } else {
                let dl = downloader.read().await.clone();
                dl.download(request, Some(tx), control.clone(), None).await
            };

            let _ = consumer.await;

            let notifications_on = settings_lock.lock().await.notifications;
            let mut native_toast: Option<(String, String)> = None;
            {
                let mut items = engine.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    match &result {
                        Ok(out) => {
                            inner.view.status = TaskStatus::Completed;
                            inner.view.downloaded = out.total_size;
                            inner.view.total = Some(out.total_size);
                            inner.view.speed_bps = 0.0;
                            let finished = DownloadFinishedPayload {
                                id,
                                path: inner.view.output.clone(),
                                filename: inner.view.filename.clone(),
                                total: out.total_size,
                            };
                            let _ = app.emit("download-finished", finished);
                            if notifications_on {
                                native_toast =
                                    Some(("Download complete".into(), inner.view.filename.clone()));
                            }
                        }
                        Err(jyroxa_core::Error::Cancelled) => {
                            inner.view.status = TaskStatus::Cancelled;
                        }
                        Err(e) => {
                            inner.view.status = TaskStatus::Failed;
                            inner.view.error = Some(e.to_string());
                            if notifications_on {
                                native_toast = Some((
                                    format!("Download failed: {}", inner.view.filename),
                                    e.to_string(),
                                ));
                            }
                        }
                    }
                    inner.control = None;
                }
            }
            if let Some((title, body)) = native_toast {
                show_native_notification(&app, &title, &body);
            }

            {
                let mut active = active_count.lock().await;
                *active = active.saturating_sub(1);
            }

            let _ = app.emit("downloads-changed", ());

            let max = settings_lock.lock().await.max_concurrent;
            if let Some(engine) = engine_weak.upgrade() {
                let _ = engine.save_queue_snapshot().await;
                engine.pump_queue(app.clone(), max).await;
            }
        });
    }

    pub async fn pause(&self, id: u64) -> bool {
        let (http, torrent_cancel) = {
            let items = self.items.lock().await;
            let Some(inner) = items.get(&id) else {
                return false;
            };
            (inner.control.clone(), inner.torrent_cancel.clone())
        };
        if let Some(c) = http {
            c.pause();
            return true;
        }
        if let Some(tx) = torrent_cancel {
            let _ = tx.send(true);
            let mut items = self.items.lock().await;
            if let Some(inner) = items.get_mut(&id) {
                inner.view.status = TaskStatus::Paused;
            }
            return true;
        }
        false
    }

    pub async fn resume(&self, app: AppHandle, id: u64) -> bool {
        let action = {
            let items = self.items.lock().await;
            let Some(inner) = items.get(&id) else {
                return false;
            };
            if let Some(c) = &inner.control {
                c.resume();
                Some(ResumeAction::Live)
            } else if inner.view.status == TaskStatus::Paused {
                Some(ResumeAction::Respawn)
            } else {
                None
            }
        };
        let Some(action) = action else {
            return false;
        };
        match action {
            ResumeAction::Live => {
                let mut items = self.items.lock().await;
                if let Some(inner) = items.get_mut(&id) {
                    inner.view.status = TaskStatus::Running;
                }
            }
            ResumeAction::Respawn => {
                {
                    let mut items = self.items.lock().await;
                    if let Some(inner) = items.get_mut(&id) {
                        inner.view.status = TaskStatus::Queued;
                    }
                }
                let max = self.settings.lock().await.max_concurrent;
                self.enqueue(id).await;
                self.pump_queue(app.clone(), max).await;
            }
        }
        let _ = app.emit("downloads-changed", ());
        let engine = self.weak.upgrade();
        if let Some(engine) = engine {
            Self::schedule_queue_persist(engine);
        }
        true
    }

    pub async fn cancel(&self, app: AppHandle, id: u64) -> bool {
        let (cancelled, output, purge_files) = {
            let items = self.items.lock().await;
            let Some(inner) = items.get(&id) else {
                return false;
            };
            let purge_files = inner.control.is_none();
            let torrent_cancel = inner.torrent_cancel.clone();
            let cancelled = if let Some(c) = &inner.control {
                c.cancel();
                true
            } else if let Some(tx) = &torrent_cancel {
                let _ = tx.send(true);
                true
            } else {
                matches!(
                    inner.view.status,
                    TaskStatus::Queued | TaskStatus::Starting | TaskStatus::Paused
                )
            };
            (cancelled, inner.view.output.clone(), purge_files)
        };
        if !cancelled {
            return false;
        }
        {
            let mut items = self.items.lock().await;
            if let Some(inner) = items.get_mut(&id) {
                if !matches!(inner.view.status, TaskStatus::Cancelled) {
                    inner.view.status = TaskStatus::Cancelled;
                }
            }
        }
        {
            let mut pending = self.pending.lock().await;
            pending.retain(|&x| x != id);
        }
        if purge_files {
            Self::delete_download_artifacts(&output);
        }
        let _ = app.emit("downloads-changed", ());
        let _ = app.emit(
            "download-progress",
            ProgressPayload {
                id,
                event: ProgressEvent::Progress {
                    downloaded: 0,
                    total: None,
                    speed_bps: 0.0,
                    connections: 0,
                    eta_secs: None,
                    avg_speed_bps: None,
                    elapsed_secs: None,
                    active_connections: None,
                    status: Some("cancelled".into()),
                    resumable: None,
                    server: None,
                    protocol: None,
                    segments: None,
                },
            },
        );
        if let Some(engine) = self.weak.upgrade() {
            Self::schedule_queue_persist(engine);
        }
        true
    }

    pub async fn pause_and_mark(&self, app: AppHandle, id: u64) -> bool {
        if self.pause(id).await {
            let (downloaded, total) = {
                let mut items = self.items.lock().await;
                let Some(inner) = items.get_mut(&id) else {
                    return false;
                };
                inner.view.status = TaskStatus::Paused;
                (inner.view.downloaded, inner.view.total)
            };
            let _ = app.emit("downloads-changed", ());
            let _ = app.emit(
                "download-progress",
                ProgressPayload {
                    id,
                    event: ProgressEvent::Progress {
                        downloaded,
                        total,
                        speed_bps: 0.0,
                        connections: 0,
                        eta_secs: None,
                        avg_speed_bps: None,
                        elapsed_secs: None,
                        active_connections: None,
                        status: Some("paused".into()),
                        resumable: Some(true),
                        server: None,
                        protocol: None,
                        segments: None,
                    },
                },
            );
            if let Some(engine) = self.weak.upgrade() {
                Self::schedule_queue_persist(engine);
            }
            true
        } else {
            false
        }
    }

    pub async fn grab_links(&self, input: &str, opts: &GrabOptionsDto) -> CoreResult<Vec<Package>> {
        let mut packages = self.linkgrabber.grab(input, &opts.into()).await?;
        for package in &mut packages {
            for link in &mut package.links {
                if jyroxa_core::video::is_youtube_page(&link.url) {
                    let info = self.probe_url(&link.url).await?;
                    link.filename = Some(info.suggested_name);
                    link.mime = info.mime;
                    link.size = info.size;
                }
            }
        }
        Ok(packages)
    }

    pub async fn probe_urls(&self, urls: Vec<String>) -> Vec<LinkInfo> {
        let grabber = self.linkgrabber.clone();
        let mut out = Vec::with_capacity(urls.len());
        for url in urls {
            out.push(grabber.probe_link(&url).await);
        }
        out
    }

    async fn run_telegram_mtproto_download(
        &self,
        chat_id: i64,
        message_id: u32,
        output: &Path,
        tx: &jyroxa_core::events::EventSender,
        control: Control,
    ) -> CoreResult<jyroxa_core::DownloadOutcome> {
        use jyroxa_core::events::ProgressEvent;
        use std::time::Instant;

        if control.is_cancelled() {
            return Err(jyroxa_core::Error::Cancelled);
        }
        let _ = tx.send(ProgressEvent::Progress {
            downloaded: 0,
            total: None,
            speed_bps: 0.0,
            connections: 1,
            eta_secs: None,
            avg_speed_bps: None,
            elapsed_secs: None,
            active_connections: Some(1),
            status: Some("connecting".into()),
            resumable: Some(true),
            server: Some("Telegram".into()),
            protocol: Some("MTProto".into()),
            segments: None,
        });
        let started = Instant::now();
        let size = self
            .telegram
            .download_mtproto_media(chat_id, message_id, output)
            .await
            .map_err(|e| jyroxa_core::Error::other(e.to_string()))?;
        let elapsed = started.elapsed();
        let _ = tx.send(ProgressEvent::Completed {
            total_size: size,
            average_bps: size as f64 / elapsed.as_secs_f64().max(0.001),
            elapsed_secs: elapsed.as_secs_f64(),
        });
        Ok(jyroxa_core::DownloadOutcome {
            output: output.to_path_buf(),
            total_size: size,
            elapsed,
            average_bps: size as f64 / elapsed.as_secs_f64().max(0.001),
            connections_used: 1,
            resumed: false,
        })
    }
}

/// Whether a download is auto-tuned. A per-download manual connection count
/// (Auto unchecked) always wins: the engine must open exactly that many
/// connections from the start. Before this, the global auto-tune setting was
/// used for every download, so "8 connections, Auto off" still started at 1.
pub(crate) fn request_autotune(connections_auto: bool, global_autotune: bool) -> bool {
    connections_auto && global_autotune
}

pub(crate) fn show_native_notification(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

#[derive(Clone, Serialize)]
pub struct ProgressPayload {
    pub id: u64,
    pub event: ProgressEvent,
}

#[derive(Clone, Serialize)]
pub struct DownloadFinishedPayload {
    pub id: u64,
    pub path: String,
    pub filename: String,
    pub total: u64,
}

async fn apply_event(items: &Mutex<HashMap<u64, InnerItem>>, id: u64, ev: &ProgressEvent) {
    let mut guard = items.lock().await;
    let Some(inner) = guard.get_mut(&id) else {
        return;
    };
    if !matches!(inner.view.status, TaskStatus::Paused) {
        inner.view.status = TaskStatus::Running;
    }
    match ev {
        ProgressEvent::VideoProgress { progress } => {
            inner.view.downloaded = progress.downloaded;
            inner.view.total = progress.total;
            inner.view.speed_bps = progress.speed_bps;
            inner.view.video_progress = Some(progress.clone());
        }
        ProgressEvent::Started { total_size, .. } => {
            inner.view.total = *total_size;
        }
        ProgressEvent::Progress {
            downloaded,
            total,
            speed_bps,
            connections: _,
            segments,
            ..
        } => {
            inner.view.downloaded = *downloaded;
            if total.is_some() {
                inner.view.total = *total;
            }
            inner.view.speed_bps = *speed_bps;
            // Keep the segment map current so list_downloads (and a reopened
            // details panel) shows the real connections, not an empty map.
            if let Some(segs) = segments {
                inner.view.segments = segs.clone();
            }
        }
        ProgressEvent::SegmentProgress {
            index,
            start,
            current,
            end,
        } => {
            let segs = &mut inner.view.segments;
            if let Some(seg) = segs.iter_mut().find(|s| s.index == *index) {
                seg.start = *start;
                seg.end = *end;
                seg.downloaded = *current;
            } else {
                segs.push(SegmentState {
                    index: *index,
                    start: *start,
                    end: *end,
                    downloaded: *current,
                });
                segs.sort_by_key(|s| s.index);
            }
        }
        ProgressEvent::Failed { error } => {
            inner.view.error = Some(error.clone());
        }
        _ => {}
    }
}

fn normalize_user_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("t.me/") || trimmed.starts_with("telegram.me/") {
        format!("https://{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn telegram_item_to_probe(
    item: &jyroxa_core::TelegramMediaItem,
    display_url: &str,
) -> jyroxa_core::ProbeInfo {
    let category = jyroxa_core::category_for(&item.filename, item.mime.as_deref());
    jyroxa_core::ProbeInfo {
        video_formats: None,
        final_url: display_url.to_string(),
        suggested_name: item.filename.clone(),
        size: item.size,
        mime: item.mime.clone(),
        resumable: item.resumable,
        category,
        server: "Telegram".into(),
        protocol: if item.needs_login {
            "MTProto".into()
        } else {
            "HTTPS".into()
        },
        telegram_login_required: false,
    }
}

/// Shared Tauri state wrapper (async mutex).
pub struct EngineState(pub Arc<DesktopEngine>);

fn desktop_data_dir(app_data: &std::path::Path) -> std::path::PathBuf {
    let new_dir = app_data.join("jyroxa");
    let legacy = app_data.join("swiftget");
    if !new_dir.exists() && legacy.is_dir() {
        let _ = std::fs::rename(&legacy, &new_dir);
    }
    new_dir
}

pub async fn init_engine(app: &AppHandle) -> CoreResult<()> {
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| jyroxa_core::Error::other(e.to_string()))?;
    let dir = desktop_data_dir(&app_data);
    std::fs::create_dir_all(&dir)?;
    let engine = DesktopEngine::build(dir)?;
    let settings = engine.get_settings().await;
    engine
        .downloader
        .write()
        .await
        .set_global_limit(settings.global_speed_limit);
    app.manage(EngineState(engine.clone()));
    if let Err(e) = engine.telegram().bootstrap().await {
        tracing::warn!("telegram session bootstrap: {e}");
    }
    if engine.get_settings().await.auto_resume {
        engine.restore_queue(app.clone()).await?;
    }
    Ok(())
}

pub fn clipboard_url_re() -> &'static regex::Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"https?://\S+").unwrap())
}

pub async fn run_queue_watchdog(app: AppHandle) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let Some(state) = app.try_state::<EngineState>() else {
            continue;
        };
        let engine = state.0.clone();
        let settings = engine.get_settings().await;
        let stuck: Vec<u64> = {
            let items = engine.items.lock().await;
            items
                .values()
                .filter(|inner| {
                    inner.view.kind == "torrent"
                        && inner.view.status == TaskStatus::Queued
                        && inner.torrent_cancel.is_none()
                        && inner.view.error.is_none()
                })
                .map(|inner| inner.view.id)
                .collect()
        };
        if stuck.is_empty() {
            continue;
        }
        for id in stuck {
            engine.enqueue(id).await;
        }
        engine
            .pump_queue(app.clone(), settings.max_concurrent)
            .await;
        let _ = engine.save_queue_snapshot().await;
    }
}

pub async fn run_clipboard_monitor(app: AppHandle) {
    let mut last_clipboard = String::new();
    let mut last_emitted_url = String::new();
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        let state = app.try_state::<EngineState>();
        let Some(state) = state else { continue };
        let settings = state.0.get_settings().await;
        if !settings.clipboard_monitor {
            continue;
        }
        let text = app.clipboard().read_text().unwrap_or_default();
        if text == last_clipboard || text.is_empty() {
            continue;
        }
        last_clipboard = text.clone();
        if text.trim_start().starts_with("magnet:") {
            let url = text.trim().to_string();
            if url != last_emitted_url {
                last_emitted_url = url.clone();
                let _ = app.emit("clipboard-url", url);
            }
            continue;
        }
        if let Some(m) = clipboard_url_re().find(&text) {
            let url = m.as_str().to_string();
            if url != last_emitted_url {
                last_emitted_url = url.clone();
                let _ = app.emit("clipboard-url", url);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn video_progress_updates_polling_snapshot_with_nullable_totals() {
        let view: super::DownloadView = serde_json::from_value(serde_json::json!({
            "id": 1, "urls": ["https://youtu.be/test"], "filename": "video.mp4",
            "output": "video.mp4", "connections": 1, "connections_auto": false,
            "status": "running", "downloaded": 0, "total": null, "speed_bps": 0,
            "segments": [], "error": null, "sha256": null, "md5": null
        }))
        .unwrap();
        assert!(view.video_progress.is_none(), "old views remain compatible");
        let items = tokio::sync::Mutex::new(std::collections::HashMap::from([(
            1,
            super::InnerItem {
                view,
                control: None,
                torrent_cancel: None,
                torrent_only_files: None,
            },
        )]));
        let progress = jyroxa_core::events::VideoProgress {
            phase: "downloading".into(),
            downloaded: 500,
            total: Some(1200),
            total_is_estimate: true,
            speed_bps: 100.0,
            eta_secs: Some(7.0),
        };
        super::apply_event(
            &items,
            1,
            &jyroxa_core::events::ProgressEvent::VideoProgress {
                progress: progress.clone(),
            },
        )
        .await;
        let snapshot = items.lock().await[&1].view.clone();
        assert_eq!(
            (snapshot.downloaded, snapshot.total, snapshot.speed_bps),
            (500, Some(1200), 100.0)
        );
        assert_eq!(snapshot.video_progress, Some(progress));
        super::apply_event(
            &items,
            1,
            &jyroxa_core::events::ProgressEvent::VideoProgress {
                progress: crate::video_progress::Tracker::fetching(),
            },
        )
        .await;
        assert_eq!(
            items.lock().await[&1].view.total,
            None,
            "new attempts must clear old totals"
        );
    }

    #[test]
    fn new_installations_use_light_theme() {
        assert_eq!(super::AppSettings::default().theme, "light");
    }

    #[test]
    fn manual_connections_disable_autotune() {
        assert!(!super::request_autotune(false, true));
        assert!(!super::request_autotune(false, false));
        assert!(super::request_autotune(true, true));
        assert!(!super::request_autotune(true, false));
    }

    use super::*;

    #[test]
    fn persisted_status_defaults_to_queued() {
        let json = r#"{"urls":["http://x"],"output":"C:\\f.bin","connections":4,"connections_auto":false,"sha256":null,"md5":null}"#;
        let item: PersistedItem = serde_json::from_str(json).unwrap();
        assert_eq!(item.status, TaskStatus::Queued);
    }

    #[test]
    fn persisted_pause_roundtrip() {
        let item = PersistedItem {
            id: 7,
            urls: vec!["http://x".into()],
            output: r"C:\f.bin".into(),
            filename: "f.bin".into(),
            connections: 4,
            connections_auto: false,
            sha256: None,
            md5: None,
            status: TaskStatus::Paused,
            kind: "http".into(),
            history: None,
            torrent_only_files: None,
            torrent_info_hash: None,
        };
        let json = serde_json::to_string(&item).unwrap();
        let back: PersistedItem = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, 7);
        assert_eq!(back.status, TaskStatus::Paused);
    }

    fn queued_fixture(engine: &DesktopEngine, name: &str) -> InnerItem {
        let id = engine.allocate_task_id().unwrap();
        DesktopEngine::restore_item(
            PersistedItem {
                id,
                urls: vec![format!("https://example.invalid/{name}")],
                output: engine.data_dir.join(name).to_string_lossy().into_owned(),
                filename: name.into(),
                connections: 4,
                connections_auto: false,
                sha256: None,
                md5: None,
                status: TaskStatus::Queued,
                kind: "http".into(),
                history: None,
                torrent_only_files: None,
                torrent_info_hash: None,
            },
            true,
        )
    }

    #[tokio::test]
    async fn failed_queue_commit_is_never_visible_or_scheduled() {
        let dir = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        std::fs::create_dir(dir.path().join("queue.v2.json")).unwrap();
        let result = engine
            .commit_queued(queued_fixture(&engine, "blocked.bin"))
            .await;
        assert!(result.is_err());
        assert!(engine.list_downloads().await.is_empty());
        assert!(engine.pending.lock().await.is_empty());
    }

    #[test]
    fn file_output_accepts_one_regular_file_component() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for name in [
            "",
            ".",
            "folder/file.bin",
            r"folder\file.bin",
            "data:extra",
            "NUL.archive.zip",
            "COM¹.txt",
            "file.bin.",
        ] {
            assert!(DesktopEngine::file_output(root, name).is_err(), "{name:?}");
        }
        std::fs::create_dir(root.join("folder")).unwrap();
        assert!(DesktopEngine::file_output(root, "folder").is_err());
        let file = root.join("report.pdf");
        std::fs::write(&file, b"existing file").unwrap();
        assert_eq!(
            DesktopEngine::file_output(root, "report.pdf").unwrap(),
            file
        );
        assert_eq!(std::fs::read(file).unwrap(), b"existing file");
    }

    #[cfg(windows)]
    #[test]
    fn output_matching_normalizes_windows_unc_prefixes_and_dot_components() {
        assert!(DesktopEngine::same_output(
            r"\\?\UNC\server\share\file.bin",
            r"\\server\share\.\File.bin"
        ));
    }

    #[tokio::test]
    async fn concurrent_queue_items_cannot_share_a_file_destination() {
        let directory = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(directory.path().to_owned()).unwrap();
        let first = queued_fixture(&engine, "shared.bin");
        let first_id = first.view.id;
        let mut second = queued_fixture(&engine, "shared.bin");
        let second_id = second.view.id;
        second.view.urls = vec!["https://another.example.invalid/shared.bin".into()];
        let (first, second) =
            tokio::join!(engine.commit_queued(first), engine.commit_queued(second));
        assert_ne!(first.is_ok(), second.is_ok());
        let accepted = if first.is_ok() { first_id } else { second_id };
        let stored = Snapshot::load(directory.path()).unwrap();
        assert_eq!(stored.items.len(), 1);
        assert_eq!(stored.items[0].id, accepted);
    }

    #[tokio::test]
    async fn concurrent_queue_commits_survive_reopen_with_auto_resume_off() {
        let dir = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        let first = queued_fixture(&engine, "first.bin");
        let second = queued_fixture(&engine, "second.bin");
        let ids = vec![first.view.id, second.view.id];
        let (a, b) = tokio::join!(engine.commit_queued(first), engine.commit_queued(second));
        a.unwrap();
        b.unwrap();
        let settings = AppSettings {
            auto_resume: false,
            ..AppSettings::default()
        };
        engine.save_settings(&settings).unwrap();
        drop(engine);

        let reopened = DesktopEngine::build(dir.path().to_owned()).unwrap();
        let items = reopened.list_downloads().await;
        assert_eq!(items.iter().map(|item| item.id).collect::<Vec<_>>(), ids);
        assert!(items.iter().all(|item| item.status == TaskStatus::Paused));
        assert!(reopened.allocate_task_id().unwrap() > ids[1]);
        assert!(reopened.pending.lock().await.is_empty());
    }

    fn capture_engine(dir: &Path) -> Arc<DesktopEngine> {
        let engine = DesktopEngine::build(dir.to_owned()).unwrap();
        let mut settings = engine.settings.try_lock().unwrap();
        settings.browser_integration.silent_add = true;
        settings.download_dir = dir.to_string_lossy().into_owned();
        engine.save_settings(&settings).unwrap();
        drop(settings);
        engine
    }

    fn capture_request(action: CaptureAction) -> CaptureRequest {
        CaptureRequest {
            request_id: "a".repeat(64),
            action,
        }
    }

    fn prepare_capture() -> CaptureRequest {
        capture_request(CaptureAction::Prepare {
            source: CaptureSource {
                url: "https://example.invalid/file.zip".into(),
                filename: "file.zip".into(),
                browser_key: "b".repeat(64),
                final_url: None,
                referrer: None,
                cookies: None,
                user_agent: None,
                file_size: None,
            },
        })
    }

    async fn capture_phase(engine: &DesktopEngine, request: CaptureRequest, now: u64) -> String {
        let id = request.request_id.clone();
        let (decision, _) = engine.decide_capture(request, now).await.unwrap();
        decision.unwrap().reply(&id)["state"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn capture_commit_and_task_survive_restart_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let engine = capture_engine(dir.path());
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 10).await,
            "prepared"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Commit), 11).await,
            "prepared"
        );
        assert!(engine.list_downloads().await.is_empty());
        assert!(Snapshot::load(dir.path()).unwrap().items.is_empty());
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
            "armed"
        );
        drop(engine);

        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 9000).await,
            "armed"
        );
        let request = capture_request(CaptureAction::Commit);
        let (one, two) = tokio::join!(
            engine.decide_capture(request.clone(), 9000),
            engine.decide_capture(request, 9000),
        );
        let (decision, first_activation) = one.unwrap();
        let (replay, second_activation) = two.unwrap();
        let decision = decision.unwrap().reply(&"a".repeat(64));
        assert_eq!(decision, replay.unwrap().reply(&"a".repeat(64)));
        let activations: Vec<_> = [first_activation, second_activation]
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(activations.len(), 1);
        let id = activations[0];
        assert_eq!(decision["task_id"].as_u64(), Some(id));
        drop(engine);

        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        assert_eq!(engine.list_downloads().await[0].id, id);
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 9001).await,
            "committed"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Abort), 9001).await,
            "committed"
        );
        assert_eq!(Snapshot::load(dir.path()).unwrap().items.len(), 1);
    }

    #[tokio::test]
    async fn capture_terminal_decisions_cannot_be_reopened() {
        for (action, now, expected) in [
            (CaptureAction::Abort, 13, "aborted"),
            (CaptureAction::Arm, 130, "expired"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let engine = capture_engine(dir.path());
            assert_eq!(
                capture_phase(&engine, prepare_capture(), 10).await,
                "prepared"
            );
            if action == CaptureAction::Abort {
                assert_eq!(
                    capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
                    "armed"
                );
            }
            assert_eq!(
                capture_phase(&engine, capture_request(action), now).await,
                expected
            );
            drop(engine);
            let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
            assert_eq!(
                capture_phase(&engine, prepare_capture(), now + 1).await,
                expected
            );
            assert_eq!(
                capture_phase(&engine, capture_request(CaptureAction::Commit), now + 1).await,
                expected
            );
            assert!(engine.list_downloads().await.is_empty());
        }
    }

    #[tokio::test]
    async fn capture_rejects_conflicting_source_and_rolls_back_failed_commit() {
        let dir = tempfile::tempdir().unwrap();
        let engine = capture_engine(dir.path());
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 10).await,
            "prepared"
        );
        let mut conflict = prepare_capture();
        if let CaptureAction::Prepare { source } = &mut conflict.action {
            source.filename = "different.zip".into();
        }
        assert!(engine.decide_capture(conflict, 11).await.is_err());
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
            "armed"
        );
        let snapshot = dir.path().join("queue.v2.json");
        let backup = dir.path().join("backup.json");
        std::fs::rename(&snapshot, &backup).unwrap();
        std::fs::create_dir(&snapshot).unwrap();
        let request = capture_request(CaptureAction::Commit);
        assert!(engine.decide_capture(request.clone(), 13).await.is_err());
        assert!(engine.list_downloads().await.is_empty());
        std::fs::remove_dir(&snapshot).unwrap();
        std::fs::rename(&backup, &snapshot).unwrap();
        assert_eq!(capture_phase(&engine, request, 14).await, "committed");
        assert_eq!(Snapshot::load(dir.path()).unwrap().items.len(), 1);
    }

    #[tokio::test]
    async fn capture_accepts_query_urls_and_optional_source_fields() {
        let dir = tempfile::tempdir().unwrap();
        let engine = capture_engine(dir.path());
        let request = capture_request(CaptureAction::Prepare {
            source: CaptureSource {
                url: "https://example.invalid/file.zip?sig=1".into(),
                filename: "file.zip".into(),
                browser_key: "b".repeat(64),
                final_url: Some("https://cdn.example.invalid/file.zip?sig=1".into()),
                referrer: Some("https://example.invalid/".into()),
                cookies: Some("sid=secret-cookie".into()),
                user_agent: Some("Mozilla/5.0".into()),
                file_size: Some(4096),
            },
        });
        assert_eq!(capture_phase(&engine, request, 10).await, "prepared");
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
            "armed"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Commit), 13).await,
            "committed"
        );
        let items = engine.items.lock().await;
        let item = items.values().next().unwrap();
        assert_eq!(item.view.urls, vec!["https://cdn.example.invalid/file.zip?sig=1"]);
        let headers = item.view.http_headers.as_ref().unwrap();
        assert_eq!(headers.get("Cookie").map(String::as_str), Some("sid=secret-cookie"));
        assert_eq!(headers.get("Referer").map(String::as_str), Some("https://example.invalid/"));
        assert_eq!(headers.get("User-Agent").map(String::as_str), Some("Mozilla/5.0"));
        drop(items);
        let serialized = std::fs::read_to_string(dir.path().join("queue.v2.json")).unwrap();
        assert!(!serialized.contains("secret-cookie"));
    }

    #[tokio::test]
    async fn capture_is_accepted_when_silent_add_is_false() {
        let dir = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        {
            let mut settings = engine.settings.lock().await;
            settings.download_dir = dir.path().to_string_lossy().into_owned();
            settings.browser_integration.silent_add = false;
            engine.save_settings(&settings).unwrap();
        }
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 10).await,
            "prepared"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
            "armed"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Commit), 13).await,
            "committed"
        );
        let downloads = engine.list_downloads().await;
        assert_eq!(downloads.len(), 1);
        assert_eq!(downloads[0].status, TaskStatus::Paused);
    }

    fn add_args_for(url: &str, dir: &Path, filename: &str) -> AddDownloadArgs {
        AddDownloadArgs {
            urls: vec![url.into()],
            output_dir: dir.to_string_lossy().into_owned(),
            filename: filename.into(),
            connections: 4,
            connections_auto: false,
            sha256: None,
            md5: None,
            http_headers: Some(std::collections::HashMap::from([(
                "X-Test".into(),
                "1".into(),
            )])),
            torrent_only_files: None,
            torrent_info_hash: None,
        }
    }

    #[tokio::test]
    async fn capture_add_download_does_not_resume_paused_download_not_created_by_capture() {
        let dir = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        let mut paused = queued_fixture(&engine, "manual.bin");
        paused.view.status = TaskStatus::Paused;
        paused.view.http_headers = Some(std::collections::HashMap::from([(
            "Cookie".into(),
            "keep-me".into(),
        )]));
        let id = paused.view.id;
        let url = paused.view.urls[0].clone();
        engine.items.lock().await.insert(id, paused);

        let args = add_args_for(&url, dir.path(), "renamed.bin");
        assert!(
            !engine
                .confirm_paused_browser_capture(id, &args)
                .await
                .unwrap()
        );
        let items = engine.items.lock().await;
        let item = items.get(&id).unwrap();
        assert_eq!(item.view.status, TaskStatus::Paused);
        assert_eq!(item.view.filename, "manual.bin");
        assert_eq!(
            item.view.http_headers.as_ref().and_then(|h| h.get("Cookie")).map(String::as_str),
            Some("keep-me")
        );
    }

    #[tokio::test]
    async fn capture_add_download_confirms_paused_capture_and_applies_safe_destination_edits() {
        let dir = tempfile::tempdir().unwrap();
        let engine = DesktopEngine::build(dir.path().to_owned()).unwrap();
        {
            let mut settings = engine.settings.lock().await;
            settings.download_dir = dir.path().to_string_lossy().into_owned();
            settings.browser_integration.silent_add = false;
            engine.save_settings(&settings).unwrap();
        }
        assert_eq!(
            capture_phase(&engine, prepare_capture(), 10).await,
            "prepared"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Arm), 12).await,
            "armed"
        );
        assert_eq!(
            capture_phase(&engine, capture_request(CaptureAction::Commit), 13).await,
            "committed"
        );
        let id = engine.list_downloads().await[0].id;
        let args = add_args_for("https://example.invalid/file.zip", dir.path(), "edited.zip");
        assert!(
            engine
                .confirm_paused_browser_capture(id, &args)
                .await
                .unwrap()
        );
        let downloads = engine.list_downloads().await;
        assert_eq!(downloads[0].filename, "edited.zip");
        assert_eq!(downloads[0].status, TaskStatus::Paused);

        std::fs::write(dir.path().join("taken.zip"), b"occupied").unwrap();
        engine
            .pending_capture_confirms
            .lock()
            .unwrap()
            .insert(id);
        let blocked = add_args_for("https://example.invalid/file.zip", dir.path(), "taken.zip");
        assert!(
            engine
                .confirm_paused_browser_capture(id, &blocked)
                .await
                .unwrap()
        );
        assert_eq!(engine.list_downloads().await[0].filename, "edited.zip");
    }

    #[cfg(windows)]
    #[test]
    fn desktop_queue_writer_is_exclusive_until_engine_exits() {
        let dir = tempfile::tempdir().unwrap();
        let owner = DesktopEngine::build(dir.path().to_owned()).unwrap();
        assert!(DesktopEngine::build(dir.path().to_owned()).is_err());
        drop(owner);
        assert!(DesktopEngine::build(dir.path().to_owned()).is_ok());
    }
}
