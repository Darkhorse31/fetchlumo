use std::sync::OnceLock;

use regex::Regex;

/// Protection signals found in a source manifest or resolver diagnostic.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protection {
    /// No protection signal was found. This does not establish authorization.
    #[default]
    Clear,
    /// HLS AES-128 encryption with the identity key format.
    EncryptedAes128,
    /// DRM, an unknown encryption scheme, or an ambiguous protection signal.
    Drm,
}

/// Inspect HLS media and session keys, without fetching or decoding keys.
/// The media job refuses both encrypted classes. Inspect each selected media
/// playlist as well as its master, since protection can be declared in either.
pub fn classify_hls(playlist: &str) -> Protection {
    playlist
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (tag, attrs) = line.split_once(':').unwrap_or((line, ""));
            match tag.trim_end() {
                "#EXT-X-KEY" | "#EXT-X-SESSION-KEY" => {
                    Some(classify_hls_key(attrs).unwrap_or(Protection::Drm))
                }
                _ => None,
            }
        })
        .max()
        .unwrap_or_default()
}

fn classify_hls_key(mut attributes: &str) -> Option<Protection> {
    let mut method = None;
    let mut key_format = None;
    loop {
        let (name, tail) = attributes.split_once('=')?;
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return None;
        }
        let tail = tail.trim_start();
        let (value, tail) = if let Some(quoted) = tail.strip_prefix('"') {
            quoted.split_once('"')?
        } else {
            let end = tail.find(',').unwrap_or(tail.len());
            tail.split_at(end)
        };
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let field = match name {
            "METHOD" => Some(&mut method),
            "KEYFORMAT" => Some(&mut key_format),
            _ => None,
        };
        if field.is_some_and(|field| field.replace(value).is_some()) {
            return None;
        }
        let tail = tail.trim_start();
        if tail.is_empty() {
            break;
        }
        attributes = tail.strip_prefix(',')?;
    }
    Some(match (method?, key_format.unwrap_or("identity")) {
        ("NONE", "identity") => Protection::Clear,
        ("AES-128", "identity") => Protection::EncryptedAes128,
        _ => Protection::Drm,
    })
}

/// Inspect a DASH MPD for `ContentProtection` elements, including namespaced
/// ones. DTDs are treated as protected because declarations can conceal markup.
/// This scan never resolves XML entities or loads external resources.
pub fn classify_dash(mpd: &str) -> Protection {
    static TOKENS: OnceLock<Regex> = OnceLock::new();
    let tokens = TOKENS.get_or_init(|| {
        Regex::new(
            r"(?s)<!--.*?-->|<!\[CDATA\[.*?\]\]>|<\?.*?\?>|<!DOCTYPE\b|<(?:[^\s<>=/:]+:)?ContentProtection(?:[\s/>]|$)",
        )
        .expect("valid DASH protection regex")
    });
    if tokens.find_iter(mpd).any(|token| {
        let text = token.as_str();
        !text.starts_with("<!--") && !text.starts_with("<![CDATA[") && !text.starts_with("<?")
    }) {
        Protection::Drm
    } else {
        Protection::Clear
    }
}

/// Classify a yt-dlp diagnostic with a standalone `DRM` marker. Only the
/// classification should be logged or persisted, since stderr can contain URLs.
pub fn classify_ytdlp_stderr(stderr: &str) -> Protection {
    if stderr
        .split(|character: char| !character.is_ascii_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("drm"))
    {
        Protection::Drm
    } else {
        Protection::Clear
    }
}
