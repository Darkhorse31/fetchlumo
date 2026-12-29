# Fetchlumo

<img src="assets/brand/fetchlumo-svg-kit/fetchlumo-app-icon.svg" width="96" height="96" alt="Fetchlumo app icon" />

**Not just another download manager. A smarter way to manage downloads.**

Fetchlumo is a free, open-source download manager for Windows and Android, built on one Rust engine. It adapts its connections to server speed limits, shares the slow last part of a file so downloads don't drag at the end, and resumes safely after a crash.

[![Windows v0.1.15](https://img.shields.io/badge/Windows-v0.1.15-0f766e)](https://github.com/Darkhorse31/fetchlumo/releases/latest) [![Android preview](https://img.shields.io/badge/Android-v0.2.0--beta.1%20preview-0f766e)](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.2.0-beta.1) [![License: MIT](https://img.shields.io/badge/License-MIT-0f766e)](LICENSE)

[Website](https://darkhorse31.github.io/fetchlumo/) · [Download](https://github.com/Darkhorse31/fetchlumo/releases/latest) · [How it works](https://darkhorse31.github.io/fetchlumo/story/) · [Install guide](https://darkhorse31.github.io/fetchlumo/install.html) · [Privacy](https://darkhorse31.github.io/fetchlumo/privacy/)

Fetchlumo was formerly Jyroxa. Older stable release files still use that name.

![Fetchlumo Windows main window in light theme, with a download queue of example files](docs/screenshots/main-light.png)

## What makes it different

- **Adaptive connections.** Starts lean, adds connections when a server caps the speed of each one, and stops adding them when more wouldn't help.
- **Tail work-stealing.** A connection that finishes early takes the tail half of the slowest remaining range, so the lanes finish together.
- **Crash-safe resume.** Progress is checkpointed atomically to `.jxstate`, with the previous generation kept as `.jxstate.bak`.
- **Checksum verification.** Optional MD5/SHA-256 checks; a mismatched file is set aside as `<name>.checksum-mismatch` so a retry starts clean.
- **LinkGrabber and browser handoff.** Extract, filter and package links from pages or text; the browser extension sends downloads to the desktop app.
- **Free and open source.** MIT license, no ads.

## Download

| Platform | Get it |
| --- | --- |
| Windows (stable) | [v0.1.15 on GitHub Releases](https://github.com/Darkhorse31/fetchlumo/releases/latest) — NSIS installer and portable zip |
| Windows (preview) | [v0.2.0-beta.1 unsigned preview](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.2.0-beta.1) |
| Android | Stable v0.1.15 has no APK. The preview attaches a [debug-signed APK](https://github.com/Darkhorse31/fetchlumo/releases/download/v0.2.0-beta.1/Fetchlumo-v0.2.0-beta.1-com.fetchlumo.app-debug.apk) |
| Browser | Extension zip on the matching [GitHub release](https://github.com/Darkhorse31/fetchlumo/releases) |

> **Unsigned builds:** until code signing is active, Windows SmartScreen may show an "Unknown publisher" warning. Download only from the official GitHub releases and verify the file against the SHA256SUMS file attached to that release. Stable v0.1.15 uses `SHA256SUMS-0.1.15.txt`. The v0.2.0-beta.1 preview uses `SHA256SUMS.txt`. On Windows PowerShell: `Get-FileHash .\<file> -Algorithm SHA256`. If the checksum differs, do not run the file.

Before trying a v0.2 preview over a previous installation, read the [upgrade and recovery guide](docs/migration/UPGRADE.md).

## Features

### Engine (Rust)

- Adaptive multi-connection downloads with a throughput auto-tuner that tests wider counts and reverts unsuccessful trials
- HTTP/1.1 per-segment connections with work-stealing when ranges are supported
- 429/503 handling with `Retry-After` backoff and stall detection
- Resume after restart via `.jxstate` sidecars (reads legacy `.sgstate`)
- Multi-mirror racing, MD5/SHA-256 verification, global and per-download speed limiting
- LinkGrabber: extract, probe, filter, and package links from pages or text

### Desktop (Windows)

- Sidebar categories and filters, search and sort, bulk actions, context menu
- Keyboard shortcuts, drag-and-drop, LinkGrabber panel
- System tray, start with Windows, prevent sleep while downloading, auto-resume on launch
- Single-instance mutex, native notifications, light/dark themes
- NSIS installer and portable zip (includes redistributable `WebView2Loader.dll` from the [WebView2 SDK](https://developer.microsoft.com/microsoft-edge/webview2/))

### Android

Stable v0.1.15 does not attach an APK. The v0.2.0-beta.1 preview attaches a debug-signed APK for `com.fetchlumo.app.debug`. A release-signed stable APK is not published yet.

- Material 3 UI with dynamic color
- Foreground service notification with Pause All / Resume All actions
- Saved download history and a Wi-Fi-only option in settings
- JNI bridge to `libjyroxa_ffi.so` built via `cargo-ndk`

## Screenshots

These captures use example/fixture download data. Speeds, remaining times, and task states are illustrative, not benchmarks.

Main window:

<p><img src="docs/screenshots/main-dark.png" width="49%" alt="Fetchlumo Windows main queue window, dark theme" /> <img src="docs/screenshots/main-light.png" width="49%" alt="Fetchlumo Windows main queue window, light theme" /></p>

Add download, with the advanced connection and checksum options:

<p><img src="docs/screenshots/add-download.png" width="49%" alt="Fetchlumo add download dialog" /> <img src="docs/screenshots/add-download-advanced.png" width="49%" alt="Fetchlumo add download dialog with advanced connection and checksum options" /></p>

Settings:

<p><img src="docs/screenshots/settings-dark.png" width="49%" alt="Fetchlumo settings panel, dark theme" /> <img src="docs/screenshots/settings-light.png" width="49%" alt="Fetchlumo settings panel, light theme" /></p>

Video format selection:

<p><img src="docs/screenshots/video-preview-dark.png" width="98%" alt="Fetchlumo video format and quality selection dialog" /></p>

Android:

<p><img src="docs/screenshots/android/home.png" width="28%" alt="Fetchlumo Android downloads queue screen" /> <img src="docs/screenshots/android/add-download.png" width="28%" alt="Fetchlumo Android add download screen" /> <img src="docs/screenshots/android/settings.png" width="28%" alt="Fetchlumo Android settings screen" /></p>

## Stable Windows files (v0.1.15)

The currently published stable packages carry the Jyroxa name. The [v0.1.15 release](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.1.15) contains these files.

| Artifact | Description |
| -------- | ----------- |
| `Jyroxa_0.1.15_x64-setup.exe` | Windows NSIS installer (includes `jyroxa-native-host.exe`) |
| `Jyroxa-0.1.15-windows-x64-portable.zip` | Portable `Jyroxa.exe`, `WebView2Loader.dll`, and `jyroxa-native-host.exe` |
| `jyroxa-browser-extension.zip` | Unpacked WebExtension for Chrome, Edge, and Firefox (load unpacked, then copy the extension ID into Settings → Browser) |
| `SHA256SUMS-0.1.15.txt` | SHA-256 checksums for the files above |

## Preview files (v0.2.0-beta.1)

| Artifact | Description |
| -------- | ----------- |
| `Fetchlumo_v0.2.0-beta.1_x64-setup.exe` | Unsigned Windows NSIS installer |
| `Fetchlumo-v0.2.0-beta.1-windows-x64-portable.zip` | Unsigned portable Windows build |
| `Fetchlumo-v0.2.0-beta.1-com.fetchlumo.app-debug.apk` | Debug-signed Android preview |
| `fetchlumo-browser-extension.zip` | Browser extension for the preview |
| `SHA256SUMS.txt` | SHA-256 checksums for the preview files |

## Build from source

- **Windows desktop / CLI:** GNU toolchain workflow in [docs/BUILD_WINDOWS_GNU.md](docs/BUILD_WINDOWS_GNU.md) (`x86_64-pc-windows-gnu`, `.toolbin` import libs).
- **Android:** JDK 17, Android SDK/NDK, `cargo-ndk`, then `./gradlew :app:assembleRelease` (see [android/README.md](android/README.md)).

Quick sanity checks:

```bash
cargo build --release
cargo test
cd apps/desktop && npm run build && cd src-tauri && cargo check
```

## Project layout

```
Jyroxa/
├── crates/
│   ├── jyroxa-core/     # download engine + LinkGrabber
│   ├── jyroxa-cli/      # fetchlumo and legacy jyroxa CLI commands
│   └── jyroxa-ffi/      # C ABI + JNI (Android)
├── apps/desktop/        # Tauri 2 + TypeScript UI
├── android/             # Gradle + Compose app
├── vendor/windows-link/ # Windows GNU linking patch
└── docs/                # build notes, benchmarks
```

## CLI examples

The new CLI command is `fetchlumo`. Existing `jyroxa` commands and flags are supported by the same implementation.

```bash
# Download with auto-tuning (up to 16 connections)
fetchlumo get https://example.com/file.zip -c 16 -o ./downloads/

# LinkGrabber (JSON output)
fetchlumo grab https://example.com/page --json

# Benchmark single vs multi-connection throughput
fetchlumo bench https://example.com/100mb.bin -c 16 --modes auto,1,16
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, project layout, and coding guidelines.

## License

MIT — see [LICENSE](LICENSE).
