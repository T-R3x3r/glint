// Makes the icon file of the page from the package @fluentui/svg-icons (MIT, Microsoft):
// node icons.mjs <folder with the SVG files> <output file>
import { readFileSync, writeFileSync } from "node:fs";

const [, , from, to] = process.argv;
const icons = {
  download: "arrow_download_20", area: "screenshot_20", window: "window_20", scroll: "arrow_autofit_height_20",
  text: "scan_text_20", record: "record_20", edit: "edit_20", pin: "pin_20", copy: "copy_20", save: "save_20",
  close: "dismiss_20", share: "share_20", down: "chevron_down_20", check: "checkmark_20", minus: "subtract_20",
  open: "open_20", undo: "arrow_undo_20", arrow: "arrow_up_right_20", box: "square_20", highlight: "highlight_20",
  counter: "number_circle_1_20", pixel: "grid_dots_20", background: "image_multiple_20", sun: "weather_sunny_20",
  moon: "weather_moon_20", letter: "text_t_20", code: "code_20", pause: "pause_20", play: "play_20",
  history: "history_20", drag: "drag_20", cloud: "cloud_arrow_up_20", click: "cursor_click_20", cursor: "cursor_20",
  layers: "window_multiple_20", shield: "shield_checkmark_20", clicks: "zoom_in_20",
};
const symbols = Object.entries(icons).map(([id, name]) => {
  const svg = readFileSync(`${from}/${name}_regular.svg`, "utf8");
  return `<symbol id="${id}" viewBox="${svg.match(/viewBox="([^"]+)"/)[1]}">${svg.replace(/^<svg[^>]*>|<\/svg>\s*$/g, "")}</symbol>`;
});
writeFileSync(to, `<svg xmlns="http://www.w3.org/2000/svg">\n${symbols.join("\n")}\n</svg>\n`);
