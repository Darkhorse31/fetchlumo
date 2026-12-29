//! On-disk records for a single resolved stream.
//!
//! The generation directory is named by the request and playlist digest. Each
//! numbered record starts with its little-endian length and SHA-256, then the
//! segment bytes. Writers fill the header only after reading the complete body.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::download::Control;
use crate::error::{Error, Result};

const CACHE_SUFFIX: &str = ".jxstream";
const LOCK_SUFFIX: &str = ".jxstream.lock";
const GENERATION_PREFIX: &str = "v1-";
pub(super) const MERGED: &str = "merged.tmp";
pub(super) const REMUXED: &str = "remux.mp4";
pub(super) const RECORD_HEADER_LEN: usize = 8 + 32;
const BUFFER_LEN: usize = 64 * 1024;

pub(super) struct StreamCache {
    pub(super) output: PathBuf,
    root: PathBuf,
    // Hold the lock through publication and cleanup.
    _lock: OutputLock,
}

impl StreamCache {
    pub(super) fn acquire(output: &Path) -> Result<Self> {
        let filename = output
            .file_name()
            .ok_or_else(|| Error::other("stream output has no filename"))?;
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let output = fs::canonicalize(parent)?.join(filename);
        let root = append_suffix(&output, CACHE_SUFFIX);
        let lock = OutputLock::acquire(append_suffix(&output, LOCK_SUFFIX))?;
        Ok(Self {
            output,
            root,
            _lock: lock,
        })
    }

    pub(super) fn prepare(&self, identity: &str) -> Result<PathBuf> {
        let path = self.root.join(format!("{GENERATION_PREFIX}{identity}"));
        let existing = self.generation()?;
        if let Some(generation) = &existing {
            validate_entries(generation)?;
            if generation != &path {
                remove_generation(generation)?;
            }
        } else if metadata(&self.root)?.is_none() {
            create_directory(&self.root)?;
        }
        if existing.as_ref() != Some(&path) {
            create_directory(&path)?;
        }
        sync_directory(&self.root)?;
        sync_directory(self.parent())?;
        Ok(path)
    }

    pub(super) fn cleanup(&self) -> Result<()> {
        if let Some(generation) = self.generation()? {
            validate_entries(&generation)?;
            remove_generation(&generation)?;
            fs::remove_dir(&self.root)?;
            sync_directory(self.parent())?;
        }
        Ok(())
    }

    pub(super) fn parent(&self) -> &Path {
        self.output.parent().expect("canonical output has a parent")
    }

    pub(super) fn check_generation(&self, generation: &Path) -> Result<()> {
        require_directory(&fs::symlink_metadata(&self.root)?)?;
        require_directory(&fs::symlink_metadata(generation)?)
    }

    fn generation(&self) -> Result<Option<PathBuf>> {
        let Some(root) = metadata(&self.root)? else {
            return Ok(None);
        };
        require_directory(&root)?;
        let mut entries = fs::read_dir(&self.root)?;
        let Some(entry) = entries.next().transpose()? else {
            return Ok(None);
        };
        let name = entry.file_name();
        let valid = name
            .to_str()
            .and_then(|name| name.strip_prefix(GENERATION_PREFIX))
            .is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            });
        if !valid || entries.next().transpose()?.is_some() {
            return Err(unsafe_cache());
        }
        let path = entry.path();
        require_directory(&fs::symlink_metadata(&path)?)?;
        Ok(Some(path))
    }
}

pub(super) fn segment_path(generation: &Path, index: usize) -> PathBuf {
    generation.join(format!("{index}.seg"))
}

pub(super) fn scan(
    generation: &Path,
    segment_count: usize,
    control: &Control,
) -> Result<(Vec<usize>, u64)> {
    let mut missing = Vec::new();
    let mut resumed = 0;
    let mut buffer = vec![0; BUFFER_LEN];
    for index in 0..segment_count {
        check_cancelled(control)?;
        match read_segment(&segment_path(generation, index), &mut buffer, None, control)? {
            Some((length, _)) => resumed += length,
            None => missing.push(index),
        }
    }
    Ok((missing, resumed))
}

pub(super) fn merge(
    generation: &Path,
    segment_count: usize,
    control: &Control,
) -> Result<(u64, bool)> {
    check_cancelled(control)?;
    let path = generation.join(MERGED);
    let mut output = fresh_file(&path)?;
    let mut buffer = vec![0; BUFFER_LEN];
    let mut total = 0;
    let mut raw_stream = false;
    for index in 0..segment_count {
        check_cancelled(control)?;
        let (length, first) = read_segment(
            &segment_path(generation, index),
            &mut buffer,
            Some(&mut output),
            control,
        )?
        .ok_or(Error::InvalidState(
            "stream cache segment changed during merge".into(),
        ))?;
        total += length;
        if index == 0 {
            raw_stream = first == Some(0x47);
        }
    }
    output.flush()?;
    output.sync_all()?;
    Ok((total, raw_stream))
}

fn read_segment(
    path: &Path,
    buffer: &mut [u8],
    mut output: Option<&mut File>,
    control: &Control,
) -> Result<Option<(u64, Option<u8>)>> {
    let Some(mut file) = open_record(path, false)? else {
        return Ok(None);
    };
    let mut header = [0; RECORD_HEADER_LEN];
    match file.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let length = u64::from_le_bytes(header[..8].try_into().expect("record length field"));
    if file.metadata()?.len().checked_sub(RECORD_HEADER_LEN as u64) != Some(length) {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut first = None;
    let mut remaining = length;
    while remaining > 0 {
        check_cancelled(control)?;
        let limit = remaining.min(buffer.len() as u64) as usize;
        let count = file.read(&mut buffer[..limit])?;
        if count == 0 {
            return Ok(None);
        }
        first.get_or_insert(buffer[0]);
        let chunk = &buffer[..count];
        hash.update(chunk);
        if let Some(output) = output.as_deref_mut() {
            output.write_all(chunk)?;
        }
        remaining -= count as u64;
    }
    if Sha256::finalize(hash)[..] != header[8..] || file.read(&mut buffer[..1])? != 0 {
        return Ok(None);
    }
    Ok(Some((length, first)))
}

pub(super) fn fresh_file(path: &Path) -> Result<File> {
    remove_regular_file(path)?;
    Ok(OpenOptions::new().write(true).create_new(true).open(path)?)
}

pub(super) fn sync_record(path: &Path) -> Result<()> {
    let file = open_record(path, true)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "stream staging file is missing"))?;
    file.sync_all()?;
    Ok(())
}

pub(super) fn check_regular_file(path: &Path) -> Result<()> {
    require_regular_file(&fs::symlink_metadata(path)?)
}

fn open_record(path: &Path, write: bool) -> Result<Option<File>> {
    let Some(metadata) = metadata(path)? else {
        return Ok(None);
    };
    require_regular_file(&metadata)?;
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    no_follow(&mut options);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    require_regular_file(&file.metadata()?)?;
    Ok(Some(file))
}

pub(super) fn check_cancelled(control: &Control) -> Result<()> {
    if control.is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

pub(super) fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?
            .sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn validate_entries(generation: &Path) -> Result<()> {
    for entry in fs::read_dir(generation)? {
        let entry = entry?;
        validate_entry(&entry)?;
    }
    Ok(())
}

fn validate_entry(entry: &fs::DirEntry) -> Result<()> {
    let name = entry.file_name();
    let owned = name.to_str().is_some_and(|name| {
        matches!(name, MERGED | REMUXED)
            || name
                .strip_suffix(".seg")
                .and_then(|index| index.parse::<usize>().ok())
                .is_some_and(|index| name == format!("{index}.seg"))
    });
    if !owned {
        return Err(unsafe_cache());
    }
    require_regular_file(&fs::symlink_metadata(entry.path())?)
}

fn remove_generation(generation: &Path) -> Result<()> {
    for entry in fs::read_dir(generation)? {
        let entry = entry?;
        validate_entry(&entry)?;
        fs::remove_file(entry.path())?;
    }
    fs::remove_dir(generation)?;
    Ok(())
}

fn remove_regular_file(path: &Path) -> Result<()> {
    if let Some(metadata) = metadata(path)? {
        require_regular_file(&metadata)?;
        fs::remove_file(path)?;
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn create_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(path)?;
    Ok(())
}

fn require_directory(metadata: &Metadata) -> Result<()> {
    if !metadata.is_dir() || is_link(metadata) {
        return Err(unsafe_cache());
    }
    Ok(())
}

fn require_regular_file(metadata: &Metadata) -> Result<()> {
    if !metadata.is_file() || is_link(metadata) {
        return Err(unsafe_cache());
    }
    Ok(())
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn unsafe_cache() -> Error {
    Error::UnsafeResume("unexpected entry in stream cache")
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn no_follow(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
}

struct OutputLock {
    path: PathBuf,
    file: File,
}

impl OutputLock {
    fn acquire(path: PathBuf) -> Result<Self> {
        let file = lock_output(&path)?;
        Ok(Self { path, file })
    }
}

impl Drop for OutputLock {
    fn drop(&mut self) {
        if let Err(error) = remove_lock(&self.file, &self.path) {
            tracing::warn!(path = ?self.path, %error, "stream lock cleanup failed");
        }
        // The file closes after this method returns.
    }
}

fn lock_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    no_follow(&mut options);
    options
}

fn require_empty_lock(metadata: &Metadata) -> Result<()> {
    require_regular_file(metadata)?;
    if metadata.len() != 0 {
        return Err(unsafe_cache());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() > 1 {
            return Err(unsafe_cache());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn lock_output(path: &Path) -> Result<File> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE,
    };

    if let Some(metadata) = metadata(path)? {
        require_empty_lock(&metadata)?;
    }
    let access = GENERIC_READ.0 | GENERIC_WRITE.0;
    let mut options = lock_options();
    options.share_mode(0).access_mode(access | DELETE.0);
    let file = match options.open(path) {
        // Keep the exclusive lock usable when the directory allows writing
        // the lock but denies deletion. Drop will report any cleanup failure.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            options.access_mode(access).open(path)?
        }
        result => result?,
    };
    require_empty_lock(&file.metadata()?)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file owns this handle and info is a writable output buffer.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xffff))?;
    if info.nNumberOfLinks != 1 {
        return Err(unsafe_cache());
    }
    Ok(file)
}

#[cfg(windows)]
fn remove_lock(file: &File, _path: &Path) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{BOOLEAN, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };

    let disposition = FILE_DISPOSITION_INFO {
        DeleteFile: BOOLEAN(1),
    };
    // SAFETY: The exclusive file handle and correctly sized buffer are live
    // throughout the call. The system deletes this file when the handle closes.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xffff))?;
    Ok(())
}

#[cfg(unix)]
fn lock_output(path: &Path) -> Result<File> {
    let options = lock_options();
    for _ in 0..8 {
        if let Some(metadata) = metadata(path)? {
            require_empty_lock(&metadata)?;
        }
        let file = match options.open(path) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            result => result?,
        };
        let locked = try_lock(&file);
        let opened = file.metadata()?;
        // A previous holder may have unlinked this inode before we locked it.
        // Reopen the path even if a contender still holds the stale inode.
        let Some(current) = metadata(path)? else {
            continue;
        };
        if !same_inode(&opened, &current) {
            continue;
        }
        match locked {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        }
        require_empty_lock(&current)?;
        return Ok(file);
    }
    Err(io::Error::new(io::ErrorKind::WouldBlock, "stream lock path kept changing").into())
}

#[cfg(unix)]
fn try_lock(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    #[cfg(not(target_os = "android"))]
    // SAFETY: The descriptor is valid for the lifetime of the borrowed file.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    #[cfg(target_os = "android")]
    let result = {
        // Android emulated storage may reject flock. OFD locks are also released
        // when this descriptor closes and conflict with opens in this process.
        let lock = libc::flock64 {
            l_type: libc::F_WRLCK as _,
            l_whence: libc::SEEK_SET as _,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        // SAFETY: Both the borrowed descriptor and lock struct are live.
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) }
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn remove_lock(file: &File, path: &Path) -> Result<()> {
    let opened = file.metadata()?;
    let Some(current) = metadata(path)? else {
        return Ok(());
    };
    if !same_inode(&opened, &current) {
        return Err(unsafe_cache());
    }
    require_empty_lock(&current)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn same_inode(opened: &Metadata, current: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    opened.dev() == current.dev() && opened.ino() == current.ino()
}

pub(super) async fn disk<T: Send + 'static>(
    cache: &Arc<StreamCache>,
    work: impl FnOnce(&StreamCache) -> Result<T> + Send + 'static,
) -> Result<T> {
    let cache = Arc::clone(cache);
    tokio::task::spawn_blocking(move || work(&cache))
        .await
        .map_err(Error::other)?
}
