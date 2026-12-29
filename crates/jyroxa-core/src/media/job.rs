use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{MediaError, Protection};

/// One step of an authorized media job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaStep {
    /// Resolve the source and check its protection classification.
    Probe,
    /// Save a format ID and processing choice.
    SelectFormat,
    /// Retrieve the selected media to the job workspace.
    Download,
    /// Remux, mux, or explicitly transcode local media when needed.
    PostProcess,
    /// Check staged output and publish it to the destination.
    Verify,
    /// Acknowledge completion and make temporary work eligible for cleanup.
    Complete,
}

impl MediaStep {
    /// Steps in execution order.
    pub const ALL: [Self; 6] = [
        Self::Probe,
        Self::SelectFormat,
        Self::Download,
        Self::PostProcess,
        Self::Verify,
        Self::Complete,
    ];
}

/// A diagnostic safe to persist without resolver text, arguments, or URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// The source or requested format is unavailable.
    #[error("The media source or selected format is unavailable.")]
    Unavailable,
    /// The source or format is unsupported.
    #[error("The media source or format is unsupported.")]
    Unsupported,
    /// The source advertised encryption or DRM.
    #[error("Protected media is not supported.")]
    Protected,
    /// The media could not be probed.
    #[error("The media probe failed.")]
    Probe,
    /// A transfer failed.
    #[error("The media transfer failed.")]
    Transfer,
    /// A post-process operation failed.
    #[error("Media processing failed.")]
    Processing,
    /// A file could not be verified or published.
    #[error("Media verification or publication failed.")]
    Verification,
}

/// Persisted progress for one pipeline step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// The step has yet to start.
    Pending,
    /// Work began and may have been interrupted.
    Running,
    /// The step finished successfully.
    Done,
    /// Work failed with a safe diagnostic and an explicit retry policy.
    Failed {
        /// A diagnostic that can be shown to the user.
        reason: FailureReason,
        /// Whether the same step can be started again.
        retryable: bool,
    },
    /// Post-processing was unnecessary for this selection.
    Skipped,
}

/// How to prepare the selected format for the final container.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Processing {
    /// One downloaded file already matches the destination container.
    Passthrough,
    /// Copy compatible streams without transcoding, including muxing inputs.
    #[default]
    Remux,
    /// Re-encode streams as explicitly chosen by the user.
    Transcode,
}

/// What a runner should do after loading a journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumePlan {
    /// Start pending or explicitly retryable work.
    Run(MediaStep),
    /// Re-run the interrupted step idempotently, or finish it after a reliable
    /// check of its existing output. A partial file alone is insufficient.
    Recover(MediaStep),
    /// A non-retryable failure. The job can be explicitly discarded.
    Blocked(MediaStep),
    /// The job was cancelled or discarded.
    Cancelled,
    /// The job completed.
    Completed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StepRecord {
    status: StepStatus,
    outputs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct JobData {
    id: String,
    source: String,
    destination: PathBuf,
    allow_transcode: bool,
    available_formats: Vec<String>,
    selected_format: Option<String>,
    processing: Option<Processing>,
    cancelled: bool,
    steps: [StepRecord; MediaStep::ALL.len()],
}

/// An ordered, resumable media job. A runner owns each job and its journal and
/// saves transitions before starting work and after acknowledging success.
#[derive(Debug)]
pub struct MediaJob(pub(super) JobData);

impl MediaJob {
    /// Create a job from an authorized HTTP(S) source and a local destination.
    /// `allow_transcode` records explicit consent and leaves remux as the default.
    pub fn new(
        source: &str,
        destination: impl AsRef<Path>,
        allow_transcode: bool,
    ) -> Result<Self, MediaError> {
        let destination = destination.as_ref();
        if destination.file_name().is_none() {
            return Err(MediaError::InvalidJob("Choose a media destination file."));
        }
        let destination = if destination.is_absolute() {
            destination.to_owned()
        } else {
            std::env::current_dir()?.join(destination)
        };
        if !destination.is_absolute() || destination.to_str().is_none() {
            return Err(MediaError::InvalidJob(
                "Choose a media destination with an absolute UTF-8 path.",
            ));
        }
        Ok(Self(JobData {
            id: format!("{:032x}", rand::random::<u128>()),
            source: display_url(source)?,
            destination,
            allow_transcode,
            available_formats: Vec::new(),
            selected_format: None,
            processing: None,
            cancelled: false,
            steps: MediaStep::ALL.map(|_| StepRecord {
                status: StepStatus::Pending,
                outputs: Vec::new(),
            }),
        }))
    }

    /// Stable identifier for this job across saves and reloads.
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Source URL for display, with credentials, query, and fragment stripped.
    pub fn source(&self) -> &str {
        &self.0.source
    }

    /// Absolute path to the published media file.
    pub fn destination(&self) -> &Path {
        &self.0.destination
    }

    /// Resolver-reported format IDs available when the probe completed.
    pub fn available_formats(&self) -> &[String] {
        &self.0.available_formats
    }

    /// Opaque ID of the actual format selected from the probe results.
    pub fn selected_format(&self) -> Option<&str> {
        self.0.selected_format.as_deref()
    }

    /// Processing choice recorded at format selection.
    pub fn processing(&self) -> Option<Processing> {
        self.0.processing
    }

    /// Whether the user explicitly allowed transcoding.
    pub fn allows_transcode(&self) -> bool {
        self.0.allow_transcode
    }

    /// A job-owned staging directory next to the destination, on the same volume.
    pub fn work_dir(&self) -> PathBuf {
        self.destination()
            .with_file_name(format!(".fetchlumo-media-{}", self.id()))
    }

    /// Create or reopen the job workspace while Download or PostProcess runs.
    pub fn prepare_work_dir(&self) -> Result<PathBuf, MediaError> {
        if !matches!(
            self.resume_plan(),
            ResumePlan::Recover(MediaStep::Download | MediaStep::PostProcess)
        ) {
            return Err(MediaError::InvalidJob("Start a media file step first."));
        }
        let path = self.work_dir();
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                self.check_work_dir()?;
            }
            Err(error) => return Err(error.into()),
        }
        super::journal::sync_parent(&path)?;
        Ok(path)
    }

    /// Write post-processed bytes here. Pass the desired container explicitly
    /// to the processor because the staging name has a `.partial` suffix.
    pub fn post_process_path(&self) -> PathBuf {
        self.work_dir().join("processed.partial")
    }

    /// Current status of a step.
    pub fn status(&self, step: MediaStep) -> StepStatus {
        self.0.steps[step as usize].status
    }

    /// Local paths produced by a successful step, retained in the journal even
    /// if staged files have since been cleaned up.
    pub fn outputs(&self, step: MediaStep) -> &[PathBuf] {
        &self.0.steps[step as usize].outputs
    }

    /// Compute the next action without resetting interrupted or terminal state.
    pub fn resume_plan(&self) -> ResumePlan {
        if self.0.cancelled {
            return ResumePlan::Cancelled;
        }
        for step in MediaStep::ALL {
            match self.status(step) {
                StepStatus::Pending
                | StepStatus::Failed {
                    retryable: true, ..
                } => {
                    return ResumePlan::Run(step);
                }
                StepStatus::Running => return ResumePlan::Recover(step),
                StepStatus::Failed {
                    retryable: false, ..
                } => return ResumePlan::Blocked(step),
                StepStatus::Done | StepStatus::Skipped => {}
            }
        }
        ResumePlan::Completed
    }

    /// Start the next pending or retryable step. An interrupted step is already
    /// Running and can be recovered directly according to [`Self::resume_plan`].
    pub fn start(&mut self, step: MediaStep) -> Result<(), MediaError> {
        if self.resume_plan() != ResumePlan::Run(step) {
            return Err(MediaError::InvalidJob("This media step cannot start now."));
        }
        self.0.steps[step as usize].status = StepStatus::Running;
        Ok(())
    }

    /// Reject encryption or DRM while probing or downloading. Use this before
    /// retrieving segments from each HLS playlist reached through a master.
    pub fn require_clear(&mut self, protection: Protection) -> Result<(), MediaError> {
        let step = match self.resume_plan() {
            ResumePlan::Recover(step @ (MediaStep::Probe | MediaStep::Download)) => step,
            _ => return Err(MediaError::InvalidJob("Start a media source step first.")),
        };
        if protection != Protection::Clear {
            self.fail(step, FailureReason::Protected, false)?;
            return Err(MediaError::ProtectedMedia);
        }
        Ok(())
    }

    /// Acknowledge a successful probe and record its available format IDs.
    /// An unavailable source should fail the probe rather than supply an empty list.
    pub fn finish_probe(
        &mut self,
        protection: Protection,
        formats: &[String],
    ) -> Result<(), MediaError> {
        self.require_running(MediaStep::Probe)?;
        self.require_clear(protection)?;
        if !valid_probed_formats(formats) {
            return Err(MediaError::InvalidJob(
                "The probe must report valid, distinct format IDs.",
            ));
        }
        self.0.available_formats = formats.to_vec();
        self.mark_done(MediaStep::Probe, Vec::new());
        Ok(())
    }

    /// Acknowledge the selected resolver format and its processing choice.
    /// Keep signed URLs with the executor. `format_id` is an opaque token.
    pub fn select_format(
        &mut self,
        format_id: &str,
        processing: Processing,
    ) -> Result<(), MediaError> {
        self.require_running(MediaStep::SelectFormat)?;
        if !self.available_formats().iter().any(|id| id == format_id) {
            return Err(MediaError::InvalidJob(
                "Choose a format reported by the media probe.",
            ));
        }
        if processing == Processing::Transcode && !self.allows_transcode() {
            return Err(MediaError::InvalidJob("Transcoding requires user consent."));
        }
        self.0.selected_format = Some(format_id.to_owned());
        self.0.processing = Some(processing);
        self.mark_done(MediaStep::SelectFormat, Vec::new());
        Ok(())
    }

    /// Record downloaded files after the runner verifies transfer completion.
    /// Supply names relative to the job workspace, one per local input file.
    pub fn finish_download(&mut self, names: &[PathBuf]) -> Result<(), MediaError> {
        self.require_running(MediaStep::Download)?;
        let passthrough = self.processing() == Some(Processing::Passthrough);
        if names.is_empty() || (passthrough && names.len() != 1) {
            return Err(MediaError::InvalidJob("Unexpected number of media inputs."));
        }
        self.check_work_dir()?;
        let mut outputs = Vec::with_capacity(names.len());
        for name in names {
            let output = self.work_dir().join(name);
            if !valid_download_name(name) || outputs.contains(&output) {
                return Err(MediaError::InvalidJob(
                    "Invalid media workspace input name.",
                ));
            }
            super::output::ensure_nonempty_file(&output)?;
            super::output::sync_staged_file(&output)?;
            outputs.push(output);
        }
        super::journal::sync_parent(&outputs[0])?;
        self.mark_done(MediaStep::Download, outputs);
        if passthrough {
            self.0.steps[MediaStep::PostProcess as usize].status = StepStatus::Skipped;
        }
        Ok(())
    }

    /// Record the staged result after the post-processor has exited successfully
    /// or recovery has independently established that processing completed.
    pub fn finish_post_process(&mut self) -> Result<(), MediaError> {
        self.require_running(MediaStep::PostProcess)?;
        self.check_work_dir()?;
        let partial = self.post_process_path();
        super::output::ensure_nonempty_file(&partial)?;
        super::output::sync_staged_file(&partial)?;
        super::journal::sync_parent(&partial)?;
        self.mark_done(MediaStep::PostProcess, vec![partial]);
        Ok(())
    }

    /// Acknowledge completion after verification and publication.
    pub fn finish_complete(&mut self) -> Result<(), MediaError> {
        self.require_running(MediaStep::Complete)?;
        super::output::ensure_nonempty_file(self.destination())?;
        self.mark_done(MediaStep::Complete, Vec::new());
        Ok(())
    }

    /// Fail the running step. Protected media always produces a terminal failure.
    pub fn fail(
        &mut self,
        step: MediaStep,
        reason: FailureReason,
        retryable: bool,
    ) -> Result<(), MediaError> {
        self.require_running(step)?;
        if reason == FailureReason::Protected && retryable {
            return Err(MediaError::InvalidJob("Protected media cannot be retried."));
        }
        self.0.steps[step as usize].status = StepStatus::Failed { reason, retryable };
        Ok(())
    }

    /// Cancel active work or discard a blocked job while retaining its failure.
    /// The caller must stop any worker before cleanup.
    pub fn cancel(&mut self) -> Result<(), MediaError> {
        if !matches!(
            self.resume_plan(),
            ResumePlan::Run(_) | ResumePlan::Recover(_) | ResumePlan::Blocked(_)
        ) {
            return Err(MediaError::InvalidJob(
                "This media job is already terminal.",
            ));
        }
        self.0.cancelled = true;
        Ok(())
    }

    pub(super) fn require_running(&self, step: MediaStep) -> Result<(), MediaError> {
        if self.resume_plan() != ResumePlan::Recover(step) {
            return Err(MediaError::InvalidJob("This media step is not running."));
        }
        Ok(())
    }

    pub(super) fn check_work_dir(&self) -> Result<(), MediaError> {
        if fs::symlink_metadata(self.work_dir())?.is_dir() {
            Ok(())
        } else {
            Err(MediaError::InvalidOutput(
                "Invalid media staging directory.",
            ))
        }
    }

    pub(super) fn mark_done(&mut self, step: MediaStep, outputs: Vec<PathBuf>) {
        self.0.steps[step as usize] = StepRecord {
            status: StepStatus::Done,
            outputs,
        };
    }

    fn valid_download_path(&self, path: &Path) -> bool {
        path.strip_prefix(self.work_dir())
            .is_ok_and(valid_download_name)
    }

    pub(super) fn validate(&self) -> Result<(), MediaError> {
        let valid_id = self.id().len() == 32
            && self
                .id()
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !valid_id
            || display_url(self.source()).as_deref().ok() != Some(self.source())
            || !self.destination().is_absolute()
            || self.destination().file_name().is_none()
        {
            return Err(inconsistent_job());
        }

        let probed = self.status(MediaStep::Probe) == StepStatus::Done;
        let selected = self.status(MediaStep::SelectFormat) == StepStatus::Done;
        if (probed && !valid_probed_formats(self.available_formats()))
            || (!probed && !self.available_formats().is_empty())
            || selected != self.selected_format().is_some()
            || selected != self.processing().is_some()
            || self
                .selected_format()
                .is_some_and(|id| !self.available_formats().iter().any(|format| format == id))
            || (self.processing() == Some(Processing::Transcode) && !self.allows_transcode())
        {
            return Err(inconsistent_job());
        }

        let mut unfinished = false;
        let passthrough = self.processing() == Some(Processing::Passthrough);
        for step in MediaStep::ALL {
            let status = self.status(step);
            if (unfinished && status != StepStatus::Pending)
                || matches!(
                    status,
                    StepStatus::Failed {
                        reason: FailureReason::Protected,
                        retryable: true
                    }
                )
            {
                return Err(inconsistent_job());
            }
            let skip = step == MediaStep::PostProcess
                && passthrough
                && self.status(MediaStep::Download) == StepStatus::Done;
            if skip != (status == StepStatus::Skipped) {
                return Err(inconsistent_job());
            }
            let outputs = self.outputs(step);
            let valid_outputs = match (step, status) {
                (MediaStep::Download, StepStatus::Done) => {
                    !outputs.is_empty()
                        && (!passthrough || outputs.len() == 1)
                        && outputs.iter().enumerate().all(|(index, path)| {
                            self.valid_download_path(path) && !outputs[..index].contains(path)
                        })
                }
                (MediaStep::PostProcess, StepStatus::Done) => outputs == [self.post_process_path()],
                (MediaStep::Verify, StepStatus::Done) => {
                    matches!(outputs, [path] if path.as_path() == self.destination())
                }
                _ => outputs.is_empty(),
            };
            if !valid_outputs {
                return Err(inconsistent_job());
            }
            unfinished |= !matches!(status, StepStatus::Done | StepStatus::Skipped);
        }
        if self.0.cancelled && !unfinished {
            return Err(inconsistent_job());
        }
        Ok(())
    }
}

fn inconsistent_job() -> MediaError {
    MediaError::InvalidJournal("inconsistent job state".into())
}

fn display_url(source: &str) -> Result<String, MediaError> {
    let mut url = url::Url::parse(source).map_err(|_| MediaError::InvalidSource)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(MediaError::InvalidSource);
    }
    url.set_password(None)
        .map_err(|_| MediaError::InvalidSource)?;
    url.set_username("")
        .map_err(|_| MediaError::InvalidSource)?;
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.into())
}

fn valid_probed_formats(formats: &[String]) -> bool {
    let mut seen = HashSet::new();
    !formats.is_empty()
        && formats.iter().all(|id| {
            !id.trim().is_empty()
                && !id.contains(['/', '\\', '?', '#', '@', '%'])
                && !id.chars().any(char::is_control)
                && seen.insert(id)
        })
}

fn valid_download_name(path: &Path) -> bool {
    let mut components = path.components();
    let Some(Component::Normal(name)) = components.next() else {
        return false;
    };
    let Some(name) = name.to_str() else {
        return false;
    };
    components.next().is_none()
        && !name.eq_ignore_ascii_case("processed.partial")
        && !name.contains(':')
        && !name.ends_with(['.', ' '])
}
