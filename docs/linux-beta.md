# Linux beta groundwork

Fetchlumo's x86_64 Linux build is an unsigned beta for evaluation. Linux is not a supported release platform.

The **Linux beta (x86_64)** verification job on Ubuntu 24.04 runs the full default core test suite with its existing opt-in live tests disabled. It builds the desktop app with embedded frontend assets, the `jyroxa` and `fetchlumo` CLI binaries, the native host, and the FFI library. It runs `--version` and `--help` on both CLI binaries. The workflow artifact contains `fetchlumo-<version>-linux-x86_64-beta-unsigned.tar.gz` with the desktop app, both CLI names, the native host, a README, a license, and `SHA256SUMS`.

## Build locally

Use an x86_64 Ubuntu 24.04 environment with `rustup`, stable Rust, and Node.js 24 with npm. From the repository root, run the following commands.

```bash
sudo apt update
sudo apt install build-essential pkg-config file patchelf \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libdbus-1-dev libxdo-dev

export CARGO_BUILD_RUSTC_WRAPPER=""
rustup toolchain install stable --profile minimal
cargo +stable test --locked -p jyroxa-core -- --test-threads=1
cargo +stable build --locked --release --target x86_64-unknown-linux-gnu \
  -p jyroxa-cli -p jyroxa-native-host -p jyroxa-ffi
(cd apps/desktop && npm ci && npm run build)
cargo +stable build --locked --release --target x86_64-unknown-linux-gnu \
  -p jyroxa-desktop --features tauri/custom-protocol
```

Run `./target/x86_64-unknown-linux-gnu/release/jyroxa-desktop` from a graphical desktop session. The Linux Tauri override selects DEB for future bundle work. The CI job produces the tarball.

## Run the CI artifact

On an x86_64 Ubuntu 24.04 desktop, install the runtime libraries and utilities.

```bash
sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0t64 libayatana-appindicator3-1 \
  librsvg2-2 libssl3t64 libdbus-1-3 libxdo3 xdg-utils ca-certificates
```

Extract the archive as your user into a directory that allows execution, run `sha256sum -c SHA256SUMS` inside that directory, then run `./jyroxa-desktop` or `./fetchlumo --help`. Keep `jyroxa` beside the desktop binary or put it on `PATH` for torrent downloads. You can also set `JYROXA_CLI` to an executable path. Video downloads use `yt-dlp` and `ffmpeg` beside the desktop binary, in `sidecars/`, or on `PATH`. Some sites also require a compatible JavaScript runtime such as Deno or Node.js.

The desktop uses the Tauri app data directory for settings and queue state. Crash logs go under `$XDG_DATA_HOME/Jyroxa` or `~/.local/share/Jyroxa`.

## Known limitations

- Browser native messaging registration and desktop handoff are unavailable on Linux. The native host is built to verify portability.
- Run one desktop instance per user. Single-instance locking and URL forwarding between instances are pending.
- Tray behavior in different desktop environments is unverified. Autostart, sleep inhibition, and `.torrent` and `magnet:` associations are pending.
- Signed packages and install and upgrade testing are pending. Desktop launch, file permissions, and WebKitGTK behavior still need testing on real Linux desktops and distributions.
