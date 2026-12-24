# Windows production qualification matrix

Date: 22 December 2026  
Worktree: `qual/windows-release-gate` at `9d48492e067839f3a675839744b9d5a7b0d3f76b`  
Candidate inspected (read-only): `C:\Users\lenovo\Desktop\Jyroxa\.tasks\sprint18-logo-release\windows-candidate-17a40d9\`  
Host: Windows NT 10.0.26300, Node v24.24.0, Python 3.12.10  
Free space on C: at start: 34.61 GB (`disk-free.txt`)  
Cargo / rustc / Tauri builds: not run (owned by another stream)

`docs/audit/TEST_COVERAGE_REPORT.md` and `docs/audit/PRIORITIZED_BACKLOG.md` are absent from this branch. The Windows gate list below was assembled from `docs/RELEASE_GATE.md`, `scripts/release-gate.mjs`, `scripts/video-sidecars.lock.json`, `.github/workflows/verify.yml`, `docs/migration/UPGRADE.md`, and the root-checkout audit copies of those two reports (read-only).

Status vocabulary: **PASS** / **FAIL** / **BLOCKED** / **NOT-RUN**.

## Gate matrix

| Gate | Status | Evidence | Notes |
| --- | --- | --- | --- |
| Candidate `SHA256SUMS.txt` | PASS | `sha256sums-verify.json`, `candidate-SHA256SUMS.txt` | Setup exe, portable ZIP and extension ZIP match the recorded SHA-256 values. |
| Portable ZIP integrity and contents | PASS | `portable-zip-entries.json`, `portable-contents.txt` | ZIP opened; 16 entries. Launchers, native host, WebView2 loader, CLI/media sidecars and six license files present. |
| Browser extension ZIP integrity and contents | PASS | `extension-zip-entries.json`, `extension-contents.txt`, `extension-file-compare.json` | ZIP opened; 18 entries. Runtime files and icons match the worktree sources. |
| Extension manifest | PASS | `extension-manifest-check.json` | MV3, Fetchlumo 0.2.0 / 0.2.0-rc.1, stable key, `nativeMessaging`, gecko id `jyroxa-browser@jyroxa`. |
| yt-dlp / FFmpeg lock hashes | PASS | `sidecar-hash-verify.json`, `candidate-binary-hashes.json` | Portable and transport copies match `scripts/video-sidecars.lock.json`. |
| yt-dlp / FFmpeg / Node `--version` | PASS | `binary-version-summary.json`, `ytdlp-version.stdout.txt`, `ffmpeg-version.stdout.txt`, `node-version.stdout.txt` | yt-dlp 2026.11.23, FFmpeg 9.1 essentials, Node v24.24.0. Node hash is recorded but not pinned in the lock file. |
| Packaged CLI `--version` / `--help` | PASS | `cli-fetchlumo-version.stdout.txt`, `cli-jyroxa-version.stdout.txt`, `cli-fetchlumo-help.stdout.txt`, `cli-jyroxa-help.stdout.txt` | `fetchlumo 0.2.0-rc.1` and `jyroxa 0.2.0-rc.1`. Candidate `cli/` hashes match portable sidecars. |
| Isolated CLI HTTP smoke | PASS | `cli-http-smoke.json` | 1 MiB loopback download, SHA-256 verified, both CLI names. |
| Repo third-party notices present | PASS | `repo-license-inventory.json` | Root `LICENSE`, `SECURITY.md`, Fluent, Tauri template, FFmpeg, yt-dlp notices exist in the tree. |
| Candidate bundled notices | FAIL | `missing-notices.json`, `license-file-compare.json`, `portable-contents.txt` | Portable ZIP includes MIT/FFmpeg/yt-dlp/Node notices that match the then-current tree. It omits Fluent icons MIT, Tauri template MIT, `jyroxa-browser-register.exe`. Extension ZIP omits `LICENSE` and Fluent notice. This branch now stages those files for the next package; the inspected candidate was not rebuilt. |
| Installer Authenticode | FAIL | `authenticode-setup.json`, `authenticode-setup.txt` | `Get-AuthenticodeSignature` status `NotSigned`. |
| Installer payload listing | BLOCKED | `installer-string-probe.json` | NSIS payload is compressed. 7-Zip is not installed. Installer was not executed. |
| NSIS upgrade / uninstall / fresh install | BLOCKED | — | `scripts/test-windows-installer.ps1` requires a disposable GitHub-hosted account and actually runs the installer. Forbidden on this machine. |
| `node scripts/release-gate.mjs` full session | BLOCKED | `release-gate-mjs.log`, `release-gate-mjs-preflight.json` | Script requires Cargo-built `jyroxa-release-gate.exe` under `target/release`. Copy failed with ENOENT. Portable candidate does not contain the harness. |
| Workspace `cargo test --release` | BLOCKED | — | Cargo builds forbidden in this stream. |
| Clippy `--features jyroxa-desktop/release-gate` | BLOCKED | — | Cargo / Clippy forbidden in this stream. |
| HTTP pause/resume/restart (release-gate) | BLOCKED | — | Needs the headless harness. |
| Browser capture protocol restart/replay | BLOCKED | — | Needs harness + native host against an isolated pipe. |
| Public HTTPS download (release-gate) | NOT-RUN | — | Part of the blocked headless session. |
| Live YouTube / Dailymotion qualities and downloads | NOT-RUN | — | Needs harness, network, and long media runs. |
| Live torrent / DHT / Debian payloads | NOT-RUN | `torrent-skip.json` | Free space > 20 GB. Skipped because the fixtures need public swarms, multi-GB payloads and long completion windows. |
| `JYROXA_TORRENT_LIVE` Cargo test | BLOCKED | — | Cargo forbidden; also a live swarm test. |
| Comparative HTTP benchmark vs v0.1.15 | FAIL | `http-comparison/comparison.json`, `http-comparison/measurements.jsonl`, `http-comparison.log` | Unmodified 36-transfer script. All payload SHA-256 values matched. Unlimited median 392.97 → 309.56 MB/s (−21.23%). Capped median 73.32 → 68.62 MB/s (−6.41%). Gate requires current medians ≥ baseline. First attempt was interrupted while another stream was running the same comparison; those partial samples are in `http-comparison-interrupted-attempt1/`. |
| Frontend unit tests | PASS | `frontend-unit-tests.log`, `frontend-npm-test.log` | 9 passed. |
| Frontend contract check and Vite build | PASS | `frontend-contract-check.log`, `frontend-build.log`, `frontend-npm-ci.log` | `npm ci`, contract OK (31 commands), production bundle succeeded. |
| Extension unit tests | PASS | `extension-unit-tests.log` | 11 passed. Mocked transport; not a live browser install. |
| Extension overlay / native-browser / live media integration | NOT-RUN | — | Needs Playwright browsers, Cargo-built host binaries, and/or live sites. |
| Native-host install / registration fixtures | BLOCKED | — | Needs Cargo-built `jyroxa-native-host.exe` and `jyroxa-browser-register.exe` on `target/release`. Candidate portable ZIP has the host but not the registrar. |
| Locked dependency advisories | PASS | `locked-advisories.log` | 904 packages, 0 unreviewed matches, 9 reviewed exceptions. |
| Windows core checkpoint / identity / restart tests | BLOCKED | — | `cargo test` forbidden. |
| Native bridge / CLI / desktop queue Cargo tests | BLOCKED | — | `cargo test` forbidden. |
| Credential / DPAPI / wrong-token IPC | BLOCKED | — | Needs Cargo-built desktop/native host. Candidate CLI smoke did not exercise credential storage. |
| Rollback / downgrade against a migrated profile | NOT-RUN | — | Documented as unqualified in `docs/migration/UPGRADE.md`. Installer execution forbidden. |
| Storage-fault / disk-full / power-loss | NOT-RUN | — | No storage-fault harness can run from packaged binaries without the release-gate engine. Abrupt power-loss remains unqualified. |
| Android JVM / device / signing | NOT-RUN | — | Out of Windows desktop candidate scope for this session. |
| Production publication | FAIL | this matrix | Blocked by unsigned installer, failed HTTP throughput gate, incomplete candidate notices, and unrun live/media/torrent/installer/rollback/storage gates. |

## Licenses and notices

| Component | Repo location | In inspected portable ZIP | In inspected extension ZIP | In inspected installer | License / notice |
| --- | --- | --- | --- | --- | --- |
| Fetchlumo | `LICENSE` | `licenses/Fetchlumo-LICENSE.txt` (hash match) | absent | listing blocked | MIT |
| Security policy | `SECURITY.md` | absent | absent | listing blocked | documentation, not a binary notice |
| FFmpeg 9.1 | `apps/desktop/src-tauri/licenses/ffmpeg-LICENSE.txt`, `ffmpeg-build-README.txt` | present, hash match | n/a | listing blocked | GPL v3 |
| yt-dlp 2026.11.23 | `apps/desktop/src-tauri/licenses/yt-dlp-LICENSE.txt`, `yt-dlp-THIRD-PARTY-LICENSES.txt` | present, hash match | n/a | listing blocked | Unlicense + bundled third-party |
| Node.js v24.24.0 | generated `node-LICENSE.txt` (git-ignored; fetched at sidecar prep) | `sidecars/node-LICENSE.txt` | n/a | listing blocked | Node.js LICENSE |
| Sidecar summary | `apps/desktop/src-tauri/licenses/THIRD-PARTY.md` | present, hash match | absent | listing blocked | inventory |
| Fluent System Icons | `docs/FLUENT-ICONS-LICENSE.txt` | absent | absent | listing blocked | MIT; required notice was not packaged |
| Tauri / NSIS template | `apps/desktop/src-tauri/windows/tauri-template-LICENSE-MIT.md` | absent | n/a | listing blocked | MIT; `THIRD-PARTY.md` pointed at a source path that is not installed |
| WebView2Loader | redistributed DLL beside the desktop binary | present | n/a | listing blocked | Microsoft redistributable; no separate notice file in the candidate |

## Source and packaging follow-up on this branch

The inspected candidate was produced before these packaging updates. They do not change the FAIL rows for that candidate.

- Copied Fluent and Tauri MIT texts into `apps/desktop/src-tauri/licenses/`.
- Listed those files in `tauri.conf.json` bundle resources and in the installer rehearsal license checks.
- Required the same license set, plus `jyroxa-browser-register.exe`, in `package-portable.ps1`.
- Added `LICENSE` and `FLUENT-ICONS-LICENSE.txt` to `scripts/package-browser-ext.ps1`. A local repack wrote `dist/fetchlumo-browser-extension.zip` with both files; that ZIP is git-ignored and is not the inspected candidate.
- Documented in `docs/RELEASE_GATE.md` that packaged-artifact checks cannot replace the Cargo harness.

Product engine, credential, rollback and storage-fault code was not changed. Those gates still need a Cargo rebuild or an installer rehearsal to qualify.
