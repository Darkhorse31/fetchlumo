//! Resolve torrent metadata (name, size, file list) without downloading payload.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse};

use crate::error::{Error, Result};
use crate::torrent::config::TorrentTuning;
use crate::torrent::engine::{TorrentSession, TorrentSource};
use crate::torrent::magnet::{is_magnet_uri, magnet_display_name};
use crate::torrent::probe_types::{TorrentFileProbe, TorrentProbeInfo};
use crate::torrent::sidecar_proto::{DHT_COLD_METADATA_TIMEOUT_SECS, METADATA_TIMEOUT_SECS};

pub const MAX_TORRENT_FILE_BYTES: usize = 16 * 1024 * 1024;

fn check_torrent_size(len: u64) -> Result<()> {
    if len > MAX_TORRENT_FILE_BYTES as u64 {
        return Err(Error::other(".torrent metadata exceeds the 16 MiB limit"));
    }
    Ok(())
}

/// Read a local .torrent file, checking both its reported size and bytes read.
pub fn read_torrent_file(path: impl AsRef<Path>) -> Result<Bytes> {
    let path = path.as_ref();
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Err(Error::other("expected a regular .torrent file"));
    }
    check_torrent_size(metadata.len())?;

    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::other("expected a regular .torrent file"));
    }
    check_torrent_size(metadata.len())?;
    let mut bytes = Vec::new();
    file.take(MAX_TORRENT_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    check_torrent_size(bytes.len() as u64)?;
    Ok(bytes.into())
}

/// Read the BEP-27 private flag from a v1-compatible .torrent file.
pub fn torrent_is_private(bytes: &[u8]) -> Result<bool> {
    check_torrent_size(bytes.len() as u64)?;
    let torrent: librqbit::TorrentMetaV1Borrowed = librqbit::torrent_from_bytes(bytes)
        .map_err(|error| Error::other(format!("invalid .torrent metadata: {error}")))?;
    Ok(torrent.info.data.private)
}

/// Cap HTTP bodies too, including chunked responses and decoded content.
pub(crate) async fn bounded_source(source: TorrentSource<'_>) -> Result<AddTorrent<'_>> {
    let bytes = match source {
        TorrentSource::FileBytes(bytes) => bytes,
        TorrentSource::Url(url) => {
            let url = url.trim();
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Ok(AddTorrent::from_url(url));
            }
            let mut response = reqwest::get(url).await?.error_for_status()?;
            if let Some(len) = response.content_length() {
                check_torrent_size(len)?;
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                check_torrent_size(bytes.len().saturating_add(chunk.len()) as u64)?;
                bytes.extend_from_slice(&chunk);
            }
            bytes.into()
        }
    };
    check_torrent_size(bytes.len() as u64)?;
    Ok(AddTorrent::from_bytes(bytes))
}

fn normalize_probe_path(path: &str) -> String {
    let components: Vec<_> = path
        .split(['/', '\\'])
        .filter_map(|component| {
            let bytes = component.as_bytes();
            let component =
                if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                    &component[2..]
                } else {
                    component
                };
            match component.trim() {
                "" | "." | ".." => None,
                _ => Some(crate::naming::sanitize_filename(component)),
            }
        })
        .collect();
    if components.is_empty() {
        return "download".into();
    }
    components.join("/")
}

/// Options for [`probe_torrent_source_with`].
#[derive(Clone, Debug, Default)]
pub struct TorrentProbeOptions {
    /// Disable tracker traffic; resolve metadata via DHT (and LSD/PEX) only.
    pub dht_only: bool,
    /// Metadata wait budget. `None` picks tracker-assisted vs DHT-cold defaults.
    pub timeout: Option<Duration>,
    /// Override the persisted DHT session folder (isolated sidecar routing table).
    pub session_data_dir: Option<PathBuf>,
}

/// Stable, process-isolated DHT routing directory (not under the ephemeral probe folder).
/// One meta probe / sidecar at a time should use this so cold bootstrap can warm and persist.
pub fn isolated_dht_session_dir() -> PathBuf {
    let root = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    root.join("Jyroxa").join("dht-session")
}

/// Fetch torrent metadata from a magnet, `.torrent` URL/path, or raw HTTP(S) torrent URL.
pub async fn probe_torrent_source(input: &str) -> Result<TorrentProbeInfo> {
    probe_torrent_source_with(input, TorrentProbeOptions::default()).await
}

/// Fetch torrent metadata with explicit DHT / timeout / session isolation options.
pub async fn probe_torrent_source_with(
    input: &str,
    options: TorrentProbeOptions,
) -> Result<TorrentProbeInfo> {
    let input = input.trim();
    if input.is_empty() {
        return Err(Error::other("empty torrent source"));
    }

    let probe_dir = std::env::temp_dir().join(format!(
        "jyroxa-torrent-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&probe_dir);
    std::fs::create_dir_all(&probe_dir).map_err(|e| Error::other(e.to_string()))?;

    let session_data_dir = options
        .session_data_dir
        .unwrap_or_else(isolated_dht_session_dir);
    let _ = std::fs::create_dir_all(&session_data_dir);

    // Meta probes must not wait on UPnP / dual-stack uTP bring-up.
    let tuning = TorrentTuning {
        session_data_dir: Some(session_data_dir.clone()),
        fastresume: false,
        enable_upnp: false,
        tcp_listen_only: true,
        merge_builtin_trackers: !options.dht_only,
        disable_trackers: options.dht_only,
        ..TorrentTuning::default()
    };

    let dht_store = session_data_dir.join("dht-routing.json");
    let cold_dht = !dht_store.is_file()
        || std::fs::metadata(&dht_store)
            .map(|m| m.len() < 64)
            .unwrap_or(true);

    let timeout = options.timeout.unwrap_or_else(|| {
        if options.dht_only || cold_dht {
            Duration::from_secs(DHT_COLD_METADATA_TIMEOUT_SECS)
        } else {
            Duration::from_secs(METADATA_TIMEOUT_SECS)
        }
    });

    let mut session = None;
    let result = tokio::time::timeout(timeout, async {
        let session = session.insert(
            TorrentSession::open(probe_dir.clone(), tuning)
                .await
                .map_err(|e| Error::other(e.to_string()))?,
        );

        // DHT discovery retries while bootstrap fills the routing table. Start
        // immediately so trackers and local torrent metadata need not wait.

        let source = if is_magnet_uri(input)
            || input.starts_with("http://")
            || input.starts_with("https://")
        {
            TorrentSource::Url(input)
        } else if std::path::Path::new(input).is_file() {
            TorrentSource::FileBytes(read_torrent_file(input)?)
        } else {
            return Err(Error::other(format!("torrent source not found: {input}")));
        };

        let response = session
            .session()
            .add_torrent(
                bounded_source(source).await?,
                Some(AddTorrentOptions {
                    list_only: true,
                    output_folder: Some(probe_dir.to_string_lossy().into_owned()),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|e| Error::other(e.to_string()))?;

        let AddTorrentResponse::ListOnly(metadata) = response else {
            return Err(Error::other(
                "expected torrent metadata without starting a download",
            ));
        };
        let name = metadata
            .info
            .name()
            .filter(|name| !name.is_empty())
            .map(|name| crate::naming::sanitize_filename(&name))
            .or_else(|| {
                magnet_display_name(input).map(|name| crate::naming::sanitize_filename(&name))
            })
            .unwrap_or_else(|| "torrent".into());
        let files = metadata
            .info
            .iter_file_details()
            .enumerate()
            .map(|(index, file)| TorrentFileProbe {
                index,
                path: normalize_probe_path(&file.filename.to_pathbuf().to_string_lossy()),
                length: file.len,
            })
            .collect();
        Ok(TorrentProbeInfo {
            name,
            total_bytes: metadata.info.lengths().total_length(),
            files,
            info_hash: Some(metadata.info_hash.as_string()),
            is_private: Some(metadata.info.info().private),
        })
    })
    .await;

    // Dropping a timed-out future does not stop the session's background tasks.
    // Stop listeners and discovery on every exit before removing probe files.
    if let Some(session) = session {
        session.stop().await;
    }
    let _ = std::fs::remove_dir_all(&probe_dir);

    match result {
        Ok(Ok(info)) => Ok(info),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(Error::other("torrent metadata timeout")),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::torrent) fn torrent_fixture(private: Option<bool>) -> Bytes {
        // SHA-1 of a single zero byte.
        let mut bytes =
            b"d4:infod6:lengthi1e4:name9:piece.bin12:piece lengthi16384e6:pieces20:".to_vec();
        bytes.extend(hex::decode("5ba93c9db0cff93f52b521d7420e43f6eda2784f").unwrap());
        if let Some(private) = private {
            bytes.extend_from_slice(if private {
                b"7:privatei1e"
            } else {
                b"7:privatei0e"
            });
        }
        bytes.extend_from_slice(b"ee");
        bytes.into()
    }

    #[test]
    fn reads_private_flag_from_info_dictionary() {
        assert!(torrent_is_private(&torrent_fixture(Some(true))).unwrap());
        assert!(!torrent_is_private(&torrent_fixture(Some(false))).unwrap());
        assert!(!torrent_is_private(&torrent_fixture(None)).unwrap());
        let mut top_level_only = torrent_fixture(None).to_vec();
        top_level_only.pop();
        top_level_only.extend_from_slice(b"7:privatei1ee");
        assert!(!torrent_is_private(&top_level_only).unwrap());
        assert!(torrent_is_private(b"d4:info").is_err());
    }

    #[test]
    fn rejects_oversized_torrent_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("test.torrent");
        let fixture = torrent_fixture(None);
        std::fs::write(&path, &fixture).unwrap();
        assert_eq!(read_torrent_file(&path).unwrap(), fixture);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_TORRENT_FILE_BYTES as u64 + 1)
            .unwrap();
        assert!(read_torrent_file(&path)
            .unwrap_err()
            .to_string()
            .contains("16 MiB"));
    }

    #[tokio::test]
    async fn caps_chunked_http_torrent_metadata() {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("http://{}/large.torrent", listener.local_addr().unwrap());
        let router = axum::Router::new().route(
            "/large.torrent",
            axum::routing::get(|| async {
                let chunk = Bytes::from(vec![0; 64 * 1024]);
                let chunks = (0..=MAX_TORRENT_FILE_BYTES / chunk.len())
                    .map(move |_| Ok::<_, std::convert::Infallible>(chunk.clone()));
                axum::body::Body::from_stream(futures::stream::iter(chunks))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            bounded_source(TorrentSource::Url(&url)),
        )
        .await
        .unwrap();
        server.abort();
        let Err(error) = result else {
            panic!("accepted an oversized torrent response");
        };
        assert!(error.to_string().contains("16 MiB"));
    }

    #[test]
    fn normalizes_probe_paths_across_platforms() {
        assert_eq!(
            normalize_probe_path("/../movies/./part\u{7f}1?.mkv"),
            "movies/part_1_.mkv"
        );
        assert_eq!(
            normalize_probe_path(r"\C:\folder\..\D:CON.txt"),
            "folder/_CON.txt"
        );
        assert_eq!(normalize_probe_path(r"/..\./"), "download");
        assert_eq!(
            normalize_probe_path("album/disc 1/track.flac"),
            "album/disc 1/track.flac"
        );
    }
}
