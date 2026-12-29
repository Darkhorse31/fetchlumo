import {
  sendNative,
  isFirefox,
  refreshSettingsFromApp,
  connectionFailureReason,
  probeVideoFormats,
} from "./native.js";
import {
  CAPTURE_POLICY_KEY,
  normalizeCapturePolicy,
  evaluateCapturePolicy,
} from "./capture-policy.js";
import {
  registerContextMenus,
  onContextMenuClick,
  grabPageLinks,
} from "./context-menus.js";
import { urlHasKnownExtension } from "./handoff-dedupe.js";
import { createDownloadCapture } from "./download-capture.js";
import { buildRecapturePayload } from "./recapture.js";
import {
  buildResourceList,
  summarizeResources,
  buildResourceHandoffPayload,
} from "./resource-view.js";
import {
  recordMedia,
  listMediaForTab,
  clearTab,
  mediaLabel,
  formatBytes,
} from "./media-monitor.js";

const api = globalThis.browser ?? globalThis.chrome;
const firefox = isFirefox();

registerContextMenus();
api.contextMenus.onClicked.addListener(onContextMenuClick);

let bypassUntil = 0;
const downloadCapture = createDownloadCapture(api, sendNative);

try {
  api.webRequest.onCompleted.addListener(
    (details) => recordMedia(details),
    { urls: ["<all_urls>"] },
    ["responseHeaders"],
  );
} catch {
}

// Firefox has no DownloadItem.finalUrl and reports only the redirect target.
const REDIRECT_TTL_MS = 60_000;
const redirectTargets = new Map();
if (firefox) {
  try {
    api.webRequest.onBeforeRedirect.addListener(({ url, redirectUrl }) => {
      const now = Date.now();
      for (const [target, at] of redirectTargets) {
        if (now - at > REDIRECT_TTL_MS) redirectTargets.delete(target);
      }
      if (redirectUrl && redirectUrl !== url) redirectTargets.set(redirectUrl, now);
    }, { urls: ["<all_urls>"], types: ["main_frame", "sub_frame"] });
  } catch {
  }
}

const wasRedirected = (url) => Date.now() - (redirectTargets.get(url) ?? 0) <= REDIRECT_TTL_MS;

api.tabs.onRemoved.addListener((tabId) => clearTab(tabId));

api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (msg?.type === "capture-recovery" && sender.url === api.runtime.getURL("popup.html")) {
    const result = msg.retry ? downloadCapture.reconcile() : downloadCapture.pending();
    void result.then(
      (pending) => sendResponse({ pending }),
      () => sendResponse({ error: true }),
    );
    return true;
  }
  if (msg?.type === "quick-action-send-page" && sender.url === api.runtime.getURL("popup.html")) {
    void sendPageToFetchlumo(msg.tabId, { allowActiveFallback: false }).then(sendResponse, () =>
      sendResponse({ ok: false, error: "Failed to communicate with Fetchlumo." }),
    );
    return true;
  }
  if (msg?.type === "quick-action-send-all-links" && sender.url === api.runtime.getURL("popup.html")) {
    void sendAllLinksToFetchlumo(msg.tabId, { allowActiveFallback: false }).then(sendResponse, () =>
      sendResponse({ ok: false, error: "Failed to communicate with Fetchlumo." }),
    );
    return true;
  }
  if (msg?.type === "recapture-url" && sender.url === api.runtime.getURL("popup.html")) {
    if (msg.incognito || sender.tab?.incognito) {
      sendResponse({ ok: false, error: "Incognito tabs are not supported for recapture." });
      return false;
    }
    const built = buildRecapturePayload({
      url: msg.url,
      referrer: msg.referrer,
      filename: msg.filename,
      pageUrl: msg.pageUrl,
    });
    if (!built.ok) {
      sendResponse({ ok: false, error: built.reason });
      return false;
    }
    void sendNative(built.payload).then(
      (res) => {
        if (res?.ok) {
          sendResponse({ ok: true });
        } else {
          const reason = connectionFailureReason(res?.error);
          sendResponse({ ok: false, error: reason.detail || reason.short || "Failed to send to Fetchlumo." });
        }
      },
      () => sendResponse({ ok: false, error: "Failed to communicate with Fetchlumo." }),
    );
    return true;
  }
  if (msg?.type === "resource-view-list" && sender.url === api.runtime.getURL("popup.html")) {
    void (async () => {
      const tabId = typeof msg.tabId === "number" ? msg.tabId : -1;
      if (tabId < 0) {
        sendResponse({ ok: true, items: [], summary: summarizeResources([]), incognito: false });
        return;
      }
      let incognito = Boolean(msg.incognito);
      try {
        const tab = await api.tabs.get(tabId);
        if (tab?.incognito) incognito = true;
      } catch {
      }
      if (incognito) {
        sendResponse({ ok: true, items: [], summary: summarizeResources([]), incognito: true });
        return;
      }
      const items = buildResourceList(listMediaForTab(tabId));
      sendResponse({
        ok: true,
        items,
        summary: summarizeResources(items),
        incognito: false,
      });
    })();
    return true;
  }
  if (msg?.type === "resource-view-send" && sender.url === api.runtime.getURL("popup.html")) {
    if (msg.incognito || sender.tab?.incognito) {
      sendResponse({ ok: false, error: "Incognito tabs are not supported." });
      return false;
    }
    const built = buildResourceHandoffPayload(msg.entry ?? { url: msg.url, filename: msg.filename, referrer: msg.referrer, initiator: msg.initiator }, {
      pageUrl: msg.pageUrl,
    });
    if (!built.ok) {
      sendResponse({ ok: false, error: built.reason });
      return false;
    }
    void sendNative(built.payload).then(
      (res) => {
        if (res?.ok) {
          sendResponse({ ok: true });
        } else {
          const reason = connectionFailureReason(res?.error);
          sendResponse({ ok: false, error: reason.detail || reason.short || "Failed to send to Fetchlumo." });
        }
      },
      () => sendResponse({ ok: false, error: "Failed to communicate with Fetchlumo." }),
    );
    return true;
  }
  if (msg?.type === "alt-bypass") {
    bypassUntil = Date.now() + 30_000;
    sendResponse({ ok: true });
    return false;
  }
  if (msg?.type === "video-grab-list") {
    void (async () => {
      const tabId = sender.tab?.id ?? -1;
      let items = tabId >= 0 ? listMediaForTab(tabId) : [];
      if (!msg.blobLike && msg.elementSrc?.startsWith("http")) {
        const dup = items.some((i) => i.url === msg.elementSrc);
        if (!dup) {
          items = [
            {
              url: msg.elementSrc,
              kind: "video",
              size: null,
            },
            ...items,
          ];
        }
      }

      const expanded = await expandHlsVariants(items);
      items = expanded;

      let probeError = null;
      const shouldProbe =
        Boolean(msg.blobLike) ||
        items.length === 0 ||
        items.every((it) => {
          const lab = mediaLabel(it);
          return lab === "Media stream" || lab === "VIDEO";
        });
      if (shouldProbe && msg.pageUrl) {
        const probe = await probeVideoFormats(msg.pageUrl);
        if (!probe?.ok) {
          const reason = connectionFailureReason(probe?.error);
          probeError =
            reason.detail ||
            reason.short ||
            "Could not find video qualities. Start Fetchlumo and try again.";
        } else {
          const title = probe.title || guessFilename(msg.pageUrl);
          const formats = probe.formats || [];
          const fromProbe = formats.map((f) => ({
            url: msg.pageUrl,
            kind: "page",
            video_page: true,
            format_id: f.format_id,
            label: f.label,
            size: f.size_bytes,
            filename: sanitizeMediaName(title),
          }));
          if (fromProbe.length) {
            items = msg.blobLike
              ? fromProbe
              : [...items.filter((it) => !it.video_page), ...fromProbe];
          }
        }
      } else if (msg.blobLike && msg.pageUrl) {
        items = [
          {
            url: msg.pageUrl,
            kind: "page",
            video_page: true,
          },
          ...items,
        ];
      }

      const mapped = items.map((it) => ({
        url: it.url,
        kind: it.kind,
        label: it.label || mediaLabel(it),
        sizeLabel: it.size ? formatBytes(it.size) : "",
        filename: it.filename || sanitizeMediaName(guessFilename(it.url)),
        format_id: it.format_id,
        video_page: it.video_page,
      }));

      sendResponse({ items: mapped, error: probeError });
    })();
    return true;
  }
  if (msg?.type === "video-grab-handoff") {
    void (async () => {
      const payload = { ...msg.payload };
      const tabId = sender.tab?.id;
      if (tabId != null) {
        const items = listMediaForTab(tabId);
        const hit = items.find((i) => i.url === payload.url);
        if (hit?.initiator && !payload.referrer) {
          payload.referrer = hit.initiator;
        }
      }
      if (!payload.referrer && msg.payload?.page_url) {
        payload.referrer = msg.payload.page_url;
      }
      if (payload.video_page) {
        payload.type = "handoff";
        payload.url = payload.page_url || payload.url;
        payload.video_page = true;
      }
      const cookies = await cookiesForUrl(payload.url, sender.tab?.cookieStoreId);
      payload.cookies = cookies || undefined;
      payload.user_agent = navigator.userAgent;
      const res = await sendNative(payload);
      if (!res?.ok) notifyHandoffFailure(res);
      sendResponse(res);
    })();
    return true;
  }
  return false;
});

async function expandHlsVariants(items) {
  const out = [];
  for (const it of items) {
    if (it.kind !== "hls" || !it.url?.includes(".m3u8")) {
      out.push(it);
      continue;
    }
    const vars = await parseHlsMaster(it.url);
    if (vars.length) {
      out.push(...vars);
    } else {
      out.push(it);
    }
  }
  return out;
}

async function parseHlsMaster(url) {
  try {
    const res = await fetch(url);
    if (!res.ok) return [];
    const text = await res.text();
    if (!/#EXT-X-STREAM-INF/i.test(text)) return [];
    const variants = [];
    const lines = text.split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (!line.startsWith("#EXT-X-STREAM-INF")) continue;
      const bw = /BANDWIDTH=(\d+)/i.exec(line)?.[1];
      const reso = /RESOLUTION=(\d+x\d+)/i.exec(line)?.[1];
      const uri = lines[i + 1]?.trim();
      if (!uri || uri.startsWith("#")) continue;
      const abs = new URL(uri, url).href;
      variants.push({
        url: abs,
        kind: "hls",
        bandwidth: bw ? Number(bw) : null,
        resolution: reso || null,
      });
    }
    return variants;
  } catch {
    return [];
  }
}

function sanitizeMediaName(name) {
  const bad = /[<>:"/\\|?*]/g;
  return (name || "video").replace(bad, "_").trim() || "video";
}

function guessFilename(url) {
  try {
    const p = new URL(url).pathname.split("/").pop() || "video";
    return p.includes(".") ? p : "video.mp4";
  } catch {
    return "video.mp4";
  }
}

// Firefox container tabs keep their own cookie store.
const cookieStore = (storeId) => (firefox && storeId ? { storeId } : {});

async function cookiesForUrl(url, storeId) {
  try {
    const list = await api.cookies.getAll({ url, ...cookieStore(storeId) });
    if (!list?.length) return "";
    return list.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

let capturePolicy = normalizeCapturePolicy(null);
let capturePolicyLoadPromise = null;

function loadCapturePolicy() {
  if (!capturePolicyLoadPromise) {
    capturePolicyLoadPromise = (async () => {
      try {
        const data = await api.storage.local.get(CAPTURE_POLICY_KEY);
        capturePolicy = normalizeCapturePolicy(data?.[CAPTURE_POLICY_KEY]);
      } catch {
      }
    })();
  }
  return capturePolicyLoadPromise;
}

void loadCapturePolicy();

api.storage.onChanged?.addListener((changes, areaName) => {
  if (areaName !== "local") return;
  if (Object.prototype.hasOwnProperty.call(changes, CAPTURE_POLICY_KEY)) {
    capturePolicy = normalizeCapturePolicy(changes[CAPTURE_POLICY_KEY]?.newValue);
  }
});

// Firefox fires onCreated before the response size (and sometimes startTime)
// is known, and has no onDeterminingFilename event to retry from.
async function settledFirefoxDownload(item, needSize) {
  let current = item;
  for (let attempt = 0; attempt < 5; attempt += 1) {
    if (attempt) await new Promise((resolve) => setTimeout(resolve, 100));
    [current] = await api.downloads.search({ id: item.id });
    if (!current) return null;
    if (current.startTime && (!needSize || current.totalBytes > 0 || current.state !== "in_progress")) break;
  }
  return current;
}

async function interceptDownload(item) {
  if (Date.now() < bypassUntil || item.incognito || !item.url) return;
  const url = new URL(item.url);
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password ||
      url.href.includes("?") || url.href.includes("#") ||
      (item.finalUrl && item.finalUrl !== item.url) || wasRedirected(item.url)) return;

  const filename = item.filename?.split(/[/\\]/).pop() ||
    (urlHasKnownExtension(item.url) ? decodeURIComponent(url.pathname.split("/").pop()) : "");
  if (!filename) return;
  await loadCapturePolicy();
  const settings = await refreshSettingsFromApp();
  if (settings.captureProtocol !== 1 || !settings.silentAdd) return;
  if (firefox) {
    item = await settledFirefoxDownload(item, settings.minSizeBytes > 0 || capturePolicy.minSizeMB > 0);
    if (!item || wasRedirected(item.url)) return;
  }
  if (!evaluateCapturePolicy({ ...item, filename }, settings, capturePolicy)) return;

  // Sources requiring browser credentials stay in the browser. The recovery
  // ledger can replay a public direct URL without saving cookies or headers.
  const cookieQuery = firefox
    ? { url: item.url, ...cookieStore(item.cookieStoreId), firstPartyDomain: null, partitionKey: {} }
    : { url: item.url };
  if ((await api.cookies.getAll(cookieQuery)).length) return;
  const stillEnabled = async () => {
    const local = await api.storage.local.get("jyroxaEnabled");
    return local.jyroxaEnabled !== false && Date.now() >= bypassUntil;
  };
  await downloadCapture.capture(item, { url: item.url, filename }, stillEnabled);
}

api.downloads.onCreated.addListener((item) => {
  void interceptDownload(item).catch(() => {});
});

// Firefox exposes this event only as a stub that logs a warning.
if (!firefox) {
  api.downloads.onDeterminingFilename?.addListener((item, suggest) => {
    // Let the browser proceed while the extension negotiates ownership.
    suggest();
    void interceptDownload(item).catch(() => {});
  });
}

api.runtime.onStartup?.addListener(() => {
  void downloadCapture.reconcile().catch(() => {});
});

api.runtime.onInstalled.addListener(() => {
  registerContextMenus();
});

const inFlightQuickActions = new Set();

function notifyHandoffFailure(res) {
  const raw = typeof res?.error === "string" ? res.error.trim() : "";
  const message = raw && !/https?:\/\//i.test(raw) ? raw : "Failed to communicate with Fetchlumo.";
  try {
    const maybePromise = api.notifications?.create?.({
      type: "basic",
      iconUrl: api.runtime.getURL("icons/icon-48.png"),
      title: "Fetchlumo",
      message,
    });
    if (maybePromise && typeof maybePromise.catch === "function") {
      maybePromise.catch(() => {});
    }
  } catch {
  }
}

async function resolveTargetTab(tabOrId, { allowActiveFallback = true } = {}) {
  if (tabOrId && typeof tabOrId === "object" && typeof tabOrId.id === "number") {
    return tabOrId;
  }
  if (typeof tabOrId === "number" && Number.isInteger(tabOrId) && tabOrId >= 0) {
    try {
      return await api.tabs.get(tabOrId);
    } catch {
      return null;
    }
  }
  if (!allowActiveFallback) {
    return null;
  }
  try {
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    return tabs?.[0] ?? null;
  } catch {
    return null;
  }
}

async function sendPageToFetchlumo(tabOrId, options) {
  const tab = await resolveTargetTab(tabOrId, options);
  if (!tab) return { ok: false, error: "No active tab found." };
  if (tab.incognito) return { ok: false, error: "Incognito tabs are not supported." };
  const built = buildRecapturePayload({
    url: tab.url || "",
    referrer: tab.url || "",
    pageUrl: tab.url || "",
  });
  if (!built.ok) return { ok: false, error: built.reason };
  const lockKey = `send-page:${tab.id ?? "unknown"}`;
  if (inFlightQuickActions.has(lockKey)) {
    return { ok: false, error: "Request already in progress." };
  }
  inFlightQuickActions.add(lockKey);
  try {
    const res = await sendNative(built.payload);
    if (res?.ok) return { ok: true };
    const reason = connectionFailureReason(res?.error);
    return { ok: false, error: reason.detail || reason.short || "Failed to send to Fetchlumo." };
  } finally {
    inFlightQuickActions.delete(lockKey);
  }
}

async function sendAllLinksToFetchlumo(tabOrId, options) {
  const tab = await resolveTargetTab(tabOrId, options);
  if (!tab) return { ok: false, error: "No active tab found." };
  const lockKey = `send-links:${tab.id ?? "unknown"}`;
  if (inFlightQuickActions.has(lockKey)) {
    return { ok: false, error: "Request already in progress." };
  }
  inFlightQuickActions.add(lockKey);
  try {
    const res = await grabPageLinks(tab);
    if (res?.ok) return { ok: true };
    const reason = connectionFailureReason(res?.error);
    return {
      ok: false,
      error: reason.detail || reason.short || res?.error || "Failed to send links to Fetchlumo.",
    };
  } finally {
    inFlightQuickActions.delete(lockKey);
  }
}

api.commands?.onCommand?.addListener((command, tab) => {
  if (command === "send-current-page") {
    void sendPageToFetchlumo(tab).then((res) => {
      if (!res.ok) notifyHandoffFailure({ error: res.error });
    });
  } else if (command === "send-all-links") {
    void sendAllLinksToFetchlumo(tab).then((res) => {
      if (!res.ok) notifyHandoffFailure({ error: res.error });
    });
  }
});
