use super::*;
use std::net::{Ipv4Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

use crate::torrent::metadata::tests::torrent_fixture;

fn local_options() -> SessionOptions {
    SessionOptions {
        dht: None,
        disable_local_service_discovery: true,
        ipv4_only: true,
        ..Default::default()
    }
}

#[test]
fn validates_file_selection() {
    assert!(validate_only_files(&[], 0).is_ok());
    assert!(validate_only_files(&[2, 0], 3).is_ok());
    assert_eq!(
        validate_only_files(&[2, 3], 3).unwrap_err().to_string(),
        "torrent file index 3 is out of range (3 files)"
    );
}

#[test]
fn clears_only_librqbit_bitfields() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let bitfield = path.join("0123456789abcdef0123456789abcdef01234567.bitv");
    std::fs::write(&bitfield, [0xff]).unwrap();
    std::fs::write(path.join("session.json"), b"{}").unwrap();
    std::fs::write(path.join("custom.bitv"), b"keep").unwrap();
    clear_resume_bitfields(path).unwrap();
    assert!(!bitfield.exists());
    assert!(path.join("session.json").is_file());
    assert!(path.join("custom.bitv").is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_torrent_uses_neither_job_nor_session_trackers() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("piece.bin"), [0]).unwrap();
    let mut options = local_options();
    options.dht = Some(DhtSessionConfig {
        bootstrap_addrs: Some(vec!["127.0.0.1:1".into()]),
        persistence: None,
        ..Default::default()
    });
    options.disable_local_service_discovery = false;
    options
        .trackers
        .insert("http://127.0.0.1:1/announce".parse().unwrap());
    options.listen = Some(ListenerOptions {
        listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
        ipv4_only: true,
        ..Default::default()
    });
    let session = TorrentSession::open_with_options(
        directory.path().to_owned(),
        TorrentTuning {
            fastresume: false,
            allow_seeding: true,
            ..Default::default()
        },
        options,
    )
    .await
    .unwrap();
    let job = TorrentJobOptions {
        extra_trackers: vec!["http://127.0.0.1:2/announce".into()],
        ..Default::default()
    };
    let handle = session
        .add(TorrentSource::FileBytes(torrent_fixture(Some(true))), job)
        .await
        .unwrap();
    assert_eq!(handle.is_private(), Some(true));
    assert!(session.session().get_dht().is_some());
    assert!(handle.0.shared().trackers.is_empty());
    assert!(session
        .session()
        .make_peer_rx_managed_torrent(handle.inner(), true)
        .is_none());

    timeout(Duration::from_secs(5), async {
        session.wait_completed(&handle).await.unwrap();
        let mut peer = tokio::net::TcpStream::connect(session.session().listen_addr().unwrap())
            .await
            .unwrap();
        let mut handshake = b"\x13BitTorrent protocol\0\0\0\0\0\x10\0\0".to_vec();
        handshake.extend(hex::decode(handle.0.info_hash().as_string()).unwrap());
        handshake.extend_from_slice(b"-JX0001-abcdefghijkl");
        peer.write_all(&handshake).await.unwrap();
        peer.read_exact(&mut [0u8; 68]).await.unwrap();
        let mut extension = vec![0; peer.read_u32().await.unwrap() as usize];
        peer.read_exact(&mut extension).await.unwrap();
        assert_eq!(&extension[..2], &[20, 0]);
        assert!(!extension
            .windows(b"ut_pex".len())
            .any(|key| key == b"ut_pex"));
        assert!(!extension
            .windows(b"ut_metadata".len())
            .any(|key| key == b"ut_metadata"));
    })
    .await
    .unwrap();
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restore_uses_saved_trackers_and_applies_managed_magnet_selection() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(root.join("piece.bin"), [0]).unwrap();
    let tuning = TorrentTuning::default();
    let session =
        TorrentSession::open_with_options(root.to_owned(), tuning.clone(), local_options())
            .await
            .unwrap();
    let embedded = "http://127.0.0.1:1/announce";
    let mut torrents = Vec::new();
    for private in [false, true] {
        let fixture = torrent_fixture(Some(private));
        let mut torrent = format!("d8:announce{}:{embedded}", embedded.len()).into_bytes();
        torrent.extend_from_slice(&fixture[1..]);
        let handle = session
            .add(
                TorrentSource::FileBytes(torrent.into()),
                TorrentJobOptions::default(),
            )
            .await
            .unwrap();
        handle.inner().wait_until_initialized().await.unwrap();
        session.pause(&handle).await.unwrap();
        torrents.push((handle.inner().id(), handle.inner().info_hash()));
    }
    session.stop().await;
    drop(session);

    let path = session_data_dir(root, &tuning).join("session.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let saved_trackers = ["http://127.0.0.1:2/announce", "http://127.0.0.1:3/announce"];
    for (id, _) in &torrents {
        saved["torrents"][id.to_string().as_str()]["trackers"] = serde_json::json!(saved_trackers);
    }
    std::fs::write(path, serde_json::to_vec(&saved).unwrap()).unwrap();

    let mut options = local_options();
    options
        .trackers
        .insert("http://127.0.0.1:4/announce".parse().unwrap());
    let restored = TorrentSession::open_with_options(root.to_owned(), tuning, options)
        .await
        .unwrap();
    let expected = saved_trackers
        .iter()
        .map(|tracker| tracker.parse().unwrap())
        .collect::<HashSet<url::Url>>();
    for (id, hash) in torrents {
        let magnet = format!("magnet:?xt=urn:btih:{}", hash.as_string());
        let handle = restored
            .add(
                TorrentSource::Url(&magnet),
                TorrentJobOptions {
                    only_files: Some(Vec::new()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(handle.inner().id(), id);
        assert_eq!(handle.inner().only_files(), Some(Vec::new()));
        assert_eq!(handle.inner().shared().trackers, expected);
        assert!(handle.inner().is_paused());
    }
    restored.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn time_limit_pauses_a_complete_torrent_with_ratio_disabled() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("piece.bin"), [0]).unwrap();
    let tuning = TorrentTuning {
        allow_seeding: true,
        ratio_limit: 0.0,
        seed_time_limit_secs: 1,
        ..Default::default()
    };
    let session =
        TorrentSession::open_with_options(directory.path().to_owned(), tuning, local_options())
            .await
            .unwrap();
    let handle = session
        .add(
            TorrentSource::FileBytes(torrent_fixture(None)),
            TorrentJobOptions::default(),
        )
        .await
        .unwrap();
    let (_cancel, receiver) = watch::channel(false);
    timeout(
        Duration::from_secs(5),
        crate::torrent::run_until_done_with_stall(&session, handle.clone(), receiver, |_| {}),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(handle.0.is_paused());
    assert!(TorrentSession::stats(&handle).finished);
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_swarm_repairs_corruption_and_missing_data_on_restart() {
    timeout(Duration::from_secs(35), verify_local_recovery())
        .await
        .unwrap();
}

async fn verify_local_recovery() {
    let seed_dir = tempfile::tempdir().unwrap();
    let download_dir = tempfile::tempdir().unwrap();
    let seed_root = seed_dir.path();
    let download_root = download_dir.path();
    let mut seed_options = local_options();
    seed_options.disable_trackers = true;
    seed_options.listen = Some(ListenerOptions {
        listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
        ipv4_only: true,
        ..Default::default()
    });
    let seed = Session::new_with_opts(seed_root.to_owned(), seed_options)
        .await
        .unwrap();
    let seed_addr = seed.listen_addr().unwrap();

    // A compact loopback tracker advertises only our seeder, including after restore.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let tracker_url = format!("http://{}/announce", listener.local_addr().unwrap());
    let router = axum::Router::new().route(
        "/announce",
        axum::routing::get(move || async move {
            let SocketAddr::V4(addr) = seed_addr else {
                unreachable!()
            };
            let mut response = b"d8:intervali60e5:peers6:".to_vec();
            response.extend(addr.ip().octets());
            response.extend(addr.port().to_be_bytes());
            response.push(b'e');
            response
        }),
    );
    let tracker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    const PIECE_LEN: usize = 16 * 1024;
    let first = vec![0x35u8; 96 * PIECE_LEN];
    let second = vec![0xdau8; 2 * PIECE_LEN];
    std::fs::write(seed_root.join("first.bin"), &first).unwrap();
    std::fs::write(seed_root.join("second.bin"), &second).unwrap();
    let mut torrent = format!(
        "d8:announce{}:{tracker_url}4:infod5:filesld6:lengthi{}e4:pathl9:first.bineed6:lengthi{}e4:pathl10:second.bineee4:name7:payload12:piece lengthi{PIECE_LEN}e6:pieces1960:",
        tracker_url.len(), first.len(), second.len(),
    ).into_bytes();
    torrent.extend(
        hex::decode("35f3502783c503c8655b1226664ec1f6a7803bc7")
            .unwrap()
            .repeat(96),
    );
    torrent.extend(
        hex::decode("afcc747f7745d3f111832c5440b4ccfd3d63f9e3")
            .unwrap()
            .repeat(2),
    );
    torrent.extend_from_slice(b"ee");
    let torrent = Bytes::from(torrent);
    let seed_handle = seed
        .add_torrent(
            librqbit::AddTorrent::from_bytes(torrent),
            Some(AddTorrentOptions {
                output_folder: Some(seed_root.to_string_lossy().into_owned()),
                overwrite: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap()
        .into_handle()
        .unwrap();
    seed_handle.wait_until_completed().await.unwrap();
    let first_index = 0;

    let tuning = TorrentTuning::default();
    let session = TorrentSession::open_with_options(
        download_root.to_owned(),
        tuning.clone(),
        local_options(),
    )
    .await
    .unwrap();
    let mut magnet = url::Url::parse(&format!(
        "magnet:?xt=urn:btih:{}",
        seed_handle.info_hash().as_string()
    ))
    .unwrap();
    magnet.query_pairs_mut().append_pair("tr", &tracker_url);
    let handle = session
        .add_with_file_priorities(
            TorrentSource::Url(magnet.as_str()),
            TorrentJobOptions {
                output_folder: Some(download_root.to_owned()),
                only_files: Some(vec![first_index]),
                ..Default::default()
            },
            vec![first_index],
        )
        .await
        .unwrap();
    let hash = handle.0.info_hash();
    let path = handle
        .0
        .with_metadata(|metadata| {
            download_root.join(&metadata.file_infos[first_index].relative_filename)
        })
        .unwrap();
    let bitfield =
        session_data_dir(download_root, &tuning).join(format!("{}.bitv", hash.as_string()));
    assert!(session.update_only_files(&handle, &[2]).await.is_err());
    let (_cancel, receiver) = watch::channel(false);
    session
        .run_until_done(handle.clone(), receiver, |_| {})
        .await
        .unwrap();
    assert!(handle.0.is_paused());
    assert_eq!(
        TorrentSession::stats(&handle).downloaded,
        first.len() as u64
    );
    assert_eq!(handle.0.stats().file_progress[1], 0);
    assert_eq!(std::fs::read(&path).unwrap(), first);
    assert!(bitfield.is_file());
    let bitfield_len = std::fs::metadata(&bitfield).unwrap().len() as usize;
    drop(handle);
    session.stop().await;
    drop(session);

    for damage in ["corrupt", "truncate", "delete"] {
        match damage {
            "corrupt" => {
                let mut corrupted = first.clone();
                corrupted[47 * PIECE_LEN] ^= 0xff;
                std::fs::write(&path, corrupted).unwrap();
            }
            "truncate" => std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len((first.len() - PIECE_LEN) as u64)
                .unwrap(),
            "delete" => std::fs::remove_file(&path).unwrap(),
            _ => unreachable!(),
        }
        // A valid-length stale cache claiming no pieces makes a skipped full
        // check observable even if sampling happened to find the corrupt piece.
        if damage == "corrupt" {
            std::fs::write(&bitfield, vec![0; bitfield_len]).unwrap();
        }
        let resumed = TorrentSession::open_with_options(
            download_root.to_owned(),
            tuning.clone(),
            local_options(),
        )
        .await
        .unwrap();
        let handle = TorrentHandle(Arc::new(
            resumed.session().get(TorrentIdOrHash::Hash(hash)).unwrap(),
        ));
        handle.0.wait_until_initialized().await.unwrap();
        let snapshot = TorrentSession::stats(&handle);
        assert!(!snapshot.finished, "{damage} must invalidate completion");
        assert!(handle.0.is_paused());
        assert_eq!(handle.0.only_files(), Some(vec![first_index]));
        assert_eq!(
            snapshot.downloaded,
            if damage == "delete" {
                0
            } else {
                (first.len() - PIECE_LEN) as u64
            }
        );
        resumed.unpause(&handle).await.unwrap();
        let (_cancel, receiver) = watch::channel(false);
        resumed
            .run_until_done(handle.clone(), receiver, |_| {})
            .await
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), first);
        drop(handle);
        resumed.stop().await;
        drop(resumed);
    }

    tracker.abort();
    seed.stop().await;
}

#[test]
fn dht_store_is_under_session_data_dir() {
    let dir = PathBuf::from("session-folder");
    assert_eq!(dht_routing_store(&dir), dir.join("dht-routing.json"));
}

#[test]
fn dht_session_config_uses_per_folder_persistence() {
    let dir = PathBuf::from("out/.jyroxa-torrent-session");
    let cfg = dht_session_config(&dir);
    let persist = cfg.persistence.expect("dht persistence");
    assert_eq!(
        persist.config_filename.as_ref(),
        Some(&dht_routing_store(&dir))
    );
}

#[test]
fn dht_session_config_sets_public_bootstrap_nodes() {
    let dir = PathBuf::from("out/.jyroxa-torrent-session");
    let cfg = dht_session_config(&dir);
    let addrs = cfg.bootstrap_addrs.expect("bootstrap addrs");
    assert!(addrs.len() >= 5);
    assert!(addrs.iter().any(|a| a.contains("transmissionbt")));
    assert!(addrs.iter().any(|a| a.contains("bittorrent.com")));
}
