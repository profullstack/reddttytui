"use strict";
// Renders the app icons from src/server/assets/icon.svg into desktop/icons/:
//   icon.png (1024), <size>x<size>.png (Linux), icon.ico (Windows),
//   icon.icns (macOS), tray.png, trayTemplate.png (+@2x).
// Only dependency: @resvg/resvg-js (prebuilt, no system libraries).

const fs = require("node:fs");
const path = require("node:path");
const { Resvg } = require("@resvg/resvg-js");

const root = path.join(__dirname, "..");
const out = path.join(root, "icons");
const svgPath = path.join(root, "..", "src", "server", "assets", "icon.svg");
const svg = fs.readFileSync(svgPath, "utf8");

// Monochrome silhouette for the macOS menu bar (template image: black + alpha).
const traySvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="96 110 320 320">
  <defs><mask id="m"><rect x="0" y="0" width="512" height="512" fill="#fff"/>
    <path d="M164 189l56 51-56 51" fill="none" stroke="#000" stroke-width="28" stroke-linecap="round" stroke-linejoin="round"/>
    <path d="M256 292h82" stroke="#000" stroke-width="28" stroke-linecap="round"/></mask></defs>
  <path mask="url(#m)" d="M148 123h216a46 46 0 0 1 46 46v143a46 46 0 0 1-46 46H210l-56 52v-52h-6a46 46 0 0 1-46-46V169a46 46 0 0 1 46-46z" fill="#000"/>
</svg>`;

function render(source, size) {
  return new Resvg(source, { fitTo: { mode: "width", value: size } }).render().asPng();
}

function ico(pngs) {
  // ICO with embedded PNG images (Vista+).
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(pngs.length, 4);
  const dir = Buffer.alloc(16 * pngs.length);
  let offset = 6 + dir.length;
  pngs.forEach(({ size, data }, i) => {
    const o = i * 16;
    dir.writeUInt8(size >= 256 ? 0 : size, o);
    dir.writeUInt8(size >= 256 ? 0 : size, o + 1);
    dir.writeUInt8(0, o + 2);
    dir.writeUInt8(0, o + 3);
    dir.writeUInt16LE(1, o + 4);
    dir.writeUInt16LE(32, o + 6);
    dir.writeUInt32LE(data.length, o + 8);
    dir.writeUInt32LE(offset, o + 12);
    offset += data.length;
  });
  return Buffer.concat([header, dir, ...pngs.map((p) => p.data)]);
}

function icns(entries) {
  // ICNS with PNG payloads: [type(4) len(4) png]...
  const chunks = entries.map(({ type, data }) => {
    const h = Buffer.alloc(8);
    h.write(type, 0, "ascii");
    h.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([h, data]);
  });
  const body = Buffer.concat(chunks);
  const h = Buffer.alloc(8);
  h.write("icns", 0, "ascii");
  h.writeUInt32BE(body.length + 8, 4);
  return Buffer.concat([h, body]);
}

fs.mkdirSync(out, { recursive: true });
const sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
const png = Object.fromEntries(sizes.map((s) => [s, render(svg, s)]));

for (const s of sizes) fs.writeFileSync(path.join(out, `${s}x${s}.png`), png[s]);
fs.writeFileSync(path.join(out, "icon.png"), png[1024]);
fs.writeFileSync(
  path.join(out, "icon.ico"),
  ico([16, 24, 32, 48, 64, 128, 256].map((size) => ({ size, data: png[size] }))),
);
fs.writeFileSync(
  path.join(out, "icon.icns"),
  icns([
    { type: "icp4", data: png[16] },
    { type: "icp5", data: png[32] },
    { type: "icp6", data: png[64] },
    { type: "ic07", data: png[128] },
    { type: "ic08", data: png[256] },
    { type: "ic09", data: png[512] },
    { type: "ic10", data: png[1024] },
    { type: "ic11", data: png[32] },
    { type: "ic12", data: png[64] },
    { type: "ic13", data: png[256] },
    { type: "ic14", data: png[512] },
  ]),
);
fs.writeFileSync(path.join(out, "tray.png"), png[32]);
fs.writeFileSync(path.join(out, "trayTemplate.png"), render(traySvg, 16));
fs.writeFileSync(path.join(out, "trayTemplate@2x.png"), render(traySvg, 32));

// Linux icon set for electron-builder (it wants a directory of NxN.png).
const linux = path.join(out, "linux");
fs.mkdirSync(linux, { recursive: true });
for (const s of [16, 32, 48, 64, 128, 256, 512]) fs.writeFileSync(path.join(linux, `${s}x${s}.png`), png[s]);

console.log(`icons written to ${path.relative(process.cwd(), out) || out}`);
