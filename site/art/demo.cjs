// Makes a Studio recording of demo.html: node demo.cjs <playwright folder> <recording folder>
// The folder gets screen.mp4 and events.json in the format of the app.
const { spawn } = require("child_process"), fs = require("fs"), path = require("path");
const { chromium } = require(process.argv[2]);
const out = process.argv[3], FPS = 60, SECS = 10.8, K = 1.5;
// The way of the pointer in CSS pixels: [start time, end time, x, y].
const way = [[0, 0, 690, 520], [.45, 1.4, 462, 141], [2.6, 3.4, 640, 330], [5.0, 5.9, 520, 240], [6.9, 7.95, 1086, 492], [8.9, 10.2, 940, 400]];
const clicks = [[1.6, 462, 141], [6.1, 520, 240], [8.2, 1086, 492]];
const smooth = (x) => x * x * x * (x * (x * 6 - 15) + 10);
function pointer(t) {
  let [, , x, y] = way[0];
  for (const [a, b, u, v] of way.slice(1)) {
    if (t < a) break;
    const p = smooth(Math.min(1, (t - a) / (b - a))), bend = Math.sin(p * Math.PI) * 18;
    [x, y] = [x + (u - x) * p + bend, y + (v - y) * p + bend * .6];
  }
  return [x, y];
}
(async () => {
  const b = await chromium.launch(), p = await b.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: K });
  await p.goto("file:///" + path.resolve(__dirname, "demo.html").replaceAll("\\", "/"));
  await p.evaluate(() => document.fonts.ready);
  const ff = spawn("ffmpeg", ["-y", "-v", "error", "-f", "image2pipe", "-c:v", "png", "-r", FPS, "-i", "-", "-c:v", "libx264", "-crf", "10", "-preset", "medium", "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-vf", "scale=out_color_matrix=bt709:out_range=tv", "-g", "30", path.join(out, "screen.mp4")], { stdio: ["pipe", "inherit", "inherit"] });
  for (let i = 0; i < SECS * FPS; i++) {
    await p.evaluate((t) => show(t), i / FPS);
    if (!ff.stdin.write(await p.screenshot())) await new Promise((r) => ff.stdin.once("drain", r));
  }
  ff.stdin.end(); await new Promise((r) => ff.on("close", r)); await b.close();
  const px = (v) => Math.round(v * K * 10) / 10;
  const steps = [...Array(Math.floor(SECS * 60)).keys()].map((i) => i / 60).map((t) => [t, ...pointer(t).map(px), 0]);
  fs.writeFileSync(path.join(out, "events.json"), JSON.stringify({
    w: 1920, h: 1200, scale: K, shapes: [{ file: "cursor0.png", kind: "arrow", hot: [0, 0], size: [48, 48] }],
    path: steps.filter((s, i) => !i || s[1] !== steps[i - 1][1] || s[2] !== steps[i - 1][2]),
    clicks: clicks.map(([t, x, y]) => ({ t, up: t + .11, x: px(x), y: px(y), button: 0 })),
    keys: [{ t: 3.3, keys: ["Ctrl", "F"], shortcut: true, mods: false, end: 3.75 }], cam_full: [], computer_off: false, keys_off: false,
  }));
})();
