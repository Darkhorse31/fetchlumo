import test from "node:test";
import assert from "node:assert/strict";
import { createDownloadCapture } from "./download-capture.js";

const source = { url: "https://example.invalid/file.zip", filename: "file.zip" };
const item = {
  id: 42,
  startTime: "2026-12-16T04:00:00.000Z",
  finalUrl: source.url,
  state: "in_progress",
  danger: "safe",
  paused: false,
};

function fixture({ lost = [], cancel, legacy = false, beforeSave } = {}) {
  const stored = {};
  const actions = [];
  const requests = new Set();
  const record = () => Object.values(stored)[0];
  let browser = { ...item };
  let desktop = "unknown";
  let activations = 0;
  let cancels = 0;
  let online = true;
  const api = {
    storage: {
      local: {
        async get(key) { return structuredClone(key ? { [key]: stored[key] } : stored); },
        async set(value) {
          beforeSave?.(Object.values(value)[0]);
          Object.assign(stored, structuredClone(value));
        },
        async remove(key) { delete stored[key]; },
      },
    },
    downloads: {
      async search() { return browser ? [{ ...browser }] : []; },
      async cancel() {
        cancels++;
        assert.equal(record().phase, "cancelling");
        assert.equal(desktop, "armed");
        if (cancel) {
          browser = cancel(browser);
        } else {
          browser = { ...browser, state: "interrupted", error: "USER_CANCELED", canResume: false };
        }
      },
      async erase() {
        assert.equal(record().outcome, "committed");
        browser = null;
      },
    },
  };
  async function native(request) {
    const { action, request_id } = request;
    requests.add(request_id);
    actions.push(action);
    if (!online) return { ok: false };
    if (legacy) return { ok: true, silent: false };
    if (action === "prepare" && desktop === "unknown") desktop = "prepared";
    if (action === "arm" && desktop === "prepared") desktop = "armed";
    if (action === "abort" && ["prepared", "armed"].includes(desktop)) desktop = "aborted";
    if (action === "commit" && desktop === "armed") {
      assert.equal(record().phase, "cancelled");
      assert.equal(browser?.error, "USER_CANCELED");
      desktop = "committed";
      activations++;
    }
    if (lost[0] === action) {
      lost.shift();
      return null;
    }
    return { ok: true, request_id, protocol: 1, state: desktop, task_id: desktop === "committed" ? 10 : null };
  }

  return {
    worker: () => createDownloadCapture(api, native),
    record, actions, requests,
    counts: () => [cancels, activations],
    entry: () => browser,
    offline: () => { online = false; },
  };
}

const enabled = () => true;

test("duplicate events, lost READY, and lost COMMIT ACK result in one task", async () => {
  const testCase = fixture({ lost: ["prepare", "commit"] });
  const capture = testCase.worker();
  await Promise.all([capture.capture(item, source, enabled), capture.capture(item, source, enabled)]);
  assert.deepEqual(testCase.actions, ["prepare", "status", "arm", "commit", "status"]);
  assert.deepEqual(testCase.counts(), [1, 1]);
  assert.equal(testCase.requests.size, 1);
  assert.equal(testCase.record().outcome, "committed");
  assert.ok(!JSON.stringify(testCase.record()).includes(source.url));
  await testCase.worker().capture(item, source, enabled);
  assert.deepEqual(testCase.counts(), [1, 1]);
});

test("legacy success and unavailable host both keep the browser download", async () => {
  const offline = fixture();
  offline.offline();
  for (const testCase of [fixture({ legacy: true }), offline]) {
    await testCase.worker().capture(item, source, enabled);
    assert.deepEqual(testCase.counts(), [0, 0]);
    assert.equal(testCase.entry().state, "in_progress");
    assert.ok(!testCase.actions.includes("commit"));
  }
});

test("cancellation rejection and a completed browser download both abort", async () => {
  for (const cancel of [
    () => { throw new Error("cancel rejected"); },
    (entry) => ({ ...entry, state: "complete" }),
  ]) {
    const testCase = fixture({ cancel });
    await testCase.worker().capture(item, source, enabled);
    assert.deepEqual(testCase.actions, ["prepare", "arm", "abort"]);
    assert.deepEqual(testCase.counts(), [1, 0]);
    assert.equal(testCase.record().outcome, "aborted");
  }
});

test("an uncertain cancellation is visible after restart and never auto-commits", async () => {
  const testCase = fixture({ cancel: () => null });
  await testCase.worker().capture(item, source, enabled);
  assert.deepEqual(await testCase.worker().reconcile(), ["cancelling"]);
  assert.deepEqual(testCase.counts(), [1, 0]);
  assert.equal(testCase.requests.size, 1);
});

test("confirmed cancellation and lost desktop responses retry with the original ID", async () => {
  const testCase = fixture({ lost: ["commit", "status"] });
  await testCase.worker().capture(item, source, enabled);
  assert.equal(testCase.record().phase, "cancelled");
  assert.deepEqual(await testCase.worker().reconcile(), []);
  assert.deepEqual(testCase.counts(), [1, 1]);
  assert.equal(testCase.requests.size, 1);
  assert.equal(testCase.record().outcome, "committed");
});

test("failure to persist cancellation intent never cancels the browser", async () => {
  const testCase = fixture({
    beforeSave: (record) => {
      if (record.phase === "cancelling") throw new Error("quota");
    },
  });
  await testCase.worker().capture(item, source, enabled);
  assert.deepEqual(testCase.counts(), [0, 0]);
  assert.equal(testCase.entry().state, "in_progress");
  await testCase.worker().reconcile();
  assert.equal(testCase.record().outcome, "aborted");
});
