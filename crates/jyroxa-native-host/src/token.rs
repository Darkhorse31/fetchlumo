//! Per-installation credential used by the desktop and the native host.

use std::io::{self, Read, Write};
use std::path::Path;

use rand::rngs::OsRng;
use rand::RngCore;

const PREFIX: &str = "v2.";
const TOKEN_BYTES: usize = 32;

pub(crate) fn read(path: &Path) -> io::Result<Option<String>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::with_capacity(PREFIX.len() + TOKEN_BYTES * 2 + 1);
    file.take((PREFIX.len() + TOKEN_BYTES * 2 + 1) as u64)
        .read_to_end(&mut bytes)?;
    let valid = bytes.strip_prefix(PREFIX.as_bytes()).is_some_and(|secret| {
        secret.len() == TOKEN_BYTES * 2
            && secret
                .iter()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
    });
    Ok(valid.then(|| String::from_utf8(bytes).expect("validated ASCII credential")))
}

pub(crate) fn ensure(path: &Path) -> io::Result<String> {
    if let Some(token) = read(path)? {
        return Ok(token);
    }
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "browser credential needs a directory",
        )
    })?;
    std::fs::create_dir_all(parent)?;
    #[cfg(windows)]
    let _lock = exclusive_writer(parent)?;
    #[cfg(not(windows))]
    let _lock = {
        static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        WRITE_LOCK.lock().expect("browser credential lock")
    };
    if let Some(token) = read(path)? {
        return Ok(token);
    }

    let mut random = [0; TOKEN_BYTES];
    OsRng
        .try_fill_bytes(&mut random)
        .map_err(|error| io::Error::other(error.to_string()))?;
    let mut token = String::from(PREFIX);
    use std::fmt::Write as _;
    for byte in random {
        write!(&mut token, "{byte:02x}").expect("write to string");
    }

    let mut candidate = tempfile::Builder::new()
        .prefix(".browser-token-")
        .tempfile_in(parent)?;
    #[cfg(windows)]
    crate::pipe_security::protect_token_file(candidate.path())?;
    candidate.write_all(token.as_bytes())?;
    candidate.as_file().sync_all()?;
    candidate.persist(path).map_err(|error| error.error)?;
    Ok(token)
}

#[cfg(windows)]
fn exclusive_writer(parent: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut options = std::fs::OpenOptions::new();
    options
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0);
    let lock = parent.join("browser-token.lock");
    loop {
        match options.open(&lock) {
            Err(error) if error.raw_os_error() == Some(32) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_credential_is_rotated_once() {
        let dir = tempfile::tempdir().unwrap();
        let first_path = dir.path().join("first");
        std::fs::write(&first_path, "legacy-time-based-token").unwrap();
        assert!(read(&first_path).unwrap().is_none());
        let first = ensure(&first_path).unwrap();
        let second = ensure(&dir.path().join("second")).unwrap();
        assert!(first != second);
        assert!(read(&first_path).unwrap() == Some(first.clone()));
        assert!(ensure(&first_path).unwrap() == first);
    }

    #[test]
    fn concurrent_installations_reuse_one_credential() {
        let dir = tempfile::tempdir().unwrap();
        let path = &dir.path().join("token");
        let ready = &std::sync::Barrier::new(6);
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        ready.wait();
                        ensure(path).unwrap()
                    })
                })
                .collect();
            let tokens: Vec<_> = threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect();
            assert!(tokens.iter().all(|token| *token == tokens[0]));
        });
    }
}
