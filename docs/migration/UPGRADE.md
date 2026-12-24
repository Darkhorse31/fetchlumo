# Upgrading from Jyroxa to Fetchlumo

Fetchlumo v0.2 introduces durable queue IDs, validated resume checkpoints and a display-name rebrand. Name and domain clearance is still pending. The v0.2.0-rc.1 candidate is an unpublished draft prerelease intended for qualification: the Windows installer is unsigned, the HTTP throughput gate versus v0.1.15 has not passed, and Android qualification is incomplete. The published v0.1.15 release remains the stable baseline.

## Installation identities

| Component | Identity |
| --- | --- |
| Desktop application | `com.jyroxa.app`, `jyroxa-desktop.exe` |
| Current-user Windows installer | Existing Jyroxa installation location and uninstall registration, Fetchlumo display name |
| Windows user profile | `%APPDATA%\com.jyroxa.app\jyroxa` (legacy `swiftget` sibling) |
| Native messaging | `com.jyroxa.browser`, `%LOCALAPPDATA%\Jyroxa`, `JyroxaBrowserHandoff` pipe |
| Browser extensions | Existing Chromium public key and Firefox extension ID, `jyroxa-browser@jyroxa` |
| CLI | `fetchlumo.exe` and compatible `jyroxa.exe` |
| Resume files | `<output>.jxstate`, legacy `.sgstate` where supported |
| Android | Release `com.fetchlumo.app`, debug `com.fetchlumo.app.debug`; pre-Play-Store switch installs as a fresh app rather than upgrading over `com.jyroxa.app`; existing JNI names and download folders |

## Back up an existing Windows profile

1. Pause downloads, wait for them to reach a paused or terminal state, and exit Jyroxa from the tray. Check that no download process is running.
2. Make an offline copy of the existing profile directory and native integration directory listed above. Store the backup in a location accessible only to your Windows account. Preserve every partial output and its adjacent `.jxstate` or `.sgstate` file together. Keep the previous verified installer and checksum with the backup.
3. Install the candidate in the existing account. Existing application and installer identities permit an in-place upgrade. Confirm your settings, queue, browser extension and resumed tasks before replacing any backups.

The desktop queue creates `queue.v2.json` from the legacy queue using an exclusive writer handle and an atomic replacement, preserving `queue.json`. Checkpoints validate their ranges and trusted resource identity before resuming. Windows checkpoints and queue snapshots written by the candidate protect sensitive source URLs with DPAPI, so the same account should be used for recovery. Legacy plaintext metadata can still exist in the old queue and in backups. Protect these files as you would other credentials.

## Recovery and rollback

A downgrade to an older executable against a migrated profile has not been qualified. Older installers and portable copies cannot enforce the candidate's schema protection. Keep the original backup until qualification is complete.

If the candidate fails, exit it and retain a copy of the current profile, partial downloads and matching checkpoints for recovery. A return to the previous version should use the complete pre-upgrade backup, including its matching partial payloads, in an isolated profile. Never mix checkpoint generations with different payloads. A backup restoration can discard progress after the backup, so preserve the newer files separately and verify the known payload digest before accepting a completed transfer. Cross-account recovery of encrypted URLs requires the original account or a fresh authorized download source.

Official production packages and rollback support will be published after the release qualification checks pass. Android v0.2 uses application IDs `com.fetchlumo.app` (release) and `com.fetchlumo.app.debug` (debug). This pre-Play-Store switch installs as a fresh app rather than upgrading over `com.jyroxa.app`; an installed `com.jyroxa.app` remains a separate app and its history does not carry over. Later Fetchlumo Android releases that keep `com.fetchlumo.app` require the same signing identity as the first published `com.fetchlumo.app` APK. The debug APK has its own application ID and does not establish compatibility with a signed production APK.
