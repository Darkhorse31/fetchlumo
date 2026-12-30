import test from "node:test";
import assert from "node:assert/strict";
import {
  SKIP_NEXT_KEY,
  captureStatusText,
  consumeSkipNext,
  decideBrowserCapture,
  filenameForCapture,
  resolveCaptureUrl,
} from "./capture-decision.js";

const settings = {
  enabled: true,
  silentAdd: false,
  captureProtocol: 1,
  minSizeBytes: 0,
  disabledHosts: [],
  fileTypes: {
    archives: true,
    programs: true,
    video: true,
    audio: true,
    documents: true,
    iso: true,
  },
};

const baseItem = {
  id: 7,
  url: "https://cdn.example.com/file.zip",
  filename: "file.zip",
  totalBytes: 5 * 1024 * 1024,
  incognito: false,
};

const baseCtx = {
  bypass: false,
  skipNext: false,
  settings,
  policy: null,
  hostAvailable: true,
  postUrls: new Set(),
  method: "GET",
};

function decide(item = {}, ctx = {}) {
  return decideBrowserCapture({ ...baseItem, ...item }, { ...baseCtx, ...ctx });
}

test("captures a signed URL with a query string and an unknown file extension", () => {
  const result = decide({
    url: "https://cdn.example.com/get?sig=abc&exp=1",
    filename: "payload.bin",
  });
  assert.equal(result.capture, true);
  assert.equal(result.url, "https://cdn.example.com/get?sig=abc&exp=1");
  assert.equal(result.filename, "payload.bin");
});

test("prefers an http(s) finalUrl over the original download URL", () => {
  const result = decide({
    url: "https://example.com/start",
    finalUrl: "https://cdn.example.com/file.zip?token=1",
  });
  assert.equal(result.capture, true);
  assert.equal(result.url, "https://cdn.example.com/file.zip?token=1");
  assert.equal(result.finalUrl, "https://cdn.example.com/file.zip?token=1");
});

test("minimum size threshold skips a known file below the policy size", () => {
  assert.equal(decide({ totalBytes: 1024 * 1024 }, { policy: { minSizeMB: 2 } }).capture, false);
  assert.equal(decide({ totalBytes: 3 * 1024 * 1024 }, { policy: { minSizeMB: 2 } }).capture, true);
});

test("excluded site skips capture for that host and its subdomains", () => {
  assert.equal(
    decide({ url: "https://dl.blocked.test/file.zip" }, { policy: { excludedDomains: ["blocked.test"] } }).capture,
    false,
  );
  assert.equal(
    decide({ url: "https://cdn.ok.test/file.zip" }, { policy: { excludedDomains: ["blocked.test"] } }).capture,
    true,
  );
});

test("excluded file type skips capture while unknown extensions still capture", () => {
  assert.equal(decide({ filename: "notes.tmp" }, { policy: { excludeExtensions: ["tmp"] } }).capture, false);
  assert.equal(decide({ filename: "payload.bin", url: "https://cdn.example.com/payload.bin" }).capture, true);
});

test("txt, json, html, and xyz downloads are captured by default", () => {
  for (const filename of ["a.txt", "a.json", "a.html", "a.xyz"]) {
    const result = decide({
      filename,
      url: `https://cdn.example.com/${filename}`,
    });
    assert.equal(result.capture, true, filename);
  }
});

test("an explicitly unchecked category is skipped while other extensions still capture", () => {
  const policy = { fileTypes: { documents: false } };
  assert.equal(decide({ filename: "report.pdf", url: "https://cdn.example.com/report.pdf" }, { policy }).capture, false);
  assert.equal(decide({ filename: "a.xyz", url: "https://cdn.example.com/a.xyz" }, { policy }).capture, true);
});

test("Alt bypass and skip-next both leave the browser download alone", () => {
  assert.equal(decide({}, { bypass: true }).reason, "bypass");
  assert.equal(decide({}, { skipNext: true }).reason, "skip-next");
  assert.equal(decide({}, { bypass: true }).capture, false);
  assert.equal(decide({}, { skipNext: true }).capture, false);
});

test("host unavailable fallback does not capture or cancel the browser download", () => {
  const result = decide({}, { hostAvailable: false });
  assert.equal(result.capture, false);
  assert.equal(result.cancelBrowser, false);
  assert.equal(result.reason, "host");
});

test("blob, data, and file URLs are skipped", () => {
  for (const url of ["blob:https://example.com/1", "data:text/plain,hi", "file:///C:/tmp/a.zip"]) {
    const result = decide({ url, filename: "a.zip" });
    assert.equal(result.capture, false, url);
    assert.equal(result.cancelBrowser, false, url);
  }
});

test("POST-initiated downloads are skipped, and unknown methods capture only GET", () => {
  assert.equal(decide({}, { method: "POST" }).capture, false);
  assert.equal(
    decide({ url: "https://cdn.example.com/file.zip" }, { postUrls: new Set(["https://cdn.example.com/file.zip"]) }).capture,
    false,
  );
  assert.equal(decide({}, { method: "GET" }).capture, true);
  assert.equal(decide({}, { method: undefined }).capture, true);
  assert.equal(decide({}, { method: "PUT" }).capture, false);
});

test("downloads started by an extension are skipped", () => {
  const result = decide({ byExtensionId: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" });
  assert.equal(result.capture, false);
  assert.equal(result.reason, "extension");
});

test("embedded credentials and incognito downloads are refused", () => {
  assert.equal(decide({ url: "https://user:pass@cdn.example.com/file.zip" }).capture, false);
  assert.equal(decide({ incognito: true }).capture, false);
});

test("capture stays on when Start downloads without asking is off", () => {
  assert.equal(decide({}, { settings: { ...settings, silentAdd: false } }).capture, true);
});

test("filenameForCapture uses the download leaf, then the URL, then download", () => {
  assert.equal(filenameForCapture({ filename: "C:\\\\Users\\\\me\\\\a.zip" }, "https://x.test/a.zip"), "a.zip");
  assert.equal(filenameForCapture({ filename: "" }, "https://x.test/path/report"), "report");
  assert.equal(filenameForCapture({ filename: "" }, "https://x.test/"), "download");
});

test("resolveCaptureUrl keeps query strings and falls back when finalUrl is not http(s)", () => {
  assert.equal(
    resolveCaptureUrl({ url: "https://a.test/f?x=1", finalUrl: "https://b.test/f?y=2" }),
    "https://b.test/f?y=2",
  );
  assert.equal(
    resolveCaptureUrl({ url: "https://a.test/f?x=1", finalUrl: "blob:https://a.test/1" }),
    "https://a.test/f?x=1",
  );
});

test("capture status text covers Active, Off, skip-next, and disconnected", () => {
  assert.equal(captureStatusText({ connected: true, enabled: true, skipNext: false }), "Active");
  assert.equal(captureStatusText({ connected: true, enabled: false, skipNext: false }), "Off");
  assert.equal(captureStatusText({ connected: true, enabled: true, skipNext: true }), "Skipped next download");
  assert.equal(captureStatusText({ connected: false, enabled: true, skipNext: false }), "Not connected to Fetchlumo");
});

test("consumeSkipNext is one-shot", async () => {
  const store = { [SKIP_NEXT_KEY]: true };
  const storage = {
    async get(key) { return { [key]: store[key] }; },
    async set(value) { Object.assign(store, value); },
  };
  assert.equal(await consumeSkipNext(storage), true);
  assert.equal(store[SKIP_NEXT_KEY], false);
  assert.equal(await consumeSkipNext(storage), false);
});
