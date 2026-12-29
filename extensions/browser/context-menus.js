import { sendNative, isFirefox } from "./native.js";
import { validateManualUrl } from "./recapture.js";

const api = globalThis.browser ?? globalThis.chrome;

function notifyContextFailure(res) {
  const raw = typeof res?.error === "string" ? res.error.trim() : "";
  const message = raw && !/https?:\/\//i.test(raw) ? raw : "Failed to send to Fetchlumo.";
  try {
    const maybePromise = api.notifications?.create?.({
      type: "basic",
      iconUrl: api.runtime?.getURL?.("icons/icon-48.png") || "icons/icon-48.png",
      title: "Fetchlumo",
      message,
    });
    if (maybePromise && typeof maybePromise.catch === "function") {
      maybePromise.catch(() => {});
    }
  } catch {
  }
}

function safeContextReferrer(rawUrl) {
  const check = validateManualUrl(rawUrl || "");
  if (!check.ok) return undefined;
  try {
    const parsed = new URL(check.url);
    parsed.search = "";
    parsed.hash = "";
    return parsed.toString();
  } catch {
    return undefined;
  }
}

let registration;

export function registerContextMenus() {
  if (isFirefox()) {
    // Firefox's browser.* API rejects callbacks. Concurrent reset passes would
    // otherwise collide on duplicate menu IDs.
    registration ??= Promise.resolve(api.contextMenus.removeAll())
      .then(createContextMenus, () => {})
      .finally(() => { registration = undefined; });
    return registration;
  }
  api.contextMenus.removeAll(createContextMenus);
}

function createContextMenus() {
  api.contextMenus.create({
    id: "jyroxa-download-link",
    title: "Download with Fetchlumo",
    contexts: ["link", "video", "audio"],
  });
  api.contextMenus.create({
    id: "jyroxa-grab-page",
    title: "Download all links with Fetchlumo",
    contexts: ["page", "frame", "selection"],
  });
}

export function onContextMenuClick(info, tab, sendFn = sendNative, notifyFn = notifyContextFailure) {
  if (tab?.incognito) {
    notifyFn({ error: "Incognito tabs are not supported." });
    return;
  }
  if (info.menuItemId === "jyroxa-download-link") {
    const targetUrl = info.linkUrl || info.srcUrl;
    if (!targetUrl) return;
    const trimmed = typeof targetUrl === "string" ? targetUrl.trim() : "";
    const isMagnet = /^magnet:/i.test(trimmed) && !/[\r\n]/.test(trimmed);
    let handoffUrl = "";
    if (isMagnet) {
      handoffUrl = trimmed;
    } else {
      const check = validateManualUrl(trimmed);
      if (!check.ok) {
        notifyFn({ error: check.reason || "Only HTTP/HTTPS or magnet links are supported." });
        return;
      }
      handoffUrl = check.url;
    }
    const pageUrl = safeContextReferrer(tab?.url);
    const payload = {
      type: "handoff",
      url: handoffUrl,
      ...(pageUrl ? { referrer: pageUrl, page_url: pageUrl } : {}),
    };
    void Promise.resolve(sendFn(payload)).then(
      (res) => {
        if (res && res.ok === false) {
          notifyFn({ error: res.error || "Failed to send to Fetchlumo." });
        }
      },
      () => {
        notifyFn({ error: "Failed to communicate with Fetchlumo." });
      },
    );
    return;
  }
  if (info.menuItemId === "jyroxa-grab-page") {
    void grabPageLinks(tab, sendFn).then(
      (res) => {
        if (!res?.ok) {
          notifyFn({ error: res?.error || "Failed to send links to Fetchlumo." });
        }
      },
      () => {
        notifyFn({ error: "Failed to communicate with Fetchlumo." });
      },
    );
  }
}

export async function grabPageLinks(tab, sendFn = sendNative) {
  if (tab?.incognito) {
    return { ok: false, error: "Incognito tabs are not supported." };
  }
  const pageUrl = tab?.url || "";
  const check = validateManualUrl(pageUrl);
  if (!check.ok) {
    return { ok: false, error: check.reason || "Only HTTP/HTTPS pages are supported." };
  }
  let html = "";
  if (tab?.id != null) {
    try {
      const [{ result }] = await api.scripting.executeScript({
        target: { tabId: tab.id },
        func: () => document.documentElement.outerHTML,
      });
      html = result || "";
    } catch {
      return { ok: false, error: "Cannot access links on this page." };
    }
  }
  const res = await sendFn({
    type: "grab_links",
    html,
    page_url: check.url,
  });
  if (res?.ok) {
    return { ok: true };
  }
  return { ok: false, error: res?.error || "Failed to send links to Fetchlumo." };
}
