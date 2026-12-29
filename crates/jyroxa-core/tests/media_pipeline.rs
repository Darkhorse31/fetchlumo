use std::fs;
use std::path::{Path, PathBuf};

use jyroxa_core::media::{
    classify_dash, classify_hls, classify_ytdlp_stderr, cleanup_temporary_files, load_job,
    recover_jobs, save_job, verify_and_publish, verify_container, Container, FailureReason,
    MediaError, MediaJob, MediaStep, Processing, Protection, ResumePlan, StepStatus,
};
use tempfile::TempDir;

const MP4_FIXTURE: &[u8] = b"\0\0\0\x18ftypisom\0\0\0\0isommp42";

fn job_in(directory: &TempDir, allow_transcode: bool) -> MediaJob {
    MediaJob::new(
        "https://alice:secret@example.test/watch?token=hidden#private",
        directory.path().join("video.mp4"),
        allow_transcode,
    )
    .unwrap()
}

fn choose(job: &mut MediaJob, processing: Processing) {
    job.start(MediaStep::Probe).unwrap();
    job.finish_probe(Protection::Clear, &["137+140".into()])
        .unwrap();
    job.start(MediaStep::SelectFormat).unwrap();
    job.select_format("137+140", processing).unwrap();
}

fn stage_download(job: &mut MediaJob) -> PathBuf {
    job.start(MediaStep::Download).unwrap();
    let workspace = job.prepare_work_dir().unwrap();
    let name = PathBuf::from("download.partial");
    let staged = workspace.join(&name);
    fs::write(&staged, MP4_FIXTURE).unwrap();
    job.finish_download(&[name]).unwrap();
    staged
}

fn mp4(path: &Path) -> Result<(), MediaError> {
    verify_container(path, Container::Mp4)
}

#[test]
fn validates_step_order_retry_and_explicit_transcoding() {
    let directory = tempfile::tempdir().unwrap();
    let mut job = job_in(&directory, false);
    assert_eq!(job.source(), "https://example.test/watch");
    assert!(job.start(MediaStep::Download).is_err());
    assert!(job
        .finish_probe(Protection::Clear, &["video".into()])
        .is_err());
    job.start(MediaStep::Probe).unwrap();
    assert!(job.start(MediaStep::Probe).is_err());
    job.fail(MediaStep::Probe, FailureReason::Probe, true)
        .unwrap();
    assert_eq!(job.resume_plan(), ResumePlan::Run(MediaStep::Probe));
    job.start(MediaStep::Probe).unwrap();
    assert!(job.finish_probe(Protection::Clear, &[]).is_err());
    job.finish_probe(Protection::Clear, &["video".into()])
        .unwrap();
    job.start(MediaStep::SelectFormat).unwrap();
    assert!(job.select_format("video", Processing::Transcode).is_err());
    assert!(job.select_format("unreported", Processing::Remux).is_err());
    assert!(job
        .select_format("https://example.test/?token=secret", Processing::Remux)
        .is_err());
    job.select_format("video", Processing::default()).unwrap();
    assert_eq!(job.processing(), Some(Processing::Remux));

    let mut opted_in = job_in(&directory, true);
    choose(&mut opted_in, Processing::Transcode);
    assert_eq!(opted_in.processing(), Some(Processing::Transcode));
}

#[test]
fn resumes_a_remux_and_keeps_temporary_output_until_durable_completion() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    let id = job.id().to_owned();
    choose(&mut job, Processing::Remux);
    let download = stage_download(&mut job);
    job.start(MediaStep::PostProcess).unwrap();
    let partial = job.post_process_path();
    fs::write(&partial, b"unfinished media").unwrap();
    save_job(&journal, &job).unwrap();
    let raw = fs::read_to_string(&journal).unwrap();
    for secret in ["alice", "secret", "hidden", "private"] {
        assert!(!raw.contains(secret));
    }

    let mut restored = load_job(&journal).unwrap();
    assert_eq!(restored.id(), id);
    assert_eq!(restored.available_formats(), &["137+140"]);
    assert_eq!(restored.selected_format(), Some("137+140"));
    assert_eq!(restored.outputs(MediaStep::Download), &[download]);
    assert_eq!(
        restored.resume_plan(),
        ResumePlan::Recover(MediaStep::PostProcess)
    );
    assert_eq!(fs::read(&partial).unwrap(), b"unfinished media");
    assert!(cleanup_temporary_files(&journal).is_err());
    assert!(!restored.destination().exists());

    fs::write(&partial, MP4_FIXTURE).unwrap();
    restored.finish_post_process().unwrap();
    restored.start(MediaStep::Verify).unwrap();
    // Simulate a crash after publication and before Verify was acknowledged.
    save_job(&journal, &restored).unwrap();
    fs::copy(&partial, restored.destination()).unwrap();
    let mut restored = load_job(&journal).unwrap();
    assert_eq!(
        restored.resume_plan(),
        ResumePlan::Recover(MediaStep::Verify)
    );
    verify_and_publish(&journal, &mut restored, mp4).unwrap();
    assert_eq!(restored.outputs(MediaStep::PostProcess), &[partial.clone()]);
    assert_eq!(
        restored.outputs(MediaStep::Verify)[0].as_path(),
        restored.destination()
    );
    assert_eq!(fs::read(restored.destination()).unwrap(), MP4_FIXTURE);
    assert!(partial.exists());

    let mut restored = load_job(&journal).unwrap();
    assert_eq!(restored.resume_plan(), ResumePlan::Run(MediaStep::Complete));
    restored.start(MediaStep::Complete).unwrap();
    restored.finish_complete().unwrap();
    assert!(cleanup_temporary_files(&journal).is_err());
    save_job(&journal, &restored).unwrap();
    cleanup_temporary_files(&journal).unwrap();
    cleanup_temporary_files(&journal).unwrap();
    assert!(!restored.work_dir().exists());
    assert_eq!(fs::read(restored.destination()).unwrap(), MP4_FIXTURE);
    let mut restored = load_job(&journal).unwrap();
    assert_eq!(restored.resume_plan(), ResumePlan::Completed);
    assert!(restored.start(MediaStep::Probe).is_err());
    assert!(restored.cancel().is_err());
}

#[test]
fn publishes_a_verified_file_without_requiring_postprocessing() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    choose(&mut job, Processing::Passthrough);
    let staged = stage_download(&mut job);
    job.start(MediaStep::Verify).unwrap();
    assert!(!job.destination().exists());
    verify_and_publish(&journal, &mut job, mp4).unwrap();
    assert_eq!(fs::read(job.destination()).unwrap(), MP4_FIXTURE);
    assert_eq!(fs::read(staged).unwrap(), MP4_FIXTURE);
    assert_eq!(
        load_job(&journal).unwrap().resume_plan(),
        ResumePlan::Run(MediaStep::Complete)
    );
}

#[test]
fn verification_failure_and_destination_collision_preserve_files() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    choose(&mut job, Processing::Passthrough);
    let staged = stage_download(&mut job);
    assert_eq!(job.status(MediaStep::PostProcess), StepStatus::Skipped);
    assert!(job.start(MediaStep::PostProcess).is_err());
    job.start(MediaStep::Verify).unwrap();
    save_job(&journal, &job).unwrap();

    fs::write(&staged, b"not a container").unwrap();
    assert!(matches!(
        verify_and_publish(&journal, &mut job, mp4),
        Err(MediaError::InvalidOutput(_))
    ));
    assert!(staged.exists());
    assert!(!job.destination().exists());

    fs::write(&staged, MP4_FIXTURE).unwrap();
    // A different file with the same length must still be rejected.
    let existing = vec![1; MP4_FIXTURE.len()];
    fs::write(job.destination(), &existing).unwrap();
    assert!(matches!(
        verify_and_publish(&journal, &mut job, mp4),
        Err(MediaError::DestinationOccupied)
    ));
    job.fail(MediaStep::Verify, FailureReason::Verification, true)
        .unwrap();
    save_job(&journal, &job).unwrap();
    assert_eq!(fs::read(job.destination()).unwrap(), existing);
    assert_eq!(fs::read(&staged).unwrap(), MP4_FIXTURE);
    assert!(cleanup_temporary_files(&journal).is_err());

    job.cancel().unwrap();
    save_job(&journal, &job).unwrap();
    let mut job = load_job(&journal).unwrap();
    assert_eq!(job.resume_plan(), ResumePlan::Cancelled);
    assert!(job.start(MediaStep::Verify).is_err());
    cleanup_temporary_files(&journal).unwrap();
    assert!(!staged.exists());
    assert_eq!(fs::read(job.destination()).unwrap(), existing);
}

#[test]
fn checks_hls_media_and_session_keys() {
    let none = "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\nsegment.ts\n";
    assert_eq!(classify_hls(none), Protection::Clear);
    assert_eq!(classify_hls("\u{feff}#EXT-X-SESSION-KEY:URI=\"abc,METHOD=NONE\",METHOD=AES-128,KEYFORMAT=\"identity\""), Protection::EncryptedAes128);
    for tag in [
        "#EXT-X-KEY:METHOD=SAMPLE-AES",
        "#EXT-X-KEY:METHOD=SAMPLE-AES-CTR",
        "#EXT-X-KEY:METHOD=AES-128,KEYFORMAT=\"com.apple.streamingkeydelivery\"",
        "#EXT-X-SESSION-KEY:METHOD=AES-128,KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"",
        "#EXT-X-KEY:METHOD=AES-128,KEYFORMAT=\"urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95\"",
        "#EXT-X-KEY:METHOD=NONE,METHOD=SAMPLE-AES",
        "#EXT-X-KEY:METHOD=NONE,BROKEN,KEYFORMAT=\"urn:uuid:123\"",
        "#EXT-X-KEY:URI=\"missing-method\"",
    ] {
        assert_eq!(classify_hls(&format!("{tag}\n{none}")), Protection::Drm, "{tag}");
    }
}

#[test]
fn dash_rejects_doctype_and_ignores_content_in_comments_cdata_and_entities() {
    for mpd in ["<!DOCTYPE MPD><MPD/>", "<MPD><Period/><!DOCTYPE MPD></MPD>"] {
        assert_eq!(classify_dash(mpd), Protection::Drm, "{mpd}");
    }
    for mpd in [
        "<MPD><!-- <!DOCTYPE MPD><ContentProtection/> --></MPD>",
        "<MPD><![CDATA[<!DOCTYPE MPD><ContentProtection/>]]></MPD>",
        "<MPD>&lt;ContentProtection/&gt; &lt;!DOCTYPE MPD&gt;</MPD>",
        "<MPD><contentprotection/><CONTENTPROTECTION/></MPD>",
    ] {
        assert_eq!(classify_dash(mpd), Protection::Clear, "{mpd}");
    }
}

#[test]
fn protection_signals_block_the_job() {
    assert_eq!(classify_dash("<MPD><!-- <ContentProtection/> --><![CDATA[<ContentProtection/>]]><ContentProtectionExtra/></MPD>"), Protection::Clear);
    assert_eq!(
        classify_dash("<MPD><dash:ContentProtection schemeIdUri='urn:uuid:test'/></MPD>"),
        Protection::Drm
    );
    assert_eq!(
        classify_dash("<MPD><ContentProtection /></MPD>"),
        Protection::Drm
    );
    assert_eq!(
        classify_ytdlp_stderr("ERROR: This video is DRM protected"),
        Protection::Drm
    );
    assert_eq!(classify_ytdlp_stderr("error: drm"), Protection::Drm);
    assert_eq!(
        classify_ytdlp_stderr("ERROR: network timeout"),
        Protection::Clear
    );

    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    job.start(MediaStep::Probe).unwrap();
    assert!(matches!(
        job.finish_probe(Protection::Drm, &[]),
        Err(MediaError::ProtectedMedia)
    ));
    save_job(&journal, &job).unwrap();
    let mut job = load_job(&journal).unwrap();
    assert_eq!(job.resume_plan(), ResumePlan::Blocked(MediaStep::Probe));
    assert!(job.start(MediaStep::Probe).is_err());
}

#[test]
fn discards_a_protected_download_after_saving_cancellation() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    fs::write(job.destination(), b"existing media").unwrap();
    choose(&mut job, Processing::Passthrough);
    job.start(MediaStep::Download).unwrap();
    let workspace = job.prepare_work_dir().unwrap();
    let name = PathBuf::from("download.partial");
    let staged = workspace.join(&name);
    fs::write(&staged, b"partial transfer").unwrap();
    assert!(matches!(
        job.require_clear(Protection::EncryptedAes128),
        Err(MediaError::ProtectedMedia)
    ));
    assert!(job.finish_download(&[name]).is_err());
    save_job(&journal, &job).unwrap();

    let mut job = load_job(&journal).unwrap();
    assert_eq!(job.resume_plan(), ResumePlan::Blocked(MediaStep::Download));
    assert!(cleanup_temporary_files(&journal).is_err());
    assert_eq!(fs::read(&staged).unwrap(), b"partial transfer");

    job.cancel().unwrap();
    assert!(cleanup_temporary_files(&journal).is_err());
    assert_eq!(fs::read(&staged).unwrap(), b"partial transfer");
    save_job(&journal, &job).unwrap();

    let mut job = load_job(&journal).unwrap();
    assert_eq!(job.resume_plan(), ResumePlan::Cancelled);
    assert_eq!(
        job.status(MediaStep::Download),
        StepStatus::Failed {
            reason: FailureReason::Protected,
            retryable: false,
        }
    );
    for step in MediaStep::ALL {
        assert!(job.start(step).is_err());
    }
    assert!(job.cancel().is_err());
    cleanup_temporary_files(&journal).unwrap();
    assert!(!workspace.exists());
    assert_eq!(fs::read(job.destination()).unwrap(), b"existing media");
}

#[test]
fn recovery_preserves_cancellation_with_a_running_step() {
    let directory = tempfile::tempdir().unwrap();
    let journal = directory.path().join("job.json");
    let mut job = job_in(&directory, false);
    job.start(MediaStep::Probe).unwrap();
    job.cancel().unwrap();
    save_job(&journal, &job).unwrap();

    let entries = recover_jobs(directory.path()).unwrap();
    assert_eq!(entries.len(), 1);
    let recovered = entries[0].job.as_ref().unwrap();
    assert_eq!(recovered.status(MediaStep::Probe), StepStatus::Running);
    assert_eq!(recovered.resume_plan(), ResumePlan::Cancelled);
}

#[test]
fn recovery_reports_bad_and_future_journals_without_replacing_them() {
    let directory = tempfile::tempdir().unwrap();
    let good = directory.path().join("a.json");
    let bad = directory.path().join("b.json");
    let future = directory.path().join("c.json");
    let impossible = directory.path().join("d.json");
    let mut job = job_in(&directory, false);
    job.start(MediaStep::Probe).unwrap();
    save_job(&good, &job).unwrap();
    fs::write(&bad, b"{\"schema_version\":1,").unwrap();
    fs::write(&future, br#"{"schema_version":2,"different":[]}"#).unwrap();
    let stale = directory.path().join(format!(".media-{:032x}.tmp", 1));
    fs::write(&stale, b"{").unwrap();
    let mut invalid: serde_json::Value = serde_json::from_slice(&fs::read(&good).unwrap()).unwrap();
    invalid["job"]["steps"][1]["status"] = "done".into();
    fs::write(&impossible, serde_json::to_vec(&invalid).unwrap()).unwrap();
    fs::write(job.destination(), MP4_FIXTURE).unwrap();

    let entries = recover_jobs(directory.path()).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries[0].job.as_ref().unwrap().resume_plan(),
        ResumePlan::Recover(MediaStep::Probe)
    );
    assert!(matches!(
        &entries[1].job,
        Err(MediaError::InvalidJournal(_))
    ));
    assert!(matches!(
        &entries[2].job,
        Err(MediaError::UnsupportedJournalVersion(2))
    ));
    assert!(matches!(
        &entries[3].job,
        Err(MediaError::InvalidJournal(_))
    ));
    assert_eq!(fs::read(&bad).unwrap(), b"{\"schema_version\":1,");
    assert_eq!(fs::read(&stale).unwrap(), b"{");
    assert_eq!(fs::read(job.destination()).unwrap(), MP4_FIXTURE);
}
