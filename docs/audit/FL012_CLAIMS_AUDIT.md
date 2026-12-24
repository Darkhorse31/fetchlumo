# FL-012 / FL-014 claims audit

Date: 2026-12-22  
Worktree: `docs/v0.2-release-prep` based on `9d48492`  
Scope: `site/*.html`, `site/js/main.js`, `README.md`, `docs/migration/UPGRADE.md`, `apps/desktop/package.json`, `apps/desktop/src-tauri/tauri.conf.json`, `CHANGELOG.md`, `docs/RELEASE_GATE.md`. Related screenshot captions were also checked.

Release lookup: `gh release list --repo Darkhorse31/fetchlumo` succeeded. Public latest is **Jyroxa v0.1.15** with assets `Jyroxa_0.1.15_x64-setup.exe`, `Jyroxa-0.1.15-windows-x64-portable.zip`, `jyroxa-browser-extension.zip`, and `SHA256SUMS-0.1.15.txt`. `gh release view v0.2.0-rc.1` returned not found. The API list visible to the active `gh` account contained no draft. Pages `https://darkhorse31.github.io/fetchlumo/` was reachable.

Verdict key: **Accurate** = left as-is. **Fixed** = inaccurate or overstated and edited. **Finding** = left for the owner.

## GitHub packages and download links

| Claim checked | File/line | Verdict | Action taken |
| --- | --- | --- | --- |
| Public latest release is the current download target | `README.md` 90–98; `site/index.html` 64; `site/install.html` 48 | Accurate after edit | Confirmed `releases/latest` resolves to Jyroxa v0.1.15. README already listed the Jyroxa asset names. Site download/install copy was updated to name that release. |
| Published asset names exist on latest | `README.md` 93–98 | Accurate | Names match `gh release view` for v0.1.15. |
| `fetchlumo-browser-extension.zip` is the public download | `site/install.html` 71 (before) | Fixed | Latest public zip is `jyroxa-browser-extension.zip`. Install copy now downloads that file and notes the candidate zip is unpublished. |
| v0.2.0-rc.1 is a public GitHub release | Handover vs `gh release list` | Finding | Draft not visible with the active account. Public docs now say the candidate is unpublished. Owner needs Darkhorse31 auth to inspect the draft. |
| Android APK is on the latest public release | `README.md` 5, 60–62; site Android copy | Fixed | v0.1.15 assets contain no APK. Docs now say Android is source-only for the current public release. |
| Site/repo links: Pages, Releases, Issues, LICENSE, CONTRIBUTING, android README | Site footers and install/FAQ links | Accurate | Targets exist in the repo and the public URLs responded. GitHub blob pages returned HTML with empty extracted source in this environment; local files exist. |
| README/site links to `reports/release-0.1.3-bench.log` and `reports/torrent-bench-0.1.8.tsv` | `README.md` 22, 37; `site/features.html` 66 (before) | Fixed | Files are absent; `reports/` is gitignored after commit `64b26e2`. README no longer links the missing files. Features page now cites the v0.1.8 release notes. |

## Branding and release status

| Claim checked | File/line | Verdict | Action taken |
| --- | --- | --- | --- |
| Fetchlumo is the product name for current public downloads | `README.md` 5; `site/index.html` 6–12, 61–68 | Fixed | Fetchlumo is described as a pending display name on the unpublished v0.2 candidate. Public stable remains Jyroxa v0.1.15. No “cleared brand” claim was present; docs now state clearance is pending. |
| v0.2 is a public preview ready to try | `README.md` 102 (before) | Fixed | Replaced “preview” wording with unpublished draft prerelease / unsigned / failed HTTP gate. |
| CHANGELOG 0.2.0-rc.1 is a normal published release | `CHANGELOG.md` 1–3 | Fixed | Added draft/prerelease status and the open gates. |
| UPGRADE.md treats the candidate as qualification-only | `docs/migration/UPGRADE.md` 3 | Fixed | Kept the qualification framing and added unsigned installer, pending clearance, failed HTTP gate, and incomplete Android qualification. |
| RELEASE_GATE.md claims the candidate passed | `docs/RELEASE_GATE.md` 74–76 | Fixed | Procedure already required all checks to pass. Added an opening statement that the document is not a pass certificate for v0.2.0-rc.1. |
| Tauri product name Fetchlumo / identifier `com.jyroxa.app` | `apps/desktop/src-tauri/tauri.conf.json` 3–4, 17 | Accurate | Display name vs technical identifier matches the compatibility rule. No description field claims signed/stable/cleared. |
| Desktop `package.json` version | `apps/desktop/package.json` 4 | Accurate | Version is `0.2.0-rc.1`. No marketing description field. |
| `site/js/main.js` product or download claims | `site/js/main.js` | Accurate | Theme and nav only. Storage key `jyroxa-site-theme` is a technical identifier and was left unchanged. |

## Platform support

| Claim checked | File/line | Verdict | Action taken |
| --- | --- | --- | --- |
| Windows and Android as current shipped platforms | `README.md` 5; `site/index.html` 6, 12, 61; OG image | Fixed on HTML/README | Copy now limits published packages to Windows Jyroxa v0.1.15 and marks Android as source/unqualified. `site/assets/og-image.png` still shows “Windows and Android” and fixture speeds; image was not redesigned. |
| Linux or macOS support in v0.2 | Audited HTML/README/CHANGELOG/UPGRADE/RELEASE_GATE | Accurate | No Linux/macOS support claim found. FAQ and README now state there are no such packages. |
| Android features listed as current published product | `README.md` 60–67; `site/index.html` 141–142; `site/features.html` 136–144; `site/faq.html` 55–56; `site/install.html` 97–98 | Fixed | Added “source tree / no APK on latest / qualification incomplete”. |
| Browser packages are store packages | `site/features.html` 123 | Fixed | Clarified unpacked ZIP, loaded manually; published name is `jyroxa-browser-extension.zip`. |
| CLI crate name `jyroxa-cli` as the user command | `site/index.html` 144 (before) | Fixed | User-facing commands are `fetchlumo` and compatible `jyroxa`. |

## Performance, screenshots, and feature honesty

| Claim checked | File/line | Verdict | Action taken |
| --- | --- | --- | --- |
| Historical HTTP/torrent tables as current Fetchlumo v0.2 results | `README.md` 9–39; `site/index.html` 69, 93–124; `site/faq.html` 64–76 | Accurate | Tables name Jyroxa v0.1.3 / v0.1.8 and include method limits. Left in place. They are not v0.2 throughput claims. |
| Screenshots are live performance evidence | `README.md` 69–87; `site/index.html` 71–74; `site/screenshots.html` 7, 48 | Fixed | Captures show fixture rows and speeds such as 182 MB/s total. Added explicit example/fixture / not-a-benchmark statements. |
| Settings General includes temp directories and language | `site/features.html` 91 (before) | Fixed | Desktop General tab has save folder, category folders, tray/startup/notifications/sleep/auto-resume. No language or temp-directory control was found. |
| Media site list is a guarantee | `site/index.html` 90; `site/features.html` 71–72; `site/faq.html` 60–61 | Accurate | Pages already say examples, not a guarantee. |
| Telegram is a default always-on feature | `site/features.html` 132–133; `site/faq.html` 90–91 | Accurate | Marked optional Cargo feature. |
| “Official Chromium ID” as brand clearance | `site/install.html` 75; `site/features.html` 125 (before) | Fixed | Wording changed to the ID used by the shipped key, so “official” is not read as brand clearance. |
| Unsigned/unqualified candidate described as stable, production-ready, or signed | Audited files | Accurate after edits | No remaining audited sentence calls v0.2.0-rc.1 stable, signed, or production-ready. |

## Files checked with no product-claim edit

| File | Verdict | Action taken |
| --- | --- | --- |
| `site/js/main.js` | Accurate | None |
| `apps/desktop/package.json` | Accurate | None |
| `apps/desktop/src-tauri/tauri.conf.json` | Accurate | None |

## Out-of-scope findings for the owner

These were seen during link/claim checks and were not rewritten, because they sit outside the listed audit files or would be a redesign:

- `docs/BENCHMARK.md` still links gitignored `reports/*` files.
- `CONTRIBUTING.md` and `android/README.md` still use the Jyroxa name only.
- `site/assets/og-image.png` still advertises Windows and Android and shows fixture speeds.
- `site/index.html` sponsor block still contains a TODO.
- Crate descriptions in several `Cargo.toml` files still say Jyroxa; those are package metadata for technical crate names.
- Current screenshots still show the small header logo the owner questioned.
- Draft release `v0.2.0-rc.1` could not be inspected with the active `gh` account.
