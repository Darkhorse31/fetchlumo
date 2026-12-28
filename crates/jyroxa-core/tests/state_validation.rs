//! Saved progress is untrusted input: reject it before reconstructing cursors.
use jyroxa_core::state::STATE_VERSION;
use jyroxa_core::{DownloadState, Error, SegmentState};

fn checkpoint() -> DownloadState {
    DownloadState {
        version: STATE_VERSION,
        urls: vec!["https://example.invalid/file.bin".into()],
        output: "file.bin".into(),
        total_size: Some(1000),
        etag: Some("\"fixture\"".into()),
        resource_scope: None,
        last_modified: None,
        supports_ranges: true,
        connections: 2,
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
                downloaded: 0,
            },
        ],
    }
}

#[test]
fn malformed_state_is_rejected_without_changing_the_journal() {
    type Mutation = (&'static str, fn(&mut DownloadState));
    let cases: &[Mutation] = &[
        ("future version", |s| s.version = STATE_VERSION + 1),
        ("old unsupported version", |s| s.version = 0),
        ("unknown size", |s| s.total_size = None),
        ("zero size", |s| s.total_size = Some(0)),
        ("empty ranges", |s| s.segments.clear()),
        ("missing tail", |s| s.segments.truncate(1)),
        ("leading gap", |s| s.segments[0].start = 1),
        ("interior gap", |s| s.segments[1].start = 501),
        ("trailing gap", |s| s.segments[1].end = 998),
        ("overlap", |s| s.segments[1].start = 499),
        ("reversed range", |s| s.segments[1].end = 499),
        ("out of bounds", |s| s.segments[1].end = 1000),
        ("range overflow", |s| s.segments[1].end = u64::MAX),
        ("too many bytes", |s| s.segments[0].downloaded = 501),
        ("cursor overflow", |s| s.segments[1].downloaded = u64::MAX),
        ("duplicate index", |s| s.segments[1].index = 0),
        ("invalid index", |s| s.segments[1].index = 2),
        ("index overflow", |s| s.segments[1].index = usize::MAX),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.jxstate");
    for (name, mutate) in cases {
        let mut state = checkpoint();
        mutate(&mut state);
        state.save(&path).unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert!(
            matches!(DownloadState::load(&path), Err(Error::InvalidState(_))),
            "accepted invalid state: {name}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), saved, "modified {name}");
    }
}

#[test]
fn split_creation_order_and_completed_ranges_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("fixture.bin");
    for legacy in [false, true] {
        for complete in [false, true] {
            let mut state = checkpoint();
            if complete {
                for segment in &mut state.segments {
                    segment.downloaded = segment.len();
                }
            }
            state.segments.reverse();
            let path = if legacy {
                DownloadState::legacy_state_path(&out)
            } else {
                DownloadState::state_path(&out)
            };
            state.save(&path).unwrap();
            assert_eq!(DownloadState::load(&path).unwrap(), Some(state.clone()));
            assert_eq!(state.is_complete(), complete);
        }
    }
}

#[test]
fn maximum_representable_size_does_not_overflow_validated_cursors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.jxstate");
    let mut state = checkpoint();
    state.total_size = Some(u64::MAX);
    state.segments = vec![SegmentState {
        index: 0,
        start: 0,
        end: u64::MAX - 1,
        downloaded: u64::MAX,
    }];
    state.save(&path).unwrap();
    let loaded = DownloadState::load(&path).unwrap().unwrap();
    assert_eq!(loaded.bytes_downloaded(), u64::MAX);
    assert_eq!(loaded.segments[0].cursor(), u64::MAX);
    assert!(loaded.is_complete());
}

#[test]
fn corrupt_current_state_does_not_silently_fall_back_to_legacy() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("fixture.bin");
    let current = DownloadState::state_path(&out);
    let legacy = DownloadState::legacy_state_path(&out);
    checkpoint().save(&legacy).unwrap();
    let saved_legacy = std::fs::read(&legacy).unwrap();
    let mut invalid = checkpoint();
    invalid.segments.truncate(1);
    invalid.save(&current).unwrap();
    let saved_current = std::fs::read(&current).unwrap();
    let backup = dir.path().join("fixture.bin.jxstate.bak");
    for damage in [None, Some(b"corrupt backup")] {
        if let Some(bytes) = damage {
            std::fs::write(&backup, bytes).unwrap();
        }
        let error = DownloadState::load_for_output(&out).unwrap_err();
        assert!(matches!(error, Error::InvalidState(_)));
        let expected = if damage.is_some() {
            "backup checkpoint failed to load"
        } else {
            "backup checkpoint is missing"
        };
        assert!(error.to_string().contains(expected));
        assert_eq!(std::fs::read(&current).unwrap(), saved_current);
        assert_eq!(std::fs::read(&legacy).unwrap(), saved_legacy);
    }
}
