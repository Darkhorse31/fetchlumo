import { connectionFailureReason } from "./native.js";

const BLOCKED_SCHEMES = new Set([
  "javascript:",
  "file:",
  "data:",
  "chrome:",
  "edge:",
  "about:",
  "blob:",
  "ftp:",
  "moz-extension:",
  "chrome-extension:",
  "magnet:",
]);

export function validateManualUrl(input) {
  if (typeof input !== "string") {
    return { ok: false, reason: "Enter a valid http or https URL." };
  }
  const trimmed = input.trim();
  if (!trimmed) {
    return { ok: false, reason: "URL cannot be empty." };
  }

  const schemeMatch = trimmed.match(/^([a-zA-Z][a-zA-Z0-9+.-]*):/);
  let candidate = trimmed;
  if (schemeMatch) {
    const scheme = schemeMatch[1].toLowerCase() + ":";
    if (BLOCKED_SCHEMES.has(scheme)) {
      return { ok: false, reason: `Unsupported URL scheme: ${scheme}` };
    }
    if (scheme !== "http:" && scheme !== "https:") {
      return { ok: false, reason: `Only http and https URLs are supported.` };
    }
  } else {
    if (!/^[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}(\/|$|\?|#)/.test(trimmed)) {
      return { ok: false, reason: "Enter a valid http or https URL." };
    }
    candidate = `https://${trimmed}`;
  }

  let parsed;
  try {
    parsed = new URL(candidate);
  } catch {
    return { ok: false, reason: "Malformed URL." };
  }

  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return { ok: false, reason: "Only http and https URLs are supported." };
  }

  if (parsed.username || parsed.password) {
    return { ok: false, reason: "URLs with embedded credentials are not allowed." };
  }

  if (!parsed.hostname) {
    return { ok: false, reason: "URL must include a valid host." };
  }

  return { ok: true, url: parsed.toString() };
}

export function sanitizeFilename(name) {
  if (typeof name !== "string") {
    return undefined;
  }
  let cleaned = name
    .replace(/[\x00-\x1f\x7f]/g, "")
    .replace(/[<>:"/\\|?*]/g, "")
    .trim()
    .replace(/^\.+/, "")
    .trim();

  if (cleaned.length > 200) {
    cleaned = cleaned.slice(0, 200).trim();
  }

  return cleaned ? cleaned : undefined;
}

export function safeReferrer(referrer, targetUrl) {
  if (typeof referrer !== "string" || !referrer.trim()) {
    return undefined;
  }
  let refParsed;
  let targetParsed;
  try {
    refParsed = new URL(referrer.trim());
    targetParsed = new URL(targetUrl);
  } catch {
    return undefined;
  }

  if (refParsed.protocol !== "http:" && refParsed.protocol !== "https:") {
    return undefined;
  }
  if (refParsed.username || refParsed.password) {
    return undefined;
  }
  if (refParsed.origin !== targetParsed.origin) {
    return undefined;
  }

  return `${refParsed.origin}${refParsed.pathname}`;
}

export function buildRecapturePayload({ url, referrer, filename, pageUrl } = {}) {
  const validated = validateManualUrl(url);
  if (!validated.ok) {
    return { ok: false, reason: validated.reason };
  }

  const payload = {
    type: "handoff",
    url: validated.url,
    recapture: true,
  };

  const safeRef = safeReferrer(referrer, validated.url);
  if (safeRef) {
    payload.referrer = safeRef;
  }

  const safeName = sanitizeFilename(filename);
  if (safeName) {
    payload.filename = safeName;
  }

  const safePage = safeReferrer(pageUrl, validated.url);
  if (safePage) {
    payload.page_url = safePage;
  }

  return { ok: true, payload };
}

function formatRelativeTime(timestamp, nowMs) {
  if (typeof timestamp !== "number" || !Number.isFinite(timestamp)) {
    return null;
  }
  const diffSec = Math.max(0, Math.floor((nowMs - timestamp) / 1000));
  if (diffSec < 10) return "just now";
  if (diffSec < 60) return `${diffSec}s ago`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDays = Math.floor(diffHr / 24);
  return `${diffDays}d ago`;
}

function classifyFailureState(errText) {
  const m = (errText || "").toLowerCase();
  if (
    !m ||
    m.includes("disconnected") ||
    m.includes("pipe not available") ||
    m.includes("not found") ||
    m.includes("timeout") ||
    m.includes("timed out")
  ) {
    return "disconnected";
  }
  return "error";
}

export function createConnectionHealth({ now = () => Date.now() } = {}) {
  let state = "disconnected";
  let lastSuccessfulPing = null;
  let message = "Fetchlumo is not reachable. Start the Fetchlumo desktop app, then click Refresh connection.";
  let detail = "";

  function transition(event, payload) {
    switch (event) {
      case "ping_start":
        state = "reconnecting";
        message = "Reconnecting to Fetchlumo…";
        detail = "";
        break;
      case "ping_success":
        state = "connected";
        lastSuccessfulPing = now();
        message = "Connected to Fetchlumo";
        detail = "";
        break;
      case "ping_failure": {
        const errText = typeof payload === "string" ? payload : payload?.error || "";
        state = classifyFailureState(errText);
        const info = connectionFailureReason(errText);
        message = info.short || "Fetchlumo is not reachable";
        detail =
          info.detail ||
          "Start the Fetchlumo desktop app, then click Refresh connection.";
        break;
      }
      default:
        break;
    }
    return getStatus();
  }

  function getStatus() {
    const lastConnectedText = formatRelativeTime(lastSuccessfulPing, now());
    return {
      state,
      lastSuccessfulPing,
      lastConnectedText,
      message,
      detail,
    };
  }

  return {
    transition,
    getStatus,
  };
}
