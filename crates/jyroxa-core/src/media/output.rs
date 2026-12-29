use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::journal::{save_job, sync_parent};
use super::{MediaError, MediaJob, MediaStep, Processing};

/// Container families supported by the built-in signature check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// An MP4 file with an ISO base media file type box.
    Mp4,
    /// Matroska or WebM, which share the EBML header signature.
    MatroskaOrWebM,
}

/// Check for a nonempty regular file and the expected signature. A caller can
/// use a stronger container verifier when it needs stream or codec validation.
pub fn verify_container(path: &Path, container: Container) -> Result<(), MediaError> {
    ensure_nonempty_file(path)?;
    let mut header = [0; 12];
    let (length, offset, magic): (usize, usize, &[u8]) = match container {
        Container::Mp4 => (12, 4, b"ftyp"),
        Container::MatroskaOrWebM => (5, 0, &[0x1a, 0x45, 0xdf, 0xa3]),
    };
    let read = File::open(path)?.read_exact(&mut header[..length]);
    match read {
        Ok(()) if &header[offset..offset + magic.len()] == magic => Ok(()),
        Ok(()) => Err(MediaError::InvalidOutput(
            "The media container signature is invalid.",
        )),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Err(
            MediaError::InvalidOutput("The media container header is incomplete."),
        ),
        Err(error) => Err(error.into()),
    }
}

/// Verify and publish the staged result while Verify is Running. `verify` must
/// check that the media has the expected container. Keep the job workspace
/// exclusive while verifying and publishing. The staged file remains available
/// until explicit cleanup. If publication was interrupted before saving Verify,
/// a retry accepts a regular destination only if its bytes match verified staging.
pub fn verify_and_publish(
    journal: &Path,
    job: &mut MediaJob,
    verify: impl FnOnce(&Path) -> Result<(), MediaError>,
) -> Result<(), MediaError> {
    job.require_running(MediaStep::Verify)?;
    let previous = if job.processing() == Some(Processing::Passthrough) {
        MediaStep::Download
    } else {
        MediaStep::PostProcess
    };
    let [staged] = job.outputs(previous) else {
        return Err(MediaError::InvalidJob(
            "The staged media output is missing.",
        ));
    };
    job.check_work_dir()?;
    let staged_metadata = ensure_nonempty_file(staged)?;
    verify(staged)?;
    sync_staged_file(staged)?;

    // Commit the running state and staged path before touching the destination.
    save_job(journal, job)?;
    let destination = job.destination();
    let linked = fs::hard_link(staged, destination);
    finish_publication(staged, &staged_metadata, destination, linked)?;
    sync_parent(destination)?;

    let mut verified = MediaJob(job.0.clone());
    verified.mark_done(MediaStep::Verify, vec![destination.to_owned()]);
    save_job(journal, &verified)?;
    *job = verified;
    Ok(())
}

fn finish_publication(
    staged: &Path,
    metadata: &Metadata,
    destination: &Path,
    linked: io::Result<()>,
) -> Result<(), MediaError> {
    let published = match linked {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            let temp = copy_for_publication(staged, destination).map_err(MediaError::Publish)?;
            let result = move_without_replacing(&temp, destination);
            if result.is_err() {
                let _ = fs::remove_file(&temp);
            }
            result
        }
        result => result,
    };
    match published {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !matches_staged(staged, metadata, destination)? {
                return Err(MediaError::DestinationOccupied);
            }
            // A prior publication may have copied the staged bytes to a different file.
            sync_staged_file(destination)?;
            Ok(())
        }
        Err(error) => Err(MediaError::Publish(error)),
    }
}

fn copy_for_publication(staged: &Path, destination: &Path) -> io::Result<PathBuf> {
    let temp = destination.with_file_name(format!(
        ".media-publish-{:032x}.tmp",
        rand::random::<u128>()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let copied = File::open(staged)
        .and_then(|mut source| io::copy(&mut source, &mut file))
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(error) = copied {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(temp)
}

#[cfg(windows)]
fn move_without_replacing(source: &Path, destination: &Path) -> io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let source = windows_move_path(source)?;
    let destination = windows_move_path(destination)?;
    // SAFETY: Both buffers are NUL-terminated and live through the call.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xffff))
}

#[cfg(windows)]
fn windows_move_path(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetFullPathNameW;

    const SEP: u16 = b'\\' as u16;
    const COLON: u16 = b':' as u16;
    const DOT: u16 = b'.' as u16;
    const QUESTION: u16 = b'?' as u16;
    const VERBATIM: &[u16] = &[SEP, SEP, QUESTION, SEP];
    const NT: &[u16] = &[SEP, QUESTION, QUESTION, SEP];

    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a null character",
        ));
    }
    wide.push(0);
    if wide.starts_with(VERBATIM) || wide.starts_with(NT) {
        return Ok(wide);
    }

    // Resolve relative components and normalize separators before adding the
    // verbatim prefix, which disables ordinary Win32 path normalization.
    let mut absolute = vec![0; 260];
    let length = loop {
        // SAFETY: `wide` is NUL-terminated and `absolute` is a writable buffer.
        let length = unsafe { GetFullPathNameW(PCWSTR(wide.as_ptr()), Some(&mut absolute), None) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        let length = length as usize;
        if length < absolute.len() {
            break length;
        }
        absolute.resize(length + 1, 0);
    };
    let absolute = &absolute[..length];
    let (prefix, tail) = match absolute {
        [_, COLON, SEP, ..] => (r"\\?\", absolute),
        [SEP, SEP, DOT, SEP, tail @ ..] => (r"\\?\", tail),
        [SEP, SEP, QUESTION, SEP, ..] | [SEP, QUESTION, QUESTION, SEP, ..] => ("", absolute),
        [SEP, SEP, tail @ ..] => (r"\\?\UNC\", tail),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "could not resolve an absolute Windows path",
            ));
        }
    };
    Ok(prefix
        .encode_utf16()
        .chain(tail.iter().copied())
        .chain([0])
        .collect())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn move_without_replacing(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source_name = CString::new(source.as_os_str().as_bytes())?;
    let destination_name = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: Both path pointers are NUL-terminated and valid for the syscall.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source_name.as_ptr(),
            libc::AT_FDCWD,
            destination_name.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOSYS | libc::EINVAL) => link_and_unlink(source, destination),
        _ => Err(error),
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
fn move_without_replacing(source: &Path, destination: &Path) -> io::Result<()> {
    link_and_unlink(source, destination)
}

#[cfg(not(windows))]
fn link_and_unlink(source: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(source, destination)?;
    fs::remove_file(source)
}

pub(super) fn ensure_nonempty_file(path: &Path) -> Result<Metadata, MediaError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(MediaError::InvalidOutput("The media output is missing."));
        }
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(MediaError::InvalidOutput(
            "The media output must be a nonempty regular file.",
        ));
    }
    Ok(metadata)
}

pub(super) fn sync_staged_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

fn matches_staged(staged: &Path, metadata: &Metadata, destination: &Path) -> io::Result<bool> {
    let destination_metadata = fs::symlink_metadata(destination)?;
    if !destination_metadata.is_file() || destination_metadata.len() != metadata.len() {
        return Ok(false);
    }
    let mut staged = File::open(staged)?;
    let mut destination = File::open(destination)?;
    let mut staged_bytes = [0; 8192];
    let mut destination_bytes = [0; 8192];
    let mut remaining = metadata.len();
    while remaining > 0 {
        let length = remaining.min(staged_bytes.len() as u64) as usize;
        staged.read_exact(&mut staged_bytes[..length])?;
        destination.read_exact(&mut destination_bytes[..length])?;
        if staged_bytes[..length] != destination_bytes[..length] {
            return Ok(false);
        }
        remaining -= length as u64;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn normalizes_windows_move_paths_and_preserves_verbatim_paths() {
        for (path, expected) in [
            (r"C:/media/./other/../video.mp4", r"\\?\C:\media\video.mp4"),
            (
                r"//server/share/media/video.mp4",
                r"\\?\UNC\server\share\media\video.mp4",
            ),
            (r"\\?\C:\media\video.mp4. ", r"\\?\C:\media\video.mp4. "),
            (
                r"\\?\UNC\server\share\video.mp4",
                r"\\?\UNC\server\share\video.mp4",
            ),
        ] {
            let expected: Vec<_> = expected.encode_utf16().chain([0]).collect();
            assert_eq!(
                windows_move_path(Path::new(path)).unwrap(),
                expected,
                "{path}"
            );
        }

        let absolute = std::env::current_dir().unwrap().join("video.mp4");
        assert_eq!(
            windows_move_path(Path::new("media/../video.mp4")).unwrap(),
            windows_move_path(&absolute).unwrap()
        );
        assert_eq!(
            windows_move_path(Path::new("C:/media/hidden\0suffix"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(windows)]
    #[test]
    fn copy_publication_accepts_a_long_windows_destination() {
        let directory = tempfile::tempdir().unwrap();
        let long_parent = directory
            .path()
            .join("a".repeat(100))
            .join("b".repeat(100))
            .join("c".repeat(100));
        fs::create_dir_all(&long_parent).unwrap();
        let staged = directory.path().join("staged");
        let destination = long_parent.join("video.mp4");
        assert!(destination.as_os_str().len() > 260);
        fs::write(&staged, b"verified media").unwrap();
        let metadata = ensure_nonempty_file(&staged).unwrap();

        finish_publication(
            &staged,
            &metadata,
            &destination,
            Err(io::ErrorKind::Unsupported.into()),
        )
        .unwrap();

        assert_eq!(fs::read(&destination).unwrap(), b"verified media");
        assert_eq!(fs::read(&staged).unwrap(), b"verified media");
        assert_eq!(fs::read_dir(&long_parent).unwrap().count(), 1);
    }

    #[test]
    fn publishes_by_copy_when_hard_links_are_unavailable() {
        let directory = tempfile::tempdir().unwrap();
        let staged = directory.path().join("staged");
        let destination = directory.path().join("video.mp4");
        fs::write(&staged, b"verified media").unwrap();
        let metadata = ensure_nonempty_file(&staged).unwrap();

        finish_publication(
            &staged,
            &metadata,
            &destination,
            Err(io::ErrorKind::Unsupported.into()),
        )
        .unwrap();

        assert_eq!(fs::read(&destination).unwrap(), b"verified media");
        assert_eq!(fs::read(&staged).unwrap(), b"verified media");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }

    #[test]
    fn copy_publication_preserves_an_existing_destination() {
        let directory = tempfile::tempdir().unwrap();
        let staged = directory.path().join("staged");
        let destination = directory.path().join("video.mp4");
        let contents = b"verified media";
        let different = b"original media";
        fs::write(&staged, contents).unwrap();
        fs::write(&destination, different).unwrap();
        let metadata = ensure_nonempty_file(&staged).unwrap();
        let publish = || {
            finish_publication(
                &staged,
                &metadata,
                &destination,
                Err(io::ErrorKind::Unsupported.into()),
            )
        };

        assert!(matches!(publish(), Err(MediaError::DestinationOccupied)));
        assert_eq!(fs::read(&destination).unwrap(), different);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);

        fs::write(&destination, contents).unwrap();
        publish().unwrap();
        assert_eq!(fs::read(&destination).unwrap(), contents);
        assert_eq!(fs::read(&staged).unwrap(), contents);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }
}
