# v0.2 Final Integration & Release Checklist

Base commit for all integration branches: `9d48492` (`Merge pull request #20 from Darkhorse31/fetchlumo/v0.2-foundation`, `origin/main`).

## Branch Status

| Branch | Worktree | Base | Head / Commits | Uncommitted / Notes |
| --- | --- | --- | --- | --- |
| `fix/desktop-header-logo` | `.tasks/sprint19-logo` | `9d48492` | `46ea55c` (1 commit) | Uncommitted edits in `android/app/src/main/res/drawable/ic_launcher_foreground.xml`, `ic_launcher_monochrome.xml`, `apps/desktop/src/icons.ts` — review and either commit separately or discard before merging. |
| `docs/v0.2-release-prep` | `.tasks/sprint19-release-prep` | `9d48492` | `b36811c` (1 commit) | Clean. Touches `README.md` and `docs/RELEASE_GATE.md`. |
| `qual/windows-release-gate` | `.tasks/sprint19-win-qual` | `9d48492` | `42408f8` + checklist commit | Clean. Touches `docs/RELEASE_GATE.md`, packaging scripts, license notices, and Windows qualification evidence. |
| `fix/http-throughput-regression` | `.tasks/sprint19-http-perf` | `9d48492` | `9d48492` (0 commits) | Uncommitted `crates/jyroxa-core/src/download.rs` + temp prompt/log files. Pending owner decision on completion-time `sync_all` disk flush vs unlimited throughput benchmark. |
| `qual/android-v0.2` | `.tasks/sprint19-android-qual` | `9d48492` | `25b8c8d` (3 commits: `6581d29`, `521cfda`, `25b8c8d`) | `docs/migration/UPGRADE.md` still references `com.jyroxa.app` on line 16; fresh debug APK build + emulator install check under `com.fetchlumo.app` still pending. |

## Preconditions

- [ ] **HAN-3 / HTTP throughput fix committed**: Owner decides on completion-time `sync_all` disk flush vs unlimited throughput benchmark, commits only the code/test fix in `fix/http-throughput-regression` (excluding `.agy-*`, `.codex-*`, `.cursor-*` temp prompt/log files).
- [ ] **Logo worktree triaged**: Decide whether uncommitted edits in `.tasks/sprint19-logo` (`ic_launcher_foreground.xml`, `ic_launcher_monochrome.xml`, `apps/desktop/src/icons.ts`) belong in `fix/desktop-header-logo` or should be discarded.
- [ ] **Android upgrade doc & emulator check**: Update `docs/migration/UPGRADE.md` (line 16 `com.jyroxa.app` -> `com.fetchlumo.app`) if needed, and complete fresh debug APK build + emulator install check under `com.fetchlumo.app`.

## Recommended Merge Order

Create an integration branch from `9d48492` and merge in this order:

1. [ ] `fix/desktop-header-logo` (`46ea55c`)
2. [ ] `docs/v0.2-release-prep` (`b36811c`)
3. [ ] `qual/windows-release-gate` (`42408f8` + checklist commit)
4. [ ] `fix/http-throughput-regression` (once committed)
5. [ ] `qual/android-v0.2` (`25b8c8d`)

### Conflict Expectations & Resolution

- Pairwise `git merge-tree --write-tree` between `fix/desktop-header-logo`, `docs/v0.2-release-prep`, `qual/windows-release-gate`, and `qual/android-v0.2` all exit `0` with no textual conflicts.
- `docs/RELEASE_GATE.md` is touched by both `docs/v0.2-release-prep` and `qual/windows-release-gate`. They merge cleanly, but review the combined file semantically to ensure release-gate rules and Windows candidate notes are consistent.
- `README.md` is touched by both `docs/v0.2-release-prep` and `qual/android-v0.2`. They merge cleanly, but verify the combined README sections read coherently.

## Post-Merge Verification

- [ ] Desktop unit tests & build:
  ```powershell
  npm --prefix apps/desktop ci
  npm --prefix apps/desktop test
  npm --prefix apps/desktop run build
  ```
- [ ] Rust workspace checks:
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  ```
- [ ] Android JVM unit tests:
  ```powershell
  cd android
  .\gradlew.bat testDebugUnitTest
  ```

## Post-Merge Rebuild & Packaging

- [ ] Windows sidecars & bundle resources:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/prepare-windows-sidecars.ps1
  powershell -NoProfile -ExecutionPolicy Bypass -File apps/desktop/prepare-bundle-resources.ps1
  ```
- [ ] Windows installer (NSIS/MSI via Tauri):
  ```powershell
  npm --prefix apps/desktop run tauri build
  ```
- [ ] Windows portable ZIP:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File apps/desktop/package-portable.ps1
  ```
- [ ] Browser extension ZIP:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts/package-browser-ext.ps1
  ```
- [ ] Generate `SHA256SUMS` for all release artifacts in `dist/` / bundle output.
- [ ] Android debug & release APK:
  ```powershell
  cd android
  .\gradlew.bat assembleDebug assembleRelease
  ```

## Package Content Checks

- [ ] **Windows installer (NSIS/MSI)**: Verify `jyroxa-browser-register.exe` and all 8 files in `licenses/` (`Fetchlumo-LICENSE.txt`, `ffmpeg-LICENSE.txt`, `ffmpeg-build-README.txt`, `yt-dlp-LICENSE.txt`, `yt-dlp-THIRD-PARTY-LICENSES.txt`, `THIRD-PARTY.md`, `FLUENT-ICONS-LICENSE.txt`, `tauri-template-LICENSE-MIT.md`) are installed (see `scripts/test-windows-installer.ps1`).
- [ ] **Windows portable ZIP**: Verify `jyroxa-browser-register.exe` at archive root and all 8 license files under `licenses/`.
- [ ] **Browser extension ZIP**: Verify `LICENSE` and `FLUENT-ICONS-LICENSE.txt` are present alongside runtime files and `icons/`.

## Owner-Only External Gates

- [ ] **Windows code-signing certificate**: Candidate is currently unsigned; sign Windows executables/installer with the production Authenticode certificate.
- [ ] **Android release keystore**: Sign the release APK/AAB with the production Android keystore.
- [ ] **FL-001 public name clearance**: Confirm final public name clearance.
- [ ] **GitHub Pages site**: Review and approve live GitHub Pages site and wording.
- [ ] **GitHub CLI account**: Switch `gh` account to `Darkhorse31` before pushing.
- [ ] **Push & PRs**: Push integration/release branches and open PRs manually.
