//! Error types for Jyroxa core.

use std::{borrow::Cow, fmt};

/// The result type used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// All errors that the engine and LinkGrabber can produce.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP error: {0}")]
    Http(#[source] reqwest::Error),

    #[error("URL parse error: {0}")]
    Url(#[from] url::ParseError),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("download checkpoint could not be persisted; partial data was preserved: {0}")]
    Checkpoint(#[source] Box<Error>),

    #[error("saved download progress is invalid ({0}); existing file was preserved")]
    InvalidState(Cow<'static, str>),

    #[error("cannot safely resume this download ({0}); existing data was preserved")]
    UnsafeResume(&'static str),

    #[error("unsafe download response ({0}); partial data was preserved")]
    InvalidResponse(&'static str),

    #[error("no usable URL was provided")]
    NoUrl,

    #[error("server returned HTTP status {0}")]
    Status(u16),

    #[error("server does not support range requests and the size is unknown")]
    NoRangeSupport,

    #[error("checksum mismatch ({algo}): expected {expected}, computed {actual}")]
    Checksum {
        algo: &'static str,
        expected: String,
        actual: String,
    },

    #[error("all mirrors failed")]
    AllMirrorsFailed,

    #[error("download was cancelled")]
    Cancelled,

    #[error("link expired ({status}) and no refresher produced a fresh URL")]
    LinkExpired { status: u16 },

    #[error("download source changed or could not be verified; partial data was preserved")]
    ValidatorChanged,

    #[error("server ignored byte ranges; falling back to single-connection download")]
    RangeIgnored,

    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn other(msg: impl fmt::Display) -> Self {
        Error::Other(msg.to_string())
    }
}

// reqwest errors may contain a full signed URL. Keep the error category and
// source chain while dropping the request URL before exposing diagnostics.
impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

/// Remove credentials and signed query strings from diagnostic URLs.
pub(crate) fn redact_url(value: &str) -> String {
    let Ok(mut url) = url::Url::parse(value) else {
        return "[unavailable source]".into();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return format!("{}:[redacted]", url.scheme());
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_remove_sensitive_url_fields() {
        assert_eq!(
            redact_url("https://user:password@example.invalid/file?token=fixture-secret#fragment"),
            "https://example.invalid/file"
        );
    }

    #[tokio::test]
    async fn http_error_does_not_include_signed_url() {
        // The local closed port makes this a deterministic transport failure.
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        drop(server);
        let error = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}/file?token=fixture-secret"))
            .send()
            .await
            .unwrap_err();
        let error = Error::from(error);
        assert!(!error.to_string().contains("fixture-secret"));
        assert!(!format!("{error:?}").contains("fixture-secret"));
    }
}
