import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execSync } from "node:child_process";

import {
  normalizeResourceEntry,
  buildResourceList,
  summarizeResources,
  buildResourceHandoffPayload,
  redactResourceUrl,
} from "./resource-view.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

test("normalizeResourceEntry accepts http/https and strips query/fragment in displayUrl", () => {
  const item = normalizeResourceEntry({
    url: "https://cdn.example.com/media/movie.mp4?token=secret&exp=123#t=10",
    kind: "video",
    size: 1048576,
    mime: "video/mp4",
    initiator: "https://app.example.com/watch?v=1#top",
  });
  assert.ok(item);
  assert.equal(item.url, "https://cdn.example.com/media/movie.mp4?token=secret&exp=123#t=10");
  assert.equal(item.displayUrl, "https://cdn.example.com/media/movie.mp4");
  assert.equal(item.host, "cdn.example.com");
  assert.equal(item.kind, "video");
  assert.equal(item.filename, "movie.mp4");
  assert.equal(item.sizeLabel, "1.0 MB");
  assert.equal(item.initiator, "https://app.example.com/watch");
});

test("normalizeResourceEntry rejects dangerous, non-http, malformed, and credentialed URLs", () => {
  const badUrls = [
    "blob:https://example.com/1234",
    "data:video/mp4;base64,AAAA",
    "file:///C:/video.mp4",
    "javascript:alert(1)",
    "chrome-extension://abcdef/video.mp4",
    "moz-extension://abcdef/video.mp4",
    "ftp://example.com/video.mp4",
    "magnet:?xt=urn:btih:1234",
    "not a url",
    "https://user:pass@example.com/video.mp4",
    "http://user@example.com/video.mp4",
    "",
  ];
  for (const url of badUrls) {
    assert.equal(normalizeResourceEntry({ url }), null, `expected null for ${url}`);
  }
});

test("redactResourceUrl strips query, fragment, and rejects credentials or non-http", () => {
  assert.equal(
    redactResourceUrl("https://cdn.example.com/a/b.m3u8?sig=xyz#seg"),
    "https://cdn.example.com/a/b.m3u8"
  );
  assert.equal(redactResourceUrl("https://user:pass@example.com/a.mp4"), "");
  assert.equal(redactResourceUrl("blob:https://example.com/123"), "");
  assert.equal(redactResourceUrl("invalid"), "");
});

test("normalizeResourceEntry sanitizes filename from path basename", () => {
  const item = normalizeResourceEntry({
    url: "https://example.com/path/..hidden%3Cfile%3E%3A%22name%22%3F.mp4?a=1",
    kind: "video",
  });
  assert.ok(item);
  assert.equal(item.filename, "hiddenfilename.mp4");
  assert.ok(item.filename.length <= 200);

  const fallback = normalizeResourceEntry({
    url: "https://example.com/",
    kind: "hls",
  });
  assert.equal(fallback.filename, "stream.m3u8");
});

test("buildResourceList dedupes, filters by kind and query, sorts by size, and caps at 200", () => {
  const entries = [
    { url: "https://a.example.com/small.mp4", kind: "video", size: 100 },
    { url: "https://a.example.com/small.mp4", kind: "video", size: 100 },
    { url: "https://b.example.com/unknown.mp4", kind: "video", size: null },
    { url: "https://c.example.com/large.mp4", kind: "video", size: 5000 },
    { url: "https://d.example.com/track.mp3", kind: "audio", size: 2000 },
    { url: "https://e.example.com/master.m3u8", kind: "hls", size: null },
    { url: "blob:https://e.example.com/ignored", kind: "video", size: 9999 },
  ];

  const allSorted = buildResourceList(entries, { sort: "size" });
  assert.equal(allSorted.length, 5);
  assert.equal(allSorted[0].filename, "large.mp4");
  assert.equal(allSorted[1].filename, "track.mp3");
  assert.equal(allSorted[2].filename, "small.mp4");
  assert.equal(allSorted[3].size, null);
  assert.equal(allSorted[4].size, null);

  const streams = buildResourceList(entries, { kind: "streams" });
  assert.equal(streams.length, 1);
  assert.equal(streams[0].kind, "hls");

  const queried = buildResourceList(entries, { query: "TRACK" });
  assert.equal(queried.length, 1);
  assert.equal(queried[0].filename, "track.mp3");

  const many = Array.from({ length: 250 }, (_, i) => ({
    url: `https://example.com/v${i}.mp4`,
    kind: "video",
  }));
  assert.equal(buildResourceList(many).length, 200);
});

test("summarizeResources counts kinds and known bytes", () => {
  const list = buildResourceList([
    { url: "https://a.example.com/1.mp4", kind: "video", size: 1000 },
    { url: "https://a.example.com/2.mp4", kind: "video", size: null },
    { url: "https://a.example.com/3.mp3", kind: "audio", size: 500 },
    { url: "https://a.example.com/4.m3u8", kind: "hls" },
  ]);
  const summary = summarizeResources(list);
  assert.deepEqual(summary, {
    total: 4,
    hls: 1,
    dash: 0,
    audio: 1,
    video: 2,
    other: 0,
    totalBytes: 1500,
  });
});

test("buildResourceHandoffPayload keeps full URL, strips query from referrer/page_url, and omits cookies/headers", () => {
  const res = buildResourceHandoffPayload(
    {
      url: "https://cdn.example.com/video.mp4?token=abc",
      filename: "video.mp4",
      referrer: "https://site.example.com/watch?v=123#t=5",
      cookies: "session=secret",
      headers: { Authorization: "Bearer secret" },
    },
    { pageUrl: "https://site.example.com/page?auth=xyz#hash" }
  );
  assert.equal(res.ok, true);
  assert.deepEqual(res.payload, {
    type: "handoff",
    url: "https://cdn.example.com/video.mp4?token=abc",
    filename: "video.mp4",
    referrer: "https://site.example.com/watch",
    page_url: "https://site.example.com/page",
  });
  assert.equal("cookies" in res.payload, false);
  assert.equal("headers" in res.payload, false);

  const nonHttpRef = buildResourceHandoffPayload(
    {
      url: "https://cdn.example.com/video.mp4",
      referrer: "chrome-extension://id/popup.html",
    },
    { pageUrl: "file:///C:/page.html" }
  );
  assert.equal(nonHttpRef.ok, true);
  assert.equal(nonHttpRef.payload.referrer, undefined);
  assert.equal(nonHttpRef.payload.page_url, undefined);

  const bad = buildResourceHandoffPayload({ url: "javascript:alert(1)" });
  assert.equal(bad.ok, false);
});

test("popup.js does not use innerHTML, insertAdjacentHTML, or outerHTML", () => {
  const popupSrc = fs.readFileSync(path.join(__dirname, "popup.js"), "utf8");
  assert.equal(/\b(innerHTML|insertAdjacentHTML|outerHTML)\b/.test(popupSrc), false);
});

test("popup.css has balanced braces, no stray declarations, and preserves all HEAD rules", () => {
  const css = fs.readFileSync(path.join(__dirname, "popup.css"), "utf8");
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");

  let depth = 0;
  let outsideBuf = "";
  for (let i = 0; i < stripped.length; i += 1) {
    const ch = stripped[i];
    if (ch === "{") {
      assert.equal(
        /[a-zA-Z0-9_-]+\s*:[^;{}]+;/.test(outsideBuf),
        false,
        `Stray declaration outside block before '{': ${outsideBuf.trim()}`
      );
      outsideBuf = "";
      depth += 1;
    } else if (ch === "}") {
      depth -= 1;
      assert.ok(depth >= 0, "Unbalanced closing brace '}' in popup.css");
    } else if (depth === 0) {
      outsideBuf += ch;
    }
  }
  assert.equal(depth, 0, "Unclosed '{' in popup.css");
  assert.equal(
    /[a-zA-Z0-9_-]+\s*:[^;{}]+;/.test(outsideBuf),
    false,
    `Stray declaration at end of popup.css: ${outsideBuf.trim()}`
  );

  const recaptureMatch = stripped.match(/\.recapture-field\s+input\s*\{([^}]*)\}/);
  assert.ok(recaptureMatch, ".recapture-field input rule must exist");
  assert.ok(
    /border-radius\s*:\s*4px\s*;/.test(recaptureMatch[1]),
    ".recapture-field input must contain border-radius: 4px;"
  );

  const headCss = execSync("git show HEAD:extensions/browser/popup.css", {
    cwd: path.resolve(__dirname, "../.."),
    encoding: "utf8",
  }).replace(/\/\*[\s\S]*?\*\//g, "");

  const extractBlocks = (src) => {
    const blocks = [];
    let d = 0;
    let start = 0;
    for (let i = 0; i < src.length; i += 1) {
      if (src[i] === "{") {
        d += 1;
      } else if (src[i] === "}") {
        d -= 1;
        if (d === 0) {
          blocks.push(src.slice(start, i + 1).replace(/\r\n/g, "\n").trim());
          start = i + 1;
        }
      }
    }
    return blocks;
  };

  const currentBlocks = new Set(extractBlocks(stripped));
  const headBlocks = extractBlocks(headCss);
  assert.ok(headBlocks.length > 0, "Expected HEAD popup.css to contain rule blocks");
  for (const block of headBlocks) {
    assert.ok(currentBlocks.has(block), `HEAD rule block missing or modified:\n${block}`);
  }
});
