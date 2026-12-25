// Makes the icon file of the page from the package @fluentui/svg-icons (MIT, Microsoft), and adds
// the mark of GitHub from Octicons for the links to the repository:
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
  search: "search_20", keyboard: "keyboard_20", film: "video_clip_20", desktop: "desktop_20",
};
const symbols = Object.entries(icons).map(([id, name]) => {
  const svg = readFileSync(`${from}/${name}_regular.svg`, "utf8");
  return `<symbol id="${id}" viewBox="${svg.match(/viewBox="([^"]+)"/)[1]}">${svg.replace(/^<svg[^>]*>|<\/svg>\s*$/g, "")}</symbol>`;
});
const github = "M10.226 17.284c-2.965-.36-5.054-2.493-5.054-5.256 0-1.123.404-2.336 1.078-3.144-.292-.741-.247-2.314.09-2.965.898-.112 2.111.36 2.83 1.01.853-.269 1.752-.404 2.853-.404 1.1 0 1.999.135 2.807.382.696-.629 1.932-1.1 2.83-.988.315.606.36 2.179.067 2.942.72.854 1.101 2 1.101 3.167 0 2.763-2.089 4.852-5.098 5.234.763.494 1.28 1.572 1.28 2.807v2.336c0 .674.561 1.056 1.235.786 4.066-1.55 7.255-5.615 7.255-10.646C23.5 6.188 18.334 1 11.978 1 5.62 1 .5 6.188.5 12.545c0 4.986 3.167 9.12 7.435 10.669.606.225 1.19-.18 1.19-.786V20.63a2.9 2.9 0 0 1-1.078.224c-1.483 0-2.359-.808-2.987-2.313-.247-.607-.517-.966-1.034-1.033-.27-.023-.359-.135-.359-.27 0-.27.45-.471.898-.471.652 0 1.213.404 1.797 1.235.45.651.921.943 1.483.943.561 0 .92-.202 1.437-.719.382-.381.674-.718.944-.943";
symbols.push(`<symbol id="github" viewBox="0 0 24 24"><path d="${github}"/></symbol>`);
writeFileSync(to, `<svg xmlns="http://www.w3.org/2000/svg">\n${symbols.join("\n")}\n</svg>\n`);
