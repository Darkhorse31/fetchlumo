# Android v0.2 qualification audit (FL-013)

23 December 2026. Branch `qual/android-v0.2`, base `9d48492`. First pass: `6581d29`. A second pass fixed the findings listed under "Second pass".

**Android v0.2 is not qualified.** This audit covers code reading, JVM unit tests and Gradle dry runs. No emulator or device was started, no APK was built, and no cargo or `cargo ndk` command was run.

Requirements source: `FETCHLUMO_HANDOVER_GROK.md` (FL-013, Priority 4, resume list) and `docs/audit/SPRINT18_LOGO_WINDOWS_RELEASE.md`. Neither file is in this worktree; both were read from the root checkout without modification.

Paths below are relative to `android/app/src/main/java/com/jyroxa/app/` unless they start with `android/` or `crates/`.

**Application ID:** the owner approved switching `applicationId` to `com.fetchlumo.app` because the app is not published on the Play Store. It is a fresh install with no v0.1.15 Play Store upgrade constraint; an installed `com.jyroxa.app` is a separate app and its history does not carry over. The `namespace`, Kotlin packages and JNI names stay `com.jyroxa.app`.

## Second pass: status

"Fixed" means changed and covered as stated by host JVM tests. Nothing here has run on Android.

| Item | Status | Reason |
| --- | --- | --- |
| 1. No-op checksum and speed-limit inputs | **Fixed** | Removed from Add Download. The JNI bridge accepts only URL, output and connections, and `crates/jyroxa-ffi/src/lib.rs` passes `None` for both, so real support stays blocked on a Rust change. No UI test (no Compose test on the JVM). |
| 2. Notification "Cancel" only paused | **Fixed** | The button is gone from the running notification, which already had Pause All; the Wi-Fi-waiting notification offers Resume All and Pause All. `ACTION_STOP` was removed. Test: `AuditFindingsTest`. |
| 3. `BootReceiver` hardening | **Fixed** | `onReceive` accepts only `BOOT_COMPLETED`, `LOCKED_BOOT_COMPLETED` and `MY_PACKAGE_REPLACED` (kept for upgrade recovery). The unprotected `QUICKBOOT_POWERON` was dropped. See the note below. Test: `AuditFindingsTest`. |
| 4. Invented LinkGrabber sizes | **Fixed** | Size is shown only for a successful probe that reported one, otherwise "Unknown"; a failed probe is Offline. Test: `AuditFindingsTest`. |
| 5. Plaintext persisted URLs | **Fixed** | AES-256-GCM with an Android Keystore key (`data/repository/StorageCipher.kt`); plaintext lists are encrypted on first load. Test: `StorageCipherTest` with a software key. The Keystore itself is unverified. |
| Pause / Resume, per item and all | **Fixed** | See below. Test: `PauseResumeTest` with a fake engine and network. |

### Boot receiver requirement

Android 12+ requires `android:exported` to be **declared** on a component with an intent filter; it does not require `true`. The [receiver documentation](https://developer.android.com/guide/topics/manifest/receiver-element) says a receiver with `exported="false"` still receives system broadcasts. `true` was kept so the reboot path is unchanged; switching to `false` is worth doing once a reboot can be tested. No `android:permission` was added: `RECEIVE_BOOT_COMPLETED` is a normal permission any app can hold, so it would not restrict senders. The protection is that the three accepted actions are protected broadcasts, plus the action check. `LOCKED_BOOT_COMPLETED` is accepted but not registered, because the app is not direct-boot aware and cannot read its list before unlock.

### Pause / Resume changes

- Pause All also clears pending Wi-Fi and recovery resumes, so nothing restarts by itself afterwards.
- Resume applies only to paused or failed rows. A transfer that finished while being paused is verified as completed, not marked failed; one the engine has dropped is started again.
- A manually paused row with saved bytes but no checkpoint is no longer overwritten after a restart. It stays paused with a message.
- Resume and Resume All on a metered network with Wi-Fi only now wait for Wi-Fi and survive process death. Turning Wi-Fi only off resumes them.
- Downloads shows Pause All and Resume All together when both apply.

### Encryption limits

- If the Keystore cannot encrypt, the list is saved in plaintext in app-private storage (logged) rather than lost.
- If it cannot decrypt, the file is kept as `downloads_cache.json.corrupt` and the list starts empty. It is not restored automatically.
- The list is now excluded from Android 12+ device transfer too, because the key does not move. Android 12+ users therefore lose history on a device transfer.
- The list is re-encrypted on each save (about once a second while downloading). Cost on a real Keystore is unmeasured.

### Noted, not changed

- LinkGrabber category chips: the selected category survives Clear and a new analysis. If the new links have none of it, its chip is hidden and the list looks empty until "All" is tapped.
- LinkGrabber batch: names are de-duplicated against files on disk only, so two links with the same file name in one batch can get the same output path.
- A source without range support has no checkpoint, so its partial transfer cannot resume after process death.

## Unit tests

```powershell
# JAVA_HOME, ANDROID_HOME and GRADLE_USER_HOME point into %USERPROFILE%\.jyroxa-tools
cd android
.\gradlew.bat testDebugUnitTest -x buildCargoNdk --offline --no-daemon --max-workers=2 --rerun-tasks
```

| Run | Result |
| --- | --- |
| Baseline, before changes (without `--rerun-tasks`) | 24 tests, 0 failures, 0 errors, 0 skipped |
| First pass | 28 tests, 0 failures, 0 errors, 0 skipped |
| Second pass (without `--rerun-tasks`; the test task ran) | **47 tests, 0 failures, 0 errors, 0 skipped** (`BUILD SUCCESSFUL`) |

Per class: `AuditFindingsTest` 4, `DataModelTest` 6, `DownloadCompletionTest` 3, `DownloadIdsTest` 5, `JyroxaNativeTest` 3, `PauseResumeTest` 11, `QualificationRegressionTest` 4, `StorageCipherTest` 4, `UrlProberTest` 7.

These run on the host JVM without `libjyroxa_ffi.so`. They do not exercise Android services, permissions, WorkManager or the native engine.

## Passed

Checked by reading code, plus a test where one is named. None of these is a device result.

| Item | Evidence |
| --- | --- |
| Foreground service declaration | `android/app/src/main/AndroidManifest.xml`: `DownloadService` is `exported="false"`, type `dataSync`, with both foreground-service permissions. |
| Notification intents | `service/DownloadService.kt` uses `FLAG_IMMUTABLE`. |
| Boot and package-replaced recovery wiring | `receiver/BootReceiver.kt` enqueues unique work (`worker/WorkManagerHelper.kt`) with a network constraint. `worker/ResumeDownloadsWorker.kt` retries on metered networks under Wi-Fi only, and leaves records paused if the service cannot start. |
| Process-death state | `data/repository/DownloadRepository.kt`: `sanitizeLoaded` turns running rows into paused and interrupted; manual pauses are not revived. Tested in `DownloadIdsTest`. |
| No false completion | `resolveTransferState` requires engine completion and a matching file size. Tested in `DownloadCompletionTest`. |
| Retry keeps the task ID | `retryDownload`. Tested in `DownloadIdsTest.failedRetryKeepsOriginalIdWhenEngineCannotStart`. |
| Missing checkpoint keeps the payload | `hasRestartCandidate`. Tested in `DownloadIdsTest`. |
| JNI signatures (source level) | The five externals in `JyroxaFfi.kt` match the `Java_com_jyroxa_app_JyroxaFfi_*` exports in `crates/jyroxa-ffi/src/lib.rs` (lines 298-351), which wrap work in `catch_unwind`. Symbol presence in a built `.so` was not checked. |
| ABI list consistency | `android/app/build.gradle.kts`: `abiFilters` and the `cargo ndk -t` list are both `armeabi-v7a`, `arm64-v8a`, `x86_64`. |
| Install identity | `applicationId` is `com.fetchlumo.app` (debug `com.fetchlumo.app.debug`); `versionCode` is 16. |
| Minification | Release has `isMinifyEnabled = false`; `android/app/proguard-rules.pro` keeps native methods and app classes. |
| Preferences | App code uses no `SharedPreferences`. No password, cookie or token fields exist. |
| Keystores not tracked | `git ls-files android` lists no `keystore.properties` or keystore. `git check-ignore` matches `keystore.properties`, `*.jks`, `*.keystore`, and now `*.p12` and `*.pfx`. |
| Preview APK untouched | `Fetchlumo-preview-debug.apk`: 45,162,198 bytes, SHA-256 `9a92afb0a5796ece4b06168f5f46ed551084b000d15bc0fa23843e57cfcf9307`, matching the handover. This worktree has no `jniLibs`. |

## Fixed

"Test" means a JVM test covers it. **"Unverified"** means it compiles but has not run on Android.

| # | Problem | Fix | Verification |
| --- | --- | --- | --- |
| 1 | Resume, Retry and Resume All in the UI never started the foreground service, so after an app restart those transfers had no foreground protection. | `ui/screens/DownloadsScreen.kt` calls `DownloadService.start` (lines 132, 191, 196). | Unverified |
| 2 | `ACTION_START` did not call `startForeground` when the service instance already existed and had left the foreground. Android kills an app that misses that call. | `service/DownloadService.kt` `onStartCommand` (line 274) promotes, then renders current state. | Unverified |
| 3 | A `START_STICKY` restart after process death resumed nothing. | The null-intent path calls `resumeInterruptedDownloads()`. Manual pauses stay paused. | Unverified |
| 4 | A refused foreground promotion would crash the service. | `startForegroundInternal` (line 97) catches `IllegalStateException`. | Unverified |
| 5 | "All queued transfers finished successfully" appeared after Pause All or a failure if any old row was completed. The progress notification also stayed behind when idle. | `batchCompletedSuccessfully` (line 27) judges only the transfers that just ran. Idle removes the progress notification; success uses a separate ID. | Decision: test. Notification behaviour: unverified |
| 6 | An unreadable download list was silently replaced by an empty one on the next save. | A `.corrupt` copy is kept (`DownloadRepository.kt` line 148). | Test |
| 7 | The temp file was renamed without being synced. | `fd.sync()` before the rename (line 163). | Unverified (power loss not testable here) |
| 8 | Full source URLs, including query strings and user info, went to logcat from the prober. The cache parser error could also quote them. | `redactUrlForLog` (`data/repository/UrlProber.kt` line 33) logs scheme, host and port; only exception class names are logged. | Redaction: test |
| 9 | The plaintext download list, which may hold signed URLs, was included in backups. | Excluded from cloud backup and legacy full backup in `android/app/src/main/res/xml/backup_rules.xml` and `data_extraction_rules.xml`. Side effect: history is not restored from those backups, including device transfer on Android 11 and lower. The second pass also excluded it from Android 12+ device transfer. | Rule text: test. `bmgr` run: not done |
| 10 | On Android 7-10, writing to public `Downloads/Jyroxa` had no runtime permission request, and Android 10 lacked legacy storage mode. | `AndroidManifest.xml`: `WRITE_EXTERNAL_STORAGE` `maxSdkVersion` 29 and `requestLegacyExternalStorage`. `MainActivity.kt` requests it on API 29 and lower. | Unverified |
| 11 | Release builds without signing config would produce `app-release-unsigned.apk` and succeed; `exportReleaseApk` would then copy nothing. An incomplete properties file broke even debug configuration. | `android/app/build.gradle.kts`: environment fallback when `keystore.properties` is absent, and `packageRelease` / `packageReleaseBundle` fail if signing is incomplete. | Dry runs below |
| 12 | `.p12` / `.pfx` keystores were not ignored. | `android/.gitignore`. | `git check-ignore` |
| 13 | Signing docs did not describe the above; the APK name was outdated. | `android/README.md`. | Read |

### Signing guard dry runs

`gradlew.bat :app:packageRelease -x buildCargoNdk --dry-run --offline` resolves the task graph without executing tasks. Nothing was built or signed, and no key or properties file was created. Placeholder process variables pointed `storeFile` at the tracked `settings.gradle.kts`, then were removed.

| Configuration | Result |
| --- | --- |
| No properties file, no variables | Fails: "Release signing is not configured" |
| Key password missing | Fails with the same message |
| All four set, file exists | Graph resolves (`BUILD SUCCESSFUL`) |
| All four set, file missing | Fails with the same message |

Not exercised: the `keystore.properties` path (no such file was written), wrong passwords or aliases, and real signing.

Environment variables: `JYROXA_ANDROID_KEYSTORE_FILE`, `JYROXA_ANDROID_KEYSTORE_PASSWORD`, `JYROXA_ANDROID_KEY_ALIAS`, `JYROXA_ANDROID_KEY_PASSWORD`.

## Still-Blocked

### Needs an emulator or physical device (none run)

| Scenario | What to check |
| --- | --- |
| Emulator reboot | Interrupted downloads resume and match checksums. Earlier sprints passed this; the code has changed since. |
| Force-stop | Records stay intact and paused; manual resume works and starts the service. |
| Process kill / low memory | Sticky restart resumes (fix 3). Android 12+ may refuse the promotion, leaving rows paused. |
| Background and screen off / Doze | Transfer and notification survive, including Wi-Fi-only pause and automatic resume in the background. |
| Notification controls | Pause All, Resume All, per-item Pause/Resume, completion and idle removal, with `POST_NOTIFICATIONS` granted and denied. |
| Retry harness | The Sprint 18 fixture never issued a request. Still unqualified. |
| API coverage | API 24-29 storage grant (fix 10), 30-33, and 34. |
| Physical devices | `arm64-v8a` and `armeabi-v7a` have not been run. |
| Backup and restore | `bmgr` backup/restore and device transfer (fix 9). |
| Keystore encryption | Upgrade from a plaintext list, restart and reboot, then check history. |

### Needs the owner or a build step

| Item | State |
| --- | --- |
| Release signing key | Owner must supply a signing key for `com.fetchlumo.app`. This pre-Play-Store identity switch does not reuse a `com.jyroxa.app` production key, because the new application ID installs as a fresh app. None was generated or changed. |
| APK signing verification | No release APK exists. Run `apksigner verify --print-certs` and check the certificate is the intended release identity. |
| Production install | Fresh install of the signed v0.2 APK. No upgrade from v0.1.15 applies, because the application ID changed. |
| Native and APK build | Not built from this tree (`cargo` was out of bounds). |

### Open findings, not changed

| Finding | Evidence | Why left |
| --- | --- | --- |
| Per-segment progress is simulated. | `generateSegments` in `DownloadRepository.kt`. | Needs engine data. |
| "Default Threads" has no reader outside Settings; the auto-categorize setting likewise. | `ui/screens/SettingsScreen.kt`, `data/model/AppSettings.kt`. | Product behaviour. |
| No Storage Access Framework. A custom folder typed in Settings may not be writable on Android 11+. | `ui/screens/SettingsScreen.kt`, `JyroxaApp.kt`. | Feature work. |
| Checkpoint lock uses `F_OFD_SETLK` (Linux 3.15+). Older Android kernels may fail it. Risk inferred, not reproduced. | `crates/jyroxa-core/src/state.rs` lines 52-69. | Rust; test on an old-kernel device. |
| HTTP link probing is likely blocked by the default cleartext policy, while the Rust engine is not subject to it. Inferred. | `UrlProber.kt`; no `usesCleartextTraffic` in the manifest. | Security policy decision. |
| `JyroxaNative`'s own externals have no matching native exports. The fallback is caught and unused. | `native/JyroxaNative.kt`. | Harmless dead code. |
| `dataSync` time limits arrive with `targetSdk` 35. | `targetSdk` is 34. | Plan before raising it. |
