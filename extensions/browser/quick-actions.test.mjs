import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const state = {
  executeResult: "<html><body><a href='https://example.com/a.zip'>A</a></body></html>",
  sentMessages: [],
};

globalThis.chrome = {
  contextMenus: {
    removeAll(cb) {
      cb?.();
    },
    create() {},
  },
  scripting: {
    async executeScript() {
      return [{ result: state.executeResult }];
    },
  },
  cookies: {
    async getAll() {
      return [];
    },
  },
  runtime: {
    lastError: null,
    sendNativeMessage(_host, msg, cb) {
      state.sentMessages.push(msg);
      const res = { ok: true };
      cb?.(res);
      return Promise.resolve(res);
    },
  },
};

const { onContextMenuClick, grabPageLinks } = await import("./context-menus.js");

test("onContextMenuClick sends srcUrl for video/audio elements and rejects unsafe URLs", async () => {
  state.sentMessages = [];

  const mockSend = async (msg) => {
    state.sentMessages.push(msg);
    return { ok: true };
  };

  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", srcUrl: "https://cdn.example.com/video.mp4" },
    { url: "https://example.com/watch" },
    mockSend,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", srcUrl: "javascript:alert(1)" },
    { url: "https://example.com/watch" },
    mockSend,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", srcUrl: "https://user:pass@example.com/video.mp4" },
    { url: "https://example.com/watch" },
    mockSend,
  );

  await new Promise((r) => setTimeout(r, 10));
  assert.equal(state.sentMessages.length, 1);
  assert.equal(state.sentMessages[0].type, "handoff");
  assert.equal(state.sentMessages[0].url, "https://cdn.example.com/video.mp4");
});

test("grabPageLinks rejects incognito and non-http tabs, and sends grab_links for valid tabs", async () => {
  state.sentMessages = [];

  const mockSend = async (msg) => {
    state.sentMessages.push(msg);
    return { ok: true };
  };

  const incog = await grabPageLinks({ id: 1, url: "https://example.com", incognito: true }, mockSend);
  assert.equal(incog.ok, false);
  assert.match(incog.error, /Incognito/i);

  const internal = await grabPageLinks({ id: 2, url: "chrome://settings", incognito: false }, mockSend);
  assert.equal(internal.ok, false);

  const cred = await grabPageLinks({ id: 3, url: "https://u:p@example.com", incognito: false }, mockSend);
  assert.equal(cred.ok, false);

  const valid = await grabPageLinks({ id: 4, url: "https://example.com/page", incognito: false }, mockSend);
  assert.equal(valid.ok, true);
  assert.equal(state.sentMessages.length, 1);
  assert.equal(state.sentMessages[0].type, "grab_links");
  assert.equal(state.sentMessages[0].page_url, "https://example.com/page");
});

test("manifest.json defines keyboard shortcuts and popup.html includes quick action controls", () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(__dirname, "manifest.json"), "utf8"));
  assert.ok(manifest.commands["send-current-page"]);
  assert.ok(manifest.commands["send-all-links"]);
  assert.doesNotMatch(manifest.commands["send-current-page"].suggested_key.default, /\bAlt\b/i);
  assert.doesNotMatch(manifest.commands["send-all-links"].suggested_key.default, /\bAlt\b/i);

  const popupHtml = fs.readFileSync(path.join(__dirname, "popup.html"), "utf8");
  assert.match(popupHtml, /id="btn-quick-send-page"/);
  assert.match(popupHtml, /id="btn-quick-send-links"/);
  assert.match(popupHtml, /id="btn-quick-toggle-domain"/);
});

test("onContextMenuClick preserves magnet links, cross-origin referrers, blocks incognito, and notifies on failure", async () => {
  state.sentMessages = [];
  const notifications = [];
  const notifyFn = (res) => notifications.push(res);
  const mockSend = async (msg) => {
    state.sentMessages.push(msg);
    if (msg.url?.includes("fail")) return { ok: false, error: "Desktop offline" };
    return { ok: true };
  };

  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", linkUrl: "magnet:?xt=urn:btih:1234567890abcdef" },
    { url: "https://tracker.example.com/list?q=1" },
    mockSend,
    notifyFn,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", srcUrl: "https://cdn.other.com/video.mp4" },
    { url: "https://example.com/watch?v=1#top" },
    mockSend,
    notifyFn,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", srcUrl: "blob:https://example.com/123" },
    { url: "https://example.com/watch" },
    mockSend,
    notifyFn,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", linkUrl: "https://example.com/file.zip" },
    { url: "https://example.com", incognito: true },
    mockSend,
    notifyFn,
  );
  onContextMenuClick(
    { menuItemId: "jyroxa-download-link", linkUrl: "https://example.com/fail.zip" },
    { url: "https://example.com" },
    mockSend,
    notifyFn,
  );

  await new Promise((r) => setTimeout(r, 20));
  assert.equal(state.sentMessages.length, 3);
  assert.equal(state.sentMessages[0].url, "magnet:?xt=urn:btih:1234567890abcdef");
  assert.equal(state.sentMessages[1].referrer, "https://example.com/watch");
  assert.equal(notifications.length, 3);
  assert.match(notifications[0].error, /Unsupported URL scheme/i);
  assert.match(notifications[1].error, /Incognito/i);
  assert.match(notifications[2].error, /Desktop offline/i);
});

test("background shortcuts, failure notifications, duplicate in-flight guard, and strict popup tabId", async () => {
  const listeners = { commands: [], messages: [] };
  const createdNotifications = [];
  let resolveNative;
  const nativeCalls = [];

  Object.assign(globalThis.chrome.contextMenus, {
    onClicked: { addListener() {} },
  });
  Object.assign(globalThis.chrome.runtime, {
    lastError: null,
    getURL(p) {
      return `chrome-extension://ext-id/${p}`;
    },
    onMessage: {
      addListener(fn) {
        listeners.messages.push(fn);
      },
    },
    onStartup: { addListener() {} },
    onInstalled: { addListener() {} },
    connectNative() {
      let msgListener;
      return {
        onMessage: {
          addListener(fn) {
            msgListener = fn;
          },
        },
        onDisconnect: { addListener() {} },
        postMessage(msg) {
          nativeCalls.push(msg);
          resolveNative = (res) => {
            msgListener?.(res);
          };
        },
        disconnect() {},
      };
    },
  });
  Object.assign(globalThis.chrome, {
    notifications: {
      create(opts) {
        createdNotifications.push(opts);
        return Promise.reject(new Error("notif error"));
      },
    },
    commands: {
      onCommand: {
        addListener(fn) {
          listeners.commands.push(fn);
        },
      },
    },
    tabs: {
      onRemoved: { addListener() {} },
      async get(id) {
        if (id === 42) return { id: 42, url: "https://example.com/page", incognito: false };
        throw new Error("No tab");
      },
      async query() {
        return [{ id: 99, url: "https://fallback.example.com", incognito: false }];
      },
    },
    downloads: {
      onCreated: { addListener() {} },
      onDeterminingFilename: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
      onCompleted: { addListener() {} },
    },
    storage: {
      local: {
        async get() {
          return {};
        },
        async set() {},
      },
    },
  });

  await import(`./background.js?test=${Date.now()}`);
  assert.equal(listeners.commands.length, 1);
  assert.equal(listeners.messages.length, 1);

  const onCommand = listeners.commands[0];
  const onMessage = listeners.messages[0];

  const popupInvalidTabRes = await new Promise((resolve) => {
    onMessage(
      { type: "quick-action-send-page", tabId: "invalid" },
      { url: "chrome-extension://ext-id/popup.html" },
      resolve,
    );
  });
  assert.equal(popupInvalidTabRes.ok, false);
  assert.equal(nativeCalls.length, 0);

  onCommand("send-current-page", { id: 42, url: "https://example.com/page", incognito: false });
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(nativeCalls.length, 1);

  const dupRes = await new Promise((resolve) => {
    onMessage(
      { type: "quick-action-send-page", tabId: 42 },
      { url: "chrome-extension://ext-id/popup.html" },
      resolve,
    );
  });
  assert.equal(dupRes.ok, false);
  assert.match(dupRes.error, /already in progress/i);
  assert.equal(nativeCalls.length, 1);

  resolveNative({ ok: false, error: "Desktop app is not running." });
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(createdNotifications.length, 1);
  assert.equal(createdNotifications[0].title, "Fetchlumo");
  assert.match(createdNotifications[0].message, /not running/i);
  const iconRelPath = createdNotifications[0].iconUrl.replace("chrome-extension://ext-id/", "");
  assert.equal(fs.existsSync(new URL(`./${iconRelPath}`, import.meta.url)), true);
});

test("inherited domain exclusion keeps parent exclusion and explains it", async () => {
  const { isDomainExcluded, normalizeCapturePolicy } = await import("./capture-policy.js");
  const policy = normalizeCapturePolicy({ excludedDomains: ["example.com"] });
  const hostname = "cdn.example.com";
  assert.equal(isDomainExcluded(hostname, policy.excludedDomains), true);
  const nextDomains = policy.excludedDomains.filter((d) => d !== hostname);
  const nextPolicy = normalizeCapturePolicy({ ...policy, excludedDomains: nextDomains });
  assert.equal(isDomainExcluded(hostname, nextPolicy.excludedDomains), true);
  const parent = nextPolicy.excludedDomains.find((d) => isDomainExcluded(hostname, [d]));
  assert.equal(parent, "example.com");
});
