import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

import {
  buildFirefoxManifest,
  collectRuntimeFiles,
  packageFirefox,
} from "../../scripts/package-browser-ext-firefox.mjs";

const extDir = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(extDir, "../..");
const read = (file) => fs.readFileSync(path.join(repo, file), "utf8").replace(/\r\n/g, "\n");
const chromium = JSON.parse(read("extensions/browser/manifest.json"));

// Independent of the packager's dependency walk: everything shippable in the source tree.
const sourceRuntimeFiles = [
  ...fs.readdirSync(extDir).filter((name) => /\.(js|css|html)$/.test(name)),
  ...fs.readdirSync(path.join(extDir, "icons")).map((name) => `icons/${name}`),
].sort();

function unzip(buffer) {
  const end = buffer.length - 22;
  assert.equal(buffer.readUInt32LE(end), 0x06054b50);
  const files = new Map();
  let at = buffer.readUInt32LE(end + 16);
  for (let i = 0; i < buffer.readUInt16LE(end + 10); i += 1) {
    assert.equal(buffer.readUInt32LE(at), 0x02014b50);
    const crc = buffer.readUInt32LE(at + 16);
    const size = buffer.readUInt32LE(at + 20);
    const nameLength = buffer.readUInt16LE(at + 28);
    const local = buffer.readUInt32LE(at + 42);
    const name = buffer.toString("utf8", at + 46, at + 46 + nameLength);
    const start = local + 30 + buffer.readUInt16LE(local + 26) + buffer.readUInt16LE(local + 28);
    const data = zlib.inflateRawSync(buffer.subarray(start, start + size));
    assert.equal(zlib.crc32(data), crc, name);
    files.set(name, data);
    at += 46 + nameLength;
  }
  return files;
}

function tempDir(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "fetchlumo-xpi-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test("Firefox manifest uses an event page and drops Chrome-only entries", () => {
  const original = structuredClone(chromium);
  const manifest = buildFirefoxManifest(chromium);
  assert.deepEqual(chromium, original);
  assert.equal(manifest.manifest_version, 3);
  assert.deepEqual(manifest.background, { scripts: ["background.js"], type: "module" });
  assert.equal("key" in manifest, false);
  assert.equal("version_name" in manifest, false);
  assert.deepEqual(manifest.permissions, chromium.permissions.filter((p) => p !== "downloads.shelf"));
  assert.ok(manifest.permissions.includes("nativeMessaging"));
  for (const key of ["name", "version", "icons", "action", "commands", "host_permissions", "content_scripts"]) {
    assert.deepEqual(manifest[key], chromium[key], key);
  }
});

test("Firefox manifest declares the gecko ID, minimum version and data transmission", () => {
  const { gecko } = buildFirefoxManifest(chromium).browser_specific_settings;
  assert.equal(gecko.id, "jyroxa-browser@jyroxa");
  assert.ok(parseInt(gecko.strict_min_version, 10) >= 140);
  assert.deepEqual(gecko.data_collection_permissions.required.sort(),
    ["authenticationInfo", "browsingActivity", "websiteContent"]);
});

test("Chromium manifest keeps its service worker, key and shelf permission", () => {
  assert.deepEqual(chromium.background, { service_worker: "background.js", type: "module" });
  assert.ok(chromium.key);
  assert.ok(chromium.permissions.includes("downloads.shelf"));
});

test("Chromium packaging list includes every runtime file", () => {
  const block = read("scripts/package-browser-ext.ps1").match(/\$RuntimeFiles = @\(([\s\S]*?)\)/)[1];
  const listed = [...block.matchAll(/'([^']+)'/g)].map((m) => m[1]).sort();
  const expected = ["manifest.json", ...sourceRuntimeFiles.filter((name) => !name.startsWith("icons/"))];
  assert.deepEqual(listed, expected.sort());
});

test("packaged xpi has the Firefox manifest at its root and every runtime file", (t) => {
  const outDir = tempDir(t);
  const cli = spawnSync(process.execPath,
    [path.join(repo, "scripts/package-browser-ext-firefox.mjs"), "--out-dir", outDir], { encoding: "utf8" });
  assert.equal(cli.status, 0, cli.stderr);
  const bytes = fs.readFileSync(path.join(outDir, "fetchlumo-browser-extension-firefox.xpi"));
  const files = unzip(bytes);
  assert.deepEqual([...files.keys()].sort(),
    ["manifest.json", "LICENSE", "FLUENT-ICONS-LICENSE.txt", ...sourceRuntimeFiles].sort());
  assert.deepEqual(JSON.parse(files.get("manifest.json")), buildFirefoxManifest(chromium));
  for (const name of sourceRuntimeFiles) {
    assert.deepEqual(files.get(name), fs.readFileSync(path.join(extDir, name)), name);
  }
  const { xpi, dir } = packageFirefox(outDir);
  assert.deepEqual(fs.readFileSync(xpi), bytes);
  assert.deepEqual(fs.readFileSync(path.join(dir, "manifest.json")), files.get("manifest.json"));
});

test("runtime file collection fails on a missing import", (t) => {
  const dir = tempDir(t);
  fs.writeFileSync(path.join(dir, "background.js"), 'import {\n  a,\n} from "./gone.js";');
  assert.throws(() => collectRuntimeFiles({ background: { scripts: ["background.js"] } }, dir), /gone\.js/);
});

test("dist xpi output is gitignored", () => {
  assert.match(read(".gitignore"), /^dist\/$/m);
});

test("native host registration accepts the gecko ID for Firefox on Windows", () => {
  const source = read("crates/jyroxa-native-host/src/integration.rs");
  const { id } = buildFirefoxManifest(chromium).browser_specific_settings.gecko;
  assert.ok(source.includes(`manifest["allowed_extensions"] = serde_json::json!(["${id}"])`));
  assert.match(read("crates/jyroxa-native-host/src/lib.rs"), /NATIVE_HOST_NAME[^=]*= "com\.jyroxa\.browser"/);
  assert.ok(source.includes(String.raw`r"Software\{leaf}"`));
  assert.ok(source.includes(String.raw`{browser_vendor}\NativeMessagingHosts\{NATIVE_HOST_NAME}`));
  assert.ok(source.includes("RegKey::predef(HKEY_CURRENT_USER)"));

  const vendors = [...source.match(/fn native_messaging_registry_keys[\s\S]*?\n}/)[0]
    .matchAll(/native_messaging_registry_key\(r"([^"]+)"\)/g)].map((m) => m[1]);
  assert.ok(vendors.includes("Mozilla"));
  const index = source.match(/if index == (\d+) \{\s*firefox_manifest_path\(\)/)[1];
  assert.equal(vendors[Number(index)], "Mozilla");
});

test("installer and app startup both run native host registration", () => {
  const tauri = JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json"));
  const hooks = read(path.join("apps/desktop/src-tauri", tauri.bundle.windows.nsis.installerHooks));
  assert.match(hooks, /jyroxa-browser-register\.exe" install /);
  assert.match(read("crates/jyroxa-native-host/src/bin/jyroxa-browser-register.rs"),
    /Some\("install"\) => \{[\s\S]*?install_native_host\(/);
  assert.match(read("apps/desktop/src-tauri/src/lib.rs"), /ensure_browser_integration_on_start\(/);
  assert.match(read("apps/desktop/src-tauri/src/browser_integration.rs"),
    /fn ensure_browser_integration_on_start[\s\S]*?match install_native_host\(desktop_exe/);
});
