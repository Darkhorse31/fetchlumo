# Fetchlumo Android app

Kotlin + Jetpack Compose (Material 3) frontend for **Fetchlumo**, with JNI into `crates/jyroxa-ffi` (`libjyroxa_ffi.so`).

- Application ID: `com.fetchlumo.app` (debug builds: `com.fetchlumo.app.debug`)
- Kotlin package and Gradle `namespace`: `com.jyroxa.app`
- Native entry: `com.jyroxa.app.JyroxaFfi` ↔ `Java_com_jyroxa_app_JyroxaFfi_*`
- High-level bridge: `com.jyroxa.app.native.JyroxaNative`
- Notifications: separate ongoing (`jyroxa_downloads_channel`) and result (`jyroxa_download_results_channel`) channels, expanded multi-transfer progress, per-item completion/failure alerts with safe retry, and Settings toggles for completion, failure, and privacy mode.

## Prerequisites

- JDK 17+
- Android SDK (API 34, build-tools 34.0.0+), NDK 27.x
- Rust + `cargo-ndk`, targets `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android`
- `android/local.properties` with `sdk.dir=` (git-ignored)

On Windows GNU hosts, clear `RUSTC_WRAPPER` when invoking `cargo ndk` for Android.

## Build native library

```bash
cd android
./gradlew buildCargoNdk
```

Outputs under `app/src/main/jniLibs/{armeabi-v7a,arm64-v8a,x86_64}/libjyroxa_ffi.so` (git-ignored).

## Build signed release APK

Configure signing in git-ignored `android/keystore.properties` (template below). When that file is absent, Gradle reads `JYROXA_ANDROID_KEYSTORE_FILE`, `JYROXA_ANDROID_KEYSTORE_PASSWORD`, `JYROXA_ANDROID_KEY_ALIAS` and `JYROXA_ANDROID_KEY_PASSWORD` from the environment. Release packaging fails if neither source is complete. Then:

```bash
./gradlew :app:assembleRelease :app:exportReleaseApk
```

Distribution copy: `../dist/Fetchlumo-<version>-universal.apk`.

## Debug

```bash
./gradlew :app:assembleDebug
# APK: app/build/outputs/apk/debug/app-debug.apk
```

## Keystore (local only)

Never commit keystores or passwords. Example `keystore.properties`:

```properties
storeFile=keystore/jyroxa-release.jks
storePassword=<store-password>
keyAlias=jyroxa
keyPassword=<key-password>
```

Generate a keystore once with `keytool`; keep files under `android/keystore/` (git-ignored).
