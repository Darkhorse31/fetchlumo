# Fetchlumo browser extension

Chromium (Chrome, Edge) and Firefox WebExtension that intercepts downloads and forwards them to the Fetchlumo desktop app via the native messaging host (`jyroxa-native-host`).

The shipped manifest includes a stable `key`; the Chromium extension ID is **`njgbdpacpmohafoefmcmnmhdjpjmjipe`** (private key is kept outside the repo).

## Load unpacked (development)

1. Build `jyroxa-native-host` and `jyroxa-desktop`; keep `jyroxa-native-host.exe` next to `jyroxa-desktop.exe`.
2. Start Fetchlumo once — the native host is registered automatically for Chrome, Edge, Brave, Chromium and Firefox in HKCU. The installer also registers it without opening the app.
3. Chrome: `chrome://extensions` → Developer mode → Load unpacked → this folder.
4. Edge: `edge://extensions` → Load unpacked.
5. Firefox: build and load the Firefox package described in [Firefox](#firefox). The `manifest.json` in this folder is for Chromium only.

Hold **Alt** while clicking a link to skip interception for ~30 seconds.

Automatic capture requires **Capture downloads**, **Start downloads without asking** and a desktop app and native host that support capture protocol 1. Direct HTTP(S) downloads without browser cookies or URL credentials can be captured. Signed links with query parameters, redirected downloads and magnet links follow the browser or operating system's usual handling. You can still send media and links explicitly from the extension.

If the browser confirms cancellation but loses its connection to Fetchlumo, start Fetchlumo and click **Refresh connection** in the extension popup. This checks the same request and retries its existing handoff. If the popup reports uncertainty, check the browser downloads and Fetchlumo queue before starting the download again.

## Headless verification

Run `npm test` here for the extension unit tests. Build the workspace release binaries and the desktop `release-gate` feature, prepare video sidecars with `scripts/fetch-video-sidecars.ps1`, then run `npm run test:integration`. Registration tests use temporary data and registry prefixes. Live video tests use the windowless engine with an isolated named pipe; they never start the desktop GUI or write into the user's Downloads folder.

The Windows video bundle includes Node (with its license), yt-dlp (with EJS), and ffmpeg. Add Download accepts YouTube watch, short and Shorts URLs, shows qualities, and offers optional browser cookies plus Retry when YouTube asks for sign-in. Without sign-in requirements, browser cookies are unnecessary. Chromium cookie encryption may prevent yt-dlp from reading a browser profile; sending a link from the extension supplies its cookies directly.

## Quick actions & shortcuts

- **Popup quick actions**: Send the active HTTP/HTTPS page or all links on the active page to Fetchlumo, and pause/resume automatic capture for the current site's domain.
- **Keyboard shortcuts**: `Ctrl+Shift+Y` sends the current page to Fetchlumo; `Ctrl+Shift+U` sends all links on the current page to Fetchlumo.
- **Context menu**: Right-clicking a link or direct `<audio>`/`<video>` element sends its URL (`linkUrl` or `srcUrl`) to Fetchlumo.

## Firefox

Requires Firefox 140 or later on desktop.

1. Run `npm run build:firefox` here (or `node scripts/package-browser-ext-firefox.mjs` from the repository root). This writes `dist/fetchlumo-browser-extension-firefox.xpi` and an unpacked copy in `dist/fetchlumo-browser-extension-firefox/`. `npm run lint:firefox` rebuilds and runs `web-ext lint`.
2. Open `about:debugging` → **This Firefox** → **Load Temporary Add-on…** and choose the `.xpi` (or the `manifest.json` in the unpacked copy). Firefox removes temporary add-ons when it restarts.

The build derives a Firefox manifest from `manifest.json`: an event-page `background.scripts` entry, no Chrome `key`, `version_name` or `downloads.shelf`, and the add-on ID `jyroxa-browser@jyroxa`. Because Mozilla treats data sent to a native app as transmission, the manifest declares `browsingActivity` (URLs), `websiteContent` (page HTML for link grabbing) and `authenticationInfo` (cookies sent with video handoffs).

The `.xpi` is **unsigned**. Release Firefox installs an add-on permanently only after Mozilla signs it through addons.mozilla.org (AMO). This project has not submitted or published it there.

Firefox's downloads API has no `finalUrl` and reports only the final URL, so the extension skips redirected downloads by watching navigation redirects. That tracking is best effort and is lost if the background page suspends first.

**Native host registration.** On Windows, the installer (`jyroxa-browser-register.exe install`) and each Fetchlumo start write `%LOCALAPPDATA%\Jyroxa\native-host\com.jyroxa.browser.firefox.json`, which lists `jyroxa-browser@jyroxa` in `allowed_extensions`. They point the default value of `HKCU\Software\Mozilla\NativeMessagingHosts\com.jyroxa.browser` at that file. Firefox reports a missing, invalid or disallowed registration as `No such native application`, which the popup shows as **Host unavailable**.
