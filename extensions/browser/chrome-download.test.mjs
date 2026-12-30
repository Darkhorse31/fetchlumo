import assert from "node:assert/strict";
import test, { beforeEach } from "node:test";

const ORIGIN = "chrome-extension://njgbdpacpmohafoefmcmnmhdjpjmjipe/";
const event = () => {
  const listeners = [];
  return { addListener: (fn) => listeners.push(fn), emit: (...args) => listeners.map((fn) => fn(...args)), listeners };
};

let state;
const store = {};
const events = {
  created: event(), determining: event(), message: event(), click: event(),
  installed: event(), command: event(), beforeRequest: event(),
};

globalThis.chrome = {
  contextMenus: {
    removeAll: async () => {},
    create: () => {},
    onClicked: events.click,
  },
  runtime: {
    getURL: (p) => ORIGIN + p,
    onMessage: events.message,
    onInstalled: events.installed,
    onStartup: event(),
    connectNative() {
      const port = {
        onMessage: event(),
        onDisconnect: event(),
        disconnect() {},
        postMessage(msg) {
          state.calls.push(msg);
          setImmediate(() => port.onMessage.emit(reply(msg)));
        },
      };
      return port;
    },
  },
  commands: { onCommand: events.command },
  notifications: { async create() { return "id"; } },
  tabs: { onRemoved: event(), get: async () => ({ id: 1 }), query: async () => [] },
  webRequest: { onCompleted: event(), onBeforeRequest: events.beforeRequest },
  cookies: { getAll: async () => [] },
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
    resume: async () => { state.resumeCalls += 1; },
  },
};

function reply(msg) {
  if (msg.type === "get_settings") {
    return { ok: true, capture_protocol: 1, settings: { enabled: true, silent_add: false, min_size_bytes: 0 } };
  }
  if (msg.type === "capture_v1") {
    const next = { prepare: "prepared", arm: "armed", commit: "committed", abort: "aborted" }[msg.action];
    return { ok: true, protocol: 1, request_id: msg.request_id, state: next, task_id: 1 };
  }
  return { ok: true };
}

await import("./background.js");

const settle = (ms = 50) => new Promise((r) => setTimeout(r, ms));
const actions = () => state.calls.filter((c) => c.type === "capture_v1").map((c) => c.action);
const actionsDone = () => actions().some((a) => a === "commit" || a === "abort");
async function until(check) {
  for (let i = 0; i < 200 && !check(); i += 1) await settle(10);
  assert.ok(check(), "timed out");
}

let nextId = 1;
function chromeDownload(url = "https://cdn.example.com/file.zip") {
  return {
    id: nextId++, url, filename: "file.zip", incognito: false, danger: "safe",
    startTime: "2026-12-29T06:00:00.000Z", state: "in_progress", paused: false,
    canResume: false, bytesReceived: 0, totalBytes: 50_000, fileSize: 50_000,
  };
}

function fireChromeDownload(item) {
  state.download = { ...item };
  events.created.emit(item);
  events.determining.emit(item, () => { state.suggested += 1; });
}

beforeEach(() => {
  state = { calls: [], resumeCalls: 0, suggested: 0 };
  delete store.fetchlumoSkipNextDownload;
});

test("Chrome skip-next is consumed once for a download that fires onCreated and onDeterminingFilename", async () => {
  store.fetchlumoSkipNextDownload = true;
  fireChromeDownload(chromeDownload());
  await settle(80);
  assert.deepEqual(actions(), []);
  assert.equal(store.fetchlumoSkipNextDownload, false);
  assert.equal(state.suggested, 1);

  store.fetchlumoSkipNextDownload = true;
  fireChromeDownload({ ...state.download, id: state.download.id });
  await settle(80);
  assert.equal(store.fetchlumoSkipNextDownload, true);
  assert.deepEqual(actions(), []);

  const next = chromeDownload("https://cdn.example.com/next.zip");
  next.filename = "next.zip";
  fireChromeDownload(next);
  await settle(80);
  assert.deepEqual(actions(), []);
  assert.equal(store.fetchlumoSkipNextDownload, false);
});

test("Chrome still captures a download when skip-next is not set", async () => {
  fireChromeDownload(chromeDownload());
  await until(actionsDone);
  assert.deepEqual(actions(), ["prepare", "arm", "commit"]);
});
