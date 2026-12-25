// Renders the signs of the clouds from the logos of Wikimedia Commons, see tools/licenses/logos.txt.
// Usage: node tools/make_logos.mjs <folder that contains node_modules/@resvg/resvg-js>
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
const { Resvg } = createRequire(path.resolve(process.argv[2], "x.js"))("@resvg/resvg-js");
// Three times the size in the settings, for screens with a high resolution.
const SIZE = 108;
// The part of the logo that has the sign without the name: x, y, width, height.
const signs = {
  onedrive: [35.98, 139.2, 648.03, 430.85],
  dropbox: [0, 0, 231.7, 196.9],
  google: [0, 0, 800, 741.37],
  mega: [0, 0, 361.4, 361.4],
  nextcloud: [9.4, 9.375, 113.9, 52],
};
// The letter of the sign is a hole. It is white on each background.
const below = { mega: '<circle cx="180.7" cy="180.7" r="170" fill="#fff"/>' };
for (const [name, [x, y, w, h]] of Object.entries(signs)) {
  const svg = fs.readFileSync(`assets/cloud/${name}.svg`, "utf8").replace(/<\?xml[^>]*\?>|<!--[\s\S]*?-->/g, "");
  const head = svg.match(/<svg[^>]*>/)[0];
  const side = Math.max(w, h);
  const box = `${x - (side - w) / 2} ${y - (side - h) / 2} ${side} ${side}`;
  const square = head.replace(/\s(width|height|viewBox|x|y)="[^"]*"/g, "").replace("<svg", `<svg width="${SIZE}" height="${SIZE}" viewBox="${box}"`);
  // Parts of the name can be in the square around the sign.
  const id = "part-of-the-sign";
  const inner = svg.slice(svg.indexOf(head) + head.length, svg.lastIndexOf("</svg>"));
  const clip = `<clipPath id="${id}"><rect x="${x}" y="${y}" width="${w}" height="${h}"/></clipPath>`;
  const all = `${square}${clip}<g clip-path="url(#${id})">${below[name] ?? ""}${inner}</g></svg>`;
  fs.writeFileSync(`assets/cloud/${name}.png`, new Resvg(all).render().asPng());
}
