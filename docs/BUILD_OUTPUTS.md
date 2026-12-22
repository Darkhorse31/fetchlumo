# Fetchlumo build outputs

Release artifacts are written under `dist/` (git-ignored). Typical names for **0.2.0-rc.1**:

| Platform | Artifact |
| -------- | -------- |
| Windows NSIS | `dist/Fetchlumo_0.2.0-rc.1_x64-setup.exe` |
| Windows portable | `dist/Fetchlumo-0.2.0-rc.1-windows-x64-portable.zip` |
| Browser extension | `dist/fetchlumo-browser-extension.zip` |
| Android universal APK | `dist/Fetchlumo-0.2.0-rc.1-universal.apk` |

Gradle copies the signed release APK via `./gradlew :app:exportReleaseApk`; release staging adds `-android-` to match the published artifact name.

## Android (release APK)

| Artifact | Path |
| -------- | ---- |
| Copied distribution name | `dist/Fetchlumo-<version>-universal.apk` |
| Gradle output | `android/app/build/outputs/apk/release/app-release.apk` |

JNI libraries (`libjyroxa_ffi.so`) are built into `android/app/src/main/jniLibs/` by `:app:buildCargoNdk` (git-ignored per `android/.gitignore`).

## Desktop (Windows GNU)

| Artifact | Path |
| -------- | ---- |
| Release executable | `target/release/jyroxa-desktop.exe` |
| WebView2 loader (required beside exe on GNU) | `target/release/WebView2Loader.dll` |
| Redistributable copy (tracked) | `apps/desktop/src-tauri/WebView2Loader.dll` |
| NSIS installer | `target/release/bundle/nsis/Fetchlumo_0.2.0-rc.1_x64-setup.exe` |
| Native messaging host | `target/release/jyroxa-native-host.exe` (bundled beside desktop via `tauri.conf.json` resources) |
| Browser host registration CLI | `target/release/jyroxa-browser-register.exe` (NSIS post-install + verify) |

Build native host binaries before the Tauri bundle: `cargo build --release -p jyroxa-native-host --bins`, then copy `target/release/jyroxa-native-host.exe` and `target/release/jyroxa-browser-register.exe` to `apps/desktop/src-tauri/` for `bundle.resources`.

Portable zip: run `apps/desktop/package-portable.ps1` after `build-gnu.ps1`. The archive includes `jyroxa-native-host.exe`, `jyroxa-browser-register.exe`, the CLI sidecars, Node/yt-dlp/FFmpeg, and the `licenses/` notices listed in `apps/desktop/src-tauri/tauri.conf.json`.

Browser extension zip: `scripts/package-browser-ext.ps1`. The archive includes the extension runtime files plus `LICENSE` and `FLUENT-ICONS-LICENSE.txt`.

**Note:** On GNU builds, `jyroxa-desktop.exe` requires `WebView2Loader.dll` beside it (installer, portable zip, or NSIS bundle).

## Workspace Rust binaries

| Artifact | Path |
| -------- | ---- |
| CLI | `target/release/jyroxa.exe` |
