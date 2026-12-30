import assert from "node:assert/strict";
import test, { beforeEach } from "node:test";

const ORIGIN = "moz-extension://0a1b2c3d-0000-4000-8000-000000000000/";
const tab = { id: 7, url: "https://example.com/page", incognito: false, cookieStoreId: "firefox-container-1" };

const event = () => {
  const listeners = [];
  return { addListener: (fn) => listeners.push(fn), emit: (...args) => listeners.map((fn) => fn(...args)), listeners };
};

let state;
const menus = new Set();
const store = {};
const events = {
  created: event(), command: event(), message: event(), click: event(),
  installed: event(), redirect: event(), determining: event(), beforeRequest: event(),
};

// Mimics Firefox's strict browser.* surface: no callbacks, errors on port.error.
globalThis.browser = {
  contextMenus: {
    removeAll(...args) {
      if (args.length) throw new Error("Incorrect argument types for contextMenus.removeAll.");
      return Promise.resolve().then(() => menus.clear());
    },
    create({ id }, cb) {
      if (typeof cb !== "undefined" || menus.has(id)) throw new Error(`bad menu ${id}`);
      menus.add(id);
      return id;
    },
    onClicked: events.click,
  },
  runtime: {
    getURL: (p) => ORIGIN + p,
    onMessage: events.message,
    onInstalled: events.installed,
    onStartup: event(),
    connectNative(host) {
      assert.equal(host, "com.jyroxa.browser");
      const port = {
        error: null,
        onMessage: event(),
        onDisconnect: event(),
        disconnect() {},
        postMessage(msg) {
          if (state.postThrows) throw new Error(state.postThrows);
          state.calls.push(msg);
          setImmediate(() => {
            if (state.disconnect) {
              port.error = state.disconnect === true ? null : { message: state.disconnect };
              port.onDisconnect.emit(port);
              return;
            }
            port.onMessage.emit(reply(msg), port);
          });
        },
      };
      return port;
    },
  },
  commands: { onCommand: events.command },
  notifications: { async create() { return "id"; } },
  scripting: {
    async executeScript({ target, func }) {
      assert.deepEqual(target, { tabId: tab.id });
      assert.equal(typeof func, "function");
      return [{ frameId: 0, result: "<html></html>" }];
    },
  },
  tabs: { onRemoved: event(), get: async () => tab, query: async () => [tab] },
  webRequest: { onCompleted: event(), onBeforeRedirect: events.redirect, onBeforeRequest: events.beforeRequest },
  cookies: { getAll: async (query) => { state.cookieQueries.push(query); return state.cookies; } },
  storage: {
    onChanged: event(),
    local: {
      get: async (keys) => (keys === null ? { ...store }
        : Object.fromEntries([keys].flat().filter((k) => k in store).map((k) => [k, store[k]]))),
      set: async (values) => { Object.assign(store, values); },
      remove: async (key) => { delete store[key]; },
    },
  },
  downloads: {
    onCreated: events.created,
    onDeterminingFilename: events.determining,
    search: async () => (state.download ? [{ ...state.download }] : []),
    cancel: async () => {
      Object.assign(state.download, { state: "interrupted", error: "USER_CANCELED", canResume: false });
    },
    erase: async () => { state.download = null; },
    resume: async () => {
      state.resumeCalls += 1;
      if (state.download) state.download.paused = false;
    },
  },
};

function reply(msg) {
  if (msg.type === "get_settings") {
    return { ok: true, capture_protocol: 1, settings: { enabled: true, silent_add: false, min_size_bytes: 1000 } };
  }
  if (msg.type === "capture_v1") {
    const next = { prepare: "prepared", arm: "armed", commit: "committed", abort: "aborted" }[msg.action];
    return { ok: true, protocol: 1, request_id: msg.request_id, state: next, task_id: 1 };
  }
  return { ok: true };
}

const { sendNative, connectionFailureReason, isFirefox } = await import("./native.js");
const { registerContextMenus } = await import("./context-menus.js");
await import("./background.js");

const settle = (ms = 50) => new Promise((r) => setTimeout(r, ms));
const actions = () => state.calls.filter((c) => c.type === "capture_v1").map((c) => c.action);
const actionsDone = () => actions().some((a) => a === "commit" || a === "abort");
async function until(check) {
  for (let i = 0; i < 200 && !check(); i += 1) await settle(10);
  assert.ok(check(), "timed out");
}

let nextId = 1;
// Shape of a Firefox DownloadItem as delivered by onCreated.
function firefoxDownload(url = "https://cdn.example.com/file.zip") {
  return {
    id: nextId++, url, filename: "C:\\Users\\me\\Downloads\\file.zip", incognito: false,
    cookieStoreId: "firefox-container-1", danger: "safe", mime: "application/zip",
    startTime: "2026-12-29T06:00:00.000Z", endTime: null, state: "in_progress", paused: false,
    canResume: false, error: null, bytesReceived: 0, totalBytes: -1, fileSize: -1, exists: false,
  };
}
function startDownload(created, later = {}) {
  state.download = { ...created, totalBytes: 50_000, ...later };
  events.created.emit(created);
}

beforeEach(() => {
  state = { calls: [], cookies: [], cookieQueries: [], resumeCalls: 0 };
  delete store.fetchlumoSkipNextDownload;
});

test("native disconnect errors come from port.error and map to Firefox-aware reasons", async () => {
  assert.equal(isFirefox(), true);
  state.disconnect = "No such native application com.jyroxa.browser";
  const missing = await sendNative({ type: "ping" });
  assert.equal(missing.error, state.disconnect);
  assert.equal(connectionFailureReason(missing.error).short, "Host unavailable");
  assert.equal(connectionFailureReason(
    "Native application tried to send a message of 9 bytes, which exceeds the limit of 1 bytes.").short,
  "Host connection failed");

  state.disconnect = true;
  const closed = connectionFailureReason((await sendNative({ type: "ping" })).error);
  assert.equal(closed.short, "Connection lost");
  assert.match(closed.detail, /Firefox/);

  state.postThrows = "Attempt to postMessage on disconnected port";
  assert.equal(connectionFailureReason((await sendNative({ type: "ping" })).error).short, "Connection lost");
});

test("context menus register through the promise API without duplicate IDs", async () => {
  events.installed.emit({ reason: "install" });
  await Promise.all([registerContextMenus(), registerContextMenus()]);
  await registerContextMenus();
  assert.deepEqual([...menus].sort(), ["jyroxa-download-link", "jyroxa-grab-page"]);

  events.click.emit({ menuItemId: "jyroxa-download-link", linkUrl: "https://example.com/a.zip" }, tab);
  events.click.emit({ menuItemId: "jyroxa-grab-page" }, tab);
  await until(() => state.calls.length === 2);
  assert.deepEqual(state.calls.map((c) => c.type).sort(), ["grab_links", "handoff"]);
});

test("shortcuts and popup quick actions reach the native host", async () => {
  events.command.emit("send-current-page", tab);
  await until(() => state.calls.length === 1);
  // Older Firefox omits the tab argument.
  events.command.emit("send-all-links");
  await until(() => state.calls.length === 2);
  await settle(10);
  for (const type of ["quick-action-send-page", "quick-action-send-all-links"]) {
    let onResponse;
    const response = new Promise((r) => { onResponse = r; });
    assert.deepEqual(events.message.emit({ type, tabId: tab.id }, { url: `${ORIGIN}popup.html` }, onResponse), [true]);
    assert.deepEqual(await response, { ok: true });
  }
  assert.deepEqual(state.calls.map((c) => c.type), ["handoff", "grab_links", "handoff", "grab_links"]);
});

test("video handoff reads cookies from the tab's container", async () => {
  state.cookies = [{ name: "sid", value: "1" }];
  await new Promise((resolve) => events.message.emit(
    { type: "video-grab-handoff", payload: { type: "handoff", url: "https://cdn.example.com/v.mp4" } },
    { tab }, resolve));
  assert.deepEqual(state.cookieQueries, [{ url: "https://cdn.example.com/v.mp4", storeId: tab.cookieStoreId }]);
  assert.equal(state.calls[0].cookies, "sid=1");
});

test("Firefox download without finalUrl is captured through onCreated", async () => {
  assert.equal(events.determining.listeners.length, 0);
  const created = firefoxDownload();
  startDownload(created);
  await until(actionsDone);
  assert.deepEqual(actions(), ["prepare", "arm", "commit"]);
  assert.equal(state.calls.find((c) => c.action === "prepare").source.filename, "file.zip");
  assert.deepEqual(state.cookieQueries, [{
    url: created.url, storeId: "firefox-container-1", firstPartyDomain: null, partitionKey: {},
  }]);
});

test("Firefox capture honors size learned after onCreated and carries cookies on redirected URLs", async () => {
  startDownload(firefoxDownload("https://cdn.example.com/small.zip"), { totalBytes: 500 });
  await settle();
  assert.deepEqual(actions(), []);

  state.cookies = [{ name: "sid", value: "1" }];
  const privateItem = firefoxDownload("https://cdn.example.com/private.zip");
  startDownload(privateItem);
  await until(actionsDone);
  assert.deepEqual(actions(), ["prepare", "arm", "commit"]);
  assert.equal(state.calls.find((c) => c.action === "prepare").source.cookies, "sid=1");

  state.cookies = [];
  state.cookieQueries = [];
  state.calls = [];
  events.redirect.emit({ url: "https://example.com/get", redirectUrl: "https://cdn.example.com/moved.zip" });
  const moved = firefoxDownload("https://cdn.example.com/moved.zip?sig=1");
  startDownload(moved);
  await until(actionsDone);
  assert.deepEqual(actions(), ["prepare", "arm", "commit"]);
  assert.equal(state.calls.find((c) => c.action === "prepare").source.url, moved.url);
});

test("Firefox does not resume a download the user paused", async () => {
  const created = { ...firefoxDownload(), paused: true };
  startDownload(created, { paused: true });
  await settle(80);
  assert.equal(state.resumeCalls, 0);
  assert.equal(state.download?.paused, true);
  assert.equal(actions().includes("commit"), false);
});

test("skip-next is consumed only by a download that would otherwise be captured", async () => {
  store.fetchlumoSkipNextDownload = true;
  events.beforeRequest.emit({ url: "https://cdn.example.com/posted.zip", method: "POST" });
  startDownload(firefoxDownload("https://cdn.example.com/posted.zip"));
  await settle(80);
  assert.deepEqual(actions(), []);
  assert.equal(store.fetchlumoSkipNextDownload, true);

  startDownload(firefoxDownload("https://cdn.example.com/file.zip"));
  await settle(80);
  assert.deepEqual(actions(), []);
  assert.equal(store.fetchlumoSkipNextDownload, false);
});

test("Firefox skips POST-tracked and extension-initiated downloads", async () => {
  events.beforeRequest.emit({ url: "https://cdn.example.com/posted.zip", method: "POST" });
  startDownload(firefoxDownload("https://cdn.example.com/posted.zip"));
  await settle();
  assert.deepEqual(actions(), []);

  const extItem = { ...firefoxDownload("https://cdn.example.com/from-ext.zip"), byExtensionId: "jyroxa-browser@jyroxa" };
  startDownload(extItem);
  await settle();
  assert.deepEqual(actions(), []);
});
