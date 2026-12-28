import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import {
  computePackageStats,
  DEFAULT_PACKAGE_NAME,
  failedItemsInPackage,
  groupPackageLinks,
  joinDestination,
  MAX_RELATIVE_PATH_LENGTH,
  MAX_SEGMENT_LENGTH,
  resolveNamingTemplate,
  resolvePackageLayout,
  sanitizePackageName,
  sanitizePathSegment,
  sanitizeRelativePath,
  sortPackagesByPriority,
} from "../src/linkgrabber-packages.ts";

const links = [
  { url: "https://www.Example.com/media/2024/Movie.mp4", filename: "Movie.mp4", packageName: "Films" },
  { url: "https://other.org/docs/report.pdf", filename: "report.pdf", package: "Docs" },
  { url: "https://example.com/clip.mkv", filename: "clip.mkv", packageName: "Films" },
  { url: "https://other.org/files/archive.zip", filename: "archive.zip" },
];
const summary = (packages) => packages.map((p) => [p.name, p.items.map((i) => i.filename)]);

function assertSafeSegment(segment) {
  assert.ok(segment.length > 0 && segment.length <= MAX_SEGMENT_LENGTH, segment);
  assert.ok(segment !== "." && segment !== "..", segment);
  assert.ok(!/[<>:"/\\|?*]/.test(segment), segment);
  assert.ok(Array.from(segment).every((c) => c.charCodeAt(0) >= 0x20 && c.charCodeAt(0) !== 0x7f), segment);
  assert.ok(!/[. ]$/.test(segment), segment);
  assert.ok(!/^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/i.test(segment.split(".")[0].trim()), segment);
}

function assertSafePath(result) {
  assert.equal(result.path, result.segments.join("/"));
  assert.ok(result.path.length <= MAX_RELATIVE_PATH_LENGTH);
  assert.ok(!result.path.startsWith("/") && !result.path.includes("\\"));
  result.segments.forEach(assertSafeSegment);
}

test("groups links by host in input order", () => {
  assert.deepEqual(summary(groupPackageLinks(links, { by: "host" })), [
    ["example.com", ["Movie.mp4", "clip.mkv"]],
    ["other.org", ["report.pdf", "archive.zip"]],
  ]);
  assert.equal(groupPackageLinks([{ url: "not a url" }], { by: "host" })[0].name, "Unknown host");
});

test("groups links by file category", () => {
  assert.deepEqual(summary(groupPackageLinks(links, { by: "category" })), [
    ["Video", ["Movie.mp4", "clip.mkv"]],
    ["Documents", ["report.pdf"]],
    ["Compressed", ["archive.zip"]],
  ]);
  assert.equal(groupPackageLinks([{ url: "https://a.test/x", category: "Programs" }], { by: "category" })[0].name, "Programs");
});

test("groups links by a sanitized user package name or the existing one", () => {
  assert.deepEqual(summary(groupPackageLinks(links, { by: "user", userPackageName: "My: Pack." })), [
    ["My_ Pack", ["Movie.mp4", "report.pdf", "clip.mkv", "archive.zip"]],
  ]);
  assert.deepEqual(summary(groupPackageLinks(links, { by: "user", userPackageName: "  " })), [
    ["Films", ["Movie.mp4", "clip.mkv"]],
    ["Docs", ["report.pdf"]],
    [DEFAULT_PACKAGE_NAME, ["archive.zip"]],
  ]);
});

test("preserves URL subfolders as safe relative paths", () => {
  const items = groupPackageLinks(links, { by: "user", userPackageName: "All" })[0].items;
  assert.deepEqual(items.map((i) => i.relativePath), ["media/2024", "docs", "", "files"]);
  const path = (url) => groupPackageLinks([{ url }], { by: "host" })[0].items[0].relativePath;
  assert.equal(path("https://a.test/My%20Files/sub/x.zip"), "My Files/sub");
  assert.equal(path("https://a.test/a/b/"), "a/b");
  assert.equal(path("https://a.test/..%2F..%2Fetc/CON/C%3A/x.zip"), ".._.._etc/_CON");
  assert.equal(path("https://a.test/%E0%A4%A/x.zip"), "%E0%A4%A");
  assert.equal(path("nope"), "");
  assert.equal(links[0].relativePath, undefined);
});

test("neutralizes traversal, absolute paths, drive letters and UNC paths", () => {
  for (const sanitize of [sanitizePathSegment, sanitizePackageName]) {
    for (const input of ["..", ".", "...", "", "   ", null, undefined, "/", "\\", "C:", "C:\\"]) {
      assert.equal(sanitize(input), DEFAULT_PACKAGE_NAME, String(input));
    }
    for (const input of ["../../etc/passwd", "..\\..\\win", "/etc", "\\root", "C:\\Windows", "d:file", "\\\\server\\share", "//server/share"]) {
      assertSafeSegment(sanitize(input));
    }
    assert.equal(sanitize("/etc"), "etc");
    assert.equal(sanitize("C:\\Windows"), "Windows");
    assert.equal(sanitize("\\\\server\\share"), "server_share");
  }
  assert.equal(sanitizeRelativePath("../../a/./b/../c"), "a/b/c");
  assert.equal(sanitizeRelativePath("C:\\Users\\me"), "Users/me");
  assert.equal(sanitizeRelativePath("\\\\server\\share\\dir"), "server/share/dir");
});

test("replaces invalid characters and trims trailing dots and spaces", () => {
  assert.equal(sanitizePathSegment('a<b>c:d"e/f\\g|h?i*j'), "a_b_c_d_e_f_g_h_i_j");
  assert.equal(sanitizePathSegment("a\u0000b\u001fc\u007fd"), "a_b_c_d");
  assert.equal(sanitizePathSegment("  name. . "), "name");
});

test("neutralizes reserved Windows device names", () => {
  const names = ["CON", "prn", "Aux", "NUL", "NUL.txt", "con.tar.gz", "COM1", "com9.log", "LPT1", "lpt9", "nul .txt"];
  for (const name of names) {
    const out = sanitizePathSegment(name);
    assertSafeSegment(out);
    assert.ok(out.startsWith("_"), name);
  }
  for (const name of ["console", "COM10", "auxiliary.txt"]) assert.equal(sanitizePathSegment(name), name);
});

test("bounds segment and relative path length", () => {
  assert.equal(sanitizePathSegment("a".repeat(500)).length, MAX_SEGMENT_LENGTH);
  const file = sanitizePathSegment(`${"b".repeat(300)}.mp4`);
  assert.equal(file.length, MAX_SEGMENT_LENGTH);
  assert.ok(file.endsWith(".mp4"));
  assertSafeSegment(sanitizePathSegment(`NUL.${"c".repeat(200)}`));
  const long = Array.from({ length: 10 }, (_, i) => `${i}`.repeat(60)).join("/");
  const bounded = sanitizeRelativePath(long);
  assert.ok(bounded.length <= MAX_RELATIVE_PATH_LENGTH);
  bounded.split("/").forEach(assertSafeSegment);
});

const context = { package: "Films", category: "Video", domain: "example.com", name: "Movie.mp4", ext: "mp4", index: 3 };

test("naming templates resolve every token", () => {
  const result = resolveNamingTemplate("{package}/{category}/{domain}/{index}-{ext}/{name}", context);
  assert.equal(result.path, "Films/Video/example.com/3-mp4/Movie.mp4");
  assert.deepEqual(result.segments, ["Films", "Video", "example.com", "3-mp4", "Movie.mp4"]);
  assert.equal(result.sanitized, false);
  assert.equal(resolveNamingTemplate("{package}\\{name}", context).path, "Films/Movie.mp4");
});

test("naming templates never produce unsafe output", () => {
  const unsafe = { package: "..", category: "C:\\Windows", domain: "\\\\host\\share", name: "../../CON", ext: "a/b", index: "1:2" };
  const templates = [
    "{package}/{category}/{domain}/{name}.{ext}",
    "/../../{index}/{unknown}",
    "C:\\{package}\\{name}",
    "\\\\server\\share\\{name}",
    "{constructor}/{toString}",
    "..",
    "",
  ];
  for (const template of templates) {
    const result = resolveNamingTemplate(template, unsafe);
    assertSafePath(result);
    assert.equal(result.sanitized, true, template);
  }
  assert.equal(resolveNamingTemplate("{unknown}/{package}", context).path, "Films");
  assert.equal(resolveNamingTemplate("{package}", { package: "{name}", name: "x" }).path, "{name}");
  const long = resolveNamingTemplate(Array(8).fill("{package}").join("/") + "/{name}", { ...context, package: "p".repeat(90) });
  assertSafePath(long);
  assert.equal(long.segments.at(-1), "Movie.mp4");
});

test("package layout nests URL subfolders and joins destinations", () => {
  const [pkg] = groupPackageLinks(links, { by: "user" });
  const layout = resolvePackageLayout("{package}/{name}", pkg.items[0], pkg.name, 1);
  assert.equal(layout.path, "Films/media/2024/Movie.mp4");
  assert.equal(layout.subfolder, "Films/media/2024");
  assert.equal(layout.filename, "Movie.mp4");
  assert.equal(resolvePackageLayout("{package}/{index}-{name}", pkg.items[0], pkg.name, 1).filename, "1-Movie.mp4");
  assert.equal(resolvePackageLayout("{package}", pkg.items[1], pkg.name, 2).subfolder, "Films");
  assert.equal(joinDestination("C:\\Downloads", "Films/media"), "C:\\Downloads\\Films\\media");
  assert.equal(joinDestination("D:\\", "Films"), "D:\\Films");
  assert.equal(joinDestination("/home/me/", "Films/media"), "/home/me/Films/media");
  assert.equal(joinDestination("/home/me", "../x"), "/home/me/x");
  assert.equal(joinDestination("/home/me", ""), "/home/me");
});

test("package layout always uses a safe filename that matches the preview path", () => {
  const unsafe = [
    ["..\\..\\evil.exe", ".._.._evil.exe"],
    ["../../x.sh", ".._.._x.sh"],
    ["CON.txt", "_CON.txt"],
    ["nul", "_nul"],
    ["a:b?.zip", "a_b_.zip"],
    ["trailing. ", "trailing"],
    ["C:\\Windows\\x.dll", "Windows_x.dll"],
    ["..", DEFAULT_PACKAGE_NAME],
    [`${"z".repeat(300)}.bin`, sanitizePathSegment(`${"z".repeat(300)}.bin`)],
  ];
  for (const [input, expected] of unsafe) {
    const item = { url: "https://a.test/dir/file", filename: input, relativePath: "dir" };
    for (const template of ["{package}/{name}", "{name}", "{package}", "{package}/{index}-{name}"]) {
      const layout = resolvePackageLayout(template, item, "Pack", 1);
      assertSafeSegment(layout.filename);
      assert.equal(layout.path, layout.subfolder ? `${layout.subfolder}/${layout.filename}` : layout.filename, template);
      assert.ok(layout.path.endsWith(layout.filename), template);
      if (!template.includes("{index}")) {
        assert.equal(layout.filename, expected, template);
        assert.equal(layout.sanitized, true, `${template} ${input}`);
      }
    }
  }
  const fromUrl = resolvePackageLayout("{package}/{name}", { url: "https://a.test/..%5C..%5Cevil.exe", relativePath: "" }, "Pack", 1);
  assert.equal(fromUrl.filename, ".._.._evil.exe");
  assert.equal(fromUrl.path, "Pack/.._.._evil.exe");
});

test("priority ordering is stable and treats unknown values as normal", () => {
  const packages = [
    { id: 1, priority: "low" },
    { id: 2, priority: "normal" },
    { id: 3, priority: "high" },
    { id: 4, priority: "urgent" },
    { id: 5, priority: "high" },
    { id: 6 },
    { id: 7, priority: "low" },
  ];
  assert.deepEqual(sortPackagesByPriority(packages).map((p) => p.id), [3, 5, 2, 4, 6, 1, 7]);
  assert.equal(packages[0].id, 1);
});

test("aggregate stats count selection, status and unknown sizes", () => {
  const items = [
    { size: 100, selected: true, status: "completed" },
    { size: 50, selected: true, status: "done" },
    { size: null, status: "failed" },
    { size: 0 },
    { size: -5, status: "failed" },
    { size: Number.NaN },
    { size: Number.POSITIVE_INFINITY },
    {},
  ];
  assert.deepEqual(computePackageStats(items), {
    total: 8, selected: 2, completed: 2, failed: 2, knownBytes: 150, unknownSizeCount: 6,
  });
  assert.deepEqual(computePackageStats([]), { total: 0, selected: 0, completed: 0, failed: 0, knownBytes: 0, unknownSizeCount: 0 });
});

test("retry extraction returns only failed items in order", () => {
  const items = [
    { id: 1, status: "failed" },
    { id: 2, status: "completed" },
    { id: 3 },
    { id: 4, status: "failed" },
    { id: 5, status: "downloading" },
  ];
  assert.deepEqual(failedItemsInPackage({ items }).map((i) => i.id), [1, 4]);
  assert.deepEqual(failedItemsInPackage({ items: [{ id: 1 }] }), []);
});

test("LinkGrabber view wires the package controls", () => {
  const view = fs.readFileSync(new URL("../src/linkgrabber-view.ts", import.meta.url), "utf8");
  for (const id of ["grab-group-by", "grab-package-name", "grab-naming-template", "grab-naming-preview", "grab-naming-note"]) {
    assert.ok(view.includes(`id="${id}"`), id);
  }
  for (const fn of ["groupPackageLinks", "sortPackagesByPriority", "computePackageStats", "failedItemsInPackage", "joinDestination"]) {
    assert.ok(view.includes(fn), fn);
  }
});
