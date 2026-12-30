//! The multi-connection, multi-mirror, auto-tuning download engine.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use futures::StreamExt;
use tokio::sync::{mpsc, watch, Notify};

use crate::checksum::{self, Algo};
use crate::error::{Error, Result};
use crate::events::{progress_tick, EventSender, ProgressEvent};
use crate::hoststats::HostStats;
use crate::limiter::RateLimiter;
use crate::segment::{split_initial, Segment, SegmentTable};
use crate::state::{resource_scope, strong_etag, DownloadState};
use crate::trace::Trace;
use crate::tuner::{parse_retry_after, Tuner, TunerInput};

/// A callback that, given an expired URL, asynchronously returns a fresh one.
/// Used for links that return 403/410 after their signed-token expires.
pub type RefreshFn = Arc<dyn Fn(String) -> BoxFuture<'static, Option<String>> + Send + Sync>;

/// Mirrors with penalty at or above this threshold are treated as dead until all are.
const MIRROR_DEAD_PENALTY: i64 = 20;

// ---------------------------------------------------------------------------
// Control (pause / resume / cancel)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Cmd {
    Run,
    Paused,
    Cancelled,
}

/// A clonable control handle for a running download.
#[derive(Clone)]
pub struct Control {
    tx: watch::Sender<Cmd>,
}

impl Default for Control {
    fn default() -> Self {
        Self::new()
    }
}

impl Control {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(Cmd::Run);
        Control { tx }
    }
    pub fn pause(&self) {
        self.tx.send_replace(Cmd::Paused);
    }
    pub fn resume(&self) {
        self.tx.send_replace(Cmd::Run);
    }
    pub fn cancel(&self) {
        self.tx.send_replace(Cmd::Cancelled);
    }
    pub fn is_cancelled(&self) -> bool {
        *self.tx.borrow() == Cmd::Cancelled
    }
    pub fn is_paused(&self) -> bool {
        *self.tx.borrow() == Cmd::Paused
    }
    pub(crate) fn subscribe(&self) -> watch::Receiver<Cmd> {
        self.tx.subscribe()
    }
}

/// Block an async worker while paused; return `Err(Cancelled)` if cancelled.
async fn wait_runnable(rx: &mut watch::Receiver<Cmd>) -> Result<()> {
    loop {
        let cmd = *rx.borrow_and_update();
        match cmd {
            Cmd::Cancelled => return Err(Error::Cancelled),
            Cmd::Run => return Ok(()),
            Cmd::Paused => {
                if rx.changed().await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// Acquire rate tokens in small steps that respect pause/cancel.
async fn acquire_rate(
    limiter: &RateLimiter,
    global: &RateLimiter,
    nbytes: u64,
    ctrl_rx: &mut watch::Receiver<Cmd>,
) -> Result<()> {
    if limiter.is_unlimited() && global.is_unlimited() {
        return wait_runnable(ctrl_rx).await;
    }
    let mut left = nbytes;
    let poll_rx = ctrl_rx.clone();
    let still_running = || matches!(*poll_rx.borrow(), Cmd::Run | Cmd::Paused);
    while left > 0 {
        wait_runnable(ctrl_rx).await?;
        let step = left.min(32 * 1024);
        limiter.acquire_until(step, still_running).await;
        if matches!(*ctrl_rx.borrow(), Cmd::Cancelled) {
            return Err(Error::Cancelled);
        }
        global.acquire_until(step, still_running).await;
        if matches!(*ctrl_rx.borrow(), Cmd::Cancelled) {
            return Err(Error::Cancelled);
        }
        left -= step;
    }
    Ok(())
}

/// Sleep that wakes promptly on pause, resume, or cancel.
async fn interruptible_sleep(rx: &mut watch::Receiver<Cmd>, dur: Duration) -> Result<()> {
    if dur.is_zero() {
        return wait_runnable(rx).await;
    }
    tokio::select! {
        res = rx.changed() => {
            if res.is_err() {
                return Ok(());
            }
            wait_runnable(rx).await
        }
        _ = tokio::time::sleep(dur) => wait_runnable(rx).await,
    }
}

async fn cancellable_http(
    fut: impl std::future::Future<Output = reqwest::Result<reqwest::Response>>,
    control: &mut watch::Receiver<Cmd>,
) -> Result<reqwest::Response> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            biased;
            changed = control.changed() => {
                if changed.is_err() || matches!(*control.borrow(), Cmd::Cancelled) {
                    return Err(Error::Cancelled);
                }
            }
            resp = &mut fut => return resp.map_err(Error::from),
        }
    }
}

const SEGMENT_WRITE_BUF: usize = 2 * 1024 * 1024;
const RETRY_AFTER_CAP: Duration = Duration::from_secs(30);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
const SEGMENT_STALL_TIMEOUT: Duration = Duration::from_secs(5);
/// Upper bound for the metadata HEAD; the ranged GET fallback covers servers that stall on HEAD.
pub(crate) const HEAD_TIMEOUT: Duration = Duration::from_secs(8);

// ---------------------------------------------------------------------------
// Configuration and request/outcome types
// ---------------------------------------------------------------------------

/// Tunable engine parameters.
#[derive(Clone, Debug)]
pub struct DownloadConfig {
    /// Hard cap on simultaneous connections (will be clamped to [`MAX_CONNECTIONS`]).
    pub max_connections: usize,
    /// Starting connection count when auto-tuning.
    pub initial_connections: usize,
    /// Smallest segment the splitter/stealer will create.
    pub min_segment_size: u64,
    /// Max retries per segment before it is considered failed.
    pub max_retries: usize,
    /// Worker failure limit across the download; never extends a range's retry budget.
    pub max_global_failures: usize,
    /// Enable per-host connection auto-tuning.
    pub autotune: bool,
    /// How often to sample throughput / tune / persist state.
    pub tune_interval: Duration,
    /// Total timeout for small metadata probes (HEAD / tiny ranged GET).
    pub request_timeout: Duration,
    /// Idle timeout while waiting for the next chunk on an open response body.
    pub read_timeout: Duration,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        DownloadConfig {
            max_connections: crate::MAX_CONNECTIONS,
            initial_connections: crate::tuner::DEFAULT_START_CONNECTIONS,
            min_segment_size: 512 << 10, // 512 KiB tails; writes still batch at 2 MiB.
            max_retries: 5,
            max_global_failures: 0,
            autotune: true,
            tune_interval: Duration::from_millis(500),
            request_timeout: Duration::from_secs(60),
            read_timeout: crate::DEFAULT_READ_TIMEOUT,
        }
    }
}

/// Optional per-download HTTP headers (e.g. Cookie / Referer from browser handoff).
pub type ExtraHeaders = std::collections::HashMap<String, String>;

/// A download request: one logical file, one or more mirror URLs.
#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub urls: Vec<String>,
    pub output: PathBuf,
    /// Desired maximum connections for this download.
    pub connections: usize,
    pub speed_limit: Option<u64>,
    pub sha256: Option<String>,
    pub md5: Option<String>,
    pub autotune: bool,
    pub extra_headers: Option<ExtraHeaders>,
}

pub fn apply_extra_headers(
    builder: reqwest::RequestBuilder,
    headers: &Option<ExtraHeaders>,
) -> reqwest::RequestBuilder {
    let Some(map) = headers else {
        return builder;
    };
    let mut b = builder;
    for (k, v) in map {
        if let (Ok(name), Ok(val)) = (
            reqwest::header::HeaderName::from_bytes(k.as_bytes()),
            reqwest::header::HeaderValue::from_str(v),
        ) {
            b = b.header(name, val);
        }
    }
    b
}

impl DownloadRequest {
    pub fn new(url: impl Into<String>, output: impl Into<PathBuf>) -> Self {
        DownloadRequest {
            urls: vec![url.into()],
            output: output.into(),
            connections: 8,
            speed_limit: None,
            sha256: None,
            md5: None,
            autotune: true,
            extra_headers: None,
        }
    }
    pub fn mirror(mut self, url: impl Into<String>) -> Self {
        self.urls.push(url.into());
        self
    }
    pub fn connections(mut self, n: usize) -> Self {
        self.connections = n;
        self
    }
    pub fn speed_limit(mut self, bps: Option<u64>) -> Self {
        self.speed_limit = bps;
        self
    }
}

/// The result of a completed download.
#[derive(Clone, Debug)]
pub struct DownloadOutcome {
    pub output: PathBuf,
    pub total_size: u64,
    pub elapsed: Duration,
    pub average_bps: f64,
    pub connections_used: usize,
    pub resumed: bool,
}

// ---------------------------------------------------------------------------
// Metadata probe
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Meta {
    size: Option<u64>,
    supports_ranges: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    final_url: String,
}

fn header_str(h: &reqwest::header::HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

fn require_identity_encoding(headers: &reqwest::header::HeaderMap) -> Result<()> {
    if headers
        .get_all(reqwest::header::CONTENT_ENCODING)
        .iter()
        .any(|value| {
            !value
                .to_str()
                .is_ok_and(|v| v.eq_ignore_ascii_case("identity"))
        })
    {
        return Err(Error::InvalidResponse("unexpected content encoding"));
    }
    Ok(())
}

/// Parse `Content-Disposition` for a filename.
pub fn filename_from_disposition(value: &str) -> Option<String> {
    crate::naming::filename_from_disposition(value).map(|s| crate::naming::sanitize_filename(&s))
}

/// Strip path separators / parent references from a candidate filename.
pub fn sanitize_name(name: &str) -> String {
    crate::naming::sanitize_filename(name)
}

/// Derive a filename from a URL path, if any.
pub fn filename_from_url(u: &url::Url) -> Option<String> {
    crate::naming::filename_from_url_path(u).map(|s| crate::naming::sanitize_filename(&s))
}

async fn probe(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    extra_headers: &Option<ExtraHeaders>,
    control: &mut watch::Receiver<Cmd>,
) -> Result<Meta> {
    match probe_metadata(client, url, timeout, extra_headers, control).await {
        Ok(m) => Ok(m),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => probe_streaming_fallback(client, url, timeout, extra_headers, control).await,
    }
}

enum MirrorPick {
    Lead {
        index: usize,
        meta: Meta,
        response: reqwest::Response,
    },
    Meta {
        index: usize,
        meta: Meta,
    },
}

fn meta_from_lead_response(resp: &reqwest::Response) -> Result<Meta> {
    use reqwest::header as h;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Status(status.as_u16()));
    }
    let headers = resp.headers();
    require_identity_encoding(headers)?;
    let supports_ranges = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let size = if supports_ranges {
        let (first, last, total) = header_str(headers, h::CONTENT_RANGE)
            .as_deref()
            .and_then(parse_content_range)
            .ok_or_else(|| Error::other("invalid metadata Content-Range"))?;
        if first != 0 || last != total - 1 {
            return Err(Error::InvalidResponse(
                "lead range does not cover the representation",
            ));
        }
        Some(total)
    } else {
        resp.content_length().filter(|&n| n > 0)
    };
    Ok(Meta {
        size,
        supports_ranges,
        etag: header_str(headers, h::ETAG),
        last_modified: header_str(headers, h::LAST_MODIFIED),
        final_url: resp.url().to_string(),
    })
}

async fn start_lead_get(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    extra_headers: &Option<ExtraHeaders>,
    control: &mut watch::Receiver<Cmd>,
) -> Result<(Meta, reqwest::Response)> {
    use reqwest::header as h;
    let resp = cancellable_http(
        apply_extra_headers(client.get(url), extra_headers)
            .header(h::RANGE, "bytes=0-")
            .header(h::ACCEPT_ENCODING, "identity")
            .timeout(timeout)
            .send(),
        control,
    )
    .await?;
    let meta = meta_from_lead_response(&resp)?;
    Ok((meta, resp))
}

async fn probe_mirror(
    index: usize,
    client: &reqwest::Client,
    url: &str,
    config: &DownloadConfig,
    extra_headers: &Option<ExtraHeaders>,
    mut control: watch::Receiver<Cmd>,
) -> Result<MirrorPick> {
    for attempt in 0..=config.max_retries {
        wait_runnable(&mut control).await?;
        if attempt > 0 {
            interruptible_sleep(&mut control, backoff_delay(attempt)).await?;
        }
        if let Ok((meta, resp)) = start_lead_get(
            client,
            url,
            config.request_timeout,
            extra_headers,
            &mut control,
        )
        .await
        {
            if meta.supports_ranges && meta.size.map(|s| s > 0).unwrap_or(false) {
                return Ok(MirrorPick::Lead {
                    index,
                    meta,
                    response: resp,
                });
            }
            drop(resp);
        } else if matches!(*control.borrow(), Cmd::Cancelled) {
            return Err(Error::Cancelled);
        }
        if let Ok(meta) = probe(
            client,
            url,
            config.request_timeout,
            extra_headers,
            &mut control,
        )
        .await
        {
            return Ok(MirrorPick::Meta { index, meta });
        } else if matches!(*control.borrow(), Cmd::Cancelled) {
            return Err(Error::Cancelled);
        }
    }
    Err(Error::AllMirrorsFailed)
}

/// Inclusive byte bounds and the complete representation size.
fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (unit, spec) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (span, total) = spec.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let (first, last, total) = (first.parse().ok()?, last.parse().ok()?, total.parse().ok()?);
    if first > last || last >= total || total == u64::MAX {
        return None;
    }
    Some((first, last, total))
}

async fn probe_metadata(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    extra_headers: &Option<ExtraHeaders>,
    control: &mut watch::Receiver<Cmd>,
) -> Result<Meta> {
    use reqwest::header as h;
    // One small GET discovers size and actual range support in a single round
    // trip. HEAD is frequently slow or advertises ranges that GET ignores.
    let resp = cancellable_http(
        apply_extra_headers(client.get(url), extra_headers)
            .header(h::RANGE, "bytes=0-0")
            .header(h::ACCEPT_ENCODING, "identity")
            .timeout(timeout)
            .send(),
        control,
    )
    .await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Status(status.as_u16()));
    }
    let headers = resp.headers();
    require_identity_encoding(headers)?;
    let supports_ranges = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let size = if supports_ranges {
        let (first, last, total) = header_str(headers, h::CONTENT_RANGE)
            .as_deref()
            .and_then(parse_content_range)
            .ok_or_else(|| Error::other("invalid metadata Content-Range"))?;
        if first != 0 || last != 0 {
            return Err(Error::other("metadata range does not match bytes=0-0"));
        }
        Some(total)
    } else {
        resp.content_length()
    };
    let meta = Meta {
        size,
        supports_ranges,
        etag: header_str(headers, h::ETAG),
        last_modified: header_str(headers, h::LAST_MODIFIED),
        final_url: resp.url().to_string(),
    };
    // Drain the single byte so the first data worker can reuse this connection.
    if supports_ranges && resp.content_length() == Some(1) {
        resp.bytes().await?;
    }
    Ok(meta)
}

/// Last-resort probe: plain GET (no Range) for hosts that reject HEAD/Range checks.
async fn probe_streaming_fallback(
    client: &reqwest::Client,
    url: &str,
    timeout: Duration,
    extra_headers: &Option<ExtraHeaders>,
    control: &mut watch::Receiver<Cmd>,
) -> Result<Meta> {
    use reqwest::header as h;
    let resp = cancellable_http(
        apply_extra_headers(client.get(url).timeout(timeout), extra_headers).send(),
        control,
    )
    .await?;
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    let headers = resp.headers().clone();
    require_identity_encoding(&headers)?;
    let mut meta = Meta {
        final_url: resp.url().to_string(),
        supports_ranges: false,
        size: resp.content_length().filter(|&n| n > 0),
        etag: header_str(&headers, h::ETAG),
        last_modified: header_str(&headers, h::LAST_MODIFIED),
    };
    if meta.size.is_none() {
        if let Some(accept) = header_str(&headers, h::ACCEPT_RANGES) {
            meta.supports_ranges = accept.to_ascii_lowercase().contains("bytes");
        }
    }
    Ok(meta)
}

// ---------------------------------------------------------------------------
// Mirror pool
// ---------------------------------------------------------------------------

struct Mirror {
    url: Mutex<String>,
    /// Higher = worse. Successes decay it, failures raise it.
    penalty: AtomicI64,
}

struct MirrorPool {
    mirrors: Vec<Arc<Mirror>>,
    rr: AtomicUsize,
    events: Option<EventSender>,
}

impl MirrorPool {
    fn new(urls: &[String], events: Option<EventSender>) -> Self {
        MirrorPool {
            mirrors: urls
                .iter()
                .map(|u| {
                    Arc::new(Mirror {
                        url: Mutex::new(u.clone()),
                        penalty: AtomicI64::new(0),
                    })
                })
                .collect(),
            rr: AtomicUsize::new(0),
            events,
        }
    }

    /// Pick a mirror, preferring those with the lowest penalty, round-robin.
    fn pick(&self) -> Arc<Mirror> {
        let n = self.mirrors.len();
        if n == 0 {
            unreachable!("mirror pool is never empty");
        }
        let viable: Vec<&Arc<Mirror>> = self
            .mirrors
            .iter()
            .filter(|m| m.penalty.load(Ordering::Relaxed) < MIRROR_DEAD_PENALTY)
            .collect();
        let pool: Vec<&Arc<Mirror>> = if viable.is_empty() {
            self.mirrors.iter().collect()
        } else {
            viable
        };
        let min = pool
            .iter()
            .map(|m| m.penalty.load(Ordering::Relaxed))
            .min()
            .unwrap_or(0);
        let pn = pool.len();
        for _ in 0..pn {
            let i = self.rr.fetch_add(1, Ordering::Relaxed) % pn;
            if pool[i].penalty.load(Ordering::Relaxed) <= min + 1 {
                return pool[i].clone();
            }
        }
        let i = self.rr.fetch_add(1, Ordering::Relaxed) % pn;
        pool[i].clone()
    }

    fn url_of(&self, m: &Mirror) -> String {
        m.url.lock().unwrap().clone()
    }

    fn reward(&self, m: &Mirror) {
        let p = m.penalty.load(Ordering::Relaxed);
        if p > 0 {
            m.penalty.store(p - 1, Ordering::Relaxed);
        }
    }

    fn demote(&self, m: &Mirror) {
        m.penalty.fetch_add(2, Ordering::Relaxed);
        if let Some(tx) = &self.events {
            let _ = tx.send(ProgressEvent::MirrorDemoted {
                url: crate::error::redact_url(&self.url_of(m)),
            });
        }
    }

    fn refresh(&self, m: &Mirror, new_url: String) {
        let old = {
            let mut u = m.url.lock().unwrap();
            let old = u.clone();
            *u = new_url.clone();
            old
        };
        m.penalty.store(0, Ordering::Relaxed);
        if let Some(tx) = &self.events {
            let _ = tx.send(ProgressEvent::LinkRefreshed {
                old: crate::error::redact_url(&old),
                new: crate::error::redact_url(&new_url),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Positional writes (cross-platform)
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn pwrite_all(file: &std::fs::File, mut offset: u64, mut buf: &[u8]) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "seek_write wrote 0 bytes",
            ));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn pwrite_all(file: &std::fs::File, mut offset: u64, mut buf: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let n = file.write_at(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "write_at wrote 0 bytes",
            ));
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shared download context
// ---------------------------------------------------------------------------

struct WriteChunk {
    offset: u64,
    data: Vec<u8>,
    seg: Arc<Segment>,
}

struct Ctx {
    client: reqwest::Client,
    writer: Mutex<Option<mpsc::Sender<WriteChunk>>>,
    buffers: Arc<Mutex<Vec<Vec<u8>>>>,
    workers: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    pool: MirrorPool,
    path: PathBuf,
    total: u64,
    table: SegmentTable,
    downloaded: AtomicU64,
    write_pending: Arc<AtomicUsize>,
    limiter: RateLimiter,
    global: Arc<RateLimiter>,
    control: Control,
    events: Option<EventSender>,
    refresher: Option<RefreshFn>,
    config: DownloadConfig,
    active_workers: AtomicUsize,
    /// Supervisor's desired worker count (workers retire when active > target).
    target: AtomicUsize,
    recent_errors: AtomicU64,
    recent_throttles: AtomicU64,
    /// Bytes received from the network (counted on arrival, before the
    /// 2 MiB write buffer is flushed) so the tuner sees smooth throughput.
    received: AtomicU64,
    global_fail_streak: AtomicUsize,
    global_fail_bound: usize,
    fatal: Arc<Mutex<Option<Error>>>,
    notify: Notify,
    final_connections: AtomicUsize,
    tuning_result: Mutex<Option<(usize, f64)>>,
    tuning_had_errors: AtomicBool,
    busy_workers: AtomicUsize,
    range_fallback: AtomicBool,
    last_progress_emit: Mutex<Instant>,
    trace: Mutex<Trace>,
    extra_headers: Option<ExtraHeaders>,
    resource_scope: String,
    etag: Option<String>,
    trusted_sha256: bool,
    resumed: bool,
}

struct DownloadWorkers(Arc<Ctx>);

impl Drop for DownloadWorkers {
    fn drop(&mut self) {
        // A dropped download future cannot join its workers. Abort their
        // network work and close the disk queue so its blocking task can exit.
        for worker in self.0.workers.lock().unwrap().drain(..) {
            worker.abort();
        }
        self.0.writer.lock().unwrap().take();
    }
}

fn spawn_disk_writer(
    path: PathBuf,
    fatal: Arc<Mutex<Option<Error>>>,
    pending: Arc<AtomicUsize>,
    buffers: Arc<Mutex<Vec<Vec<u8>>>>,
) -> (mpsc::Sender<WriteChunk>, tokio::task::JoinHandle<()>) {
    let (tx, mut rx) = mpsc::channel::<WriteChunk>(64);
    // Keep one blocking writer alive instead of cloning the file and scheduling
    // a new blocking task for every buffer. Network workers never do disk I/O.
    let handle = tokio::task::spawn_blocking(move || {
        let file = match std::fs::OpenOptions::new().write(true).open(&path) {
            Ok(f) => f,
            Err(e) => {
                let mut slot = fatal.lock().unwrap();
                if slot.is_none() {
                    *slot = Some(Error::other(e.to_string()));
                }
                return;
            }
        };
        while let Some(mut chunk) = rx.blocking_recv() {
            if let Err(e) = pwrite_all(&file, chunk.offset, &chunk.data) {
                let mut slot = fatal.lock().unwrap();
                if slot.is_none() {
                    *slot = Some(Error::other(e.to_string()));
                }
                pending.fetch_sub(1, Ordering::AcqRel);
                break;
            }
            // The producer owns the segment cursor. Writing an older queued
            // buffer must never rewind it and cause duplicate reads or splits.
            chunk
                .seg
                .committed
                .fetch_max(chunk.offset + chunk.data.len() as u64, Ordering::Release);
            pending.fetch_sub(1, Ordering::AcqRel);
            chunk.data.clear();
            let mut recycled = buffers.lock().unwrap();
            if recycled.len() < crate::MAX_CONNECTIONS {
                recycled.push(chunk.data);
            }
        }
    });
    (tx, handle)
}

async fn drain_disk_writes(ctx: &Ctx) -> Result<()> {
    for _ in 0..10_000 {
        if let Some(err) = ctx.fatal.lock().unwrap().take() {
            return Err(err);
        }
        if ctx.write_pending.load(Ordering::Acquire) == 0 {
            if let Some(err) = ctx.fatal.lock().unwrap().take() {
                return Err(err);
            }
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    Err(Error::other("timed out draining disk writes"))
}

impl Ctx {
    fn emit(&self, ev: ProgressEvent) {
        if let Some(tx) = &self.events {
            let _ = tx.send(ev);
        }
    }

    fn set_fatal(&self, err: Error) {
        let mut slot = self.fatal.lock().unwrap();
        // A checkpoint failure forbids a cleanup save even if another worker
        // already reported a transfer error.
        if slot.is_none() || matches!(&err, Error::Checkpoint(_)) {
            *slot = Some(err);
        }
        self.control.cancel();
    }
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

/// The download engine. Cheap to clone-share via the owned client.
#[derive(Clone)]
pub struct Downloader {
    client: reqwest::Client,
    probe_client: reqwest::Client,
    segment_client: reqwest::Client,
    global_limiter: Arc<RateLimiter>,
    host_stats: Arc<HostStats>,
    config: DownloadConfig,
}

impl Downloader {
    /// Build an engine with a fresh client and the given config.
    pub fn new(config: DownloadConfig) -> Result<Self> {
        let segment_client = crate::build_segment_client_with(config.read_timeout)?;
        Ok(Downloader {
            client: crate::build_client_with(config.read_timeout)?,
            probe_client: segment_client.clone(),
            segment_client,
            global_limiter: Arc::new(RateLimiter::unlimited()),
            host_stats: Arc::new(HostStats::with_default_file()),
            config,
        })
    }

    /// Use a custom client for probes and single-stream transfers. Disable its
    /// automatic content decoders, as in `crate::build_client`, so prefetched
    /// range bodies and headers retain their original byte representation.
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.probe_client = client.clone();
        self.client = client;
        self
    }
    pub fn with_global_limit(mut self, bytes_per_sec: Option<u64>) -> Self {
        self.global_limiter = Arc::new(RateLimiter::new(bytes_per_sec));
        self
    }

    /// Update the shared global speed cap without rebuilding the client.
    pub fn set_global_limit(&mut self, bytes_per_sec: Option<u64>) {
        self.global_limiter = Arc::new(RateLimiter::new(bytes_per_sec));
    }
    pub fn with_host_stats(mut self, stats: Arc<HostStats>) -> Self {
        self.host_stats = stats;
        self
    }
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }
    pub fn config(&self) -> &DownloadConfig {
        &self.config
    }

    pub fn set_config(&mut self, config: DownloadConfig) {
        self.config = config;
    }

    /// Run a download to completion (or cancellation/failure).
    pub async fn download(
        &self,
        req: DownloadRequest,
        events: Option<EventSender>,
        control: Control,
        refresher: Option<RefreshFn>,
    ) -> Result<DownloadOutcome> {
        if req.urls.is_empty() {
            return Err(Error::NoUrl);
        }
        let trusted_sha256 = req
            .sha256
            .as_deref()
            .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
        if req.sha256.is_some() && !trusted_sha256 {
            return Err(Error::other(
                "expected SHA-256 must contain 64 hexadecimal digits",
            ));
        }

        // Race a bounded number of mirrors. A silent primary must not delay
        // healthy alternatives, and all losing probes are dropped on selection.
        let mut ctrl_rx = control.subscribe();
        let probe_parallelism = req
            .urls
            .len()
            .min(req.connections.max(1))
            .min(self.config.max_connections.clamp(1, crate::MAX_CONNECTIONS))
            .min(4);
        let (reference_index, meta, lead_response) = {
            let mut probes = futures::stream::FuturesUnordered::new();
            let mut mirrors = req.urls.iter().enumerate();
            for (index, url) in mirrors.by_ref().take(probe_parallelism) {
                probes.push(probe_mirror(
                    index,
                    &self.probe_client,
                    url,
                    &self.config,
                    &req.extra_headers,
                    control.subscribe(),
                ));
            }
            loop {
                wait_runnable(&mut ctrl_rx).await?;
                tokio::select! {
                    result = probes.next() => match result {
                        Some(Ok(MirrorPick::Lead { index, meta, response })) => {
                            break (index, meta, Some(response));
                        }
                        Some(Ok(MirrorPick::Meta { index, meta })) => {
                            break (index, meta, None);
                        }
                        Some(Err(_)) => {
                            if let Some((index, url)) = mirrors.next() {
                                probes.push(probe_mirror(index, &self.probe_client, url, &self.config,
                                    &req.extra_headers, control.subscribe()));
                            }
                        }
                        None => return Err(Error::AllMirrorsFailed),
                    },
                    _ = ctrl_rx.changed() => wait_runnable(&mut ctrl_rx).await?,
                }
            }
        };
        let mut transfer_urls = req.urls.clone();
        // Avoid repeating redirects for every segment. Requests carrying custom
        // headers keep their original URL and reqwest's redirect header policy.
        if req
            .extra_headers
            .as_ref()
            .map_or(true, |headers| headers.is_empty())
        {
            transfer_urls[reference_index] = meta.final_url.clone();
        }
        let host = url::Url::parse(&meta.final_url)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_string()))
            .unwrap_or_default();

        // Resolve output path and ensure its directory exists.
        let output = req.output.clone();
        if let Some(parent) = output.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let state_path = DownloadState::state_path(&output);
        // Invalid checkpoints must fail before even the non-range fallback can
        // remove the sidecar or replace the user's existing partial file.
        let saved_state = DownloadState::load_for_output(&output)?;
        let scope = resource_scope(&meta.final_url)
            .ok_or(Error::UnsafeResume("invalid download address"))?;
        let existing_payload = match std::fs::metadata(&output) {
            Ok(info) => Some(info),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let can_resume = saved_state.is_some() && existing_payload.is_some();
        if let (Some(state), Some(file)) = (&saved_state, &existing_payload) {
            if Some(file.len()) != state.total_size {
                return Err(Error::InvalidState(
                    "payload length differs from saved progress".into(),
                ));
            }
            if state.total_size != meta.size {
                return Err(Error::ValidatorChanged);
            }
            if !meta.supports_ranges {
                return Err(Error::UnsafeResume("server no longer supports safe resume"));
            }
            if !trusted_sha256
                && (state.resource_scope.as_deref() != Some(scope.as_str())
                    || !state.validators_match(
                        meta.size,
                        meta.etag.as_deref(),
                        meta.last_modified.as_deref(),
                    ))
            {
                return Err(Error::UnsafeResume(
                    "the source cannot be confirmed as the same file",
                ));
            }
        }

        #[cfg(any(unix, windows))]
        DownloadState::recover_interrupted_save(&state_path)
            .map_err(|err| Error::Checkpoint(Box::new(err)))?;

        // The quarantine name keeps the digest requirement after checkpoint removal.
        if req.sha256.is_none()
            && req.md5.is_none()
            && std::fs::symlink_metadata(checksum_quarantine_path(&output)).is_ok()
        {
            return Err(Error::UnsafeResume(
                "a checksum is required after a checksum mismatch",
            ));
        }

        let mut max_conn = req.connections.clamp(
            1,
            self.config.max_connections.clamp(1, crate::MAX_CONNECTIONS),
        );
        let supports = meta.supports_ranges && meta.size.map(|s| s > 0).unwrap_or(false);

        if !supports || (!trusted_sha256 && strong_etag(meta.etag.as_deref()).is_none()) {
            return self
                .download_single(&req, &output, &state_path, events, control)
                .await;
        }

        let total = meta.size.unwrap();

        let host_cap = self.host_stats.host_cap(&host);
        let remembered = self.host_stats.best_connections(&host);
        let remembered_bps = self.host_stats.best_throughput(&host);
        let initial_conn = if req.autotune {
            let wide = crate::tuner::initial_connections_with_throughput(
                total,
                max_conn,
                remembered,
                remembered_bps,
            );
            wide.clamp(1, host_cap.unwrap_or(max_conn).clamp(1, max_conn))
        } else {
            max_conn
        };
        // Saturated host memory already picked the count — skip the tuner loop so
        // autotune matches a plain N-conn download on short transfers.
        let mut supervise_req = req.clone();
        if req.autotune
            && remembered == Some(initial_conn)
            && remembered_bps.is_some_and(|b| b >= crate::tuner::SATURATED_THROUGHPUT_BPS)
        {
            supervise_req.autotune = false;
            supervise_req.connections = initial_conn;
            max_conn = initial_conn;
        }
        let steal_cap = max_conn.saturating_mul(4).max(8);

        // Load resume state if validators still match.
        let mut resumed = false;
        let table = match saved_state {
            Some(st) if can_resume => {
                resumed = true;
                SegmentTable::from_state(&st.segments, self.config.min_segment_size, steal_cap)
            }
            other => {
                if other.is_some() {
                    // There is no payload to reuse; discard only its journal.
                    DownloadState::remove(&state_path)?;
                }
                let ranges = split_initial(total, initial_conn);
                SegmentTable::from_ranges(&ranges, self.config.min_segment_size, steal_cap)
            }
        };

        // Preallocate the output file to its full size.
        preallocate(&output, total)?;

        let already = table.snapshot().iter().map(|s| s.downloaded).sum::<u64>();

        let global_fail_bound = if self.config.max_global_failures == 0 {
            self.config
                .max_retries
                .saturating_mul(initial_conn)
                .max(self.config.max_retries * 2)
        } else {
            self.config.max_global_failures
        };

        let fatal_slot: Arc<Mutex<Option<Error>>> = Arc::new(Mutex::new(None));
        let write_pending = Arc::new(AtomicUsize::new(0));
        let buffers = Arc::new(Mutex::new(Vec::new()));
        let (writer, disk_writer) = spawn_disk_writer(
            output.clone(),
            fatal_slot.clone(),
            write_pending.clone(),
            buffers.clone(),
        );

        let ctx = Arc::new(Ctx {
            client: self.segment_client.clone(),
            writer: Mutex::new(Some(writer)),
            buffers,
            workers: Mutex::new(Vec::new()),
            // An opaque ETag cannot prove equivalence across different URLs.
            // Without a trusted digest, retain the chosen resource only.
            pool: MirrorPool::new(
                if trusted_sha256 {
                    &transfer_urls
                } else {
                    std::slice::from_ref(&transfer_urls[reference_index])
                },
                events.clone(),
            ),
            path: output.clone(),
            total,
            table,
            downloaded: AtomicU64::new(already),
            write_pending: write_pending.clone(),
            limiter: RateLimiter::new(req.speed_limit),
            global: self.global_limiter.clone(),
            control: control.clone(),
            events: events.clone(),
            refresher,
            config: self.config.clone(),
            active_workers: AtomicUsize::new(0),
            target: AtomicUsize::new(initial_conn),
            recent_errors: AtomicU64::new(0),
            recent_throttles: AtomicU64::new(0),
            received: AtomicU64::new(already),
            global_fail_streak: AtomicUsize::new(0),
            global_fail_bound,
            fatal: fatal_slot,
            notify: Notify::new(),
            final_connections: AtomicUsize::new(initial_conn),
            tuning_result: Mutex::new(None),
            tuning_had_errors: AtomicBool::new(false),
            busy_workers: AtomicUsize::new(0),
            range_fallback: AtomicBool::new(false),
            last_progress_emit: Mutex::new(Instant::now()),
            trace: Mutex::new(Trace::new()),
            extra_headers: req.extra_headers.clone(),
            resource_scope: scope,
            etag: strong_etag(meta.etag.as_deref()).map(str::to_owned),
            trusted_sha256,
            resumed,
        });
        let _workers = DownloadWorkers(ctx.clone());

        // Establish a recoverable record before any worker can write data.
        // Join the idle writer on failure instead of leaving a blocking task.
        if let Err(err) = persist_state(&ctx, &req, &meta, &state_path, initial_conn) {
            *ctx.writer.lock().unwrap() = None;
            disk_writer.await.map_err(Error::other)?;
            return Err(err);
        }

        ctx.emit(ProgressEvent::Started {
            total_size: Some(total),
            connections: initial_conn,
            resumed_from: already,
            supports_ranges: true,
        });

        let start = Instant::now();

        let lead = lead_response.and_then(|resp| {
            // Claim ownership before spawning any workers. Merely finding the
            // segment leaves it queued and lets another worker fetch it again.
            let seg = ctx.table.next_work(false)?;
            if seg.current() == 0 {
                Some((resp, seg))
            } else {
                // A resumed cursor cannot consume a response beginning at zero.
                ctx.table.requeue(seg);
                None
            }
        });
        if let Some((resp, seg)) = lead {
            spawn_lead_worker(ctx.clone(), resp, seg);
            for _ in 1..initial_conn {
                spawn_worker(ctx.clone());
            }
        } else {
            for _ in 0..initial_conn {
                spawn_worker(ctx.clone());
            }
        }

        let (checkpoint_sender, checkpoint_writer) = spawn_checkpoint_writer(state_path.clone(), {
            let ctx = ctx.clone();
            move |err| {
                ctx.set_fatal(err);
                ctx.notify.notify_waiters();
            }
        });

        // Keep the sole checkpoint sender in this future so cancellation by
        // dropping the download also closes the checkpoint queue.
        tokio::select! {
            _ = supervise(
                ctx.clone(), supervise_req, meta.clone(), checkpoint_sender,
                host.clone(), self.host_stats.clone(), max_conn, initial_conn, host_cap, start,
            ) => {},
            _ = async {
                loop {
                    if ctx.table.all_done()
                        || ctx.range_fallback.load(Ordering::Acquire)
                        || ctx.fatal.lock().unwrap().is_some()
                        || ctx.control.is_cancelled()
                    {
                        break;
                    }
                    if ctx.active_workers.load(Ordering::Acquire) == 0 {
                        reconcile_workers(&ctx);
                    }
                    let _ = tokio::time::timeout(Duration::from_millis(150), ctx.notify.notified()).await;
                }
            } => {},
        }

        // No worker may keep writing after fallback replaces the file or after
        // cancellation removes it. Join the writer so Windows releases its handle
        // and checkpoints contain only completed positional writes.
        let workers = std::mem::take(&mut *ctx.workers.lock().unwrap());
        for worker in &workers {
            worker.abort();
        }
        for worker in workers {
            let _ = worker.await;
        }
        *ctx.writer.lock().unwrap() = None;
        disk_writer.await.map_err(Error::other)?;
        let transfer_elapsed = start.elapsed();

        // The supervisor owned the only sender, so this drains and returns.
        checkpoint_writer.await.map_err(Error::other)?;

        if ctx.range_fallback.load(Ordering::Acquire)
            && !control.is_cancelled()
            && ctx.fatal.lock().unwrap().is_none()
        {
            DownloadState::remove(&state_path)?;
            return self
                .download_single(&req, &output, &state_path, events, control)
                .await;
        }

        // Surface any fatal error or cancellation.
        let fatal = ctx.fatal.lock().unwrap().take();
        if let Some(err) = fatal {
            // A failed checkpoint must not be retried over its previous
            // generation during cleanup. Other failures may checkpoint writes.
            if !matches!(err, Error::Checkpoint(_)) {
                persist_state(&ctx, &req, &meta, &state_path, initial_conn)?;
            }
            return Err(err);
        }
        if control.is_cancelled() {
            let _ = std::fs::remove_file(&output);
            let _ = DownloadState::remove(&state_path);
            ctx.emit(ProgressEvent::Failed {
                error: "cancelled".into(),
            });
            return Err(Error::Cancelled);
        }
        if !ctx.table.all_done() {
            persist_state(&ctx, &req, &meta, &state_path, initial_conn)?;
            return Err(Error::other("download ended with incomplete segments"));
        }

        drain_disk_writes(&ctx).await?;
        // Persist all payload bytes and a complete recoverable checkpoint
        // before sidecar removal or the Completed event. With the disk writer
        // closed, verification can read the stable contents during this sync.
        let verification = (req.sha256.is_some() || req.md5.is_some()).then(|| {
            let (path, sha256, md5) = (output.clone(), req.sha256.clone(), req.md5.clone());
            tokio::task::spawn_blocking(move || {
                verify_checksums(&path, sha256.as_deref(), md5.as_deref())
            })
        });
        let persisted = persist_state(&ctx, &req, &meta, &state_path, initial_conn);
        let verified = match verification {
            Some(task) => task.await.map_err(Error::other).and_then(|result| result),
            None => Ok(()),
        };
        let completion_sync = persisted?;
        verified.map_err(|err| {
            handle_verification_error(err, &output, &state_path, ctx.events.as_ref())
        })?;
        let elapsed = start.elapsed();
        crate::trace::http_timing(transfer_elapsed, completion_sync);

        let connections_used = ctx.final_connections.load(Ordering::Relaxed).max(1);

        // Save only after successful writes and checksum verification, including
        // short downloads that finish before a complete measurement window.
        if !host.is_empty() {
            let avg_bps =
                total.saturating_sub(already) as f64 / transfer_elapsed.as_secs_f64().max(1e-9);
            if req.autotune {
                let measured = *ctx.tuning_result.lock().unwrap();
                if let Some((count, throughput)) = measured {
                    self.host_stats.observe(&host, count, throughput);
                } else if ctx.target.load(Ordering::Acquire) == initial_conn
                    && !ctx.tuning_had_errors.load(Ordering::Relaxed)
                    && ctx.recent_errors.load(Ordering::Relaxed) == 0
                    && ctx.recent_throttles.load(Ordering::Relaxed) == 0
                {
                    self.host_stats.observe(&host, initial_conn, avg_bps);
                }
            } else {
                self.host_stats.observe(&host, connections_used, avg_bps);
            }
        }

        // Success: drop the state sidecar.
        DownloadState::remove(&state_path)?;

        let avg = total as f64 / elapsed.as_secs_f64().max(1e-9);
        ctx.emit(ProgressEvent::Completed {
            total_size: total,
            elapsed_secs: elapsed.as_secs_f64(),
            average_bps: avg,
        });

        Ok(DownloadOutcome {
            output,
            total_size: total,
            elapsed,
            average_bps: avg,
            connections_used,
            resumed,
        })
    }

    /// Fallback for servers without range support (or unknown size): a single
    /// streaming connection written sequentially. Not resumable.
    async fn download_single(
        &self,
        req: &DownloadRequest,
        output: &std::path::Path,
        state_path: &std::path::Path,
        events: Option<EventSender>,
        control: Control,
    ) -> Result<DownloadOutcome> {
        // A fresh single-connection run cannot reuse a segmented state file.
        DownloadState::remove(state_path)?;

        let emit = |ev: ProgressEvent| {
            if let Some(tx) = &events {
                let _ = tx.send(ev);
            }
        };
        emit(ProgressEvent::Started {
            total_size: None,
            connections: 1,
            resumed_from: 0,
            supports_ranges: false,
        });

        let limiter = RateLimiter::new(req.speed_limit);
        let mut ctrl_rx = control.subscribe();
        let start = Instant::now();

        let mut last_err = None;
        for attempt in 0..=self.config.max_retries {
            if control.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if attempt > 0 {
                let backoff = backoff_delay(attempt);
                emit(ProgressEvent::Retrying {
                    attempt,
                    error: last_err
                        .as_ref()
                        .map(|e: &Error| e.to_string())
                        .unwrap_or_default(),
                });
                interruptible_sleep(&mut ctrl_rx, backoff).await?;
            }

            let url = req.urls[attempt % req.urls.len()].clone();
            match self
                .single_attempt(
                    &url,
                    output,
                    &limiter,
                    &self.global_limiter,
                    &control,
                    &mut ctrl_rx,
                    &events,
                    &req.extra_headers,
                )
                .await
            {
                Ok((total, transfer_elapsed, completion_sync)) => {
                    verify_checksums(output, req.sha256.as_deref(), req.md5.as_deref()).map_err(
                        |err| handle_verification_error(err, output, state_path, events.as_ref()),
                    )?;
                    let elapsed = start.elapsed();
                    crate::trace::http_timing(transfer_elapsed, completion_sync);
                    let avg = total as f64 / elapsed.as_secs_f64().max(1e-9);
                    emit(ProgressEvent::Completed {
                        total_size: total,
                        elapsed_secs: elapsed.as_secs_f64(),
                        average_bps: avg,
                    });
                    return Ok(DownloadOutcome {
                        output: output.to_path_buf(),
                        total_size: total,
                        elapsed,
                        average_bps: avg,
                        connections_used: 1,
                        resumed: false,
                    });
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e) => last_err = Some(e),
            }
        }
        let err = last_err.unwrap_or(Error::AllMirrorsFailed);
        emit(ProgressEvent::Failed {
            error: err.to_string(),
        });
        Err(err)
    }

    #[allow(clippy::too_many_arguments)]
    async fn single_attempt(
        &self,
        url: &str,
        output: &std::path::Path,
        limiter: &RateLimiter,
        global: &RateLimiter,
        control: &Control,
        ctrl_rx: &mut watch::Receiver<Cmd>,
        events: &Option<EventSender>,
        extra_headers: &Option<ExtraHeaders>,
    ) -> Result<(u64, Duration, Duration)> {
        let transfer_started = Instant::now();
        use tokio::io::AsyncWriteExt;
        let resp = loop {
            let send_fut = apply_extra_headers(self.client.get(url), extra_headers).send();
            break tokio::select! {
                r = send_fut => r?,
                changed = ctrl_rx.changed() => {
                    if changed.is_err() {
                        return Err(Error::Cancelled);
                    }
                    wait_runnable(ctrl_rx).await?;
                    continue;
                }
            };
        };
        if !resp.status().is_success() {
            return Err(Error::Status(resp.status().as_u16()));
        }
        let total_hint = resp.content_length();
        let mut file = tokio::io::BufWriter::with_capacity(
            SEGMENT_WRITE_BUF,
            tokio::fs::File::create(output).await?,
        );
        let mut stream = resp.bytes_stream();
        let mut written: u64 = 0;
        let mut last_progress = Instant::now();
        while let Some(chunk) = loop {
            break tokio::select! {
                item = stream.next() => item,
                changed = ctrl_rx.changed() => {
                    if changed.is_err() {
                        return Err(Error::Cancelled);
                    }
                    wait_runnable(ctrl_rx).await?;
                    continue;
                }
            };
        } {
            wait_runnable(ctrl_rx).await?;
            if control.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let chunk = chunk?;
            acquire_rate(limiter, global, chunk.len() as u64, ctrl_rx).await?;
            file.write_all(&chunk).await?;
            written += chunk.len() as u64;
            if let Some(tx) = events
                .as_ref()
                .filter(|_| last_progress.elapsed() >= PROGRESS_EMIT_INTERVAL)
            {
                last_progress = Instant::now();
                let _ = tx.send(progress_tick(
                    written,
                    total_hint,
                    0.0,
                    1,
                    None,
                    None,
                    None,
                    Some(1),
                    Some("downloading"),
                    Some(false),
                    None,
                    None,
                    None,
                ));
            }
        }
        file.flush().await?;
        let transfer_elapsed = transfer_started.elapsed();
        let sync_started = Instant::now();
        file.get_ref().sync_all().await?;
        Ok((written, transfer_elapsed, sync_started.elapsed()))
    }
}

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

fn spawn_lead_worker(ctx: Arc<Ctx>, resp: reqwest::Response, seg: Arc<Segment>) {
    spawn_worker_with_lead(ctx, Some((resp, seg)));
}

fn spawn_worker(ctx: Arc<Ctx>) {
    spawn_worker_with_lead(ctx, None);
}

fn spawn_worker_with_lead(ctx: Arc<Ctx>, lead: Option<(reqwest::Response, Arc<Segment>)>) {
    ctx.active_workers.fetch_add(1, Ordering::AcqRel);
    let task_ctx = ctx.clone();
    let handle = tokio::spawn(async move {
        let ctx = task_ctx;
        let client = ctx.client.clone();
        let mut ctrl_rx = ctx.control.subscribe();
        let mut lead = lead;
        // Keep claiming work (queue, then stealing) until nothing remains.
        loop {
            if ctx.range_fallback.load(Ordering::Acquire)
                || ctx.fatal.lock().unwrap().is_some()
                || ctx.control.is_cancelled()
            {
                break;
            }
            let target = ctx.target.load(Ordering::Acquire);
            let active = ctx.active_workers.load(Ordering::Acquire);
            if active > target {
                // Over the connection target — retire without taking new work.
                if let Some((_, seg)) = lead.take() {
                    ctx.table.requeue(seg);
                }
                break;
            }
            let target_now = ctx.target.load(Ordering::Acquire);
            let active_now = ctx.active_workers.load(Ordering::Acquire);
            let idle = active_now > ctx.busy_workers.load(Ordering::Acquire);
            let allow_steal = idle && target_now > 1 && active_now > 1;
            let (seg, prefetched) = if let Some((response, seg)) = lead.take() {
                (seg, Some(response))
            } else {
                let Some(seg) = ctx.table.next_work(allow_steal) else {
                    if ctx.table.all_done() {
                        break;
                    }
                    let _ = tokio::time::timeout(Duration::from_millis(50), ctx.notify.notified())
                        .await;
                    continue;
                };
                (seg, None)
            };
            ctx.notify.notify_waiters();
            ctx.busy_workers.fetch_add(1, Ordering::AcqRel);
            seg.set_in_use(true);
            let seg_result = run_segment(&ctx, &client, &seg, &mut ctrl_rx, prefetched).await;
            seg.set_in_use(false);
            ctx.busy_workers.fetch_sub(1, Ordering::AcqRel);
            match seg_result {
                Ok(()) => {
                    ctx.global_fail_streak.store(0, Ordering::Release);
                }
                Err(Error::Cancelled) => break,
                Err(
                    e @ (Error::UnsafeResume(_)
                    | Error::InvalidResponse(_)
                    | Error::ValidatorChanged),
                ) => {
                    ctx.set_fatal(e);
                    break;
                }
                Err(e @ Error::LinkExpired { .. }) => {
                    ctx.set_fatal(e);
                    break;
                }
                Err(Error::RangeIgnored) => {
                    ctx.range_fallback.store(true, Ordering::Release);
                    ctx.notify.notify_waiters();
                    break;
                }
                Err(e) => {
                    if seg.remaining() == 0 {
                        continue;
                    }
                    ctx.table.requeue(seg.clone());
                    let streak = ctx.global_fail_streak.fetch_add(1, Ordering::AcqRel) + 1;
                    emit_retry(&ctx, streak, &e.to_string());
                    if streak >= ctx.global_fail_bound
                        || seg.failures.load(Ordering::Relaxed) > ctx.config.max_retries
                    {
                        ctx.set_fatal(e);
                        break;
                    }
                    ctx.notify.notify_waiters();
                    let _ = interruptible_sleep(&mut ctrl_rx, backoff_delay(streak)).await;
                }
            }
            let target = ctx.target.load(Ordering::Acquire);
            let active = ctx.active_workers.load(Ordering::Acquire);
            if active > target {
                break;
            }
        }
        ctx.active_workers.fetch_sub(1, Ordering::AcqRel);
        ctx.notify.notify_waiters();
    });
    let mut workers = ctx.workers.lock().unwrap();
    workers.retain(|worker| !worker.is_finished());
    workers.push(handle);
}

/// Ensure enough workers exist for the current target while work remains.
fn reconcile_workers(ctx: &Arc<Ctx>) {
    if ctx.table.all_done()
        || ctx.fatal.lock().unwrap().is_some()
        || ctx.control.is_cancelled()
        || ctx.control.is_paused()
    {
        return;
    }
    let target = ctx.target.load(Ordering::Acquire);
    let active = ctx.active_workers.load(Ordering::Acquire);
    if active < target {
        let need = target.saturating_sub(active);
        let remaining = ctx
            .total
            .saturating_sub(ctx.downloaded.load(Ordering::Relaxed));
        let want_queued = need.max(ctx.table.queued());
        while ctx.table.queued() < want_queued {
            if !ctx.table.try_queue_probe_split(remaining) {
                break;
            }
        }
        for _ in 0..need {
            spawn_worker(ctx.clone());
        }
    }
}

async fn flush_segment_buf(
    ctx: &Arc<Ctx>,
    buf: &mut Vec<u8>,
    at: &mut u64,
    seg: &Arc<Segment>,
    ctrl_rx: &mut watch::Receiver<Cmd>,
) -> Result<()> {
    wait_runnable(ctrl_rx).await?;
    if buf.is_empty() {
        return Ok(());
    }
    let len = buf.len();
    acquire_rate(&ctx.limiter, &ctx.global, len as u64, ctrl_rx).await?;
    let offset = *at;
    let replacement = ctx
        .buffers
        .lock()
        .unwrap()
        .pop()
        .unwrap_or_else(|| Vec::with_capacity(SEGMENT_WRITE_BUF));
    let data = std::mem::replace(buf, replacement);
    *at += len as u64;
    ctx.write_pending.fetch_add(1, Ordering::AcqRel);
    let tx = ctx.writer.lock().unwrap().clone();
    let send_err = match tx {
        Some(tx) => tx
            .send(WriteChunk {
                offset,
                data,
                seg: seg.clone(),
            })
            .await
            .is_err(),
        None => true,
    };
    if send_err {
        ctx.write_pending.fetch_sub(1, Ordering::AcqRel);
        return Err(Error::other("disk writer stopped"));
    }
    // Publish completion only once the buffer is accounted for and queued;
    // otherwise the download can finish before its final write is submitted.
    ctx.downloaded.fetch_add(len as u64, Ordering::Relaxed);
    Ok(())
}

async fn handle_read_stall(
    ctx: &Arc<Ctx>,
    seg: &Arc<Segment>,
    ctrl_rx: &mut watch::Receiver<Cmd>,
    write_buf: &mut Vec<u8>,
    write_at: &mut u64,
    attempt: usize,
) -> Result<()> {
    flush_segment_buf(ctx, write_buf, write_at, seg, ctrl_rx).await?;
    ctx.recent_errors.fetch_add(1, Ordering::Relaxed);
    let may_split =
        ctx.target.load(Ordering::Acquire) > 1 && ctx.active_workers.load(Ordering::Acquire) > 1;
    if may_split {
        if let Some(stolen) = ctx.table.split_tail(seg) {
            ctx.table.requeue(stolen);
            ctx.notify.notify_waiters();
        }
    }
    emit_retry(ctx, attempt + 1, "read stall");
    Ok(())
}

/// Download a single segment (with retries, mirror selection, and link refresh).
async fn run_segment(
    ctx: &Arc<Ctx>,
    client: &reqwest::Client,
    seg: &Arc<Segment>,
    ctrl_rx: &mut watch::Receiver<Cmd>,
    prefetched: Option<reqwest::Response>,
) -> Result<()> {
    let mut prefetched = prefetched;
    loop {
        wait_runnable(ctrl_rx).await?;
        if ctx.range_fallback.load(Ordering::Acquire) {
            return Ok(());
        }

        let begin = seg.current();
        let end = seg.download_end();
        if begin > end {
            seg.mark_done();
            seg.clear_cap_end();
            return Ok(());
        }

        let mirror = ctx.pool.pick();
        let url = ctx.pool.url_of(&mirror);
        let from_lead = prefetched.is_some();
        let resp = if let Some(resp) = prefetched.take() {
            resp
        } else {
            let range = format!("bytes={}-{}", begin, end);

            let mut req_builder = apply_extra_headers(client.get(&url), &ctx.extra_headers)
                .header(reqwest::header::RANGE, range)
                .header(reqwest::header::ACCEPT_ENCODING, "identity");
            if resource_scope(&url).as_deref() == Some(ctx.resource_scope.as_str()) {
                if let Some(etag) = &ctx.etag {
                    req_builder = req_builder.header(reqwest::header::IF_RANGE, etag);
                }
            }

            let resp = tokio::select! {
                res = async {
                    tokio::time::timeout(SEGMENT_STALL_TIMEOUT.min(ctx.config.read_timeout), req_builder.send())
                        .await.map_err(|_| Error::other("timed out waiting for response headers"))?
                        .map_err(Error::from)
                } => res,
                changed = ctrl_rx.changed() => {
                    if changed.is_err() {
                        return Err(Error::Cancelled);
                    }
                    wait_runnable(ctrl_rx).await?;
                    continue;
                }
            };

            match resp {
                Ok(r) => r,
                Err(e) => {
                    ctx.pool.demote(&mirror);
                    ctx.recent_errors.fetch_add(1, Ordering::Relaxed);
                    let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
                    if attempt > ctx.config.max_retries {
                        return Err(e);
                    }
                    emit_retry(ctx, attempt, &e.to_string());
                    interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
                    continue;
                }
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::OK && (ctx.resumed || ctx.etag.is_some()) {
            return Err(Error::ValidatorChanged);
        }
        if status == reqwest::StatusCode::OK {
            return Err(Error::RangeIgnored);
        }
        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::GONE {
            drop(resp);
            // Expired link: try to refresh via the hook.
            if let Some(refresher) = &ctx.refresher {
                let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
                if attempt <= ctx.config.max_retries {
                    if let Ok(Some(fresh)) =
                        tokio::time::timeout(ctx.config.request_timeout, refresher(url.clone()))
                            .await
                    {
                        if !ctx.trusted_sha256
                            && resource_scope(&fresh) != resource_scope(&url)
                            && resource_scope(&fresh).as_deref()
                                != Some(ctx.resource_scope.as_str())
                        {
                            return Err(Error::UnsafeResume(
                                "refreshed address could refer to a different file",
                            ));
                        }
                        ctx.pool.refresh(&mirror, fresh);
                        interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
                        continue;
                    }
                }
            }
            return Err(Error::LinkExpired {
                status: status.as_u16(),
            });
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || status == reqwest::StatusCode::SERVICE_UNAVAILABLE
        {
            ctx.pool.demote(&mirror);
            ctx.recent_throttles.fetch_add(1, Ordering::Relaxed);
            let throttles = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            if throttles > ctx.config.max_retries {
                return Err(Error::Status(status.as_u16()));
            }
            let delay = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| parse_retry_after(v, RETRY_AFTER_CAP))
                .unwrap_or_else(|| backoff_delay(throttles));
            emit_retry(
                ctx,
                throttles,
                &format!("HTTP {} (throttled)", status.as_u16()),
            );
            drop(resp);
            // Hand the range back right away so a connection the server *did*
            // accept can carry on with it, instead of this segment sitting idle
            // for the whole back-off (hosts that cap concurrent requests answer
            // the extra ones with 429 and used to stall the download's tail).
            seg.set_in_use(false);
            ctx.table.requeue(seg.clone());
            ctx.notify.notify_waiters();
            interruptible_sleep(ctrl_rx, delay).await?;
            return Ok(());
        }
        if status.is_server_error() {
            ctx.pool.demote(&mirror);
            ctx.recent_errors.fetch_add(1, Ordering::Relaxed);
            let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            if attempt > ctx.config.max_retries {
                return Err(Error::Status(status.as_u16()));
            }
            emit_retry(ctx, attempt, &format!("HTTP {}", status.as_u16()));
            drop(resp);
            interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
            continue;
        }
        if !(status == reqwest::StatusCode::PARTIAL_CONTENT || status.is_success()) {
            ctx.pool.demote(&mirror);
            let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            if attempt > ctx.config.max_retries {
                return Err(Error::Status(status.as_u16()));
            }
            emit_retry(ctx, attempt, &format!("HTTP {}", status.as_u16()));
            drop(resp);
            interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
            continue;
        }

        if status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(Error::InvalidResponse(
                "range request did not return partial content",
            ));
        }
        {
            require_identity_encoding(resp.headers())?;
            if !ctx.trusted_sha256
                && (resource_scope(resp.url().as_str()).as_deref()
                    != Some(ctx.resource_scope.as_str())
                    || strong_etag(header_str(resp.headers(), reqwest::header::ETAG).as_deref())
                        != ctx.etag.as_deref())
            {
                return Err(Error::ValidatorChanged);
            }
            let actual = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range);
            let expected_end = if from_lead { ctx.total - 1 } else { end };
            if !matches!(actual, Some((first, last, total)) if first == begin && last == expected_end && total == ctx.total)
            {
                return Err(Error::InvalidResponse(
                    "Content-Range does not match requested range",
                ));
            }
            if resp
                .content_length()
                .is_some_and(|length| length != expected_end - begin + 1)
            {
                return Err(Error::InvalidResponse(
                    "Content-Length does not match range",
                ));
            }
        }

        // Stream the body, batched into positioned writes.
        let mut pos = begin;
        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<Error> = None;
        let mut write_buf = Vec::with_capacity(SEGMENT_WRITE_BUF);
        let mut write_at = pos;
        let idle_timeout = SEGMENT_STALL_TIMEOUT.min(ctx.config.read_timeout);
        let mut stall_deadline = tokio::time::Instant::now() + idle_timeout;
        let mut stalled = false;

        loop {
            // A steal can finish our range while we are waiting for a slow
            // response. Local disk/rate-limit/paused time is not a network stall.
            if pos > seg.download_end() {
                flush_segment_buf(ctx, &mut write_buf, &mut write_at, seg, ctrl_rx).await?;
                break;
            }
            if ctx.control.is_paused() {
                wait_runnable(ctrl_rx).await?;
                stall_deadline = tokio::time::Instant::now() + idle_timeout;
            }
            let chunk_res = tokio::select! {
                _ = tokio::time::sleep_until(stall_deadline) => {
                    stalled = true;
                    break;
                }
                item = stream.next() => item,
                _ = ctx.notify.notified() => continue,
                changed = ctrl_rx.changed() => {
                    if changed.is_err() {
                        return Err(Error::Cancelled);
                    }
                    wait_runnable(ctrl_rx).await?;
                    stall_deadline = tokio::time::Instant::now() + idle_timeout;
                    continue;
                }
            };
            match chunk_res {
                Some(Ok(chunk)) => {
                    if matches!(*ctrl_rx.borrow(), Cmd::Paused) {
                        wait_runnable(ctrl_rx).await?;
                    }
                    if chunk.is_empty() {
                        continue;
                    }
                    // A stealer may shorten this range while the response is
                    // open. Publish the network cursor under the same lock as
                    // splitting, including bytes still in the write buffer.
                    let reached_end = {
                        let _bounds = seg.bounds.lock().unwrap();
                        let cur_end = seg.download_end();
                        let keep = (cur_end + 1).saturating_sub(pos) as usize;
                        let bytes = &chunk[..keep.min(chunk.len())];
                        if !bytes.is_empty() {
                            if write_buf.is_empty() {
                                write_at = pos;
                            }
                            write_buf.extend_from_slice(bytes);
                            pos += bytes.len() as u64;
                            ctx.received
                                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                            seg.current.store(pos, Ordering::Release);
                            seg.failures.store(0, Ordering::Relaxed);
                        }
                        pos > cur_end
                    };
                    if write_buf.len() >= SEGMENT_WRITE_BUF {
                        flush_segment_buf(ctx, &mut write_buf, &mut write_at, seg, ctrl_rx).await?;
                    }

                    if reached_end {
                        flush_segment_buf(ctx, &mut write_buf, &mut write_at, seg, ctrl_rx).await?;
                        break;
                    }
                    stall_deadline = tokio::time::Instant::now() + idle_timeout;
                }
                Some(Err(e)) => {
                    flush_segment_buf(ctx, &mut write_buf, &mut write_at, seg, ctrl_rx).await?;
                    ctx.recent_errors.fetch_add(1, Ordering::Relaxed);
                    stream_err = Some(e.into());
                    break;
                }
                None => {
                    flush_segment_buf(ctx, &mut write_buf, &mut write_at, seg, ctrl_rx).await?;
                    break;
                }
            }
        }

        drop(stream);
        if stalled {
            let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            handle_read_stall(
                ctx,
                seg,
                ctrl_rx,
                &mut write_buf,
                &mut write_at,
                attempt - 1,
            )
            .await?;
            if attempt > ctx.config.max_retries {
                return Err(Error::other("segment repeatedly stalled"));
            }
            interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
            continue;
        }

        if let Some(e) = stream_err {
            // Connection dropped mid-segment: retry, resuming from `pos`.
            ctx.pool.demote(&mirror);
            let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            if attempt > ctx.config.max_retries {
                return Err(e);
            }
            emit_retry(ctx, attempt, &e.to_string());
            interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
            continue;
        }

        if pos > seg.end() || seg.remaining() == 0 {
            seg.mark_done();
            ctx.pool.reward(&mirror);
            return Ok(());
        }
        // A clean HTTP EOF can still be short for the requested range. In
        // particular, an empty 206 must consume the budget instead of looping.
        if pos == begin {
            ctx.recent_errors.fetch_add(1, Ordering::Relaxed);
            let attempt = seg.failures.fetch_add(1, Ordering::Relaxed) + 1;
            if attempt > ctx.config.max_retries {
                return Err(Error::other("partial response made no progress"));
            }
            emit_retry(ctx, attempt, "partial response made no progress");
            interruptible_sleep(ctrl_rx, backoff_delay(attempt)).await?;
        } else {
            seg.failures.store(0, Ordering::Relaxed);
        }
    }
}

fn emit_retry(ctx: &Ctx, attempt: usize, error: &str) {
    ctx.emit(ProgressEvent::Retrying {
        attempt,
        error: error.to_string(),
    });
}

// ---------------------------------------------------------------------------
// Supervisor: sampling, auto-tuning, state checkpoints
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
async fn supervise(
    ctx: Arc<Ctx>,
    req: DownloadRequest,
    meta: Meta,
    checkpoint_sender: std::sync::mpsc::Sender<DownloadState>,
    host: String,
    host_stats: Arc<HostStats>,
    max_conn: usize,
    initial_conn: usize,
    host_cap: Option<usize>,
    start: Instant,
) {
    let mut last_bytes = ctx.received.load(Ordering::Relaxed);
    let mut last_time = Instant::now();
    let mut speed_ewma = 0.0f64;
    let speed_alpha = 0.35;

    let cap = host_cap.unwrap_or(max_conn).clamp(1, max_conn);
    let mut tuner = if req.autotune {
        let mut t = Tuner::new(initial_conn, max_conn, Some(cap));
        if host_stats
            .best_connections(&host)
            .is_some_and(|n| n >= crate::tuner::DEFAULT_START_CONNECTIONS)
        {
            if let Some(bps) = host_stats.best_throughput(&host) {
                t.hold_saturated_from_memory(bps);
            }
        }
        Some(t)
    } else {
        None
    };
    let mut target = initial_conn;
    ctx.target.store(target, Ordering::Release);
    ctx.final_connections.fetch_max(target, Ordering::Release);
    let mut last_persist = Instant::now();

    let sample_interval = if tuner.is_some() {
        ctx.config.tune_interval
    } else {
        ctx.config.tune_interval.max(Duration::from_secs(1))
    };

    let mut ctrl_rx = ctx.control.subscribe();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(sample_interval) => {}
            res = ctrl_rx.changed() => {
                if res.is_err() || ctx.control.is_cancelled() {
                    break;
                }
                continue;
            }
        }

        let now = Instant::now();
        let bytes = ctx.downloaded.load(Ordering::Relaxed);
        let net = ctx.received.load(Ordering::Relaxed);
        let dt = now
            .saturating_duration_since(last_time)
            .as_secs_f64()
            .max(1e-6);
        let speed = (net.saturating_sub(last_bytes)) as f64 / dt;
        last_bytes = net;
        last_time = now;

        if speed_ewma <= 0.0 {
            speed_ewma = speed;
        } else {
            speed_ewma = speed_alpha * speed + (1.0 - speed_alpha) * speed_ewma;
        }

        let active = ctx.active_workers.load(Ordering::Acquire);
        let elapsed = start.elapsed().as_secs_f64();
        let avg = bytes as f64 / elapsed.max(1e-6);
        let eta = if speed_ewma > 1.0 {
            Some(ctx.total.saturating_sub(bytes) as f64 / speed_ewma)
        } else {
            None
        };

        let status = if ctx.control.is_paused() {
            "paused"
        } else {
            "downloading"
        };

        let should_emit = {
            let mut last = ctx.last_progress_emit.lock().unwrap();
            if last.elapsed() >= PROGRESS_EMIT_INTERVAL {
                *last = now;
                true
            } else {
                false
            }
        };
        if should_emit {
            ctx.emit(progress_tick(
                bytes,
                Some(ctx.total),
                speed_ewma,
                target,
                eta,
                Some(avg),
                Some(elapsed),
                Some(active),
                Some(status),
                Some(true),
                if host.is_empty() { None } else { Some(&host) },
                Some("HTTP/1.1"),
                Some(ctx.table.snapshot()),
            ));
        }

        let errors = ctx.recent_errors.swap(0, Ordering::Relaxed);
        let throttles = ctx.recent_throttles.swap(0, Ordering::Relaxed);
        if errors > 0 || throttles > 0 {
            ctx.tuning_had_errors.store(true, Ordering::Relaxed);
        }

        let busy = ctx.busy_workers.load(Ordering::Relaxed);
        let queued = ctx.table.queued();
        ctx.trace.lock().unwrap().maybe_tick(
            active,
            busy,
            target,
            queued,
            errors,
            &ctx.table.segments(),
            bytes,
        );

        if let Some(t) = tuner.as_mut() {
            let remaining = ctx.total.saturating_sub(bytes);
            let out = t.tick(&TunerInput {
                throughput: speed,
                active_connections: active.max(1),
                throttle_events: throttles,
                error_events: errors,
                bytes_remaining: remaining,
            });
            *ctx.tuning_result.lock().unwrap() = if t.best_throughput() > 0.0 {
                Some((t.best_connections(), t.best_throughput()))
            } else {
                None
            };
            if out.target != target {
                target = out.target;
                ctx.target.store(target, Ordering::Release);
                ctx.final_connections.fetch_max(target, Ordering::Release);
                ctx.emit(ProgressEvent::ConnectionsChanged {
                    count: target,
                    reason: if throttles > 0 {
                        "throttle backoff".into()
                    } else if errors > 0 {
                        format!("backing off after {errors} error(s)")
                    } else {
                        "auto-tune".into()
                    },
                });
            }
            if throttles > 0 && !host.is_empty() {
                host_stats.record_throttle(&host, t.host_cap());
            }
        }

        // Checkpoint about once a second. Not in the last second: that flush
        // would still be running when the final checkpoint needs the disk.
        if last_persist.elapsed() >= Duration::from_secs(1) && eta.map_or(true, |s| s >= 1.0) {
            // A send fails only after the writer reported a fatal error.
            let _ = checkpoint_sender.send(build_state(&ctx, &req, &meta, target));
            last_persist = Instant::now();
        }

        reconcile_workers(&ctx);

        if ctx.active_workers.load(Ordering::Acquire) == 0
            && !ctx.table.all_done()
            && !ctx.control.is_cancelled()
            && ctx.fatal.lock().unwrap().is_none()
        {
            reconcile_workers(&ctx);
        }

        if (ctx.active_workers.load(Ordering::Acquire) == 0 && ctx.table.all_done())
            || ctx.control.is_cancelled()
            || ctx.fatal.lock().unwrap().is_some()
        {
            break;
        }
    }
}

/// One blocking thread persists periodic checkpoints so the supervisor never
/// waits on the disk. Snapshots queued behind a slow write coalesce to the
/// newest. Dropping the sender, including by dropping the download future,
/// closes the queue so runtime shutdown never waits for another snapshot.
fn spawn_checkpoint_writer(
    state_path: PathBuf,
    on_error: impl FnOnce(Error) + Send + 'static,
) -> (
    std::sync::mpsc::Sender<DownloadState>,
    tokio::task::JoinHandle<()>,
) {
    spawn_checkpoint_writer_inner(
        state_path,
        on_error,
        #[cfg(test)]
        None,
        #[cfg(test)]
        None,
    )
}

fn spawn_checkpoint_writer_inner(
    state_path: PathBuf,
    on_error: impl FnOnce(Error) + Send + 'static,
    #[cfg(test)] write_count: Option<Arc<std::sync::atomic::AtomicUsize>>,
    #[cfg(test)] skipped: Option<Arc<tokio::sync::Notify>>,
) -> (
    std::sync::mpsc::Sender<DownloadState>,
    tokio::task::JoinHandle<()>,
) {
    let (tx, rx) = std::sync::mpsc::channel::<DownloadState>();
    let handle = tokio::task::spawn_blocking(move || {
        let mut last_persisted: Option<DownloadState> = None;
        while let Ok(mut st) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                st = newer;
            }
            if last_persisted.as_ref() == Some(&st) && std::fs::metadata(&state_path).is_ok() {
                #[cfg(test)]
                if let Some(signal) = &skipped {
                    signal.notify_one();
                }
                continue;
            }
            match persist_checkpoint(&st, &state_path) {
                Ok(_) => {
                    #[cfg(test)]
                    if let Some(ref counter) = write_count {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                    last_persisted = Some(st);
                }
                Err(err) => {
                    on_error(Error::Checkpoint(Box::new(err)));
                    break;
                }
            }
        }
    });
    (tx, handle)
}

fn build_state(ctx: &Ctx, req: &DownloadRequest, meta: &Meta, connections: usize) -> DownloadState {
    DownloadState {
        version: crate::state::STATE_VERSION,
        urls: req.urls.clone(),
        output: ctx.path.clone(),
        total_size: Some(ctx.total),
        // Digest-based transfers may use mirrors with unrelated validators.
        // Never let a later hashless retry treat their unverified checkpoint
        // bytes as if every response had passed the reference ETag check.
        etag: if ctx.trusted_sha256 {
            None
        } else {
            meta.etag.clone()
        },
        resource_scope: resource_scope(&meta.final_url),
        last_modified: meta.last_modified.clone(),
        supports_ranges: true,
        connections,
        segments: ctx.table.committed_snapshot(),
    }
}

fn persist_state(
    ctx: &Ctx,
    req: &DownloadRequest,
    meta: &Meta,
    state_path: &std::path::Path,
    connections: usize,
) -> Result<Duration> {
    let st = build_state(ctx, req, meta, connections);
    persist_checkpoint(&st, state_path).map_err(|err| Error::Checkpoint(Box::new(err)))
}

fn persist_checkpoint(st: &DownloadState, state_path: &std::path::Path) -> Result<Duration> {
    // The snapshot was captured before this persistence barrier. Concurrent
    // later writes may be synced too, but can never advance this saved cursor.
    // Even a zero-byte checkpoint needs durable file length metadata.
    let file = std::fs::OpenOptions::new().write(true).open(&st.output)?;
    let sync_started = Instant::now();
    file.sync_all()?;
    let sync_elapsed = sync_started.elapsed();
    drop(file);
    st.save(state_path)?;
    Ok(sync_elapsed)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Preallocate (or keep) the output file at the given size.
pub fn preallocate(path: &std::path::Path, size: u64) -> Result<()> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(path)?;
    if file.metadata()?.len() != size {
        file.set_len(size)?;
    }
    Ok(())
}

/// Exponential backoff with full jitter.
fn backoff_delay(attempt: usize) -> Duration {
    use rand::Rng;
    let base = 200u64; // ms
    let cap = 30_000u64;
    let exp = base.saturating_mul(1u64 << attempt.min(7)).min(cap);
    let jitter = rand::thread_rng().gen_range(0..=exp.max(1));
    Duration::from_millis(exp / 2 + jitter / 2)
}

fn verify_checksums(path: &std::path::Path, sha256: Option<&str>, md5: Option<&str>) -> Result<()> {
    if let Some(expected) = sha256 {
        checksum::verify_file(path, Algo::Sha256, expected)?;
    }
    if let Some(expected) = md5 {
        checksum::verify_file(path, Algo::Md5, expected)?;
    }
    Ok(())
}

fn checksum_quarantine_path(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_os_string();
    name.push(".checksum-mismatch");
    PathBuf::from(name)
}

fn handle_verification_error(
    err: Error,
    output: &Path,
    state_path: &Path,
    events: Option<&EventSender>,
) -> Error {
    if matches!(err, Error::Checksum { .. }) {
        if quarantine_payload(output).is_ok() {
            // Keep the resume state if the bad payload could not be moved.
            let _ = DownloadState::remove(state_path);
            let _ = DownloadState::remove(&DownloadState::legacy_state_path(output));
        }
        if let Some(tx) = events {
            let _ = tx.send(ProgressEvent::Failed {
                error: err.to_string(),
            });
        }
    }
    err
}

fn quarantine_payload(output: &Path) -> std::io::Result<()> {
    let base = checksum_quarantine_path(output);
    for suffix in 0..=u64::MAX {
        let mut candidate = base.as_os_str().to_os_string();
        if suffix != 0 {
            candidate.push(format!(".{suffix}"));
        }
        let candidate = Path::new(&candidate);
        if std::fs::symlink_metadata(candidate).is_ok() {
            continue;
        }
        match move_without_overwriting(output, candidate) {
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            result => return result,
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(windows)]
fn move_without_overwriting(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::MoveFileW;

    let from: Vec<_> = from.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<_> = to.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: Both strings are NUL-terminated and live throughout the call.
    unsafe { MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr())) }
        .map_err(|err| std::io::Error::from_raw_os_error(err.code().0 & 0xffff))
}

#[cfg(not(windows))]
fn move_without_overwriting(from: &Path, to: &Path) -> std::io::Result<()> {
    // Link creation claims the sibling atomically without replacing any entry.
    std::fs::hard_link(from, to)?;
    if let Err(err) = std::fs::remove_file(from) {
        let _ = std::fs::remove_file(to);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_is_bounded() {
        for attempt in 1..=10 {
            let d = backoff_delay(attempt);
            assert!(d <= Duration::from_secs(30));
        }
    }

    #[test]
    fn disposition_parsing() {
        assert_eq!(
            filename_from_disposition("attachment; filename=\"my file.zip\""),
            Some("my file.zip".to_string())
        );
        assert_eq!(
            filename_from_disposition("attachment; filename*=UTF-8''my%20file.zip"),
            Some("my file.zip".to_string())
        );
        // Path traversal is stripped.
        assert_eq!(
            filename_from_disposition("attachment; filename=\"../../etc/passwd\""),
            Some("passwd".to_string())
        );
    }

    #[test]
    fn preallocate_sets_size() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.bin");
        preallocate(&p, 4096).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 4096);
        // Idempotent.
        preallocate(&p, 4096).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 4096);
    }

    #[test]
    fn payload_persistence_failure_cannot_advance_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("missing-payload.bin");
        let path = DownloadState::state_path(&output);
        let mut st: DownloadState = serde_json::from_value(serde_json::json!({
            "version": 1, "urls": [], "output": output,
            "total_size": 100, "etag": null, "last_modified": null,
            "supports_ranges": true, "connections": 1,
            "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": 20}]
        }))
        .unwrap();
        st.save(&path).unwrap();
        let previous = std::fs::read(&path).unwrap();
        st.segments[0].downloaded = 80;
        assert!(
            matches!(persist_checkpoint(&st, &path), Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
        );
        assert_eq!(std::fs::read(&path).unwrap(), previous);
        assert!(!dir.path().join("missing-payload.bin.jxstate.tmp").exists());
    }

    #[test]
    fn checkpoint_worker_dropped_without_join_does_not_block_runtime_shutdown() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            // A cancelled download future drops both halves without joining.
            runtime.block_on(async {
                drop(spawn_checkpoint_writer(
                    dir.path().join("payload.bin.jxstate"),
                    |_| {},
                ));
            });
            drop(runtime);
            done_tx.send(()).unwrap();
        });
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("runtime shutdown blocked on an unclosed checkpoint worker");
    }

    #[tokio::test]
    async fn checkpoint_worker_persists_ordered_latest_snapshot_on_join() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        preallocate(&output, 100).unwrap();
        let path = DownloadState::state_path(&output);
        let fatal = Arc::new(std::sync::Mutex::new(None));

        let (sender, worker) = spawn_checkpoint_writer(path.clone(), {
            let fatal = fatal.clone();
            move |err| {
                *fatal.lock().unwrap() = Some(err);
            }
        });
        for downloaded in [10u64, 40, 90] {
            let st: DownloadState = serde_json::from_value(serde_json::json!({
                "version": 1, "urls": [], "output": output,
                "total_size": 100, "etag": null, "last_modified": null,
                "supports_ranges": true, "connections": 1,
                "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": downloaded}]
            }))
            .unwrap();
            sender.send(st).unwrap();
        }
        drop(sender);
        worker.await.unwrap();

        assert!(fatal.lock().unwrap().is_none());
        let loaded = DownloadState::load(&path).unwrap().unwrap();
        assert_eq!(loaded.segments[0].downloaded, 90);
    }

    #[tokio::test]
    async fn checkpoint_worker_propagates_sync_failure_to_ctx_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("missing.bin");
        let path = DownloadState::state_path(&output);
        let fatal = Arc::new(std::sync::Mutex::new(None));

        let (sender, worker) = spawn_checkpoint_writer(path.clone(), {
            let fatal = fatal.clone();
            move |err| {
                *fatal.lock().unwrap() = Some(err);
            }
        });
        let st: DownloadState = serde_json::from_value(serde_json::json!({
            "version": 1, "urls": [], "output": output,
            "total_size": 100, "etag": null, "last_modified": null,
            "supports_ranges": true, "connections": 1,
            "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": 25}]
        }))
        .unwrap();
        sender.send(st).unwrap();
        drop(sender);
        worker.await.unwrap();

        let guard = fatal.lock().unwrap();
        assert!(matches!(&*guard, Some(Error::Checkpoint(_))));
    }

    #[tokio::test]
    async fn checkpoint_worker_skips_unchanged_snapshots_and_writes_on_change() {
        let skipped = Arc::new(tokio::sync::Notify::new());
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        preallocate(&output, 100).unwrap();
        let path = DownloadState::state_path(&output);
        let fatal = Arc::new(std::sync::Mutex::new(None));
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let (sender, worker) = spawn_checkpoint_writer_inner(
            path.clone(),
            {
                let fatal = fatal.clone();
                move |err| {
                    *fatal.lock().unwrap() = Some(err);
                }
            },
            Some(writes.clone()),
            Some(skipped.clone()),
        );

        let make_state = |downloaded: u64| -> DownloadState {
            serde_json::from_value(serde_json::json!({
                "version": 1, "urls": [], "output": output,
                "total_size": 100, "etag": null, "last_modified": null,
                "supports_ranges": true, "connections": 1,
                "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": downloaded}]
            }))
            .unwrap()
        };

        sender.send(make_state(25)).unwrap();
        let timeout = Duration::from_secs(10);
        tokio::time::timeout(timeout, async {
            while writes.load(Ordering::Relaxed) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("first checkpoint was not written");
        assert_eq!(writes.load(Ordering::Relaxed), 1);

        sender.send(make_state(25)).unwrap();
        sender.send(make_state(25)).unwrap();
        tokio::time::timeout(timeout, skipped.notified())
            .await
            .expect("unchanged checkpoint was not skipped");
        assert_eq!(writes.load(Ordering::Relaxed), 1);

        sender.send(make_state(50)).unwrap();
        drop(sender);
        worker.await.unwrap();

        assert!(fatal.lock().unwrap().is_none());
        assert_eq!(writes.load(Ordering::Relaxed), 2);
        let loaded = DownloadState::load(&path).unwrap().unwrap();
        assert_eq!(loaded.segments[0].downloaded, 50);
    }

    #[tokio::test]
    async fn checkpoint_worker_rewrites_if_sidecar_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("payload.bin");
        preallocate(&output, 100).unwrap();
        let path = DownloadState::state_path(&output);
        let fatal = Arc::new(std::sync::Mutex::new(None));
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let (sender, worker) = spawn_checkpoint_writer_inner(
            path.clone(),
            {
                let fatal = fatal.clone();
                move |err| {
                    *fatal.lock().unwrap() = Some(err);
                }
            },
            Some(writes.clone()),
            None,
        );

        let st: DownloadState = serde_json::from_value(serde_json::json!({
            "version": 1, "urls": [], "output": output,
            "total_size": 100, "etag": null, "last_modified": null,
            "supports_ranges": true, "connections": 1,
            "segments": [{"index": 0, "start": 0, "end": 99, "downloaded": 25}]
        }))
        .unwrap();

        sender.send(st.clone()).unwrap();
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if writes.load(Ordering::Relaxed) == 1 {
                break;
            }
        }
        assert_eq!(writes.load(Ordering::Relaxed), 1);
        assert!(path.exists());

        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists());

        sender.send(st).unwrap();
        drop(sender);
        worker.await.unwrap();

        assert!(fatal.lock().unwrap().is_none());
        assert_eq!(writes.load(Ordering::Relaxed), 2);
        assert!(path.exists());
    }
}
