import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import {
  createManifest,
  exportManifest,
  filterLinks,
  importManifest,
  MANIFEST_FORMAT,
  MANIFEST_VERSION,
  markDuplicates,
  matchesDomain,
  MAX_REGEX_LENGTH,
  parseSearch,
  removeDuplicates,
  sanitizeUrl,
} from "../src/linkgrabber-filters.ts";

const links = [
  { url: "https://cdn.example.com/media/Movie.mp4", filename: "Movie.mp4", package: "Films" },
  { url: "https://example.com/docs/report.pdf", filename: "report.pdf", package: "Docs" },
  { url: "https://other.org/files/archive.zip", filename: "archive.zip", package: "Backups" },
  { url: "https://notexample.com/song.mp3", filename: "song.mp3" },
  { url: "https://EXAMPLE.com/media/clip.mkv", filename: "clip.mkv", package: "Films" },
];
const names = (filter) => filterLinks(links, filter).items.map((l) => l.filename);

test("category filter supports multiple categories", () => {
  assert.equal(names({}).length, links.length);
  assert.equal(names({ categories: [] }).length, links.length);
  assert.deepEqual(names({ categories: ["Video"] }), ["Movie.mp4", "clip.mkv"]);
  assert.deepEqual(names({ categories: ["Documents", "Compressed"] }), ["report.pdf", "archive.zip"]);
  assert.deepEqual(filterLinks([{ url: "https://a.test/x", category: "Programs" }], { categories: ["Programs"] }).items.length, 1);
});

test("domain filter is case-insensitive and matches subdomains", () => {
  assert.deepEqual(names({ domain: "example.com" }), ["Movie.mp4", "report.pdf", "clip.mkv"]);
  assert.deepEqual(names({ domain: "EXAMPLE.COM" }), ["Movie.mp4", "report.pdf", "clip.mkv"]);
  assert.deepEqual(names({ domain: "cdn.example.com" }), ["Movie.mp4"]);
  assert.ok(matchesDomain("https://a.b.example.com:8443/x", "example.com"));
  assert.ok(!matchesDomain("https://notexample.com/x", "example.com"));
  assert.ok(!matchesDomain("https://example.com.evil.test/x", "example.com"));
  assert.ok(!matchesDomain("not a url", "example.com"));
});

test("substring search covers filename, URL and package", () => {
  assert.deepEqual(names({ search: "movie" }), ["Movie.mp4"]);
  assert.deepEqual(names({ search: "other.org" }), ["archive.zip"]);
  assert.deepEqual(names({ search: "films" }), ["Movie.mp4", "clip.mkv"]);
  assert.deepEqual(names({ search: ".*", useRegex: false }), []);
});

test("regex search supports patterns and /pattern/flags", () => {
  assert.deepEqual(names({ search: "\\.(mp4|mkv)$", useRegex: true }), ["Movie.mp4", "clip.mkv"]);
  assert.deepEqual(names({ search: "/^Movie/", useRegex: true }), ["Movie.mp4"]);
  assert.deepEqual(names({ search: "/^movie/i", useRegex: true }), ["Movie.mp4"]);
  assert.deepEqual(names({ search: "/films/gi", useRegex: true }), ["Movie.mp4", "clip.mkv"]);
  assert.equal(parseSearch("abc", true).mode, "regex");
});

test("filters combine", () => {
  assert.deepEqual(names({ categories: ["Video"], domain: "example.com", search: "clip" }), ["clip.mkv"]);
  assert.deepEqual(names({ categories: ["Video", "Documents"], domain: "example.com", search: "^re", useRegex: true }), ["report.pdf"]);
  assert.deepEqual(names({ categories: ["Music"], domain: "example.com" }), []);
});

test("invalid regex never throws and falls back to plain text", () => {
  for (const pattern of ["(", "[a-", "*", "/x/zz", "/x/ii", "(a+)+$", "(a|aa)*", "\\"]) {
    let result;
    assert.doesNotThrow(() => { result = filterLinks(links, { search: pattern, useRegex: true }); }, pattern);
    assert.equal(result.search.ok, false, pattern);
    assert.ok(result.search.error.length > 0);
  }
  const items = [{ url: "https://a.test/file(1).zip" }, { url: "https://a.test/other.zip" }];
  const fallback = filterLinks(items, { search: "file(", useRegex: true });
  assert.equal(fallback.search.ok, false);
  assert.deepEqual(fallback.items, [items[0]]);
});

test("overlong regex patterns are rejected", () => {
  const long = "a".repeat(MAX_REGEX_LENGTH + 1);
  const result = parseSearch(long, true);
  assert.equal(result.ok, false);
  assert.match(result.error, /too long/i);
  assert.equal(parseSearch("a".repeat(MAX_REGEX_LENGTH), true).ok, true);
});

test("exact duplicates are detected and the first occurrence is kept", () => {
  const items = [
    { url: "https://a.test/x.zip", filename: "first.zip" },
    { url: "https://a.test/y.zip" },
    { url: "  https://a.test/x.zip\n", filename: "second.zip" },
  ];
  const report = markDuplicates(items);
  assert.equal(report.totalCount, 3);
  assert.equal(report.uniqueCount, 2);
  assert.equal(report.duplicateCount, 1);
  assert.deepEqual(report.entries.map((e) => e.isDuplicate), [false, false, true]);
  assert.equal(report.entries[2].duplicateOf, 0);
  assert.deepEqual(removeDuplicates(items), [items[0], items[1]]);
  assert.deepEqual(filterLinks(items, { hideDuplicates: true }).items, [items[0], items[1]]);
});

test("signed URLs and other URL variations are not duplicates", () => {
  const urls = [
    "https://a.test/x.zip?sig=A",
    "https://a.test/x.zip?sig=B",
    "https://s3.test/x.zip?X-Amz-Signature=aaa",
    "https://s3.test/x.zip?X-Amz-Signature=bbb",
    "https://a.test/x.zip#token=1",
    "https://a.test/x.zip#token=2",
    "https://a.test/X.zip",
    "https://a.test/x.zip",
    "https://a.test/x.zip/",
    "https://a.test/q?a=1&b=2",
    "https://a.test/q?b=2&a=1",
  ];
  const items = urls.map((url) => ({ url }));
  assert.equal(markDuplicates(items).duplicateCount, 0);
  assert.equal(removeDuplicates(items).length, urls.length);
});

test("duplicates are never based on filename alone", () => {
  const items = [
    { url: "https://a.test/file.zip", filename: "file.zip" },
    { url: "https://b.test/file.zip", filename: "file.zip" },
  ];
  assert.equal(markDuplicates(items).duplicateCount, 0);
  assert.equal(removeDuplicates(items).length, 2);
});

test("TXT import skips blanks and comments and reports bad rows", () => {
  const text = "\uFEFF# list\r\nhttps://a.test/1.zip\r\n\r\n  # indented\nhttp://b.test/2.zip\nnot a url\n";
  const result = importManifest(text, "links.txt");
  assert.equal(result.kind, "txt");
  assert.deepEqual(result.items, [{ url: "https://a.test/1.zip" }, { url: "http://b.test/2.zip" }]);
  assert.equal(result.rejected.length, 1);
  assert.equal(result.rejected[0].line, 6);
  assert.ok(result.rejected[0].reason);
});

test("CSV import handles headers, quoted fields and escaped quotes", () => {
  const csv = [
    "URL,Filename,packageName,Size",
    'https://a.test/1.zip,"one, two.zip","Pack ""A""",1024',
    "",
    "https://a.test/2.zip,,,",
    'https://a.test/3.zip,three.zip,"multi\nline",5',
    "https://a.test/4.zip,four.zip,P,abc",
    ",nofile.zip",
  ].join("\r\n");
  const result = importManifest(csv, "csv");
  assert.deepEqual(result.items, [
    { url: "https://a.test/1.zip", filename: "one, two.zip", package: 'Pack "A"', size: 1024 },
    { url: "https://a.test/2.zip" },
    { url: "https://a.test/3.zip", filename: "three.zip", package: "multi\nline", size: 5 },
  ]);
  assert.deepEqual(result.rejected.map((r) => r.line), [7, 8]);
  assert.match(result.rejected[0].reason, /size/i);
  assert.match(result.rejected[1].reason, /Missing URL/);

  const reordered = importManifest("package,url\nP1,https://a.test/x", "x.csv");
  assert.deepEqual(reordered.items, [{ url: "https://a.test/x", package: "P1" }]);
});

test("CSV import handles headerless single-column files and malformed rows", () => {
  const result = importManifest('https://a.test/1\n"https://a.test/2?x=1,2"\nhttps://a.test/3,extra\n"https://a.test/4', "list.csv");
  assert.deepEqual(result.items.map((i) => i.url), ["https://a.test/1", "https://a.test/2?x=1,2"]);
  assert.deepEqual(result.rejected.map((r) => r.line), [3, 4]);
  assert.match(result.rejected[1].reason, /Unterminated/);
  assert.equal(importManifest("url,filename\nhttps://a.test/1,a", undefined).kind, "csv");
});

const manifest = (items, extra = {}) => JSON.stringify({ format: MANIFEST_FORMAT, version: MANIFEST_VERSION, items, ...extra }, null, 2);

test("JSON manifest import accepts valid manifests", () => {
  const text = manifest([
    { url: "https://a.test/1.zip", filename: "1.zip", package: "P" },
    { url: "http://b.test/2.zip" },
  ]);
  const result = importManifest(text, "m.json");
  assert.deepEqual(result.items, [
    { url: "https://a.test/1.zip", filename: "1.zip", package: "P" },
    { url: "http://b.test/2.zip" },
  ]);
  assert.deepEqual(result.rejected, []);
  assert.equal(importManifest(text).kind, "json");
});

test("JSON manifest import rejects wrong version, format and invalid JSON", () => {
  const cases = [
    [manifest([{ url: "https://a.test" }], { version: 2 }), /version/i],
    [manifest([{ url: "https://a.test" }], { format: "other" }), /format/i],
    [manifest("nope"), /items/],
    ["{ not json", /Invalid JSON/],
    ["[]", /object/],
    ["null", /object/],
    ["", /Invalid JSON/],
  ];
  for (const [text, reason] of cases) {
    let result;
    assert.doesNotThrow(() => { result = importManifest(text, "json"); });
    assert.equal(result.items.length, 0, text);
    assert.equal(result.rejected.length, 1, text);
    assert.match(result.rejected[0].reason, reason);
  }
});

test("JSON manifest import reports malformed items with line numbers", () => {
  const text = [
    "{",
    `  "format": "${MANIFEST_FORMAT}",`,
    '  "version": 1,',
    '  "items": [',
    '    { "url": "https://a.test/ok" },',
    "    42,",
    '    { "filename": "x" },',
    '    { "url": "https://a.test/y", "filename": 3 }',
    "  ]",
    "}",
  ].join("\n");
  const result = importManifest(text, "json");
  assert.deepEqual(result.items, [{ url: "https://a.test/ok" }]);
  assert.deepEqual(result.rejected.map((r) => r.line), [6, 7, 8]);
});

test("unsafe and unsupported schemes are rejected in every format", () => {
  const bad = [
    "javascript:alert(1)",
    "JavaScript:alert(1)",
    "file:///etc/passwd",
    "data:text/html;base64,AAAA",
    "blob:https://a.test/uuid",
    "vbscript:msgbox(1)",
    "ftp://a.test/file",
    "https://",
    "https:a.test",
    "https://bad host/x",
  ];
  const results = [
    importManifest(bad.join("\n"), "txt"),
    importManifest(["url", ...bad].join("\n"), "csv"),
    importManifest(manifest(bad.map((url) => ({ url }))), "json"),
  ];
  for (const result of results) {
    assert.equal(result.items.length, 0, result.kind);
    assert.equal(result.rejected.length, bad.length, result.kind);
    for (const row of result.rejected) {
      assert.ok(Number.isInteger(row.line) && row.line > 0);
      assert.ok(row.reason);
    }
    assert.match(result.rejected[0].reason, /Unsafe/);
  }
});

test("import never throws on unexpected input", () => {
  for (const input of [undefined, null, 42, {}, "\0\0", '"', "url\n\"a\"b"]) {
    assert.doesNotThrow(() => importManifest(input));
    assert.doesNotThrow(() => importManifest(input, "csv"));
  }
});

test("export strips credentials and sensitive query parameters", () => {
  const sensitive = ["token", "access_token", "auth", "authorization", "key", "api_key", "apikey", "password", "passwd", "pwd",
    "sig", "signature", "Signature", "secret", "session", "sessionid", "X-Amz-Signature", "X-Amz-Credential",
    "X-Amz-Security-Token", "X-Goog-Signature", "AWSAccessKeyId", "Policy", "TOKEN"];
  for (const name of sensitive) {
    const out = sanitizeUrl(`https://a.test/file.zip?download=1&${name}=SECRET&v=2`);
    assert.equal(out, "https://a.test/file.zip?download=1&v=2", name);
  }
  assert.equal(sanitizeUrl("https://user:pass@a.test:8443/file.zip"), "https://a.test:8443/file.zip");
  assert.equal(sanitizeUrl("https://user@a.test/file.zip?token=x"), "https://a.test/file.zip");
  assert.equal(sanitizeUrl("https://a.test/f?Expires=123&Signature=abc&Key-Pair-Id=K&page=2"), "https://a.test/f?page=2");
  assert.equal(sanitizeUrl("https://a.test/f?%74oken=abc&keyword=cats&author=me"), "https://a.test/f?keyword=cats&author=me");
  assert.equal(sanitizeUrl("https://a.test/f#access_token=abc"), "https://a.test/f");
  assert.equal(sanitizeUrl("https://a.test/f#/route?sig=abc&tab=1"), "https://a.test/f#/route?tab=1");
  assert.equal(sanitizeUrl("https://a.test/f#section-2"), "https://a.test/f#section-2");
});

test("export produces a versioned manifest without mutating input", () => {
  const items = [
    { url: "https://u:p@a.test/x.zip?sig=abc&id=7", filename: "x.zip", packageName: "P", size: 10 },
    { url: "https://b.test/y.zip" },
  ];
  const snapshot = structuredClone(items);
  items.forEach(Object.freeze);
  Object.freeze(items);

  const json = exportManifest(items);
  const parsed = JSON.parse(json);
  assert.equal(parsed.format, "fetchlumo-linkgrabber-manifest");
  assert.equal(parsed.version, 1);
  assert.deepEqual(parsed.items, [
    { url: "https://a.test/x.zip?id=7", filename: "x.zip", package: "P", size: 10 },
    { url: "https://b.test/y.zip" },
  ]);
  assert.deepEqual(items, snapshot);
  assert.notEqual(createManifest(items).items[1], items[1]);
  assert.deepEqual(importManifest(json, "json").items, parsed.items);
});

test("LinkGrabber view wires the new review controls", () => {
  const view = fs.readFileSync(new URL("../src/linkgrabber-view.ts", import.meta.url), "utf8");
  for (const id of ["grab-filter-search", "grab-regex-toggle", "grab-regex-error", "grab-domain-filter", "grab-hide-dupes",
    "grab-remove-dupes", "grab-dupe-count", "grab-import", "grab-import-file", "grab-import-summary", "grab-export", "grab-export-note"]) {
    assert.ok(view.includes(`id="${id}"`), id);
  }
  assert.ok(view.includes('accept=".txt,.csv,.json"'));
  assert.ok(view.includes("row.dataset.id"));
  assert.ok(!view.includes("row.dataset.url"));
  assert.ok(!/jyroxa/i.test(view));
});
