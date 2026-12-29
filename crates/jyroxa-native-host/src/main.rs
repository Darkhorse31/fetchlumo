//! Chrome / Edge / Firefox native messaging host entry point.

use jyroxa_native_host::framing::{read_json_frame, write_json_frame, FramingError};
#[cfg(windows)]
use jyroxa_native_host::handoff::{parse_extension_message, ExtensionMessage, PipeMessage};
#[cfg(windows)]
use jyroxa_native_host::pipe_client::{forward_to_desktop, PipeError};
use std::io::{self, Read, Write};
#[cfg(windows)]
use std::process::Stdio;

#[cfg(windows)]
fn read_install_token() -> Option<String> {
    jyroxa_native_host::integration::read_browser_token()
}

fn respond<W: Write>(w: &mut W, value: serde_json::Value) {
    let _ = write_json_frame(w, &value);
}

#[cfg(windows)]
fn try_launch_desktop() {
    if std::env::var("JYROXA_NATIVE_HOST_NO_LAUNCH").is_ok() {
        return;
    }
    let marker = jyroxa_native_host::integration::jyroxa_data_dir().join("desktop-exe.txt");
    let Ok(exe_text) = std::fs::read_to_string(&marker) else {
        return;
    };
    let exe = exe_text.trim();
    if exe.is_empty() {
        return;
    }
    let _ = std::process::Command::new(exe)
        .arg("--minimized")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(windows)]
fn extension_to_pipe(msg: ExtensionMessage) -> PipeMessage {
    match msg {
        ExtensionMessage::Ping => PipeMessage::Ping,
        ExtensionMessage::GetSettings => PipeMessage::GetSettings,
        ExtensionMessage::SetSilentAdd { silent_add } => PipeMessage::SetSilentAdd { silent_add },
        ExtensionMessage::GrabLinks { html, page_url } => PipeMessage::GrabLinks { html, page_url },
        ExtensionMessage::ProbeVideoFormats { page_url } => {
            PipeMessage::ProbeVideoFormats { page_url }
        }
        ExtensionMessage::Handoff(h) | ExtensionMessage::DownloadUrl(h) => PipeMessage::Handoff(h),
        ExtensionMessage::CaptureV1(request) => PipeMessage::CaptureV1(request),
    }
}

#[cfg(windows)]
fn handle_message(
    _stdin: &mut impl Read,
    stdout: &mut impl Write,
    raw: serde_json::Value,
) -> Result<(), FramingError> {
    let parsed = match parse_extension_message(&raw) {
        Ok(m) => m,
        Err(e) => {
            respond(
                stdout,
                serde_json::json!({ "ok": false, "error": e.to_string() }),
            );
            return Ok(());
        }
    };

    let Some(token) = read_install_token() else {
        respond(
            stdout,
            serde_json::json!({ "ok": false, "error": "native host not installed" }),
        );
        return Ok(());
    };

    let pipe_msg = extension_to_pipe(parsed);
    let mut result = forward_to_desktop(&token, pipe_msg.clone());

    if matches!(result, Err(PipeError::Unavailable(_))) {
        try_launch_desktop();
        std::thread::sleep(std::time::Duration::from_millis(800));
        result = forward_to_desktop(&token, pipe_msg);
    }

    match result {
        Ok(v) => respond(stdout, v),
        Err(e) => respond(
            stdout,
            serde_json::json!({ "ok": false, "error": e.to_string() }),
        ),
    }
    Ok(())
}

#[cfg(not(windows))]
fn handle_message(
    _stdin: &mut impl Read,
    stdout: &mut impl Write,
    _raw: serde_json::Value,
) -> Result<(), FramingError> {
    write_json_frame(
        stdout,
        &serde_json::json!({"ok": false, "error": "Browser handoff is only available on Windows"}),
    )
}

fn run_host_loop(stdin: &mut impl Read, stdout: &mut impl Write) {
    loop {
        let frame = read_json_frame(&mut *stdin);
        match frame {
            Ok(v) => {
                let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handle_message(&mut *stdin, &mut *stdout, v)
                }));
                match handled {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => break,
                    Err(_) => {
                        respond(
                            stdout,
                            serde_json::json!({
                                "ok": false,
                                "error": "native host internal error"
                            }),
                        );
                    }
                }
            }
            Err(FramingError::Io(e))
                if e.kind() == io::ErrorKind::UnexpectedEof
                    || e.kind() == io::ErrorKind::BrokenPipe =>
            {
                break;
            }
            Err(_) => break,
        }
    }
}

fn main() {
    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();
    let stdout = io::stdout();
    let mut stdout_lock = stdout.lock();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_host_loop(&mut stdin_lock, &mut stdout_lock);
    }));
}
