import test from "node:test";
import assert from "node:assert/strict";
import {
  validateManualUrl,
  sanitizeFilename,
  safeReferrer,
  buildRecapturePayload,
  createConnectionHealth,
} from "./recapture.js";

test("validateManualUrl accepts valid http and https URLs", () => {
  const r1 = validateManualUrl("https://example.com/file.zip");
  assert.equal(r1.ok, true);
  assert.equal(r1.url, "https://example.com/file.zip");

  const r2 = validateManualUrl("  http://cdn.example.org:8080/a/b?x=1  ");
  assert.equal(r2.ok, true);
  assert.equal(r2.url, "http://cdn.example.org:8080/a/b?x=1");

  const r3 = validateManualUrl("example.com/archive.tar.gz");
  assert.equal(r3.ok, true);
  assert.equal(r3.url, "https://example.com/archive.tar.gz");
});

test("validateManualUrl rejects dangerous and unsupported schemes", () => {
  const bad = [
    "javascript:alert(1)",
    "file:///C:/Windows/System32/cmd.exe",
    "data:text/plain;base64,SGVsbG8=",
    "chrome://settings",
    "edge://settings",
    "about:blank",
    "blob:https://example.com/123",
    "ftp://files.example.com/a.zip",
    "moz-extension://abc/popup.html",
    "chrome-extension://abc/popup.html",
    "magnet:?xt=urn:btih:123",
  ];
  for (const url of bad) {
    const res = validateManualUrl(url);
    assert.equal(res.ok, false, `Expected rejection for ${url}`);
    assert.ok(res.reason);
  }
});

test("validateManualUrl rejects malformed, empty, and credentialed URLs", () => {
  assert.equal(validateManualUrl("").ok, false);
  assert.equal(validateManualUrl("   ").ok, false);
  assert.equal(validateManualUrl(null).ok, false);
  assert.equal(validateManualUrl("not a url").ok, false);
  assert.equal(validateManualUrl("https://user:pass@example.com/file.zip").ok, false);
  assert.equal(validateManualUrl("https://user@example.com/file.zip").ok, false);
});

test("sanitizeFilename removes path traversal, invalid chars, and empty results", () => {
  assert.equal(sanitizeFilename("../../../etc/passwd"), "etcpasswd");
  assert.equal(sanitizeFilename('bad<>:"/\\|?*name.zip'), "badname.zip");
  assert.equal(sanitizeFilename("...hidden.txt"), "hidden.txt");
  assert.equal(sanitizeFilename("   "), undefined);
  assert.equal(sanitizeFilename("..."), undefined);
  assert.equal(sanitizeFilename(null), undefined);
  const longName = "a".repeat(250) + ".zip";
  assert.equal(sanitizeFilename(longName).length, 200);
});

test("safeReferrer keeps same-origin http/https without query/credentials and drops others", () => {
  const target = "https://example.com/downloads/file.zip";
  assert.equal(
    safeReferrer("https://example.com/page?token=secret#hash", target),
    "https://example.com/page",
  );
  assert.equal(safeReferrer("https://other.com/page", target), undefined);
  assert.equal(safeReferrer("http://example.com/page", target), undefined);
  assert.equal(safeReferrer("file:///C:/test.html", target), undefined);
  assert.equal(safeReferrer("https://user:pass@example.com/page", target), undefined);
});

test("buildRecapturePayload builds clean handoff payload without cookies or headers", () => {
  const res = buildRecapturePayload({
    url: "https://example.com/file.zip",
    referrer: "https://example.com/index.html?token=abc",
    filename: "my<file>.zip",
    pageUrl: "https://other.com/ignored",
  });
  assert.equal(res.ok, true);
  assert.deepEqual(res.payload, {
    type: "handoff",
    url: "https://example.com/file.zip",
    recapture: true,
    referrer: "https://example.com/index.html",
    filename: "myfile.zip",
  });
  assert.equal("cookies" in res.payload, false);
  assert.equal("headers" in res.payload, false);
});

test("createConnectionHealth tracks state transitions, timestamps, and Fetchlumo branding", () => {
  let clock = 1_000_000;
  const health = createConnectionHealth({ now: () => clock });

  assert.equal(health.getStatus().state, "disconnected");
  assert.equal(health.getStatus().lastSuccessfulPing, null);

  health.transition("ping_start");
  assert.equal(health.getStatus().state, "reconnecting");
  assert.match(health.getStatus().message, /Fetchlumo/);
  assert.doesNotMatch(health.getStatus().message, /Jyroxa/i);

  clock += 5_000;
  health.transition("ping_success");
  assert.equal(health.getStatus().state, "connected");
  assert.equal(health.getStatus().lastSuccessfulPing, 1_005_000);
  assert.equal(health.getStatus().lastConnectedText, "just now");

  clock += 120_000;
  health.transition("ping_failure", "Pipe not available");
  const afterFail = health.getStatus();
  assert.equal(afterFail.state, "disconnected");
  assert.equal(afterFail.lastSuccessfulPing, 1_005_000);
  assert.equal(afterFail.lastConnectedText, "2m ago");
  assert.match(afterFail.detail, /Fetchlumo/);
  assert.doesNotMatch(afterFail.detail, /Jyroxa/i);

  health.transition("ping_failure", "Error when communicating with native messaging host");
  assert.equal(health.getStatus().state, "error");
});
