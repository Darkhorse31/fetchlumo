//! Job state, recovery, and preflight checks for authorized media.
//!
//! Executors supply resolved format IDs, manifest classifications, and local
//! files. The job keeps the display URL only, so an executor must obtain an
//! authorized source URL again if a resumed operation needs network access.

mod job;
mod journal;
mod output;
mod protection;
mod sidecar;

pub use job::{FailureReason, MediaJob, MediaStep, Processing, ResumePlan, StepStatus};
pub use journal::{cleanup_temporary_files, load_job, recover_jobs, save_job, RecoveredJob};
pub use output::{verify_and_publish, verify_container, Container};
pub use protection::{classify_dash, classify_hls, classify_ytdlp_stderr, Protection};
pub use sidecar::{
    check_version, detect_sidecar, parse_version, SidecarStatus, SidecarTool, SidecarVersion,
    FFMPEG_PINNED_VERSION, YTDLP_PINNED_VERSION,
};

/// An error in a media job, journal, or local output.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// The source was not a valid HTTP(S) URL.
    #[error("The media source must be a valid HTTP or HTTPS URL.")]
    InvalidSource,
    /// The requested transition or its input did not satisfy the job model.
    #[error("{0}")]
    InvalidJob(&'static str),
    /// The source advertised encryption or DRM.
    #[error("Protected media is not supported.")]
    ProtectedMedia,
    /// The journal could not be decoded or its state was inconsistent.
    #[error("Invalid media journal ({0}).")]
    InvalidJournal(String),
    /// The journal uses a schema version this build cannot read.
    #[error("Unsupported media journal schema version {0}. Use a compatible Fetchlumo version.")]
    UnsupportedJournalVersion(u32),
    /// A staged file was missing, empty, or did not match its container check.
    #[error("{0}")]
    InvalidOutput(&'static str),
    /// A different file or directory already occupied the final destination.
    #[error("The media destination already exists. Choose a different destination.")]
    DestinationOccupied,
    /// The filesystem could not publish the staged file without overwriting.
    #[error("Could not publish the verified media without overwriting the destination: {0}")]
    Publish(#[source] std::io::Error),
    /// A local filesystem operation failed.
    #[error("Media filesystem error: {0}")]
    Io(#[from] std::io::Error),
}
