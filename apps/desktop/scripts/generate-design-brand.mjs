import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Resvg } from "@resvg/resvg-js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const kit = path.join(root, "assets/brand/fetchlumo-svg-kit");
const brand = path.join(root, "assets/brand/fetchlumo");
fs.mkdirSync(brand, { recursive: true });
const source = name => fs.readFileSync(path.join(kit, `fetchlumo-${name}.svg`), "utf8");
const light = source("icon-light");
const dark = source("icon-dark");
const appIcon = source("app-icon");
const png = (svg, size) =>
  new Resvg(svg, { fitTo: { mode: "width", value: size }, font: { loadSystemFonts: false } }).render().asPng();
const sizes = [16, 20, 24, 32, 48, 64, 128, 256, 512, 1024];
for (const size of sizes) {
  fs.writeFileSync(path.join(brand, `fetchlumo-${size}.png`), png(light, size));
  fs.writeFileSync(path.join(brand, `fetchlumo-dark-${size}.png`), png(dark, size));
}
function ico(entries) {
  const header = Buffer.alloc(6 + entries.length * 16);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  let offset = header.length;
  entries.forEach(([size, data], index) => {
    const start = 6 + index * 16;
    header[start] = header[start + 1] = size === 256 ? 0 : size;
    header.writeUInt16LE(1, start + 4);
    header.writeUInt16LE(32, start + 6);
    header.writeUInt32LE(data.length, start + 8);
    header.writeUInt32LE(offset, start + 12);
    offset += data.length;
  });
  return Buffer.concat([header, ...entries.map(([, data]) => data)]);
}
const icon = ico([16, 24, 32, 48, 64, 128, 256].map(size => [size, png(appIcon, size)]));
const desktop = path.join(root, "apps/desktop/src-tauri/icons");
const write = (file, data) => fs.writeFileSync(file, data);
write(path.join(brand, "fetchlumo-tray.png"), png(appIcon, 32));
write(path.join(root, "apps/desktop/src/assets/logo.svg"), light);
write(path.join(root, "apps/desktop/src/assets/logo-dark.svg"), dark);
write(path.join(root, "apps/desktop/src/assets/app-icon.svg"), appIcon);
write(path.join(root, "site/assets/logo.svg"), appIcon);
write(path.join(desktop, "icon.ico"), icon);
for (const [name, size] of [["32x32.png",32],["64x64.png",64],["128x128.png",128],["128x128@2x.png",256],["icon.png",512],["tray.png",32]]) {
  write(path.join(desktop, name), png(appIcon, size));
}
for (const name of fs.readdirSync(desktop)) {
  const square = name.match(/^Square(\d+)x\d+Logo\.png$/);
  if (square || name === "StoreLogo.png") write(path.join(desktop, name), png(appIcon, square ? Number(square[1]) : 50));
}
const chunks = [["ic07",128],["ic08",256],["ic09",512],["ic10",1024]].map(([type,size]) => {
  const data = png(appIcon,size), header = Buffer.alloc(8);
  header.write(type);
  header.writeUInt32BE(data.length+8,4);
  return Buffer.concat([header,data]);
});
const icnsHeader = Buffer.alloc(8);
icnsHeader.write("icns");
icnsHeader.writeUInt32BE(8+chunks.reduce((sum,chunk)=>sum+chunk.length,0),4);
write(path.join(desktop,"icon.icns"),Buffer.concat([icnsHeader,...chunks]));
for (const size of [16,32,48,128]) write(path.join(root, `extensions/browser/icons/icon-${size}.png`), png(appIcon,size));
function bitmap(width, height) {
  const stride = (width * 3 + 3) & ~3;
  const pixels = Buffer.alloc(stride * height, 255);
  const markSize = Math.min(width - 32, height - 28, 72);
  const rendered = new Resvg(appIcon, { fitTo: { mode: "width", value: markSize }, font: { loadSystemFonts: false } }).render();
  const rgba = rendered.pixels;
  const left = 16, top = 14;
  for (let y = 0; y < markSize; y++) for (let x = 0; x < markSize; x++) {
    const src = (y * markSize + x) * 4;
    const dst = (height - top - y - 1) * stride + (left + x) * 3;
    const alpha = rgba[src + 3] / 255;
    for (let c = 0; c < 3; c++) pixels[dst + c] = Math.round(rgba[src + 2 - c] * alpha + 255 * (1 - alpha));
  }
  const header = Buffer.alloc(54);
  header.write("BM"); header.writeUInt32LE(54 + pixels.length, 2); header.writeUInt32LE(54, 10);
  header.writeUInt32LE(40, 14); header.writeInt32LE(width, 18); header.writeInt32LE(height, 22);
  header.writeUInt16LE(1, 26); header.writeUInt16LE(24, 28); header.writeUInt32LE(pixels.length, 34);
  return Buffer.concat([header, pixels]);
}
write(path.join(desktop, "header.bmp"), bitmap(150,57));
write(path.join(desktop, "sidebar.bmp"), bitmap(164,314));

// Keep the symbol inside the adaptive icon's central safe area.
const paths = [...dark.matchAll(/<path fill="([^"]+)" d="([^"]+)"\/>/g)];
if (paths.length !== 3) throw new Error("Unexpected Fetchlumo symbol paths");
const foreground = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108"><g transform="translate(21.12 31.92) scale(.48)">${paths.map(([,fill,d]) => `<path fill="${fill}" d="${d}"/>`).join("")}</g></svg>`;
const androidRes = path.join(root, "android/app/src/main/res");
const vector = mono => `<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp" android:height="108dp"
    android:viewportWidth="108" android:viewportHeight="108">
    <group android:translateX="21.12" android:translateY="31.92" android:scaleX="0.48" android:scaleY="0.48">
${paths.map(([,fill,d]) => `        <path android:fillColor="${mono ? "#000000" : fill}" android:pathData="${d}" />`).join("\n")}
    </group>
</vector>
`;
write(path.join(androidRes, "drawable/ic_launcher_foreground.xml"), vector(false));
write(path.join(androidRes, "drawable/ic_launcher_monochrome.xml"), vector(true));
for (const file of [path.join(androidRes,"values/colors.xml"), path.join(androidRes,"drawable/ic_launcher_background.xml"), path.join(desktop,"android/values/ic_launcher_background.xml")]) {
  const xml = fs.readFileSync(file, "utf8");
  write(file, xml.replace(/(name="ic_launcher_background">|android:fillColor=")#[0-9a-fA-F]{6}/, "$1#080B14"));
}
for (const [density, size] of Object.entries({ mdpi:48, hdpi:72, xhdpi:96, xxhdpi:144, xxxhdpi:192 })) {
  for (const base of [path.join(androidRes,`mipmap-${density}`), path.join(desktop,"android",`mipmap-${density}`)]) {
    if (!fs.existsSync(base)) continue;
    write(path.join(base,"ic_launcher.png"),png(appIcon,size));
    write(path.join(base,"ic_launcher_round.png"),png(appIcon,size));
    const fg = path.join(base,"ic_launcher_foreground.png");
    if (fs.existsSync(fg)) write(fg,png(foreground,size * 108 / 48));
  }
}
console.log("Generated Fetchlumo desktop, installer, tray, browser, website and Android icons from the supplied SVG kit.");
