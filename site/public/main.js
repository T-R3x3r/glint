const $ = (q, e = document) => e.querySelector(q), $$ = (q, e = document) => [...e.querySelectorAll(q)];
const root = document.documentElement, still = matchMedia("(prefers-reduced-motion: reduce)"), coarse = matchMedia("(pointer: coarse)");
const keep = (k, v) => { try { localStorage.setItem(k, v); } catch { /* The choice then lasts until the page closes. */ } };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const icon = (name) => `<svg aria-hidden="true"><use href="img/icons.svg#${name}"/></svg>`;
const make = (html) => { const t = document.createElement("template"); t.innerHTML = html; return t.content.firstElementChild; };

/* Theme and accent color */
$("#theme").onclick = () => { root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark"; keep("theme", root.dataset.theme); };

/* Moves the selection of a group with the arrow keys, as controls of Windows do. */
function arrows(items, pick) {
  items.forEach((b, i) => {
    b.addEventListener("click", () => pick(b));
    b.addEventListener("keydown", (e) => {
      const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
      if (!d) return;
      e.preventDefault();
      const n = items[(i + d + items.length) % items.length];
      n.focus(); pick(n);
    });
  });
}
const swatches = $$(".swatches button");
const accent = (b) => {
  root.dataset.accent = b.dataset.accent; keep("accent", b.dataset.accent);
  for (const s of swatches) { s.setAttribute("aria-checked", s === b); s.tabIndex = s === b ? 0 : -1; }
};
arrows(swatches, accent);
accent(swatches.find((s) => s.dataset.accent === root.dataset.accent) ?? swatches[0]);

/* The section in view gets the mark in the bar. */
const links = $$(".bar nav a");
new Map(links.map((a) => [$(a.hash), a])).forEach((a, section, all) => {
  new IntersectionObserver(([e]) => {
    if (e.isIntersecting) all.forEach((o) => o === a ? o.setAttribute("aria-current", "true") : o.removeAttribute("aria-current"));
    else a.removeAttribute("aria-current");
  }, { rootMargin: "-45% 0px -50% 0px" }).observe(section);
});

/* Capture modes */
const tabs = $$("[role=tab]");
arrows(tabs, (t) => {
  for (const o of tabs) {
    o.setAttribute("aria-selected", o === t); o.tabIndex = o === t ? 0 : -1;
    $("#" + o.getAttribute("aria-controls")).hidden = o !== t;
  }
});

/* The page of the scrolling capture */
const beans = [["Ethiopia Guji", "Peach, jasmine, black tea", 19.5, 22, 62], ["Colombia Huila", "Caramel, red apple", 17.2, 12, 48], ["House espresso", "Dark chocolate, hazelnut", 14.9, 18, 32], ["Kenya Nyeri", "Blackcurrant, grapefruit", 21, 338, 46],
  ["Filter blend", "Honey, orange, almond", 13.5, 36, 60], ["Decaf", "Cocoa, brown sugar", 15.8, 158, 38], ["Rwanda Gitesi", "Cherry, vanilla", 18.4, 352, 58], ["Peru Cajamarca", "Milk chocolate, plum", 16.3, 262, 48],
  ["Sumatra Kerinci", "Cedar, dark fruit", 17.9, 96, 34], ["Costa Rica Tarrazú", "Lime, cane sugar", 18.8, 74, 52], ["Burundi Kayanza", "Red berries, floral", 19.2, 318, 60], ["Brazil Cerrado", "Peanut, nougat", 12.9, 28, 42]];
for (const p of $$(".page")) {
  p.append(make("<b>Our coffees</b>"));
  for (const [name, taste, price, h, l] of beans) {
    const row = make(`<div><u></u><span><b>${name}</b><em>${taste}</em></span><s>€${price.toFixed(2)}</s></div>`);
    row.firstChild.style.setProperty("--h", h); row.firstChild.style.setProperty("--l", l + "%");
    p.append(row);
  }
}
{
  const pane = $("#p-scroll"), view = $(".view", pane), strip = $(".strip", pane);
  let start = 0, run = 0;
  const frame = (now) => {
    start ||= now;
    const t = still.matches ? 1 : clamp(((now - start) % 9000 - 700) / 6200, 0, 1), page = view.firstChild.offsetHeight;
    // The wheel moves the page in steps.
    const steps = 9, s = t * steps, at = Math.min(1, (Math.floor(s) + (1 - (1 - s % 1) ** 4)) / steps);
    view.scrollTop = at * (page - view.clientHeight);
    const whole = Math.min(strip.firstChild.offsetHeight, pane.clientHeight * .86), first = whole * view.clientHeight / page;
    strip.style.height = first + (whole - first) * at + "px";
    run = still.matches ? 0 : requestAnimationFrame(frame);
  };
  new IntersectionObserver(([e]) => { cancelAnimationFrame(run); run = start = 0; if (e.isIntersecting) run = requestAnimationFrame(frame); }).observe(pane);
}

/* Before and after */
const slider = $("#slider");
$("input", slider).addEventListener("input", (e) => slider.style.setProperty("--at", e.target.value + "%"));

/* Video: it plays only while it is on the screen. */
{
  const clip = $("#clip"), button = $("#play");
  let wanted = !still.matches, seen = false, ready = null;
  // Safari plays a video only from a server that can send parts of a file, or from memory.
  const load = () => ready ??= fetch(clip.src).then((r) => r.blob()).then((b) => { clip.src = URL.createObjectURL(b); }).catch(() => { /* The address in the page stays. */ });
  const play = () => load().then(() => wanted && seen && clip.play()).catch(label);
  const label = () => { button.innerHTML = icon(clip.paused ? "play" : "pause"); button.setAttribute("aria-label", clip.paused ? "Play the video" : "Pause the video"); };
  clip.onplay = clip.onpause = label;
  button.onclick = () => { wanted = clip.paused; clip.paused ? play() : clip.pause(); };
  new IntersectionObserver(([e]) => { seen = e.isIntersecting; if (!seen) clip.pause(); else if (wanted) play(); }, { threshold: .25 }).observe(clip);
  label();
}

/* The spreadsheet gets its text when it comes into view. */
{
  const sheet = $(".sheet");
  if (!still.matches) {
    sheet.classList.add("wait");
    new IntersectionObserver(([e], o) => { if (e.isIntersecting) { o.disconnect(); setTimeout(() => sheet.classList.remove("wait"), 450); } }, { threshold: .7 }).observe(sheet);
  }
}

/* Pictures */
const fileName = () => { const d = new Date(), p = (n) => String(n).padStart(2, "0"); return `Glint ${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} at ${p(d.getHours())}.${p(d.getMinutes())}.${p(d.getSeconds())}.png`; };
const png = (canvas) => new Promise((r) => canvas.toBlob(r, "image/png"));
function save(blob) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob); a.download = fileName(); a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
}
// The promise goes into the clipboard item, because Safari needs the call during the click.
const copy = (blob) => navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);

/* The desktop: a drag captures an area, a click captures a window. */
const stage = $("#stage"), screen = $(".screen"), desk = $("#desk"), sel = $(".sel"), lineX = $(".line.x"), lineY = $(".line.y"), ghost = $(".ghost"), toast = $(".toast");
const W = 2880, H = 1620;
const windows = [[1800, 390, 840, 990], [225, 135, 1695, 1200]];
let used = false, toastTimer = 0;

function say(text) {
  toast.hidden = true; toast.textContent = text; void toast.offsetWidth; toast.hidden = false;
  stage.classList.add("busy");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toast.hidden = true; stage.classList.remove("busy"); }, 3200);
}
const toDesk = (e) => { const r = screen.getBoundingClientRect(); return [clamp((e.clientX - r.left) / r.width, 0, 1) * W, clamp((e.clientY - r.top) / r.height, 0, 1) * H]; };
const under = ([x, y]) => windows.find(([l, t, w, h]) => x >= l && x < l + w && y >= t && y < t + h);
function place(el, [x, y, w, h]) {
  el.style.left = x / W * 100 + "%"; el.style.top = y / H * 100 + "%"; el.style.width = w / W * 100 + "%"; el.style.height = h / H * 100 + "%";
}
function mark(box, whole) {
  sel.hidden = !box; if (!box) return;
  place(sel, box);
  sel.classList.toggle("window", !!whole); sel.classList.toggle("up", box[1] + box[3] > H * .88);
  sel.firstChild.textContent = `${Math.round(box[2])} × ${Math.round(box[3])}`;
}
const cross = (p) => { lineX.hidden = lineY.hidden = !p; if (p) { lineX.style.top = p[1] / H * 100 + "%"; lineY.style.left = p[0] / W * 100 + "%"; } };
const span = (a, b) => [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1])];

function cut(box) {
  const [x, y, w, h] = box.map(Math.round), c = document.createElement("canvas");
  c.width = w; c.height = h;
  c.getContext("2d").drawImage(desk, x, y, w, h, 0, 0, w, h);
  return c;
}
async function capture(box) {
  await desk.decode();
  const canvas = cut(box), blob = await png(canvas), url = URL.createObjectURL(blob), ratio = canvas.width / canvas.height;
  const card = make(`<div class="card" role="group" aria-label="Capture, ${canvas.width} by ${canvas.height} pixels"><img alt="Your capture"><button class="main c1">Copy</button><button class="main c2">Save</button>
    <button class="tiny tl" aria-label="Close" title="Close">${icon("close")}</button><button class="tiny tr" aria-label="Pin above the windows" title="Pin above the windows">${icon("pin")}</button><button class="tiny bl" aria-label="Edit" title="Edit">${icon("edit")}</button></div>`);
  const img = $("img", card), [doCopy, doSave, close, pin, edit] = $$("button", card);
  img.src = url;
  card.classList.toggle("fill", ratio > .9 && ratio < 2.2);
  card.blob = blob;
  const leave = () => { card.classList.add("out"); setTimeout(() => card.remove(), still.matches ? 0 : 200); };
  doCopy.onclick = () => copy(blob).then(() => { say("Copied. Paste it into any app."); leave(); }, () => say("This browser keeps the clipboard closed. Save works."));
  doSave.onclick = () => { save(blob); leave(); };
  close.onclick = leave;
  pin.onclick = () => { stick(url, box); leave(); };
  edit.onclick = () => { openEditor(canvas); leave(); };
  // Chrome and Edge make a real file from this text when the card lands on the desktop or in a folder.
  img.addEventListener("dragstart", (e) => { e.dataTransfer.setData("DownloadURL", `image/png:${fileName()}:${url}`); e.dataTransfer.effectAllowed = "copy"; });
  card.addEventListener("click", (e) => { if (e.target === card || e.target === img) card.classList.toggle("on"); });
  const cards = $(".cards");
  cards.append(card);
  while (cards.children.length > 3) cards.firstChild.remove();
  return card;
}
function stick(url, box) {
  const pin = make(`<div class="pin"><img alt="Pinned capture"><button aria-label="Close the pinned capture">${icon("close")}</button></div>`);
  $("img", pin).src = url;
  const b = [...box]; b[0] = clamp(b[0] + 90, 0, W - b[2]); b[1] = clamp(b[1] - 90, 0, H - b[3]);
  place(pin, b);
  $("button", pin).onclick = () => pin.remove();
  pin.ondblclick = () => pin.remove();
  pin.classList.toggle("stay", coarse.matches);
  pin.addEventListener("pointerdown", (e) => {
    if (e.target.closest("button")) return;
    pin.setPointerCapture(e.pointerId); e.preventDefault();
    const from = toDesk(e), at = [b[0], b[1]];
    pin.onpointermove = (m) => { const p = toDesk(m); b[0] = at[0] + p[0] - from[0]; b[1] = at[1] + p[1] - from[1]; place(pin, b); };
    pin.onpointerup = pin.onpointercancel = () => { pin.onpointermove = null; };
  });
  $(".pins").append(pin);
  say("Pinned. Drag it around, double-click to close.");
}

let from = null;
const own = (e) => e.target === desk || e.target === screen;
screen.addEventListener("pointermove", (e) => {
  if (e.pointerType === "touch") return;
  stopGhost();
  const p = toDesk(e);
  if (from) {
    const box = span(from, p);
    cross(null);
    mark(box[2] > 12 || box[3] > 12 ? box : under(p), !(box[2] > 12 || box[3] > 12));
  } else if (own(e)) { cross(p); mark(under(p), true); } else { cross(null); mark(null); }
});
screen.addEventListener("pointerleave", () => { if (!from) { cross(null); mark(null); } });
screen.addEventListener("pointerdown", (e) => {
  if (e.button || !own(e) || e.pointerType === "touch") return;
  e.preventDefault();
  stopGhost(); used = true;
  from = toDesk(e); screen.setPointerCapture(e.pointerId); stage.classList.add("busy");
});
const end = async (e, cancel) => {
  if (!from) return;
  const a = from, p = toDesk(e), box = span(a, p), whole = under(p);
  from = null; mark(null); stage.classList.remove("busy");
  if (cancel) return;
  if (box[2] > 24 && box[3] > 24) await capture(box); else if (box[2] <= 12 && box[3] <= 12) await capture(whole ?? [0, 0, W, H]);
};
screen.addEventListener("pointerup", (e) => end(e));
screen.addEventListener("pointercancel", (e) => end(e, true));
addEventListener("keydown", (e) => { if (e.key === "Escape" && from) { from = null; mark(null); stage.classList.remove("busy"); } });

/* The pointer that shows the first capture */
let ghostRun = 0;
function stopGhost() { if (ghostRun) { ghostRun = 0; ghost.hidden = true; mark(null); stage.classList.remove("busy"); } }
async function demo() {
  const run = ghostRun = performance.now(), alive = () => ghostRun === run;
  const a = [560, 530], b = [1788, 890], begin = [1500, 1240];
  const show = (p) => { ghost.style.left = p[0] / W * 100 + "%"; ghost.style.top = p[1] / H * 100 + "%"; };
  const glide = (f, t, ms, each) => new Promise((done) => {
    const t0 = performance.now();
    const step = (now) => {
      if (!alive()) return done();
      const k = clamp((now - t0) / ms, 0, 1), s = k < .5 ? 4 * k ** 3 : 1 - (2 - 2 * k) ** 3 / 2, p = [f[0] + (t[0] - f[0]) * s, f[1] + (t[1] - f[1]) * s];
      show(p); each?.(p);
      k < 1 ? requestAnimationFrame(step) : done();
    };
    requestAnimationFrame(step);
  });
  stage.classList.add("busy");
  if (!still.matches) {
    show(begin); ghost.hidden = false;
    await glide(begin, a, 900); await wait(160);
    if (alive()) await glide(a, b, 1100, (p) => mark(span(a, p)));
    await wait(260);
    if (!alive()) return;
  }
  stopGhost();
  const card = await capture([...a, b[0] - a[0], b[1] - a[1]]);
  await wait(700);
  card.classList.add("on");
  if (!coarse.matches) setTimeout(() => card.classList.remove("on"), 2600);
}
$("#demo").onclick = () => { used = true; demo(); };
new IntersectionObserver(([e], o) => {
  if (!e.isIntersecting) return;
  o.disconnect();
  setTimeout(() => { if (!used && !from && !screen.matches(":hover")) demo(); }, 1400);
}, { threshold: .5 }).observe(stage);

/* Editor */
const editor = $("#editor"), sheet = $(".work canvas"), note = $(".work input"), pen = sheet.getContext("2d");
const RED = "#ff2d55";
const fills = [null, ["#8ff0c4", "#1fc0d6", "#1667d8", "#2b2aa8"], ["#ffc46b", "#ff5f8f", "#7a3bf0", "#3d2bd6"], ["#2456f0", "#5b8cff", "#9ae8ff"], ["#e9d5ff", "#c9c3ff", "#ffd9ec"], ["#1a1c2e", "#33205f", "#7a35d8"]];
let shot = null, items = [], fill = 1, tool = "arrow", draft = null;
const unit = () => clamp(Math.max(shot.width, shot.height) / 1200, .35, 2.2);
const pad = () => fill ? Math.round(Math.max(shot.width, shot.height) * .075) : 0;

function draw() {
  const p = pad(), w = shot.width, h = shot.height, u = unit();
  sheet.width = w + 2 * p; sheet.height = h + 2 * p;
  if (fill) {
    const g = pen.createLinearGradient(0, 0, sheet.width, sheet.height), c = fills[fill];
    c.forEach((x, i) => g.addColorStop(i / (c.length - 1), x));
    pen.fillStyle = g; pen.fillRect(0, 0, sheet.width, sheet.height);
    pen.save(); pen.shadowColor = "#00102a80"; pen.shadowBlur = p * .7; pen.shadowOffsetY = p * .22; pen.fillStyle = "#fff";
    pen.beginPath(); pen.roundRect(p, p, w, h, 14 * u); pen.fill(); pen.restore();
  }
  pen.save(); pen.translate(p, p);
  pen.beginPath(); fill ? pen.roundRect(0, 0, w, h, 14 * u) : pen.rect(0, 0, w, h); pen.clip();
  pen.drawImage(shot, 0, 0);
  // Hidden parts and highlights belong to the picture. The other objects are always above them.
  const all = draft ? [...items, draft] : items;
  for (const it of all) if (it.tool === "pixel" || it.tool === "mark") paint(it, u);
  for (const it of all) if (it.tool !== "pixel" && it.tool !== "mark") paint(it, u);
  pen.restore();
}
function paint({ tool: t, a, b, text, n }, u) {
  const [x, y, w, h] = span(a, b ?? a);
  pen.save(); pen.lineWidth = 6 * u; pen.lineJoin = pen.lineCap = "round"; pen.strokeStyle = pen.fillStyle = RED;
  if (t === "pixel" && w >= 2 && h >= 2) {
    const size = 11 * u, c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(w / size)); c.height = Math.max(1, Math.round(h / size));
    const s = c.getContext("2d"); s.imageSmoothingQuality = "high"; s.drawImage(shot, x, y, w, h, 0, 0, c.width, c.height);
    pen.imageSmoothingEnabled = false; pen.drawImage(c, x, y, w, h);
  } else if (t === "mark") { pen.globalCompositeOperation = "multiply"; pen.fillStyle = "#ffe14d"; pen.beginPath(); pen.roundRect(x, y, w, h, 3 * u); pen.fill(); }
  if (t === "pixel" || t === "mark") { pen.restore(); return; }
  pen.shadowColor = "#0000004d"; pen.shadowBlur = 5 * u; pen.shadowOffsetY = 1.5 * u;
  if (t === "box") { pen.beginPath(); pen.roundRect(x, y, w, h, 5 * u); pen.stroke(); }
  if (t === "arrow") {
    const d = Math.atan2(b[1] - a[1], b[0] - a[0]), l = Math.min(26 * u, Math.hypot(w, h) * .6);
    pen.beginPath(); pen.moveTo(...a); pen.lineTo(...b);
    for (const s of [-.62, .62]) { pen.moveTo(...b); pen.lineTo(b[0] - l * Math.cos(d + s), b[1] - l * Math.sin(d + s)); }
    pen.stroke();
  }
  if (t === "text") { pen.font = `700 ${32 * u}px "Segoe UI Variable Display", "Segoe UI", Selawik, sans-serif`; pen.textBaseline = "middle"; pen.fillText(text, ...a); }
  if (t === "count") {
    pen.beginPath(); pen.arc(...a, 19 * u, 0, 7); pen.fill();
    pen.shadowColor = "transparent"; pen.fillStyle = "#fff"; pen.font = `700 ${23 * u}px "Segoe UI", Selawik, sans-serif`; pen.textAlign = "center"; pen.textBaseline = "middle"; pen.fillText(n, a[0], a[1] + u);
  }
  pen.restore();
}
function setTool(t) { tool = t; for (const b of $$("[data-tool]", editor)) b.setAttribute("aria-pressed", b.dataset.tool === t); }
function setFill(i) { fill = i; $$(".fills button").forEach((b, k) => { b.setAttribute("aria-checked", k === i); b.tabIndex = k === i ? 0 : -1; }); if (shot) draw(); }
function openEditor(canvas) {
  shot = canvas; items = []; draft = null; note.hidden = true; used = true;
  setTool("arrow"); setFill(1); editor.showModal(); draw();
}
const undo = () => { items.pop(); draw(); };
{
  const names = ["No background", "Teal", "Sunset", "Blue", "Lilac", "Night"], group = $(".fills");
  fills.forEach((c, i) => {
    const b = make(`<button role="radio" title="${names[i]}" aria-label="${names[i]}"></button>`);
    b.style.setProperty("--f", c ? `linear-gradient(135deg, ${c.join(", ")})` : "linear-gradient(to top right, #fff 46%, #e5383b 46% 54%, #fff 54%)");
    group.append(b);
  });
  arrows([...group.children], (b) => setFill([...group.children].indexOf(b)));
}
for (const b of $$("[data-tool]", editor)) b.onclick = () => setTool(b.dataset.tool);
const toShot = (e) => { const r = sheet.getBoundingClientRect(), k = sheet.width / r.width; return [(e.clientX - r.left) * k - pad(), (e.clientY - r.top) * k - pad()]; };
function finishNote() {
  if (note.hidden) return;
  if (note.value.trim()) items.push({ tool: "text", a: note.at, text: note.value.trim() });
  note.hidden = true; draw();
}
sheet.addEventListener("pointerdown", (e) => {
  if (e.button) return;
  e.preventDefault();
  if (!note.hidden) { finishNote(); return; }
  const a = toShot(e);
  if (tool === "count") { items.push({ tool, a, n: items.filter((i) => i.tool === "count").length + 1 }); draw(); return; }
  if (tool === "text") {
    const r = sheet.getBoundingClientRect(), w = $(".work").getBoundingClientRect(), size = 32 * unit() * r.width / sheet.width;
    note.at = a; note.value = ""; note.hidden = false;
    note.style.fontSize = Math.max(12, size) + "px"; note.style.left = clamp(e.clientX - w.left - 5, 4, w.width - 264) + "px"; note.style.top = e.clientY - w.top - Math.max(12, size) * .72 + "px";
    note.focus(); return;
  }
  sheet.setPointerCapture(e.pointerId);
  draft = { tool, a, b: a };
});
sheet.addEventListener("pointermove", (e) => { if (draft) { draft.b = toShot(e); draw(); } });
sheet.addEventListener("pointerup", () => { if (!draft) return; const s = span(draft.a, draft.b); if (Math.hypot(s[2], s[3]) > 8 * unit()) items.push(draft); draft = null; draw(); });
sheet.addEventListener("pointercancel", () => { draft = null; draw(); });
note.addEventListener("keydown", (e) => { e.stopPropagation(); if (e.key === "Enter") finishNote(); if (e.key === "Escape") { e.preventDefault(); note.hidden = true; } });
note.addEventListener("blur", finishNote);
// The keys must also work when no control has the focus, for example after a note.
addEventListener("keydown", (e) => {
  if (!editor.open || !note.hidden) return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") { e.preventDefault(); undo(); return; }
  const t = { a: "arrow", r: "box", t: "text", x: "pixel", n: "count", h: "mark" }[e.key.toLowerCase()];
  if (t && !e.ctrlKey && !e.metaKey && !e.altKey) setTool(t);
});
$("#e-undo").onclick = undo;
$("#e-close").onclick = () => editor.close();
$("#e-save").onclick = async () => { finishNote(); save(await png(sheet)); };
$("#e-copy").onclick = (e) => {
  finishNote();
  const b = e.target, tell = (t) => { b.textContent = t; setTimeout(() => { b.textContent = "Copy"; }, 1800); };
  copy(png(sheet)).then(() => tell("Copied"), () => tell("Not allowed here"));
};
$("#try").onclick = async () => {
  await desk.decode();
  const canvas = cut([526, 196, 1264, 960]);
  openEditor(canvas);
  items.push({ tool: "arrow", a: [896, 592], b: [784, 466] }, { tool: "text", a: [910, 606], text: "Friday peak" });
  draw();
};
