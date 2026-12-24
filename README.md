# Fetchlumo (formerly Jyroxa)

<img src="assets/brand/fetchlumo-svg-kit/fetchlumo-app-icon.svg" width="96" height="96" alt="Fetchlumo" />

Fetchlumo is the display name used for the unpublished v0.2 Windows candidate (formerly Jyroxa). Name and domain clearance is still pending, so this is not a cleared public brand. The currently published stable packages remain **Jyroxa v0.1.15** for Windows. The Rust engine provides adaptive multi-connection downloads, pause/resume, filename detection, LinkGrabber, tray and background downloads, and a desktop UI. Android exists in the source tree; the latest public release does not attach an APK. v0.2 Android emulator qualification passed under `com.fetchlumo.app.debug` (clean install alongside old `com.jyroxa.app.debug`, launch with no crashes, 48 MiB download with matching SHA-256, Pause/Resume holding paused state and resuming mid-chunk via byte ranges, 48/48 JVM unit tests). Physical arm64-v8a/armeabi-v7a device testing and the owner release signing key for `com.fetchlumo.app` are still pending before public release. There are no Linux or macOS packages in v0.2.

[Project website](https://darkhorse31.github.io/fetchlumo/) · [GitHub Releases](https://github.com/Darkhorse31/fetchlumo/releases)

## Speed

| Server | Fetchlumo auto before, v0.1.2 (MB/s) | Fetchlumo auto now, v0.1.3 (MB/s) | IDM 6.42 reference (MiB/s → MB/s) | Speedup vs IDM |
| --- | ---: | ---: | ---: | ---: |
| Singapore (sin-speed.hetzner.com) | 5.52 | **24.59** | 10.08 → 10.57 | **2.33×** |
| Falkenstein (fsn1-speed.hetzner.com) | 5.36 | **10.13** | 6.72 → 7.05 | **1.44×** |

![Fetchlumo auto and IDM 6.42 median throughput in decimal MB/s](docs/img/benchmark.svg)

Measured **2026-11-13**, same Windows PC, same Hetzner 100 MB files (100 MiB / 104,857,600 bytes), **median of three runs**. Fetchlumo confirmation: 30-second cooldowns; historical v0.1.2 and IDM references: ten-second cooldowns. IDM was measured earlier that day and was not rerun for this release.

IDM’s supplied **10.08 / 6.72** references use MiB/s; decimal equivalents are shown above. Ratios and chart bars use matching decimal MB/s. These results describe two internet paths on this date. **Ghost Downloader could not be benchmarked headlessly yet**; no numbers are claimed.

[Method, ranges and source data](docs/BENCHMARK.md). The raw confirmation log previously stored under `reports/` is not present in the current tree.

### BitTorrent (Debian 13.7.0 amd64 netinst, v0.1.8)

Legal torrent: `https://cdimage.debian.org/debian-cd/current/amd64/bt-cd/debian-13.7.0-amd64-netinst.iso.torrent` (~756 MiB payload). Three runs each on the same Windows host; aria2c 1.37.0 portable with `--bt-max-peers=200`, `--bt-request-peer-speed-limit=50M`, DHT/LPD/PEX enabled, and the same public tracker list as Fetchlumo.

| Client | Run | Metadata (ms) | Total (s) | Avg (MiB/s) |
| --- | ---: | ---: | ---: | ---: |
| Fetchlumo | 1 | 233 | 16.4 | 55.37 |
| Fetchlumo | 2 | 318 | 18.8 | 44.37 |
| Fetchlumo | 3 | 282 | 16.4 | 50.23 |
| aria2c | 1 | — | 50.5 | 14.96 |
| aria2c | 2 | — | 49.9 | 15.15 |
| aria2c | 3 | — | 50.4 | 14.99 |

**Summary:** Fetchlumo **median ~16.4 s / ~50 MiB/s**, metadata **~282 ms**. aria2c **~50 s / ~15 MiB/s** (tuned flags). The raw TSV previously stored at `reports/torrent-bench-0.1.8.tsv` is not present in the current tree. The same figures are recorded in the [v0.1.8 GitHub release notes](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.1.8).

**Not in v0.1.8:** BEP-19 web seeds via the multi-connection HTTP engine (librqbit peers/DHT only for now).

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

Android source is in this repository. It is not a published package on the current stable release. v0.2 Android emulator qualification passed under `com.fetchlumo.app.debug` (clean install alongside old `com.jyroxa.app.debug`, launch with no crashes, 48 MiB download with matching SHA-256, Pause/Resume holding paused state and resuming mid-chunk via byte ranges, 48/48 JVM unit tests). Physical arm64-v8a/armeabi-v7a device testing and the owner release signing key for `com.fetchlumo.app` are still pending before public release.

- Material 3 UI with dynamic color
- Foreground service notification with Pause All / Resume All actions
- Saved download history and a Wi‑Fi-only option in settings
- JNI bridge to `libjyroxa_ffi.so` built via `cargo-ndk`

## Screenshots

These captures use example/fixture download data. Speeds, remaining times, and task states are illustrative, not benchmarks.

Main window:

<p><img src="docs/screenshots/main-dark.png" width="49%" alt="Fetchlumo main window, dark theme" /> <img src="docs/screenshots/main-light.png" width="49%" alt="Fetchlumo main window, light theme" /></p>

Add download, with the advanced connection and checksum options:

<p><img src="docs/screenshots/add-download.png" width="49%" alt="Add download dialog" /> <img src="docs/screenshots/add-download-advanced.png" width="49%" alt="Add download dialog with advanced options" /></p>

Settings:

<p><img src="docs/screenshots/settings-dark.png" width="49%" alt="Fetchlumo settings panel, dark theme" /> <img src="docs/screenshots/settings-light.png" width="49%" alt="Fetchlumo settings panel, light theme" /></p>

Video format selection:

<p><img src="docs/screenshots/video-preview-dark.png" width="98%" alt="Video format and quality selection" /></p>

Android:

<p><img src="docs/screenshots/android/home.png" width="28%" alt="Fetchlumo Android Downloads screen" /> <img src="docs/screenshots/android/add-download.png" width="28%" alt="Fetchlumo Android Add Download screen" /> <img src="docs/screenshots/android/settings.png" width="28%" alt="Fetchlumo Android Settings screen" /></p>

## Download

Download the published Windows and browser packages from [GitHub Releases](https://github.com/Darkhorse31/fetchlumo/releases/latest). The currently published packages carry the Jyroxa name. The [v0.1.15 release](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.1.15) contains these files.

| Artifact | Description |
| -------- | ----------- |
| `Jyroxa_0.1.15_x64-setup.exe` | Windows NSIS installer (includes `jyroxa-native-host.exe`) |
| `Jyroxa-0.1.15-windows-x64-portable.zip` | Portable `Jyroxa.exe`, `WebView2Loader.dll`, and `jyroxa-native-host.exe` |
| `jyroxa-browser-extension.zip` | Unpacked WebExtension for Chrome, Edge, and Firefox (load unpacked, then copy the extension ID into Settings → Browser) |
| `SHA256SUMS-0.1.15.txt` | SHA-256 checksums for the files above |

For Android, see the [build instructions](android/README.md).

Fetchlumo v0.2.0-rc.1 is an unpublished draft prerelease for qualification. It is not the public latest release, the Windows candidate installer is unsigned, and the HTTP throughput gate versus v0.1.15 has not passed. Before trying a v0.2 candidate over a previous installation, read the [upgrade and recovery guide](docs/migration/UPGRADE.md).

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

## License

MIT — see [LICENSE](LICENSE).
