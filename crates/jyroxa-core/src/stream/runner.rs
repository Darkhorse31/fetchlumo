//! Parallel segment fetch for HLS and DASH, then merge to a single file.

use std::collections::HashMap;
use std::future::Future;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::stream::{FuturesUnordered, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::download::{Cmd, Control};
use crate::error::{Error, Result};
use crate::events::{progress_tick, EventSender, ProgressEvent};
use crate::stream::dash::{dash_segment_urls, parse_mpd};
use crate::stream::hls::{parse_m3u8, HlsPlaylist};
use crate::tuner::parse_retry_after;
use crate::{build_client, MAX_CONNECTIONS, USER_AGENT};

use super::cache::{self, StreamCache, MERGED, RECORD_HEADER_LEN, REMUXED};

const SEGMENT_ATTEMPTS: usize = 3;
const RETRY_BACKOFF: Duration = Duration::from_millis(150);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDownloadResult {
    pub total_size: u64,
    pub output: PathBuf,
}

pub fn is_stream_manifest_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains(".m3u8") || lower.contains(".mpd")
}

fn apply_headers(
    mut builder: reqwest::RequestBuilder,
    headers: &[(&str, &str)],
) -> reqwest::RequestBuilder {
    for &(name, value) in headers {
        builder = builder.header(name, value);
    }
    builder
}

async fn fetch_text(
    client: &reqwest::Client,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<String> {
    let req = apply_headers(client.get(url).header("User-Agent", USER_AGENT), headers);
    let res = req.send().await.map_err(Error::from)?;
    if !res.status().is_success() {
        return Err(Error::other(format!(
            "http {} for {}",
            res.status(),
            crate::error::redact_url(url)
        )));
    }
    res.text().await.map_err(Error::from)
}

async fn resolve_hls_segments(
    client: &reqwest::Client,
    manifest_url: &str,
    headers: &[(&str, &str)],
    identity: &mut Sha256,
) -> Result<Vec<String>> {
    let text = fetch_text(client, manifest_url, headers).await?;
    hash_manifest(identity, manifest_url, &text);
    let playlist = parse_m3u8(&text, manifest_url).map_err(Error::other)?;
    match playlist {
        HlsPlaylist::Master { variants } => {
            let best = variants
                .iter()
                .max_by_key(|v| v.bandwidth.unwrap_or(0))
                .ok_or_else(|| Error::other("empty HLS master"))?;
            Box::pin(resolve_hls_segments(client, &best.uri, headers, identity)).await
        }
        HlsPlaylist::Media {
            segments, init_map, ..
        } => {
            let mut urls = Vec::new();
            if let Some(map) = init_map {
                urls.push(map);
            }
            urls.extend(segments.into_iter().map(|s| s.uri));
            Ok(urls)
        }
    }
}

async fn resolve_dash_segments(
    client: &reqwest::Client,
    manifest_url: &str,
    headers: &[(&str, &str)],
    identity: &mut Sha256,
) -> Result<Vec<String>> {
    let text = fetch_text(client, manifest_url, headers).await?;
    hash_manifest(identity, manifest_url, &text);
    let info = parse_mpd(&text, manifest_url).map_err(Error::other)?;
    let best = info
        .variants
        .iter()
        .max_by_key(|v| v.bandwidth.unwrap_or(0))
        .ok_or_else(|| Error::other("empty DASH MPD"))?;
    let mut urls = Vec::new();
    if let Some(init) = best.init_url.clone() {
        urls.push(init);
    }
    urls.extend(dash_segment_urls(best));
    Ok(urls)
}

fn hash_field(identity: &mut Sha256, field: &str) {
    identity.update((field.len() as u64).to_le_bytes());
    identity.update(field.as_bytes());
}

fn hash_manifest(identity: &mut Sha256, url: &str, text: &str) {
    identity.update(b"manifest");
    hash_field(identity, url);
    hash_field(identity, text);
}

async fn cancelled(control: &Control) {
    let mut receiver = control.subscribe();
    let _ = receiver.wait_for(|cmd| *cmd == Cmd::Cancelled).await;
}

struct SegmentFetcher<'a> {
    client: &'a reqwest::Client,
    headers: &'a [(&'a str, &'a str)],
    cache: &'a Arc<StreamCache>,
    generation: &'a Path,
    control: &'a Control,
    stop: Control,
}

enum AttemptError {
    Fatal(Error),
    Retry(Error, Option<Duration>),
}

impl From<Error> for AttemptError {
    fn from(error: Error) -> Self {
        Self::Fatal(error)
    }
}

impl AttemptError {
    fn network(error: reqwest::Error) -> Self {
        if error.is_timeout()
            || error.is_connect()
            || error.is_request()
            || error.is_body()
            || error.is_decode()
        {
            Self::Retry(error.into(), None)
        } else {
            Self::Fatal(error.into())
        }
    }
}

impl SegmentFetcher<'_> {
    async fn interruptible<T>(&self, future: impl Future<Output = T>) -> Result<T> {
        tokio::select! {
            biased;
            _ = cancelled(self.control) => Err(Error::Cancelled),
            _ = cancelled(&self.stop) => Err(Error::Cancelled),
            result = future => Ok(result),
        }
    }

    async fn download(&self, index: usize, url: &str) -> Result<u64> {
        for attempt in 1..SEGMENT_ATTEMPTS {
            match self.attempt(index, url).await {
                Ok(size) => return Ok(size),
                Err(AttemptError::Fatal(error)) => return Err(error),
                Err(AttemptError::Retry(_, retry_after)) => {
                    let backoff = RETRY_BACKOFF * (1 << (attempt - 1));
                    let delay = backoff.max(retry_after.unwrap_or_default());
                    self.interruptible(tokio::time::sleep(delay)).await?;
                }
            }
        }
        self.attempt(index, url).await.map_err(|error| match error {
            AttemptError::Fatal(error) | AttemptError::Retry(error, _) => error,
        })
    }

    async fn attempt(&self, index: usize, url: &str) -> std::result::Result<u64, AttemptError> {
        self.interruptible(async {
            let mut receiver = self.control.subscribe();
            let _ = receiver.wait_for(|cmd| *cmd != Cmd::Paused).await;
        })
        .await?;
        let request = apply_headers(
            self.client.get(url).header("User-Agent", USER_AGENT),
            self.headers,
        );
        let mut response = self
            .interruptible(request.send())
            .await?
            .map_err(AttemptError::network)?;
        let status = response.status();
        if !status.is_success() {
            let error = Error::Status(status.as_u16());
            if matches!(status.as_u16(), 408 | 429) || status.is_server_error() {
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| {
                        let value = value.trim();
                        parse_retry_after(value, Duration::MAX).or_else(|| {
                            // An overflowing decimal delay also exceeds our wait limit.
                            (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
                                .then_some(Duration::MAX)
                        })
                    });
                if retry_after.is_some_and(|delay| delay > MAX_RETRY_AFTER) {
                    return Err(AttemptError::Fatal(error));
                }
                return Err(AttemptError::Retry(error, retry_after));
            }
            return Err(AttemptError::Fatal(error));
        }

        let generation = self.generation.to_path_buf();
        let file = cache::disk(self.cache, move |cache| {
            cache.check_generation(&generation)?;
            cache::fresh_file(&cache::segment_path(&generation, index))
        })
        .await?;
        let mut file = tokio::fs::File::from_std(file);
        // Until the body is complete, its reserved header contains no receipt.
        file.seek(SeekFrom::Start(RECORD_HEADER_LEN as u64))
            .await
            .map_err(Error::from)?;
        let body = self.write_body(&mut response, &mut file).await;
        // Even on a stopped body, wait for any pending Tokio file writes before
        // the supervisor can release the lock or remove the cache.
        file.flush().await.map_err(Error::from)?;
        let (size, digest) = body?;
        file.seek(SeekFrom::Start(0)).await.map_err(Error::from)?;
        let mut header = [0; RECORD_HEADER_LEN];
        header[..8].copy_from_slice(&size.to_le_bytes());
        header[8..].copy_from_slice(&digest);
        file.write_all(&header).await.map_err(Error::from)?;
        file.flush().await.map_err(Error::from)?;
        file.sync_all().await.map_err(Error::from)?;
        let generation = self.generation.to_path_buf();
        cache::disk(self.cache, move |cache| {
            cache.check_generation(&generation)?;
            cache::sync_directory(&generation)
        })
        .await?;
        Ok(size)
    }

    async fn write_body(
        &self,
        response: &mut reqwest::Response,
        file: &mut tokio::fs::File,
    ) -> std::result::Result<(u64, [u8; 32]), AttemptError> {
        let mut size = 0;
        let mut hash = Sha256::new();
        let expected = response.content_length();
        while let Some(chunk) = self
            .interruptible(response.chunk())
            .await?
            .map_err(AttemptError::network)?
        {
            file.write_all(&chunk).await.map_err(Error::from)?;
            size += chunk.len() as u64;
            hash.update(&chunk);
        }
        if expected.is_some_and(|length| length != size) {
            return Err(AttemptError::Retry(
                Error::InvalidResponse("incomplete stream segment"),
                None,
            ));
        }
        Ok((size, hash.finalize().into()))
    }
}

/// Download an HLS or DASH manifest with parallel segment workers.
pub async fn stream_download(
    manifest_url: &str,
    output: &Path,
    headers: HashMap<String, String>,
    connections: usize,
    events: Option<EventSender>,
    control: Control,
) -> Result<StreamDownloadResult> {
    let connections = connections.clamp(1, MAX_CONNECTIONS);
    let requested_path = output.to_path_buf();
    let cache = tokio::task::spawn_blocking(move || StreamCache::acquire(&requested_path))
        .await
        .map_err(Error::other)??;
    let cache = Arc::new(cache);
    let result = stream_locked(
        &cache,
        manifest_url,
        &headers,
        connections,
        events.as_ref(),
        &control,
    )
    .await;
    let (total, published_as_mp4) = match result {
        Ok(published) => {
            if let Err(error) = cache::disk(&cache, StreamCache::cleanup).await {
                tracing::warn!(%error, "stream was published but cache cleanup failed");
            }
            published
        }
        Err(Error::Cancelled) => {
            cache::disk(&cache, StreamCache::cleanup).await?;
            return Err(Error::Cancelled);
        }
        Err(error) => return Err(error),
    };

    if let Some(tx) = events {
        let _ = tx.send(progress_tick(
            total,
            Some(total),
            0.0,
            connections,
            None,
            None,
            None,
            Some(0),
            Some("completed"),
            Some(false),
            None,
            None,
            None,
        ));
    }

    Ok(StreamDownloadResult {
        total_size: total,
        output: if published_as_mp4 {
            output.with_extension("mp4")
        } else {
            output.to_path_buf()
        },
    })
}

async fn stream_locked(
    cache: &Arc<StreamCache>,
    manifest_url: &str,
    headers: &HashMap<String, String>,
    connections: usize,
    events: Option<&EventSender>,
    control: &Control,
) -> Result<(u64, bool)> {
    cache::check_cancelled(control)?;
    let client = build_client()?;
    let mut identity = Sha256::new();
    let mut ordered_headers: Vec<_> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    ordered_headers.sort_unstable();
    hash_field(&mut identity, USER_AGENT);
    identity.update((ordered_headers.len() as u64).to_le_bytes());
    for &(name, value) in &ordered_headers {
        hash_field(&mut identity, name);
        hash_field(&mut identity, value);
    }
    let segments = tokio::select! {
        biased;
        _ = cancelled(control) => return Err(Error::Cancelled),
        segments = async {
            if manifest_url.to_ascii_lowercase().contains(".mpd") {
                resolve_dash_segments(&client, manifest_url, &ordered_headers, &mut identity).await
            } else {
                resolve_hls_segments(&client, manifest_url, &ordered_headers, &mut identity).await
            }
        } => segments?,
    };
    if segments.is_empty() {
        return Err(Error::other("no segments resolved"));
    }
    identity.update(b"segments");
    for url in &segments {
        hash_field(&mut identity, url);
    }
    let identity = hex::encode(identity.finalize());
    let segment_count = segments.len();
    let scan_control = control.clone();
    let (generation, missing, resumed) = cache::disk(cache, move |cache| {
        cache::check_cancelled(&scan_control)?;
        let generation = cache.prepare(&identity)?;
        let (missing, resumed) = cache::scan(&generation, segment_count, &scan_control)?;
        Ok((generation, missing, resumed))
    })
    .await?;

    if let Some(tx) = events {
        let _ = tx.send(ProgressEvent::Started {
            total_size: missing.is_empty().then_some(resumed),
            connections,
            resumed_from: resumed,
            supports_ranges: false,
        });
        if resumed > 0 {
            let _ = tx.send(progress_tick(
                resumed,
                missing.is_empty().then_some(resumed),
                0.0,
                connections,
                None,
                None,
                None,
                Some(0),
                Some("resuming stream"),
                Some(true),
                None,
                None,
                None,
            ));
        }
    }

    let fetcher = SegmentFetcher {
        client: &client,
        headers: &ordered_headers,
        cache,
        generation: &generation,
        control,
        stop: Control::new(),
    };
    fetcher
        .download_missing(&segments, missing, resumed, connections, events)
        .await?;

    let merge_dir = generation.clone();
    let merge_control = control.clone();
    let (total, raw_stream) = cache::disk(cache, move |cache| {
        cache.check_generation(&merge_dir)?;
        cache::merge(&merge_dir, segment_count, &merge_control)
    })
    .await?;
    let remux = if raw_stream && should_remux(&cache.output) {
        remux_to_mp4(cache, &generation, control).await?
    } else {
        Remux::None
    };
    let publish_control = control.clone();
    let published_as_mp4 = cache::disk(cache, move |cache| {
        cache::check_cancelled(&publish_control)?;
        cache.check_generation(&generation)?;
        let merged = generation.join(MERGED);
        let remuxed = generation.join(REMUXED);
        let candidate = if matches!(remux, Remux::Converted) {
            &remuxed
        } else {
            &merged
        };
        cache::check_regular_file(candidate)?;
        let mp4 = cache.output.with_extension("mp4");
        // Both candidates were synced before this commit point. Rename supports
        // replacement of an existing file, including on Windows.
        let published_as_mp4 = match remux {
            Remux::Converted => {
                std::fs::rename(remuxed, &mp4)?;
                true
            }
            Remux::Rename if std::fs::rename(&merged, &mp4).is_ok() => true,
            Remux::None | Remux::Rename => {
                std::fs::rename(merged, &cache.output)?;
                false
            }
        };
        // If this fails, retain the verified segments for a later resume.
        cache::sync_directory(cache.parent())?;
        Ok(published_as_mp4)
    })
    .await?;
    Ok((total, published_as_mp4))
}

impl SegmentFetcher<'_> {
    async fn download_missing(
        &self,
        segments: &[String],
        missing: Vec<usize>,
        resumed: u64,
        connections: usize,
        events: Option<&EventSender>,
    ) -> Result<()> {
        let mut missing = missing.into_iter();
        let mut workers = FuturesUnordered::new();
        for index in missing.by_ref().take(connections) {
            workers.push(self.download(index, &segments[index]));
        }
        let started = Instant::now();
        let mut last_progress = None;
        let mut downloaded = 0;
        let mut failure = None;
        while let Some(result) = workers.next().await {
            match result {
                Ok(size) if failure.is_none() => {
                    downloaded += size;
                    if let Some(index) = missing.next() {
                        workers.push(self.download(index, &segments[index]));
                    }
                    if let Some(tx) = events {
                        let now = Instant::now();
                        if last_progress.map_or(true, |last| now - last >= PROGRESS_INTERVAL) {
                            last_progress = Some(now);
                            let elapsed = (now - started).as_secs_f64().max(0.001);
                            let speed = downloaded as f64 / elapsed;
                            let _ = tx.send(progress_tick(
                                resumed + downloaded,
                                None,
                                speed,
                                connections,
                                None,
                                Some(speed),
                                Some(elapsed),
                                Some(workers.len()),
                                Some("downloading stream"),
                                Some(true),
                                None,
                                None,
                                None,
                            ));
                        }
                    }
                }
                Err(error) if failure.is_none() => {
                    failure = Some(error);
                    self.stop.cancel();
                }
                _ => {}
            }
        }
        // Drain active futures after stopping them so no cache writes outlive the lock.
        cache::check_cancelled(self.control)?;
        failure.map_or(Ok(()), Err)
    }
}

enum Remux {
    None,
    Rename,
    Converted,
}

fn should_remux(output: &Path) -> bool {
    match output.extension().and_then(|extension| extension.to_str()) {
        Some(extension) => extension != "mp4" && extension.eq_ignore_ascii_case("mp4"),
        None => true,
    }
}

async fn remux_to_mp4(
    cache: &Arc<StreamCache>,
    generation: &Path,
    control: &Control,
) -> Result<Remux> {
    cache::check_cancelled(control)?;
    let ffmpeg = resolve_ffmpeg();
    if !ffmpeg.exists() {
        return Ok(Remux::Rename);
    }
    let remuxed = generation.join(REMUXED);
    let stage = remuxed.clone();
    let stage_dir = generation.to_path_buf();
    cache::disk(cache, move |cache| {
        cache.check_generation(&stage_dir)?;
        cache::fresh_file(&stage).map(drop)
    })
    .await?;
    cache::check_cancelled(control)?;
    let child = tokio::process::Command::new(ffmpeg)
        .args(["-nostdin", "-y", "-i"])
        .arg(generation.join(MERGED))
        .args(["-c", "copy", "-bsf:a", "aac_adtstoasc"])
        .arg(&remuxed)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = child else {
        return Ok(Remux::None);
    };
    let status = tokio::select! {
        biased;
        _ = cancelled(control) => {
            child.kill().await?;
            return Err(Error::Cancelled);
        }
        status = child.wait() => status?,
    };
    if !status.success() {
        return Ok(Remux::None);
    }
    let stage_dir = generation.to_path_buf();
    cache::disk(cache, move |cache| {
        cache.check_generation(&stage_dir)?;
        cache::sync_record(&remuxed)
    })
    .await?;
    Ok(Remux::Converted)
}

#[cfg(not(target_os = "linux"))]
pub fn resolve_ffmpeg() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let side = exe.parent().map(|p| p.join("ffmpeg.exe"));
        if let Some(ref p) = side {
            if p.is_file() {
                return p.clone();
            }
        }
    }
    PathBuf::from("ffmpeg.exe")
}

#[cfg(target_os = "linux")]
/// Returns an empty path if no FFmpeg executable is found.
pub fn resolve_ffmpeg() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let exe = std::env::current_exe().ok();
    let path = std::env::var_os("PATH");
    exe.iter()
        .filter_map(|exe| exe.parent())
        .flat_map(|dir| [dir.to_path_buf(), dir.join("sidecars")])
        .chain(path.iter().flat_map(std::env::split_paths))
        .map(|dir| Path::new(".").join(dir).join("ffmpeg"))
        .find(|path| {
            path.metadata().is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_manifest_urls() {
        assert!(is_stream_manifest_url("https://x/y/playlist.m3u8"));
        assert!(is_stream_manifest_url("https://x/manifest.mpd"));
        assert!(!is_stream_manifest_url("https://x/y/video.mp4"));
    }
}
