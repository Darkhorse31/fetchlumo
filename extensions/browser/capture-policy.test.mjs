import test from "node:test";
import assert from "node:assert/strict";
import {
  normalizeDomain,
  normalizeDomainList,
  isDomainExcluded,
  normalizeExtensionList,
  normalizeMinSizeMB,
  normalizeCapturePolicy,
  resolveCategoryOverrides,
  evaluateCapturePolicy,
} from "./capture-policy.js";

const baseSettings = {
  enabled: true,
  silentAdd: true,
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

test("domain normalization handles whitespace, protocols, wildcards, paths, ports, trailing slashes, and deduplication", () => {
  assert.equal(normalizeDomain("  HTTPS://*.Example.COM:8443/path/to/file?x=1  "), "example.com");
  assert.equal(normalizeDomain(".cdn.example.com/"), "cdn.example.com");
  assert.equal(normalizeDomain(""), "");
  assert.equal(normalizeDomain("not a domain"), "");
  assert.deepEqual(
    normalizeDomainList(" https://example.com/foo, EXAMPLE.COM:8080\n*.sub.test.org ; "),
    ["example.com", "sub.test.org"]
  );
});

test("domain exclusion matches exact domain and subdomains, but not lookalike domains", () => {
  const excluded = normalizeDomainList("Example.COM");
  assert.equal(isDomainExcluded("example.com", excluded), true);
  assert.equal(isDomainExcluded("CDN.EXAMPLE.COM", excluded), true);
  assert.equal(isDomainExcluded("a.b.example.com", excluded), true);
  assert.equal(isDomainExcluded("notexample.com", excluded), false);
  assert.equal(isDomainExcluded("example.com.evil.org", excluded), false);
});

test("evaluateCapturePolicy honors both policy excludedDomains and app disabledHosts", () => {
  const itemA = { url: "https://cdn.example.com/archive.zip", filename: "archive.zip", totalBytes: 5000 };
  const itemB = { url: "https://dl.blocked.org/file.zip", filename: "file.zip", totalBytes: 5000 };
  const itemC = { url: "https://notexample.com/archive.zip", filename: "archive.zip", totalBytes: 5000 };

  const settings = { ...baseSettings, disabledHosts: ["blocked.org"] };
  const policy = { excludedDomains: ["example.com"] };

  assert.equal(evaluateCapturePolicy(itemA, settings, policy), false);
  assert.equal(evaluateCapturePolicy(itemB, settings, policy), false);
  assert.equal(evaluateCapturePolicy(itemC, settings, policy), true);
});

test("extension normalization and include/exclude filters", () => {
  assert.deepEqual(normalizeExtensionList(" .ZIP, rar\n.Tar.Gz ; zip "), ["zip", "rar", "tar.gz"]);

  const zipItem = { url: "https://site.test/a.zip", filename: "a.zip", totalBytes: 1024 };
  const pdfItem = { url: "https://site.test/b.pdf", filename: "b.pdf", totalBytes: 1024 };
  const tmpItem = { url: "https://site.test/c.tmp", filename: "c.tmp", totalBytes: 1024 };

  assert.equal(evaluateCapturePolicy(zipItem, baseSettings, { includeExtensions: ["zip"] }), true);
  assert.equal(evaluateCapturePolicy(pdfItem, baseSettings, { includeExtensions: ["zip"] }), false);
  assert.equal(evaluateCapturePolicy(zipItem, baseSettings, { excludeExtensions: ["zip"] }), false);
  assert.equal(evaluateCapturePolicy(tmpItem, baseSettings, { excludeExtensions: ["tmp"] }), false);
});

test("compound extension include/exclude matching handles tar.gz case-insensitively", () => {
  const tarGzItem = { url: "https://site.test/archive.TAR.GZ?dl=1", filename: "archive.TAR.GZ", totalBytes: 2048 };
  const gzOnlyItem = { url: "https://site.test/notes.gz", filename: "notes.gz", totalBytes: 2048 };

  assert.equal(evaluateCapturePolicy(tarGzItem, baseSettings, { includeExtensions: ["tar.gz"] }), true);
  assert.equal(evaluateCapturePolicy(gzOnlyItem, baseSettings, { includeExtensions: ["tar.gz"] }), false);
  assert.equal(evaluateCapturePolicy(tarGzItem, baseSettings, { excludeExtensions: ["tar.gz"] }), false);
  assert.equal(evaluateCapturePolicy(gzOnlyItem, baseSettings, { excludeExtensions: ["tar.gz"] }), true);
});

test("resolveCategoryOverrides keeps null until a category checkbox changes, then persists overrides", () => {
  const displayed = { archives: true, programs: true, video: true, audio: true, documents: true, iso: true };
  assert.equal(resolveCategoryOverrides(null, displayed, { ...displayed }), null);

  const modified = { ...displayed, archives: false };
  assert.deepEqual(resolveCategoryOverrides(null, displayed, modified), modified);

  assert.deepEqual(resolveCategoryOverrides(modified, modified, { ...displayed }), displayed);
});

test("unknown extensions capture by default and still honor exclude and include lists", () => {
  for (const filename of ["a.txt", "a.json", "a.html", "a.xyz"]) {
    const item = { url: `https://site.test/${filename}`, filename, totalBytes: 1024 };
    assert.equal(evaluateCapturePolicy(item, baseSettings, null), true, filename);
  }
  const txtItem = { url: "https://site.test/a.txt", filename: "a.txt", totalBytes: 1024 };
  assert.equal(evaluateCapturePolicy(txtItem, baseSettings, { excludeExtensions: ["txt"] }), false);
  assert.equal(evaluateCapturePolicy(txtItem, baseSettings, { includeExtensions: ["zip"] }), false);
  assert.equal(evaluateCapturePolicy(txtItem, baseSettings, { includeExtensions: ["txt"] }), true);
});

test("unchecked popup categories skip matching files only after the user changed categories", () => {
  const pdfItem = { url: "https://site.test/b.pdf", filename: "b.pdf", totalBytes: 1024 };
  const xyzItem = { url: "https://site.test/a.xyz", filename: "a.xyz", totalBytes: 1024 };
  const appUncheckedDocs = {
    ...baseSettings,
    fileTypes: { ...baseSettings.fileTypes, documents: false },
  };
  assert.equal(evaluateCapturePolicy(pdfItem, appUncheckedDocs, null), true);
  assert.equal(evaluateCapturePolicy(pdfItem, baseSettings, { fileTypes: { documents: false } }), false);
  assert.equal(evaluateCapturePolicy(xyzItem, baseSettings, { fileTypes: { documents: false } }), true);
});

test("category toggles override app fileTypes when specified, and empty defaults preserve behavior", () => {
  const zipItem = { url: "https://site.test/a.zip", filename: "a.zip", totalBytes: 1024 };
  const pdfItem = { url: "https://site.test/b.pdf", filename: "b.pdf", totalBytes: 1024 };

  assert.equal(evaluateCapturePolicy(zipItem, baseSettings, null), true);
  assert.equal(
    evaluateCapturePolicy(zipItem, baseSettings, { fileTypes: { archives: false } }),
    false
  );
  assert.equal(
    evaluateCapturePolicy(pdfItem, baseSettings, { fileTypes: { archives: false } }),
    true
  );
});

test("minimum size threshold in MB drops smaller known files, preserves unknown/-1/0 sizes, and treats invalid values as 0", () => {
  assert.equal(normalizeMinSizeMB(-5), 0);
  assert.equal(normalizeMinSizeMB("abc"), 0);
  assert.equal(normalizeMinSizeMB(NaN), 0);
  assert.equal(normalizeMinSizeMB("2.5"), 2.5);

  const policy = { minSizeMB: 2 };
  const small = { url: "https://site.test/s.zip", filename: "s.zip", totalBytes: 1024 * 1024 };
  const large = { url: "https://site.test/l.zip", filename: "l.zip", totalBytes: 3 * 1024 * 1024 };
  const unknown = { url: "https://site.test/u.zip", filename: "u.zip", totalBytes: -1 };
  const zero = { url: "https://site.test/z.zip", filename: "z.zip", totalBytes: 0 };

  assert.equal(evaluateCapturePolicy(small, baseSettings, policy), false);
  assert.equal(evaluateCapturePolicy(large, baseSettings, policy), true);
  assert.equal(evaluateCapturePolicy(unknown, baseSettings, policy), true);
  assert.equal(evaluateCapturePolicy(zero, baseSettings, policy), true);
  assert.equal(evaluateCapturePolicy(small, baseSettings, { minSizeMB: -1 }), true);
});

test("capture disabled fallback always returns false", () => {
  const item = { url: "https://site.test/a.zip", filename: "a.zip", totalBytes: 5 * 1024 * 1024 };
  assert.equal(
    evaluateCapturePolicy(item, { ...baseSettings, enabled: false }, { includeExtensions: ["zip"] }),
    false
  );
});

test("normalizeCapturePolicy returns safe defaults for empty/invalid input", () => {
  assert.deepEqual(normalizeCapturePolicy(undefined), {
    excludedDomains: [],
    includeExtensions: [],
    excludeExtensions: [],
    minSizeMB: 0,
    fileTypes: null,
  });
});
