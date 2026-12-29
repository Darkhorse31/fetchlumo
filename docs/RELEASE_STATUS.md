# Release status notes

These notes were moved out of the public README so the README can describe the published downloads. They are for maintainers and testers.

## Current published builds (checked 29 December 2026)

- Latest stable GitHub release: **Jyroxa v0.1.15** (Windows installer, portable zip, browser extension, `SHA256SUMS-0.1.15.txt`). No Android APK.
- Public prerelease: **Fetchlumo v0.2.0-beta.1 (Unsigned Preview)** with Windows installer and portable zip, debug-signed `Fetchlumo-v0.2.0-beta.1-com.fetchlumo.app-debug.apk`, browser extension, and `SHA256SUMS.txt`.
- Draft release: **v0.2.0-rc.1** remains unpublished.

## Name and domain

Fetchlumo is the display name used for the v0.2 line (formerly Jyroxa). Name and domain clearance was still pending in earlier candidate notes. Older stable packages keep Jyroxa file names.

## Android qualification (internal)

v0.2 Android emulator qualification passed under `com.fetchlumo.app.debug`: clean install alongside old `com.jyroxa.app.debug`, launch with no crashes, 48 MiB download with matching SHA-256, Pause/Resume holding paused state and resuming mid-chunk via byte ranges, 48/48 JVM unit tests. Physical arm64-v8a/armeabi-v7a device testing and the owner release signing key for `com.fetchlumo.app` were still pending before a public release-signed package. The published preview APK is debug-signed.

There are no Linux or macOS packages in v0.2.

## v0.2.0-rc.1 draft

Fetchlumo v0.2.0-rc.1 is an unpublished draft prerelease for qualification. It is not the public latest release, the Windows candidate installer is unsigned, and the HTTP throughput gate versus v0.1.15 has not passed. See [docs/migration/UPGRADE.md](migration/UPGRADE.md) and [docs/audit/HTTP_THROUGHPUT_REGRESSION.md](audit/HTTP_THROUGHPUT_REGRESSION.md).

## Benchmarks

HTTP comparison tables and method notes remain in [docs/BENCHMARK.md](BENCHMARK.md). They are not reproduced here.

The previous README also recorded a BitTorrent comparison against aria2c 1.37.0 for Debian 13.7.0 amd64 netinst on v0.1.8 (three runs each on the same Windows host). Those figures are also listed on the [v0.1.8 GitHub release notes](https://github.com/Darkhorse31/fetchlumo/releases/tag/v0.1.8). The raw TSV previously stored at `reports/torrent-bench-0.1.8.tsv` is not present in the current tree.

| Client | Run | Metadata (ms) | Total (s) | Avg (MiB/s) |
| --- | ---: | ---: | ---: | ---: |
| Fetchlumo | 1 | 233 | 16.4 | 55.37 |
| Fetchlumo | 2 | 318 | 18.8 | 44.37 |
| Fetchlumo | 3 | 282 | 16.4 | 50.23 |
| aria2c | 1 | — | 50.5 | 14.96 |
| aria2c | 2 | — | 49.9 | 15.15 |
| aria2c | 3 | — | 50.4 | 14.99 |

**Not in v0.1.8:** BEP-19 web seeds via the multi-connection HTTP engine (librqbit peers/DHT only for now).

## Stream recovery

Disk-backed HLS/DASH recovery (`crates/jyroxa-core/src/stream/cache.rs`, commit `891b4e9`, 29 December 2026) is merged to main after the v0.2.0-beta.1 tag. It is not in v0.1.15 or v0.2.0-beta.1.
