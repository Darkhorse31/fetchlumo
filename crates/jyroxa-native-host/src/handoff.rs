//! Browser → native host → desktop handoff messages.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExtensionMessage {
    Ping,
    Handoff(BrowserHandoff),
    CaptureV1(CaptureRequest),
    GetSettings,
    SetSilentAdd { silent_add: bool },
    GrabLinks { html: String, page_url: String },
    DownloadUrl(BrowserHandoff),
    ProbeVideoFormats { page_url: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserHandoff {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_url: Option<String>,
    /// When true, `url` is a watch/page URL and the desktop app should resolve formats (yt-dlp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_page: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PipeEnvelope {
    pub token: String,
    #[serde(flatten)]
    pub message: PipeMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PipeMessage {
    Handoff(BrowserHandoff),
    CaptureV1(CaptureRequest),
    Ping,
    GetSettings,
    SetSilentAdd { silent_add: bool },
    GrabLinks { html: String, page_url: String },
    ProbeVideoFormats { page_url: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureRequest {
    pub request_id: String,
    #[serde(flatten)]
    pub action: CaptureAction,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum CaptureAction {
    Prepare { source: CaptureSource },
    Status,
    Arm,
    Commit,
    Abort,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CaptureSource {
    pub url: String,
    pub filename: String,
    pub browser_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<u64>,
}

impl CaptureSource {
    pub fn download_url(&self) -> &str {
        self.final_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(self.url.as_str())
    }
}

pub fn is_capture_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Debug, Error)]
pub enum HandoffError {
    #[error("missing url")]
    MissingUrl,
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

impl BrowserHandoff {
    pub fn validate(&self) -> Result<(), HandoffError> {
        let u = self.url.trim();
        let valid = url::Url::parse(u)
            .ok()
            .is_some_and(|parsed| match parsed.scheme() {
                "http" | "https" => parsed.host_str().is_some(),
                "magnet" => parsed.query_pairs().any(|(key, value)| {
                    key == "xt"
                        && value.strip_prefix("urn:btih:").is_some_and(|hash| {
                            hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                }),
                "file" => parsed.to_file_path().ok().is_some_and(|path| {
                    path.is_file()
                        && path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
                }),
                _ => false,
            });
        if !valid {
            return Err(HandoffError::MissingUrl);
        }
        Ok(())
    }
}

pub fn parse_extension_message(raw: &serde_json::Value) -> Result<ExtensionMessage, HandoffError> {
    let msg: ExtensionMessage = serde_json::from_value(raw.clone())?;
    if let ExtensionMessage::Handoff(ref h) | ExtensionMessage::DownloadUrl(ref h) = msg {
        h.validate()?;
    }
    Ok(msg)
}

pub fn handoff_to_headers(h: &BrowserHandoff) -> Vec<(String, String)> {
    headers_from_parts(h.user_agent.as_deref(), h.referrer.as_deref(), h.cookies.as_deref())
}

pub fn capture_source_to_headers(source: &CaptureSource) -> Vec<(String, String)> {
    headers_from_parts(
        source.user_agent.as_deref(),
        source.referrer.as_deref(),
        source.cookies.as_deref(),
    )
}

fn headers_from_parts(
    user_agent: Option<&str>,
    referrer: Option<&str>,
    cookies: Option<&str>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(ua) = user_agent.filter(|s| !s.is_empty()) {
        out.push(("User-Agent".into(), ua.to_string()));
    }
    if let Some(r) = referrer.filter(|s| !s.is_empty()) {
        out.push(("Referer".into(), r.to_string()));
    }
    if let Some(c) = cookies.filter(|s| !s.is_empty()) {
        out.push(("Cookie".into(), c.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_handoff_json() {
        let raw = serde_json::json!({
            "type": "handoff",
            "url": "https://cdn.example/file.zip",
            "referrer": "https://example/",
            "cookies": "a=1",
            "user_agent": "Mozilla/5.0",
            "filename": "file.zip"
        });
        let msg = parse_extension_message(&raw).unwrap();
        match msg {
            ExtensionMessage::Handoff(h) => {
                assert_eq!(h.url, "https://cdn.example/file.zip");
                assert_eq!(h.filename.as_deref(), Some("file.zip"));
            }
            _ => panic!("expected handoff"),
        }
    }

    #[test]
    fn rejects_bad_url() {
        let raw = serde_json::json!({ "type": "handoff", "url": "ftp://x" });
        assert!(parse_extension_message(&raw).is_err());
    }

    #[test]
    fn accepts_magnet_handoff_and_rejects_invalid_hash() {
        let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
        assert!(
            parse_extension_message(&serde_json::json!({ "type": "handoff", "url": magnet }))
                .is_ok()
        );
        assert!(parse_extension_message(
            &serde_json::json!({ "type": "handoff", "url": "magnet:?xt=urn:btih:invalid" })
        )
        .is_err());
    }

    #[test]
    fn accepts_existing_torrent_file_handoff() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample + test.torrent");
        std::fs::write(&path, b"fixture").unwrap();
        let file = url::Url::from_file_path(&path).unwrap();
        assert!(parse_extension_message(
            &serde_json::json!({ "type": "handoff", "url": file.as_str() })
        )
        .is_ok());
        std::fs::remove_file(path).unwrap();
        assert!(parse_extension_message(
            &serde_json::json!({ "type": "handoff", "url": file.as_str() })
        )
        .is_err());
    }

    #[test]
    fn capture_source_accepts_legacy_fields_and_optional_handoff_metadata() {
        let legacy = serde_json::json!({
            "url": "https://cdn.example/file.zip",
            "filename": "file.zip",
            "browser_key": "a".repeat(64)
        });
        let old: CaptureSource = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.url, "https://cdn.example/file.zip");
        assert_eq!(old.final_url, None);
        assert_eq!(old.cookies, None);
        assert_eq!(old.file_size, None);

        let modern = serde_json::json!({
            "url": "https://example/start",
            "filename": "file.zip",
            "browser_key": "b".repeat(64),
            "final_url": "https://cdn.example/file.zip?sig=1",
            "referrer": "https://example/",
            "cookies": "sid=1",
            "user_agent": "Mozilla/5.0",
            "file_size": 4096
        });
        let source: CaptureSource = serde_json::from_value(modern).unwrap();
        assert_eq!(source.download_url(), "https://cdn.example/file.zip?sig=1");
        assert_eq!(
            capture_source_to_headers(&source),
            vec![
                ("User-Agent".into(), "Mozilla/5.0".into()),
                ("Referer".into(), "https://example/".into()),
                ("Cookie".into(), "sid=1".into()),
            ]
        );
    }

    #[test]
    fn pipe_envelope_round_trip() {
        let env = PipeEnvelope {
            token: "secret".into(),
            message: PipeMessage::Handoff(BrowserHandoff {
                url: "https://x/y".into(),
                referrer: None,
                cookies: None,
                user_agent: None,
                filename: Some("y".into()),
                page_url: None,
                video_page: None,
                format_id: None,
            }),
        };
        let text = serde_json::to_string(&env).unwrap();
        let back: PipeEnvelope = serde_json::from_str(&text).unwrap();
        assert_eq!(back, env);
    }
}
