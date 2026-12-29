const api = globalThis.browser ?? globalThis.chrome;
const HOST = "com.jyroxa.browser";

// Chromium now also exposes `browser`, so detect Gecko by its extension scheme.
export const isFirefox = () => api?.runtime?.getURL?.("")?.startsWith("moz-extension://") === true;

const DEFAULT_SETTINGS = {
  enabled: true,
  minSizeBytes: 0,
  fileTypes: {
    archives: true,
    programs: true,
    video: true,
    audio: true,
    documents: true,
    iso: true,
  },
  silentAdd: false,
  captureProtocol: 0,
  disabledHosts: [],
  videoGrabEnabled: true,
};

let cachedSettings = { ...DEFAULT_SETTINGS, disabledHosts: [] };
let lastSettingsFetch = 0;

function mapSettings(raw) {
  if (!raw) return { ...DEFAULT_SETTINGS, disabledHosts: [] };
  const ft = raw.file_types || raw.fileTypes || {};
  return {
    enabled: raw.enabled !== false,
    minSizeBytes: raw.min_size_bytes ?? raw.minSizeBytes ?? 0,
    fileTypes: {
      archives: ft.archives !== false,
      programs: ft.programs !== false,
      video: ft.video !== false,
      audio: ft.audio !== false,
      documents: ft.documents !== false,
      iso: ft.iso !== false,
    },
    silentAdd: Boolean(raw.silent_add ?? raw.silentAdd),
    captureProtocol: raw.capture_protocol === 1 ? 1 : 0,
    disabledHosts: raw.disabled_hosts || raw.disabledHosts || [],
    videoGrabEnabled: raw.video_grab_enabled ?? raw.videoGrabEnabled ?? true,
  };
}

export function connectionFailureReason(errText) {
  const raw = (errText || "").trim();
  const m = raw.toLowerCase();
  if (!m) {
    return {
      short: "Fetchlumo not reachable",
      detail: "No response from the native messaging host.",
    };
  }
  if (m.includes("pipe not available")) {
    return {
      short: "Fetchlumo not running",
      detail: "The native host started, but Fetchlumo is not responding. Start Fetchlumo, then click Refresh connection.",
    };
  }
  if (
    m.includes("failed to start") || m.includes("cannot find the file") ||
    m.includes("file not found")
  ) {
    return {
      short: "Host failed to start",
      detail: "The browser could not start or communicate with Fetchlumo's native host. Repair Fetchlumo's installation, then click Refresh connection. " + raw,
    };
  }
  if (
    m.includes("error when communicating") || m.includes("native host has exited") ||
    m.includes("native application tried to send")
  ) {
    return {
      short: "Host connection failed",
      detail: "Fetchlumo's native host exited or sent an invalid response. Repair Fetchlumo's installation, then click Refresh connection. " + raw,
    };
  }
  if (
    m.includes("native messaging host not found") ||
    m.includes("specified native messaging host not found") ||
    m.includes("specify native messaging host") ||
    m.includes("no such native application")
  ) {
    return {
      short: "Host unavailable",
      detail:
        "The browser could not load com.jyroxa.browser. Its registration, manifest, or host file may be missing or invalid. In Fetchlumo Settings > Browser, click Install / update host, then Refresh connection. Repair the installation if it still fails.",
    };
  }
  if (m.includes("forbidden") || m.includes("access to the specified native messaging host")) {
    return {
      short: "Extension not allowed",
      detail:
        "The native host rejected this extension ID. Load the official Fetchlumo extension or add your ID in Fetchlumo settings.",
    };
  }
  if (m.includes("native host not installed") || m.includes("integration token missing")) {
    return {
      short: "Host not configured",
      detail: "The host started, but Fetchlumo's pairing token is missing. Repair browser integration in Fetchlumo Settings > Browser, then click Refresh connection.",
    };
  }
  if (m.includes("timeout")) {
    return {
      short: "No response",
      detail: "The native host did not answer in time. Fetchlumo may not be running.",
    };
  }
  if (
    m.includes("desktop pipe not available") ||
    m.includes("pipe not available") ||
    m.includes("unavailable")
  ) {
    return {
      short: "Fetchlumo not running",
      detail:
        "The native host is registered but Fetchlumo is not responding. Start Fetchlumo, then click Refresh connection.",
    };
  }
  if (
    m === "disconnected" || m.includes("disconnected from port") ||
    m.includes("postmessage on disconnected port")
  ) {
    return {
      short: "Connection lost",
      detail:
        `The native host closed the connection. Restart Fetchlumo and fully quit ${isFirefox() ? "Firefox" : "Chrome"} if you just updated.`,
    };
  }
  if (m.includes("chrome") || m.includes("reload")) {
    return {
      short: "Fetchlumo not reachable",
      detail: m,
    };
  }
  return {
    short: "Fetchlumo not reachable",
    detail: errText,
  };
}

export async function sendNative(payload, timeoutMs = 12_000) {
  return new Promise((resolve) => {
    let port;
    let timer;
    let settled = false;
    const finish = (value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(value);
      try { port?.disconnect(); } catch {}
    };
    try {
      port = api.runtime.connectNative(HOST);
      timer = setTimeout(() => finish({ ok: false, error: "timeout" }), timeoutMs);
      port.onMessage.addListener(finish);
      port.onDisconnect.addListener(() => {
        // Chrome reports on runtime.lastError, Firefox on port.error.
        const error = api.runtime.lastError?.message || port.error?.message || "disconnected";
        finish({ ok: false, error });
      });
      port.postMessage(payload);
    } catch (error) {
      finish({ ok: false, error: error.message || String(error) });
    }
  });
}

export async function refreshSettingsFromApp() {
  if (Date.now() - lastSettingsFetch < 5000) {
    return cachedSettings;
  }
  const local = await api.storage.local.get(["jyroxaEnabled", "jyroxaSettings"]);
  if (local.jyroxaSettings) {
    cachedSettings = mapSettings(local.jyroxaSettings);
  }
  const res = await sendNative({ type: "get_settings" });
  if (res?.ok && res.settings) {
    const settings = { ...res.settings, capture_protocol: res.capture_protocol };
    cachedSettings = mapSettings(settings);
    await api.storage.local.set({ jyroxaSettings: settings });
    lastSettingsFetch = Date.now();
  }
  if (local.jyroxaEnabled === false) {
    cachedSettings.enabled = false;
  }
  return cachedSettings;
}

export async function probeVideoFormats(pageUrl) {
  return sendNative(
    { type: "probe_video_formats", page_url: pageUrl },
    120_000,
  );
}

export async function pingApp() {
  const res = await sendNative({ type: "ping" });
  return Boolean(res?.ok && res.connected);
}

export function pingFailureFromResponse(res) {
  if (res?.ok && res.connected) {
    return null;
  }
  if (res?.error) {
    return connectionFailureReason(res.error);
  }
  return connectionFailureReason("disconnected");
}

export function extEnabled() {
  return cachedSettings.enabled !== false;
}

export function getCachedSettings() {
  return cachedSettings;
}
