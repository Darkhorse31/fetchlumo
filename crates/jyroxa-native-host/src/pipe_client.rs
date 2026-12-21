//! Forward native-messaging requests to the desktop app named pipe.

use crate::handoff::{PipeEnvelope, PipeMessage};
use serde_json::Value;
#[cfg(windows)]
use std::io::{BufRead, BufReader, Read, Write};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PipeError {
    #[error("desktop pipe not available: {0}")]
    Unavailable(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub fn forward_to_desktop(token: &str, message: PipeMessage) -> Result<Value, PipeError> {
    let envelope = PipeEnvelope {
        token: token.to_string(),
        message,
    };
    let payload = serde_json::to_string(&envelope)?;

    #[cfg(windows)]
    {
        use std::fs::OpenOptions;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(crate::handoff_pipe_name())
            .map_err(|e| PipeError::Unavailable(e.to_string()))?;
        file.write_all(payload.as_bytes())?;
        file.write_all(b"\n")?;
        file.flush()?;

        let mut response = Vec::new();
        BufReader::new(file.take(u64::from(crate::framing::MAX_NATIVE_MESSAGE_BYTES) + 1))
            .read_until(b'\n', &mut response)?;
        if response.last() != Some(&b'\n') {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "desktop response missing or incomplete",
            )
            .into());
        }
        Ok(serde_json::from_slice(&response)?)
    }

    #[cfg(not(windows))]
    {
        let _ = (token, payload);
        Err(PipeError::Unavailable("named pipe only on Windows".into()))
    }
}
