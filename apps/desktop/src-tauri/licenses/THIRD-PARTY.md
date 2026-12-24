# Fetchlumo Windows sidecars

Fetchlumo invokes independently distributed command-line tools. The version and
SHA-256 pins for the media binaries are recorded in scripts/video-sidecars.lock.json.

- FFmpeg 9.1 essentials build by Gyan, GPL v3. The original license and build
  README accompany the executable. Upstream binary release and build data:
  https://github.com/GyanD/codexffmpeg/releases/tag/9.1
  Source revision: https://github.com/FFmpeg/FFmpeg/commit/74e4393595
- yt-dlp 2026.11.23, distributed Windows executable. The upstream source is
  Unlicense and the PyInstaller executable includes GPLv3+ code.
  Release: https://github.com/yt-dlp/yt-dlp/releases/tag/2026.11.23
  Source archive: https://github.com/yt-dlp/yt-dlp/releases/download/2026.11.23/yt-dlp.tar.gz
  Upstream license and third-party notices accompany the executable.
- Node.js is shipped with its upstream LICENSE file. Its version is reported
  by node.exe --version, and the matching source tag is available at
  https://github.com/nodejs/node/releases.
- Fetchlumo source and application code are MIT licensed. The Tauri installer
  template is attributed in licenses/tauri-template-LICENSE-MIT.md.
- Microsoft Fluent System Icons used for generated desktop, tray, installer and
  extension artwork are MIT licensed. The copyright notice is in
  licenses/FLUENT-ICONS-LICENSE.txt.
