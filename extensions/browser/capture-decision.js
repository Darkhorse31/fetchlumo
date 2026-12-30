import { evaluateCapturePolicy } from "./capture-policy.js";

export const SKIP_NEXT_KEY = "fetchlumoSkipNextDownload";

function parseHttpUrl(value) {
  if (typeof value !== "string" || !value) return null;
  try {
    const parsed = new URL(value);
    if (!["http:", "https:"].includes(parsed.protocol)) return null;
    if (parsed.username || parsed.password) return null;
    return parsed;
  } catch {
    return null;
  }
}

export function resolveCaptureUrl(item) {
  const finalParsed = parseHttpUrl(item?.finalUrl);
  if (finalParsed) return finalParsed.href;
  const original = parseHttpUrl(item?.url);
  return original ? original.href : "";
}

export function filenameForCapture(item, url) {
  const fromItem = String(item?.filename || "").split(/[/\\]/).pop()?.trim();
  if (fromItem) return fromItem;
  try {
    const leaf = decodeURIComponent(new URL(url).pathname.split("/").pop() || "").trim();
    if (leaf) return leaf;
  } catch {
  }
  return "download";
}

function skip(reason) {
  return { capture: false, cancelBrowser: false, reason, url: "", filename: "", finalUrl: "" };
}

export function decideBrowserCapture(item, ctx = {}) {
  if (!item?.url) return skip("no-url");
  if (item.incognito) return skip("incognito");
  if (item.byExtensionId) return skip("extension");
  if (ctx.bypass) return skip("bypass");
  if (ctx.skipNext) return skip("skip-next");
  if (ctx.settings?.enabled === false) return skip("off");
  if (ctx.captureProtocol != null && ctx.captureProtocol !== 1) return skip("protocol");
  if (ctx.settings?.captureProtocol != null && ctx.settings.captureProtocol !== 1) return skip("protocol");
  if (ctx.hostAvailable === false) return skip("host");

  const method = typeof ctx.method === "string" ? ctx.method.toUpperCase() : "";
  if (method && method !== "GET") return skip("method");

  const original = parseHttpUrl(item.url);
  const finalParsed = item.finalUrl ? parseHttpUrl(item.finalUrl) : original;
  if (item.url && !original && !parseHttpUrl(item.finalUrl)) return skip("scheme");
  if (!original && item.url) {
    try {
      const raw = new URL(item.url);
      if (raw.username || raw.password) return skip("credentials");
    } catch {
    }
  }
  if (!finalParsed && item.finalUrl) {
    try {
      const raw = new URL(item.finalUrl);
      if (raw.username || raw.password) return skip("credentials");
    } catch {
    }
  }
  const url = resolveCaptureUrl(item);
  if (!url) return skip("scheme");

  const postUrls = ctx.postUrls;
  if (postUrls && (postUrls.has?.(item.url) || postUrls.has?.(url) || postUrls.has?.(item.finalUrl))) {
    return skip("post");
  }

  const filename = filenameForCapture(item, url);
  if (!evaluateCapturePolicy({ ...item, url, filename }, ctx.settings || {}, ctx.policy)) {
    return skip("policy");
  }

  return {
    capture: true,
    cancelBrowser: true,
    reason: "ok",
    url,
    filename,
    finalUrl: parseHttpUrl(item.finalUrl)?.href || url,
  };
}

export function captureStatusText({ connected, enabled, skipNext } = {}) {
  if (!connected) return "Not connected to Fetchlumo";
  if (!enabled) return "Off";
  if (skipNext) return "Skipped next download";
  return "Active";
}

export async function consumeSkipNext(storage) {
  const data = await storage.get(SKIP_NEXT_KEY);
  if (data?.[SKIP_NEXT_KEY] !== true) return false;
  await storage.set({ [SKIP_NEXT_KEY]: false });
  return true;
}
