use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::job::JobData;
use super::{MediaError, MediaJob, ResumePlan};

const SCHEMA_VERSION: u32 = 1;

#[derive(Deserialize)]
struct Header {
    schema_version: u32,
}

#[derive(Serialize, Deserialize)]
struct Journal<T> {
    schema_version: u32,
    job: T,
}

/// A journal found in a recovery scan. A damaged entry is reported at its path
/// while recovery can still inspect the other journals in the directory.
#[derive(Debug)]
pub struct RecoveredJob {
    /// Location of the journal.
    pub path: PathBuf,
    /// Restored job or a diagnostic for this journal.
    pub job: Result<MediaJob, MediaError>,
}

/// Save a job by atomically replacing its journal. Use a dedicated `.json` path
/// outside the staging directory and serialize writes for each job. The parent
/// directory must exist. A journal is never unlinked before replacement.
pub fn save_job(path: &Path, job: &MediaJob) -> Result<(), MediaError> {
    job.validate()?;
    let bytes = serde_json::to_vec(&Journal {
        schema_version: SCHEMA_VERSION,
        job: &job.0,
    })
    .map_err(|_| MediaError::InvalidJournal("job contains unencodable data".into()))?;

    // As in state.rs, create exclusively, flush, close, rename, then flush the
    // directory. Unique names keep an interrupted write from blocking retries.
    let tmp = path.with_file_name(format!(".media-{:032x}.tmp", rand::random::<u128>()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    sync_parent(path)?;
    Ok(())
}

/// Load and validate one journal. Missing, malformed, and unsupported journals
/// return errors, allowing the caller to avoid starting a replacement download.
pub fn load_job(path: &Path) -> Result<MediaJob, MediaError> {
    let bytes = fs::read(path)?;
    let header: Header = serde_json::from_slice(&bytes).map_err(invalid_json)?;
    if header.schema_version != SCHEMA_VERSION {
        return Err(MediaError::UnsupportedJournalVersion(header.schema_version));
    }
    let journal: Journal<JobData> = serde_json::from_slice(&bytes).map_err(invalid_json)?;
    let job = MediaJob(journal.job);
    job.validate()?;
    Ok(job)
}

/// Scan regular `.json` files in a dedicated journal directory, in path order.
/// Keep a failed entry visible to the caller rather than creating a fresh job.
/// Interrupted saves can leave harmless `.media-<hex>.tmp` files, which this scan ignores.
pub fn recover_jobs(directory: &Path) -> Result<Vec<RecoveredJob>, MediaError> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && entry.file_type()?.is_file()
        {
            let job = load_job(&path);
            entries.push(RecoveredJob { path, job });
        }
    }
    entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

/// Remove the job workspace after a saved completion or explicit cancellation.
/// Stop all job workers before calling. Repeating cleanup is safe.
pub fn cleanup_temporary_files(journal: &Path) -> Result<(), MediaError> {
    let job = load_job(journal)?;
    match job.resume_plan() {
        ResumePlan::Completed => {
            super::output::ensure_nonempty_file(job.destination())?;
        }
        ResumePlan::Cancelled => {}
        _ => {
            return Err(MediaError::InvalidJob(
                "Finish or cancel the media job before cleanup.",
            ));
        }
    }
    let workspace = job.work_dir();
    match fs::remove_dir_all(&workspace) {
        Ok(()) => sync_parent(&workspace)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn invalid_json(error: serde_json::Error) -> MediaError {
    // Serde's full diagnostic can quote values from the journal.
    MediaError::InvalidJournal(format!(
        "invalid JSON or fields at line {}, column {}",
        error.line(),
        error.column()
    ))
}

pub(super) fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let parent = path.parent().filter(|path| !path.as_os_str().is_empty());
        fs::File::open(parent.unwrap_or_else(|| Path::new(".")))?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
