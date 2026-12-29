// Builds the unsigned Firefox .xpi from the shared extension sources.
// Usage: node scripts/package-browser-ext-firefox.mjs [--out-dir <dir>]
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const EXT = path.join(ROOT, "extensions", "browser");
const PACKAGE_NAME = "fetchlumo-browser-extension-firefox";

export const GECKO_ID = "jyroxa-browser@jyroxa";
// Built-in data collection consent needs Firefox 140. This also covers module
// background scripts (112) and install-time host permissions (127).
export const GECKO_MIN_VERSION = "140.0";

const CHROME_ONLY_KEYS = ["key", "version_name", "minimum_chrome_version", "update_url"];
const CHROME_ONLY_PERMISSIONS = new Set(["downloads.shelf", "downloads.ui", "offscreen"]);

export function buildFirefoxManifest(chromium) {
  const manifest = structuredClone(chromium);
  for (const key of CHROME_ONLY_KEYS) delete manifest[key];
  manifest.background = { scripts: [chromium.background.service_worker], type: "module" };
  manifest.permissions = chromium.permissions.filter((p) => !CHROME_ONLY_PERMISSIONS.has(p));
  manifest.browser_specific_settings = {
    gecko: {
      id: GECKO_ID,
      strict_min_version: GECKO_MIN_VERSION,
      // Mozilla counts data handed to a native messaging app as transmission:
      // download/page URLs, page HTML for link grabbing, and cookies for video handoff.
      data_collection_permissions: {
        required: ["browsingActivity", "websiteContent", "authenticationInfo"],
      },
    },
  };
  return manifest;
}

const manifestRefs = (manifest) => [
  ...Object.values(manifest.icons ?? {}),
  ...(manifest.action?.default_popup ? [manifest.action.default_popup] : []),
  ...Object.values(manifest.action?.default_icon ?? {}),
  ...(manifest.background?.scripts ?? []),
  ...(manifest.content_scripts ?? []).flatMap((c) => [...(c.js ?? []), ...(c.css ?? [])]),
  ...(manifest.web_accessible_resources ?? []).flatMap((w) => w.resources),
];

const DEPENDENCIES = {
  ".js": [/(?:^|[\s;])(?:import|export)\s*(?:[^;"'()]*?\bfrom\s*)?["'](\.{1,2}\/[^"']+)["']/gm,
    /getURL\??\.?\(\s*["']([^"']+)["']\s*\)/g],
  ".html": [/\s(?:src|href)=["']([^"':#?]+)["']/g],
  ".css": [/url\(\s*["']?([^"'):]+?)["']?\s*\)/g],
};

/** Every file reachable from the manifest, followed through imports and asset references. */
export function collectRuntimeFiles(manifest, extDir = EXT) {
  const found = new Set();
  const visit = (name) => {
    if (found.has(name)) return;
    const file = path.join(extDir, name);
    if (!fs.statSync(file, { throwIfNoEntry: false })?.isFile()) {
      throw new Error(`Missing extension runtime file ${file}`);
    }
    found.add(name);
    const patterns = DEPENDENCIES[path.posix.extname(name)];
    if (!patterns) return;
    const text = fs.readFileSync(file, "utf8");
    for (const pattern of patterns) {
      for (const [, ref] of text.matchAll(pattern)) {
        visit(path.posix.normalize(path.posix.join(path.posix.dirname(name), ref)));
      }
    }
  };
  manifestRefs(manifest).forEach(visit);
  return [...found].sort();
}

export function createZip(entries) {
  const parts = [];
  const central = [];
  let offset = 0;
  for (const [name, data] of entries) {
    const nameBytes = Buffer.from(name);
    const deflated = zlib.deflateRawSync(data, { level: 9 });
    const header = Buffer.alloc(26);
    header.writeUInt16LE(20, 0); // version needed
    header.writeUInt16LE(8, 4); // deflate
    header.writeUInt16LE(0x21, 8); // 1980-01-01, keeps the archive reproducible
    header.writeUInt32LE(zlib.crc32(data), 10);
    header.writeUInt32LE(deflated.length, 14);
    header.writeUInt32LE(data.length, 18);
    header.writeUInt16LE(nameBytes.length, 22);

    const directory = Buffer.alloc(46);
    directory.writeUInt32LE(0x02014b50, 0);
    directory.writeUInt16LE(20, 4);
    header.copy(directory, 6);
    directory.writeUInt32LE(offset, 42);
    central.push(directory, nameBytes);

    const signature = Buffer.from([0x50, 0x4b, 0x03, 0x04]);
    parts.push(signature, header, nameBytes, deflated);
    offset += signature.length + header.length + nameBytes.length + deflated.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(central.reduce((sum, b) => sum + b.length, 0), 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...parts, ...central, end]);
}

export function packageFirefox(outDir = path.join(ROOT, "dist")) {
  const manifest = buildFirefoxManifest(JSON.parse(fs.readFileSync(path.join(EXT, "manifest.json"), "utf8")));
  const entries = [
    ["manifest.json", Buffer.from(JSON.stringify(manifest, null, 2) + "\n")],
    ...collectRuntimeFiles(manifest).map((name) => [name, fs.readFileSync(path.join(EXT, name))]),
    ["LICENSE", fs.readFileSync(path.join(ROOT, "LICENSE"))],
    ["FLUENT-ICONS-LICENSE.txt", fs.readFileSync(path.join(ROOT, "docs", "FLUENT-ICONS-LICENSE.txt"))],
  ];
  fs.mkdirSync(outDir, { recursive: true });
  const xpi = path.join(outDir, `${PACKAGE_NAME}.xpi`);
  fs.writeFileSync(xpi, createZip(entries));
  // Same contents unpacked, for linting and development.
  const dir = path.join(outDir, PACKAGE_NAME);
  fs.rmSync(dir, { recursive: true, force: true });
  for (const [name, data] of entries) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), data);
  }
  return { xpi, dir };
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const at = args.indexOf("--out-dir");
  if (at >= 0 && !args[at + 1]) throw new Error("--out-dir needs a path");
  const { xpi, dir } = packageFirefox(at >= 0 ? path.resolve(args[at + 1]) : undefined);
  console.log(`Packaged ${xpi} (unpacked copy in ${dir})`);
}
