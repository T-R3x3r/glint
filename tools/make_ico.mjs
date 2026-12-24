// Renders the SVG icons to .ico files.
// Usage: node tools/make_ico.mjs <folder that contains node_modules/@resvg/resvg-js>
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
const require = createRequire(path.resolve(process.argv[2], "x.js"));
const { Resvg } = require("@resvg/resvg-js");
const render = (svg, w) => new Resvg(svg, { fitTo: { mode: "width", value: w } }).render().asPng();
// `small` is the picture for widths up to 32 pixels.
function ico(src, out, sizes, small = src) {
  const [large, low] = [src, small].map((f) => fs.readFileSync(f, "utf8"));
  const pngs = sizes.map((s) => render(s > 32 ? large : low, s));
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(sizes.length, 4);
  let at = head.length;
  sizes.forEach((s, i) => {
    const o = 6 + 16 * i;
    head[o] = s & 255;
    head[o + 1] = s & 255;
    head.writeUInt16LE(1, o + 4);
    head.writeUInt16LE(32, o + 6);
    head.writeUInt32LE(pngs[i].length, o + 8);
    head.writeUInt32LE(at, o + 12);
    at += pngs[i].length;
  });
  fs.writeFileSync(out, Buffer.concat([head, ...pngs]));
}
ico("assets/icon/app.svg", "assets/glint.ico", [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 128, 256], "assets/icon/app-small.svg");
for (const n of ["light", "dark", "rec"]) ico(`assets/icon/tray-${n}.svg`, `assets/tray-${n}.ico`, [16, 20, 24, 28, 32, 40, 48]);
fs.writeFileSync("assets/icon/app.png", render(fs.readFileSync("assets/icon/app.svg", "utf8"), 256));
