use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

// Pins match scripts/video-sidecars.lock.json. ffprobe ships with ffmpeg.
/// Pinned and minimum yt-dlp release.
pub const YTDLP_PINNED_VERSION: SidecarVersion = SidecarVersion(2026, 11, 23);
/// Pinned and minimum FFmpeg and ffprobe release.
pub const FFMPEG_PINNED_VERSION: SidecarVersion = SidecarVersion(9, 1, 0);

const CAPTURE_LIMIT: u64 = 16 * 1024;

/// An ordered release tuple: year, month, day for yt-dlp and major, minor,
/// patch for FFmpeg and ffprobe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SidecarVersion(pub u32, pub u32, pub u32);

/// Tool whose candidate path or version banner is being checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarTool {
    /// yt-dlp resolver.
    YtDlp,
    /// FFmpeg media processor.
    Ffmpeg,
    /// ffprobe container and stream inspector.
    Ffprobe,
}

impl SidecarTool {
    /// Executable name as shown to the user.
    pub fn name(self) -> &'static str {
        match self {
            Self::YtDlp => "yt-dlp",
            Self::Ffmpeg => "ffmpeg",
            Self::Ffprobe => "ffprobe",
        }
    }

    /// Bundled release, which currently serves as the supported minimum.
    pub fn pinned_version(self) -> SidecarVersion {
        match self {
            Self::YtDlp => YTDLP_PINNED_VERSION,
            Self::Ffmpeg | Self::Ffprobe => FFMPEG_PINNED_VERSION,
        }
    }

    fn display_version(self, SidecarVersion(major, minor, patch): SidecarVersion) -> String {
        match self {
            Self::YtDlp => format!("{major:04}.{minor:02}.{patch:02}"),
            _ if patch == 0 => format!("{major}.{minor}"),
            _ => format!("{major}.{minor}.{patch}"),
        }
    }

    fn version_arg(self) -> &'static str {
        match self {
            Self::YtDlp => "--version",
            Self::Ffmpeg | Self::Ffprobe => "-version",
        }
    }
}

/// Result of version classification or an executable check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarStatus {
    /// The executable matches the pin.
    Ok(SidecarVersion),
    /// The explicit candidate path was absent.
    Missing,
    /// The candidate was not a runnable file.
    NotExecutable,
    /// Starting the command, reading its output, or its exit status failed.
    FailedToRun,
    /// The version command exceeded the deadline and was stopped.
    TimedOut,
    /// The banner did not identify a supported release version.
    UnparsableVersion,
    /// The executable is older than the supported minimum.
    TooOld(SidecarVersion),
    /// Informational: the executable is newer than the bundled release.
    NewerThanPinned(SidecarVersion),
}

impl SidecarStatus {
    /// Render a diagnostic naming the tool without including raw output or paths.
    pub fn message(self, tool: SidecarTool) -> String {
        let name = tool.name();
        let pin = tool.display_version(tool.pinned_version());
        let problem = match self {
            Self::Ok(version) => {
                return format!("{name} {} is ready.", tool.display_version(version))
            }
            Self::NewerThanPinned(version) => {
                return format!(
                    "{name} {} is newer than the pinned version {pin}.",
                    tool.display_version(version)
                );
            }
            Self::Missing => format!("{name} is missing."),
            Self::NotExecutable => format!("{name} is not executable."),
            Self::FailedToRun => format!("The {name} version check failed."),
            Self::TimedOut => format!("The {name} version check timed out."),
            Self::UnparsableVersion => format!("Could not read the {name} release version."),
            Self::TooOld(version) => format!(
                "{name} {} is outdated. Version {pin} or later is required.",
                tool.display_version(version)
            ),
        };
        format!("{problem} Repair Fetchlumo's video sidecars, then retry.")
    }
}

/// Parse a release from the first banner line. yt-dlp uses `YYYY.MM.DD`.
/// FFmpeg tools accept a `tool version` banner or a bare release token, with
/// optional `n` prefix, patch number, and distributor build suffix.
pub fn parse_version(tool: SidecarTool, output: &str) -> Option<SidecarVersion> {
    let first = output.lines().next()?.trim();
    if tool == SidecarTool::YtDlp {
        return parse_date(first);
    }
    let mut words = first.split_ascii_whitespace();
    let name = words.next()?;
    let token = if name == tool.name() {
        if words.next()? != "version" {
            return None;
        }
        words.next()?
    } else {
        name
    };
    let release = token.strip_prefix('n').unwrap_or(token);
    let release = release.split(['-', '+']).next()?;
    let mut parts = release.split('.');
    let major = decimal(parts.next()?)?;
    let minor = decimal(parts.next()?)?;
    let patch = parts.next().map_or(Some(0), decimal)?;
    parts
        .next()
        .is_none()
        .then_some(SidecarVersion(major, minor, patch))
}

fn decimal(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn parse_date(date: &str) -> Option<SidecarVersion> {
    let mut parts = date.split('.');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if year.len() != 4 || month.len() != 2 || day.len() != 2 || parts.next().is_some() {
        return None;
    }
    let (year, month, day) = (decimal(year)?, decimal(month)?, decimal(day)?);
    let days_in_month = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    (year != 0 && (1..=days_in_month).contains(&day)).then_some(SidecarVersion(year, month, day))
}

/// Classify a banner against the supported minimum and bundled release.
pub fn check_version(tool: SidecarTool, output: &str) -> SidecarStatus {
    let Some(found) = parse_version(tool, output) else {
        return SidecarStatus::UnparsableVersion;
    };
    match found.cmp(&tool.pinned_version()) {
        std::cmp::Ordering::Less => SidecarStatus::TooOld(found),
        std::cmp::Ordering::Equal => SidecarStatus::Ok(found),
        std::cmp::Ordering::Greater => SidecarStatus::NewerThanPinned(found),
    }
}

/// Run a version check on an explicit candidate path using a Tokio runtime.
/// The supplied timeout covers waiting and pipe reads, with a fixed capture
/// limit per stream. Dropping the future also requests termination of the
/// direct child. Candidate selection and installation belong to the caller.
pub async fn detect_sidecar(
    tool: SidecarTool,
    candidate: &Path,
    timeout: Duration,
) -> SidecarStatus {
    let path = match candidate.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return SidecarStatus::Missing,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return SidecarStatus::NotExecutable
        }
        Err(_) => return SidecarStatus::FailedToRun,
    };
    if !path.is_file() {
        return SidecarStatus::NotExecutable;
    }
    // Windows may invoke batch files through cmd.exe, even through Command.
    #[cfg(windows)]
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return SidecarStatus::NotExecutable;
    }
    let mut command = Command::new(path);
    command.arg(tool.version_arg());
    classify_output(tool, run_version(command, timeout).await)
}

fn classify_output(tool: SidecarTool, result: Result<Capture, SidecarStatus>) -> SidecarStatus {
    match result {
        Ok((exit, stdout, stderr)) if exit.success() => {
            let banner = if stdout.iter().all(u8::is_ascii_whitespace) {
                &stderr
            } else {
                &stdout
            };
            check_version(tool, &String::from_utf8_lossy(banner))
        }
        Ok(_) => SidecarStatus::FailedToRun,
        Err(status) => status,
    }
}

type Capture = (ExitStatus, Vec<u8>, Vec<u8>);

async fn run_version(mut command: Command, timeout: Duration) -> Result<Capture, SidecarStatus> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut command = tokio::process::Command::from(command);
    let mut child = command.kill_on_drop(true).spawn().map_err(|error| {
        if error.kind() == io::ErrorKind::PermissionDenied {
            SidecarStatus::NotExecutable
        } else {
            SidecarStatus::FailedToRun
        }
    })?;
    let stdout = child.stdout.take().expect("stdout configured as a pipe");
    let stderr = child.stderr.take().expect("stderr configured as a pipe");
    let result = tokio::time::timeout(timeout, async {
        tokio::try_join!(child.wait(), capture(stdout), capture(stderr))
    })
    .await;
    let status = match result {
        Ok(Ok(output)) => return Ok(output),
        Ok(Err(_)) => SidecarStatus::FailedToRun,
        Err(_) => SidecarStatus::TimedOut,
    };
    // Reap the child even if it already exited before the kill request.
    let _ = child.start_kill();
    let _ = child.wait().await;
    Err(status)
}

async fn capture(pipe: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity((CAPTURE_LIMIT + 1) as usize);
    pipe.take(CAPTURE_LIMIT + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > CAPTURE_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "sidecar version output exceeded the capture limit",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn parses_release_banners_and_classifies_against_pins() {
        use SidecarTool::{Ffmpeg, Ffprobe, YtDlp};

        assert_eq!(
            check_version(YtDlp, "2026.11.23\r\n"),
            SidecarStatus::Ok(YTDLP_PINNED_VERSION)
        );
        assert_eq!(
            check_version(YtDlp, "2026.02.29"),
            SidecarStatus::UnparsableVersion
        );
        assert_eq!(
            check_version(YtDlp, "2026.09.30"),
            SidecarStatus::TooOld(SidecarVersion(2026, 9, 30))
        );
        assert_eq!(
            check_version(YtDlp, "2027.01.01"),
            SidecarStatus::NewerThanPinned(SidecarVersion(2027, 1, 1))
        );
        assert_eq!(
            check_version(
                Ffmpeg,
                "ffmpeg version 9.1-essentials_build-example Copyright...\nother lines"
            ),
            SidecarStatus::Ok(FFMPEG_PINNED_VERSION)
        );
        assert_eq!(
            check_version(Ffprobe, "ffprobe version n7.1 Copyright..."),
            SidecarStatus::TooOld(SidecarVersion(7, 1, 0))
        );
        assert_eq!(
            parse_version(Ffmpeg, "7.1.1"),
            Some(SidecarVersion(7, 1, 1))
        );
        assert_eq!(
            check_version(Ffmpeg, "9.1.1"),
            SidecarStatus::NewerThanPinned(SidecarVersion(9, 1, 1))
        );
        assert_eq!(
            check_version(Ffmpeg, "ffmpeg version N-333-g123"),
            SidecarStatus::UnparsableVersion
        );
        assert_eq!(
            check_version(Ffprobe, "ffmpeg version 9.1"),
            SidecarStatus::UnparsableVersion
        );
        let message = SidecarStatus::Missing.message(Ffprobe);
        assert!(
            message.contains("ffprobe") && message.contains("Repair Fetchlumo's video sidecars")
        );
    }

    #[test]
    #[ignore = "spawned in isolation by the version command tests"]
    fn version_child() {
        match std::env::var("FETCHLUMO_MEDIA_VERSION_FIXTURE").as_deref() {
            Ok("banner") => println!("ffmpeg version 9.1-essentials_build-fixture"),
            Ok("large") => {
                std::io::stderr()
                    .write_all(&vec![b'x'; 2 * CAPTURE_LIMIT as usize])
                    .unwrap();
            }
            Ok("sleep") => std::thread::sleep(Duration::from_secs(15)),
            _ => {}
        }
    }

    fn fixture(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "media::sidecar::tests::version_child",
            "--ignored",
            "--nocapture",
        ]);
        command.env("FETCHLUMO_MEDIA_VERSION_FIXTURE", mode);
        command
    }

    #[tokio::test]
    async fn version_command_captures_limits_and_times_out() {
        let (exit, stdout, _) = run_version(fixture("banner"), Duration::from_secs(5))
            .await
            .unwrap();
        assert!(exit.success());
        let stdout = String::from_utf8(stdout).unwrap();
        let banner = stdout
            .lines()
            .find(|line| line.starts_with("ffmpeg version"))
            .unwrap();
        assert_eq!(
            check_version(SidecarTool::Ffmpeg, banner),
            SidecarStatus::Ok(FFMPEG_PINNED_VERSION)
        );
        assert_eq!(
            run_version(fixture("large"), Duration::from_secs(5))
                .await
                .unwrap_err(),
            SidecarStatus::FailedToRun
        );
        assert_eq!(
            run_version(fixture("sleep"), Duration::from_millis(200))
                .await
                .unwrap_err(),
            SidecarStatus::TimedOut
        );
    }

    #[tokio::test]
    async fn detection_checks_an_explicit_path() {
        let directory = tempfile::tempdir().unwrap();
        let candidate = directory.path().join("candidate with spaces");
        let timeout = Duration::from_secs(5);
        assert_eq!(
            detect_sidecar(SidecarTool::YtDlp, &candidate, timeout).await,
            SidecarStatus::Missing
        );
        std::fs::write(
            &candidate,
            b"#!/bin/sh\n[ \"$1\" = --version ] || exit 1\nprintf '%s\\n' 2026.11.23 >&2\n",
        )
        .unwrap();
        assert_eq!(
            detect_sidecar(SidecarTool::YtDlp, &candidate, timeout).await,
            SidecarStatus::NotExecutable
        );
        #[cfg(all(unix, not(target_os = "android")))]
        {
            use std::os::unix::fs::PermissionsExt;

            std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(
                detect_sidecar(SidecarTool::YtDlp, &candidate, timeout).await,
                SidecarStatus::Ok(YTDLP_PINNED_VERSION)
            );
            assert_eq!(
                detect_sidecar(SidecarTool::Ffmpeg, &candidate, timeout).await,
                SidecarStatus::FailedToRun
            );
        }
    }
}
