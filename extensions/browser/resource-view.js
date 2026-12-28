import { formatBytes, mediaLabel } from "./media-monitor.js";
import { sanitizeFilename } from "./recapture.js";

const ALLOWED_KINDS = new Set(["hls", "dash", "audio", "video", "other"]);
const MAX_RESOURCE_ITEMS = 200;

function parseSafeHttpUrl(rawUrl) {
  if (typeof rawUrl !== "string") return null;
  const trimmed = rawUrl.trim();
  if (!trimmed) return null;
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return null;
  }
  if (parsed.username || parsed.password) {
    return null;
  }
  if (!parsed.hostname) {
    return null;
  }
  return parsed;
}

export function redactResourceUrl(url) {
  const parsed = parseSafeHttpUrl(url);
  if (!parsed) return "";
  return `${parsed.origin}${parsed.pathname}`;
}

function classifyKind(entry, parsedUrl) {
  if (entry?.kind && ALLOWED_KINDS.has(entry.kind)) {
    return entry.kind;
  }
  const path = parsedUrl.pathname.toLowerCase();
  const mime = typeof entry?.mime === "string" ? entry.mime.toLowerCase() : "";
  if (path.endsWith(".m3u8") || mime.includes("mpegurl")) return "hls";
  if (path.endsWith(".mpd") || mime.includes("dash+xml")) return "dash";
  if (mime.startsWith("audio/") || /\.(mp3|m4a|aac|ogg|opus|flac|wav)$/i.test(path)) return "audio";
  if (mime.startsWith("video/") || /\.(mp4|webm|m4v|mov|mkv|avi)$/i.test(path)) return "video";
  return "other";
}

function suggestFilename(parsedUrl, kind) {
  const segments = parsedUrl.pathname.split("/").filter(Boolean);
  const rawBase = segments.length > 0 ? segments[segments.length - 1] : "";
  let decoded = rawBase;
  try {
    decoded = decodeURIComponent(rawBase);
  } catch {
    decoded = rawBase;
  }
  const sanitized = sanitizeFilename(decoded);
  if (sanitized) return sanitized;
  if (kind === "hls") return "stream.m3u8";
  if (kind === "dash") return "stream.mpd";
  if (kind === "audio") return "audio";
  if (kind === "video") return "video";
  return "resource";
}

export function normalizeResourceEntry(entry) {
  if (!entry || typeof entry !== "object") return null;
  const parsed = parseSafeHttpUrl(entry.url);
  if (!parsed) return null;

  const kind = classifyKind(entry, parsed);
  const size = typeof entry.size === "number" && Number.isFinite(entry.size) && entry.size > 0
    ? entry.size
    : null;
  const bandwidth = typeof entry.bandwidth === "number" && Number.isFinite(entry.bandwidth) && entry.bandwidth > 0
    ? entry.bandwidth
    : null;
  const resolution = typeof entry.resolution === "string" && entry.resolution.trim()
    ? entry.resolution.trim()
    : null;

  const label = mediaLabel({
    url: parsed.toString(),
    kind,
    size,
    bandwidth,
    resolution,
    label: typeof entry.label === "string" && entry.label.trim() ? entry.label.trim() : undefined,
  });

  const displayUrl = `${parsed.origin}${parsed.pathname}`;
  const host = parsed.hostname;
  const filename = suggestFilename(parsed, kind);
  const sizeLabel = size ? formatBytes(size) : "";
  const initiator = redactResourceUrl(entry.initiator) || null;

  return {
    url: parsed.toString(),
    displayUrl,
    host,
    kind,
    label,
    filename,
    mime: typeof entry.mime === "string" ? entry.mime : null,
    size,
    sizeLabel,
    bandwidth,
    resolution,
    initiator,
  };
}

function matchesKind(item, kindFilter) {
  if (!kindFilter || kindFilter === "all") return true;
  if (kindFilter === "streams") {
    return item.kind === "hls" || item.kind === "dash";
  }
  return item.kind === kindFilter;
}

function matchesQuery(item, query) {
  if (typeof query !== "string" || !query.trim()) return true;
  const q = query.trim().toLowerCase();
  return (
    item.label.toLowerCase().includes(q) ||
    item.filename.toLowerCase().includes(q) ||
    item.host.toLowerCase().includes(q)
  );
}

export function buildResourceList(entries, { kind, query, sort } = {}) {
  if (!Array.isArray(entries)) return [];
  const seen = new Set();
  const normalized = [];

  for (const entry of entries) {
    const item = normalizeResourceEntry(entry);
    if (!item) continue;
    if (seen.has(item.url)) continue;
    seen.add(item.url);
    normalized.push(item);
  }

  const filtered = normalized.filter(
    (item) => matchesKind(item, kind) && matchesQuery(item, query)
  );

  if (sort === "size") {
    filtered.sort((a, b) => {
      const aKnown = a.size !== null;
      const bKnown = b.size !== null;
      if (aKnown && !bKnown) return -1;
      if (!aKnown && bKnown) return 1;
      if (aKnown && bKnown && b.size !== a.size) return b.size - a.size;
      return 0;
    });
  } else if (sort === "name") {
    filtered.sort((a, b) => a.label.localeCompare(b.label));
  }

  return filtered.slice(0, MAX_RESOURCE_ITEMS);
}

export function summarizeResources(list) {
  const summary = {
    total: 0,
    hls: 0,
    dash: 0,
    audio: 0,
    video: 0,
    other: 0,
    totalBytes: 0,
  };
  if (!Array.isArray(list)) return summary;

  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    summary.total += 1;
    if (item.kind === "hls") summary.hls += 1;
    else if (item.kind === "dash") summary.dash += 1;
    else if (item.kind === "audio") summary.audio += 1;
    else if (item.kind === "video") summary.video += 1;
    else summary.other += 1;
    if (typeof item.size === "number" && Number.isFinite(item.size) && item.size > 0) {
      summary.totalBytes += item.size;
    }
  }

  return summary;
}

export function buildResourceHandoffPayload(entry, { pageUrl } = {}) {
  const rawUrl = typeof entry === "string" ? entry : entry?.url;
  const parsed = parseSafeHttpUrl(rawUrl);
  if (!parsed) {
    return { ok: false, reason: "Only valid http or https URLs without credentials are allowed." };
  }

  const payload = {
    type: "handoff",
    url: parsed.toString(),
  };

  const rawFilename = typeof entry === "object" && entry !== null ? entry.filename : undefined;
  const cleanFilename = sanitizeFilename(rawFilename) || suggestFilename(parsed, classifyKind(entry, parsed));
  if (cleanFilename) {
    payload.filename = cleanFilename;
  }

  const rawReferrer = typeof entry === "object" && entry !== null ? entry.referrer || entry.initiator : undefined;
  const cleanReferrer = redactResourceUrl(rawReferrer);
  if (cleanReferrer) {
    payload.referrer = cleanReferrer;
  }

  const cleanPageUrl = redactResourceUrl(pageUrl);
  if (cleanPageUrl) {
    payload.page_url = cleanPageUrl;
  }

  return { ok: true, payload };
}
