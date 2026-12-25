"""Tests the release build with the real mouse, keyboard, clipboard and sound device. The hidden tests of
`tests/ui/glint.sh` cannot see faults there, for example a shortcut that Windows does not deliver.

    python tests/ui/real/real.py                 # all steps, about 5 minutes
    python tests/ui/real/real.py area editor     # only these steps
    python tests/ui/real/real.py -tray           # without this step

Do not use the computer during the test. A movement of the mouse stops it. A test page covers up to two screens,
an installed Glint stops for this time, and the clipboard gets its old content at the end. The step `microphone`
runs only with its name. The main screen must have at least 2400 x 1400 units. The test needs Python with numpy,
pillow and pywin32, and also ffmpeg and Edge."""
import io, traceback
from kit import *
import kit
sys.stdout.reconfigure(encoding="utf-8")
ONLY = [a for a in sys.argv[1:] if a[0] != "-"]; NOT = [a[1:] for a in sys.argv[1:] if a[0] == "-"]
# A browser that is muted in the volume mixer of Windows cannot be used for the sound test.
BROWSER = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"
MINE = os.path.expandvars(r"%LOCALAPPDATA%\Programs\Glint\glint.exe")
QA, SEL, REC = "Glint Quick Access", "Glint Selection", "Glint Recording"
P, CH, PROCS, EX, STEPS, PAINT = {}, {}, [], [], [], []


def place(n="1"):
    """Reads the places of the page elements and converts them to screen pixels."""
    i = len(EVENTS); page("rects", n)
    e = since(i, "rects", 6, lambda e: e["n"] == n)
    if not e: raise RuntimeError(f"page {n} does not answer")
    c = win32gui.ClientToScreen(CH[n], (0, 0)); k = e["dpr"]
    P[n] = {a: (round(c[0] + r[0] * k), round(c[1] + r[1] * k), round(r[2] * k), round(r[3] * k)) for a, r in e["r"].items()}


def stage(port):
    for n, (x, y, r, b) in zip("12", SCREENS):
        area = (r - x) * (b - y)
        old = visible_windows("Chrome_WidgetWin_1")
        PROCS.append(subprocess.Popen([BROWSER, f"--app=http://127.0.0.1:{port}/?n={n}", f"--user-data-dir={OUT}/chrome{n}", "--no-first-run",
            "--no-default-browser-check", "--disable-sync", "--autoplay-policy=no-user-gesture-required", f"--window-position={x + 60},{y + 60}",
            "--window-size=1200,900", "--start-fullscreen", "--disable-features=Translate,ChromeWhatsNewUI"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        if not since(0, "ready", 40, lambda e: e["n"] == n): raise RuntimeError("the browser did not start")
        # The browser also has small windows, for example the text about the F11 key. The page is the largest one.
        def size(h): r = win32gui.GetWindowRect(h); return (r[2] - r[0]) * (r[3] - r[1])
        t = time.time(); full = 0
        while time.time() - t < 25 and full < 8:
            v = sorted((h for h in visible_windows("Chrome_WidgetWin_1") if h not in old), key=size); full = full + 1 if v and size(v[-1]) >= area * .97 else 0; time.sleep(.2)
        CH[n] = PAGES[n] = v[-1]; print("page", n, win32gui.GetWindowRect(CH[n]))
        if full < 8: raise RuntimeError("the page does not cover the screen")
        place(n)
    time.sleep(5)   # The text about the F11 key goes away.


def run(*a): return subprocess.run(a, capture_output=True).stdout
def center(b): return b[0] + b[2] / 2, b[1] + b[3] / 2
def inner(b, x=.5, y=.5): return b[0] + b[2] * x, b[1] + b[3] * y
def focus_page(id="paste", n="1"): click(*inner(P[n][id], .5, .75)); time.sleep(.15)


def card(name=None):
    """Moves the pointer to the newest card. Returns its window, or the place of a button."""
    if not win(QA, 6): raise LookupError("no card")
    w = max(wins(QA), key=lambda w: w["y"])
    move(w["x"] + w["w"] * .5, w["y"] + w["h"] * .5); time.sleep(.35)
    return spot(w, name) if name else w


def clean():
    g("overlays-close"); g("pins-close")
    if wins(SEL): key(0x1B, True); key(0x1B, False)
    gone(QA, 2)


def shoot(box, n="1", keys="ctrl+shift+4"):
    """Captures a rectangle with the shortcut and the mouse. Returns the file and the screen before."""
    x, y, w, h = box; move(x + 5, y + 5, .1); time.sleep(.05); a = grab(box)
    k = len(files("png")); s = seq(); t = time.time(); press(keys, 0); o = win(SEL); ms = (time.time() - t) * 1000
    if not o: raise LookupError("the selection did not open")
    time.sleep(.25); drag(x, y, x + w, y + h); f = fresh_file("png", k)
    if not f: raise LookupError("no picture")
    changed(s); return f, a, ms


def same_colors(d, img):
    h, w = img.shape[:2]; at = [img[int(h * v), int(w * q)] for q, v in ((.2, .2), (.5, .5), (.8, .3), (.3, .8), (.9, .9))]
    return d.get("w") == w and d.get("h") == h and all(abs(int(a) - int(b)) <= 3 for p, q in zip(at, d["px"]) for a, b in zip(p, q))


def step(f): STEPS.append(f); return f


@step
def focus():
    """Many quick uses of the shortcuts. The overlay must get the keyboard each time, and the page must get it back."""
    title = lambda: win32gui.GetWindowText(win32gui.GetForegroundWindow())
    for combo in ("ctrl+shift+4", "print"):
        took, back, shut, focus_page_first = [], [], [], focus_page()
        for i in range(12):
            t = time.time(); press(combo, 0)
            while time.time() - t < 2.5 and title() != SEL: time.sleep(.004)
            took.append((time.time() - t) * 1000 if title() == SEL else None); time.sleep(.08); press("esc", 0); t = time.time()
            while time.time() - t < 2 and win32gui.GetForegroundWindow() != CH["1"]: time.sleep(.004)
            back.append((time.time() - t) * 1000 if win32gui.GetForegroundWindow() == CH["1"] else None); time.sleep(.25)
            if wins(SEL): shut.append(i); press("esc"); click(*inner(P["1"]["pat"])); press("esc"); time.sleep(.3)
        show = lambda v: " ".join("none" if x is None else f"{x:.0f}" for x in v)
        ok(f"{combo}: the selection gets the keyboard", None not in took, f"ms: {show(took)}"); ok(f"  Esc closes it and the page gets the keyboard back", None not in back and not shut, f"ms: {show(back)}, open after Esc: {shut}")


@step
def keys():
    for combo in ("print", "ctrl+shift+4", "ctrl+shift+2", "ctrl+shift+5"):
        focus_page(); i = len(EVENTS); t = time.time(); press(combo, 0); w = win(SEL); ms = (time.time() - t) * 1000
        time.sleep(.3); front = fore(); press("esc"); shut = gone(SEL); time.sleep(.25)
        ok(f"shortcut {combo}", w and shut, f"window after about {ms:.0f} ms, Esc closes it: {shut}")
        ok(f"  the page gets the keyboard back after {combo}", win32gui.GetForegroundWindow() == CH["1"], f"in front before: {front!r}, now: {fore()!r}")
        got = [e["key"] for e in EVENTS[i:] if e["kind"] == "key"]
        ok(f"  the page does not get the keys of {combo}", not [k for k in got if k not in ("Control", "Shift")], got)


@step
def area():
    for n in P:
        focus_page("paste", n); b = P[n]["pat"]; f, a, ms = shoot((b[0] + 33, b[1] + 21, 801, 603), n); img = load(f)
        ok(f"screenshot with the mouse on screen {n}", equal(img, a) > .995, f"{img.shape[1]}x{img.shape[0]}, equal {equal(img, a):.2%}")
        fm = formats(); ok("  clipboard formats", all(x in fm for x in ("PNG", "DIB", "HDROP")), fm)
        d = clip(cb.CF_DIB); ok("  the bitmap on the clipboard is equal", d and equal(dib_image(d), img) == 1)
        h = clip(cb.CF_HDROP); ok("  the file on the clipboard exists", h and os.path.isfile(h[0]) and os.path.getsize(h[0]) == os.path.getsize(f), h and os.path.basename(h[0]))
        i = len(EVENTS); press("ctrl+v"); e = since(i, "paste", 5, lambda e: e["n"] == n); q = [x for x in (e or {}).get("files", []) if x["type"].startswith("image")]
        ok("  Ctrl+V directly after the capture puts the picture into a web page", q and same_colors(q[0], img), q and {k: q[0].get(k) for k in ("name", "type", "w", "h")} or e)
        clean()


@step
def fullscreen():
    for n in P:
        move(*center(P[n]["pat"])); k = len(files("png")); press("ctrl+shift+3"); f = fresh_file("png", k); size = Image.open(f).size if f else None
        ok(f"full screen on screen {n}", size == (lambda r: (r[2] - r[0], r[3] - r[1]))(SCREENS[int(n) - 1]), size); clean()


@step
def cards():
    pat = P["1"]["pat"]; focus_page("text"); f, a, _ = shoot(pat); card(); time.sleep(.2)
    s = seq(); i = len(EVENTS); press("ctrl+c")
    ok("Ctrl+C with the pointer on the card copies", changed(s) and not [e for e in EVENTS[i:] if e["kind"] == "key" and e["key"] == "c"], formats())
    time.sleep(.8)
    if not wins(QA): print("      the card closes after Ctrl+C"); shoot(pat)
    p = card("Copy"); s = seq(); click(*p); ok("the Copy button copies", changed(s)); time.sleep(.8)
    if not wins(QA): print("      the card closes after Copy"); shoot(pat)
    card(); press("space"); v = win("Glint Preview", 3); ok("Space shows the large preview", v)
    if v: press("space"); time.sleep(.4)
    if wins("Glint Preview"): press("esc")
    ok("  the preview closes", gone("Glint Preview", 2))
    saved = lambda: set(glob.glob(OUT + "/export/**/*.*", recursive=True))
    old = saved(); card(); press("ctrl+s"); time.sleep(1.5); new = saved() - old
    ok("Ctrl+S with the pointer on the card saves the file", len(new) == 1, [os.path.basename(x) for x in new]); clean()
    shoot(pat); card(); press("ctrl+w"); ok("Ctrl+W closes the card", gone(QA, 2)); clean()
    focus_page("text"); i = len(EVENTS); press("ctrl+c"); ok("without a card Ctrl+C goes to the page again", since(i, "key", 2, lambda e: e["key"] == "c"))


def folder():
    """Opens the test folder in the file manager, below the scrolling field of the page."""
    if EX and win32gui.IsWindow(EX[0]): return EX[0]
    old = visible_windows("CabinetWClass"); subprocess.Popen(["explorer.exe", DROP.replace("/", "\\")]); h = await_window("CabinetWClass", old, 20)
    if not h: raise LookupError("no folder window")
    time.sleep(1); b = P["1"]["scroll"]; top = b[1] + b[3] + 30
    # The taskbar covers a window below this line, also when the page hides it.
    end = win32api.GetMonitorInfo(win32api.MonitorFromPoint((0, 0)))["Work"][3] - 8
    win32gui.MoveWindow(h, b[0], top, b[2], end - top, True); EX[:] = [h]; MORE[:] = [h]; time.sleep(.6); return h
def in_folder(x=.8, y=.85):
    for z in (-1, -2): win32gui.SetWindowPos(folder(), z, 0, 0, 0, 0, 0x13)   # In front of the page.
    r = win32gui.GetWindowRect(folder()); return r[0] + (r[2] - r[0]) * x, r[1] + (r[3] - r[1]) * y


@step
def dragging():
    pat = P["1"]["pat"]; f, a, _ = shoot(pat); img = load(f); w = card(); i = len(EVENTS)
    drag(w["x"] + w["w"] * .5, w["y"] + w["h"] * .2, *center(P["1"]["drop"]), secs=.8, hold=.15); e = since(i, "drop", 5); q = (e or {}).get("files", [])
    ok("the card can be dragged into a web page", q and same_colors(q[0], img), q and {k: q[0].get(k) for k in ("name", "type", "w", "h")} or e)
    ok("  the card closes after the drag", gone(QA, 3)); clean()
    folder(); click(*in_folder()); f, a, _ = shoot(pat); w = card(); old = set(os.listdir(DROP))
    drag(w["x"] + w["w"] * .5, w["y"] + w["h"] * .2, *in_folder(.75, .8), secs=.9, hold=.15); time.sleep(1.5); new = set(os.listdir(DROP)) - old
    ok("the card can be dragged into a folder", len(new) == 1 and os.path.getsize(DROP + "/" + list(new)[0]) == os.path.getsize(f), new); clean()


def dib_any(d):
    head = int.from_bytes(d[:4], "little"); start = 14 + head + (12 if int.from_bytes(d[16:20], "little") == 3 and head == 40 else 0)
    return Image.open(io.BytesIO(b"BM" + (14 + len(d)).to_bytes(4, "little") + bytes(4) + start.to_bytes(4, "little") + d)).convert("RGB")


@step
def paste():
    folder(); f, a, _ = shoot(P["1"]["pat"]); img = load(f); clean(); old = set(os.listdir(DROP))
    click(*in_folder()); time.sleep(.3); press("ctrl+v"); time.sleep(1.5); new = set(os.listdir(DROP)) - old
    ok("Ctrl+V in a folder window makes the file", len(new) == 1, new)
    # The end of this step stops Paint. An open Paint of the user must not lose its picture.
    if b"mspaint.exe" in run("tasklist", "/FI", "IMAGENAME eq mspaint.exe"): return print("      Paint is open already, so this part does not run")
    old = visible_windows(); subprocess.Popen(["cmd", "/c", "start", "", "mspaint.exe"]); t = time.time(); p = None
    while time.time() - t < 25 and not p:
        p = next((x for x in visible_windows() if x not in old and "Paint" in win32gui.GetWindowText(x)), None); time.sleep(.2)
    if not p: return ok("Paint starts", False)
    PAINT[:] = [win32process.GetWindowThreadProcessId(p)[1]]
    MORE.append(p); time.sleep(3); win32gui.MoveWindow(p, 300, 200, 1900, 1300, True); time.sleep(.8); r = win32gui.GetWindowRect(p); click(r[0] + 900, r[1] + 26); time.sleep(.3)
    press("ctrl+v"); time.sleep(2); s = seq(); press("ctrl+c"); c = changed(s, 5); d = clip(cb.CF_DIB) if c else None; got = None
    if d:
        try: got = dib_any(d)
        except Exception as e: got = str(e)
    ok("Ctrl+V in Paint puts the picture in", hasattr(got, "size") and equal(np.asarray(got).astype(np.int16), img) > .99, getattr(got, "size", got))
    run("taskkill", "/F", "/PID", str(PAINT[0])); PAINT.clear(); MORE.remove(p); time.sleep(.6)


@step
def text():
    focus_page("text"); page("clear"); s = seq(); b = P["1"]["words"]; press("ctrl+shift+2"); win(SEL); time.sleep(.25)
    drag(b[0] + 5, b[1] + 5, b[0] + b[2] - 5, b[1] + b[3] - 5); v = clip(cb.CF_UNICODETEXT) if changed(s, 10) else None
    ok("text recognition with the shortcut", v and "Glint reads this line of text." in v and "Order 4821 costs 19.50 in total." in v, repr(v))
    time.sleep(.4); press("ctrl+v"); time.sleep(.3); i = len(EVENTS); page("value"); e = since(i, "value")
    ok("  Ctrl+V directly after it puts the text into the page", e and "Order 4821 costs 19.50" in e["text"], e and repr(e["text"])); clean()


@step
def window():
    h = folder(); b = W.RECT(); ctypes.windll.dwmapi.DwmGetWindowAttribute(W.HWND(h), 9, ctypes.byref(b), 16); box = (b.left, b.top, b.right - b.left, b.bottom - b.top)
    click(*in_folder()); move(*center(P["1"]["pat"])); time.sleep(.5); a = grab(box); k = len(files("png")); g("capture-window"); win(SEL); time.sleep(.3); click(*center(box)); f = fresh_file("png", k)
    if not f: return ok("window capture", False, "no picture")
    img = load(f); H, V = (img.shape[1] - box[2]) // 2, (img.shape[0] - box[3]) // 2; best = 0; q = a[40:-40, 40:-40]
    for dx in range(-2, 3):
        for dy in range(-2, 3):
            c = img[V + dy + 40:V + dy + box[3] - 40, H + dx + 40:H + dx + box[2] - 40]
            if c.shape == q.shape: best = max(best, equal(c, q))
    if best <= .97:
        c = img[V:V + box[3], H:H + box[2]]; m = (np.abs(c - a).max(axis=2) <= 2) if c.shape == a.shape else np.zeros((4, 4)); print("      equal parts in a grid of 6 x 6:", [[f"{q.mean():.0%}" for q in np.array_split(r, 6, axis=1)] for r in np.array_split(m, 6)])
    ok("window capture", best > .97, f"window {box[2]}x{box[3]}, picture {img.shape[1]}x{img.shape[0]}, equal {best:.1%}"); clean()


@step
def scrolling():
    page("clear"); b = P["1"]["scroll"]; k = len(files("png")); g("scrolling"); win(SEL); time.sleep(.3); drag(b[0], b[1], b[0] + b[2], b[1] + b[3]); time.sleep(.5)
    w = win(SEL, 1)
    if w: click(*spot(w, "Start Capture"))
    win("Glint Auto-Scroll", 5); time.sleep(.6); w = next(x for x in wins("Glint Auto-Scroll") if x["title"] == "Glint Auto-Scroll")
    click(*spot(w, "Auto-Scroll.*")); t = time.time(); last = -1; move(*inner(b, .7, .4))
    while time.time() - t < 60:
        time.sleep(1.2); guard(); i = len(EVENTS); page("value"); e = since(i, "value"); at = e["scroll"] if e else -1
        if at == last and at > 0: break
        last = at
    time.sleep(1); click(*spot(win("Glint Scroll Buttons", 2), "Done")); f = fresh_file("png", k, 25)
    if not f: return ok("scrolling capture", False, f"no picture, the page is at {last}")
    img = load(f); s = b[2] / 800; p = 100 * s; H = img.shape[0]; rows = []
    for i in range(60):
        y = int((i + .5) * p)
        if y < H: rows.append(sum(1 << (7 - q) for q in range(8) if img[y, int((q * 12 + 6) * s)].sum() < 200))
    ok("scrolling capture", rows == list(range(60)) and abs(H - 60 * p) < 4, f"{img.shape[1]}x{H}, expected height {60 * p:.0f}, correct rows {sum(i == r for i, r in enumerate(rows))} of 60, scrolled to {last}, {time.time() - t:.0f} s"); clean()


# --- Recordings --------------------------------------------------------------------------
def tones(f, hz, stream=0):
    """The level of one tone in steps of 5 ms, the length of a step, and the samples."""
    a = np.frombuffer(run("ffmpeg", "-v", "error", "-i", f, "-map", f"0:a:{stream}", "-ac", "1", "-ar", "48000", "-f", "f32le", "-"), np.float32); n = 240
    a = a[:len(a) // n * n].reshape(-1, n); t = np.arange(n) / 48000; return np.abs((a * np.exp(-2j * np.pi * hz * t)).mean(axis=1)) * 2, n / 48000, a
def starts(level, dt, low): on = level > low; return [i * dt for i in range(1, len(on)) if on[i] and not on[i - 1]]
def light(f, box):
    """The light of a part of the picture for each picture of a video, with its time."""
    x, y, w, h = [int(v) // 2 * 2 for v in box]
    l = np.frombuffer(run("ffmpeg", "-v", "error", "-i", f, "-vf", f"crop={w}:{h}:{x}:{y},scale=8:8,format=gray", "-fps_mode", "passthrough", "-f", "rawvideo", "-"), np.uint8).reshape(-1, 64).mean(axis=1)
    p = [float(v) for v in run("ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time", "-of", "csv=p=0", f).decode().replace(",", "").split()]
    n = min(len(l), len(p)); return l[:n], p[:n]
def streams(f): return json.loads(run("ffprobe", "-v", "error", "-show_entries", "stream=codec_type,width,height,duration", "-of", "json", f))["streams"]
def record_box(kind, b, w=600, h=400): g(f"record?mode={kind}&x={b[0]}&y={b[1]}&width={w}&height={h}"); return win(REC, 8)
SHOT = [None]


@step
def recording():
    fl, tx = P["1"]["flash"], P["1"]["text"]; box = (fl[0] - 60, tx[1] - 20, fl[2] + 120, fl[1] + fl[3] - tx[1] + 60); focus_page("text"); page("clear"); k = len(files("mp4"))
    press("ctrl+shift+5"); win(SEL); time.sleep(.3); drag(box[0], box[1], box[0] + box[2], box[1] + box[3]); time.sleep(.5); click(*spot(win(SEL), "Record Video")); w = win(REC, 8); time.sleep(1)
    page("beeps", times=5, gap=1.0, vol=.06, hz=1000); time.sleep(.8); click(*inner(tx, .5, .5)); typed("Hallo Größe"); press("ctrl+a"); move(*inner(tx, .8, .3), .4); time.sleep(4.2)
    print("      sound of the page:", [{k: e.get(k) for k in ("kind", "state", "latency", "text")} for e in EVENTS if e["kind"] in ("audio", "error", "beeps-end")])
    i = len(EVENTS); page("value"); e = since(i, "value"); ok("the page gets the typed keys during the recording", e and e["text"] == "Hallo Größe", e and repr(e["text"]))
    ok("  the bar of the recording is visible", w and wins(REC)); s = seq(); click(*spot(win(REC), "Stop Recording")); f = fresh_file("mp4", k, 25)
    if not f: return ok("recording with the shortcut and the mouse", False, "no file")
    changed(s, 8); time.sleep(.8); SHOT[0] = f; j = streams(f); v = next(x for x in j if x["codec_type"] == "video"); a = next((x for x in j if x["codec_type"] == "audio"), None)
    ok("recording with the shortcut and the mouse", abs(v["width"] - box[2]) <= 2 and a and abs(float(v["duration"]) - float(a["duration"])) < .1, f"{v['width']}x{v['height']}, video {v['duration']} s, sound {a and a['duration']} s")
    l, p = light(f, (fl[0] - box[0] + 100, fl[1] - box[1] + 30, 300, 120)); vs = [p[i] for i in range(1, len(l)) if l[i] > 128 >= l[i - 1]]; e, dt, _ = tones(f, 1000); snd = starts(e, dt, .01)
    d = [min((x - y for x in snd), key=abs, default=9) for y in vs]; ok("the real computer sound is in the recording", len(snd) == 5, f"{len(snd)} tones, level {e.max():.3f}")
    ok("  picture and sound are at the same time", len(vs) == 5 and max(map(abs, d)) < .08, f"sound minus picture: {[f'{x * 1000:.0f} ms' for x in d]}")
    for n, at in (("click", (vs[0] if vs else 1) + .55), ("typed", (vs[0] if vs else 1) + 1.0), ("end", max(p) - 1)): run("ffmpeg", "-v", "error", "-y", "-ss", f"{at:.2f}", "-i", f, "-frames:v", "1", f"{OUT}/rec_{n}.png")
    fm = formats(); ok("  the file of the recording is on the clipboard", "HDROP" in fm and clip(cb.CF_HDROP)[0].lower().endswith(".mp4"), fm); time.sleep(.2); focus_page(); i = len(EVENTS); press("ctrl+v"); e = since(i, "paste", 6)
    ok("  Ctrl+V puts the recording into a web page", e and e["files"] and e["files"][0]["type"] == "video/mp4" and e["files"][0]["size"] == os.path.getsize(f), e and e["files"])


@step
def playback():
    if not SHOT[0]: return ok("playback with sound", False, "no recording")
    if not wins(QA): g("restore"); time.sleep(.6)
    card(); press("ctrl+e"); w = win("Video Editor", 12); ok("Ctrl+E on the card opens the video editor", w)
    if not w: return
    time.sleep(1.5); k = len(files("mp4")); record_box("video", P[max(P)]["pat"]); time.sleep(.8); click(*spot(w, "Go to Start")); click(*spot(w, "Play")); time.sleep(7.5); g("record-stop"); f = fresh_file("mp4", k, 20); time.sleep(1)
    e, dt, _ = tones(f, 1000); n = starts(e, dt, .01); gaps = [b - a for a, b in zip(n, n[1:])]; ok("the video editor plays the sound", len(n) == 5 and all(abs(x - 1) < .05 for x in gaps), f"{len(n)} tones, distances {[f'{x:.2f}' for x in gaps]}")
    w = win("Video Editor"); p = spot(w, "Export and copy.*"); s = seq(); click(*p); done = changed(s, 60); ok("Export and copy puts a video on the clipboard", done and "HDROP" in formats(), done and os.path.basename(clip(cb.CF_HDROP)[0])); time.sleep(.6)
    w = win("Video Editor", 1)
    if w: click(*spot(w, "Close")); time.sleep(.5)
    ok("  the editor closes", gone("Video Editor", 4), [x["title"] for x in wins("Glint")]); clean()


@step
def now():
    k = len(files("mp4")); move(*center(P["1"]["pat"])); press("ctrl+shift+6"); ok("Record Now starts without a question", win(REC, 6)); time.sleep(2); click(*spot(win(REC), "Pause")); time.sleep(2)
    click(*spot(win(REC), "Resume.*|Pause|Continue.*")); time.sleep(1.5); press("ctrl+shift+5"); f = fresh_file("mp4", k, 15); time.sleep(.6); d = float(streams(f)[0]["duration"]) if f else 0
    ok("  the pause is not in the file and the shortcut stops the recording", f and 2.5 < d < 5.3, f"{d:.1f} s"); clean()
    k = len(files("gif")); b = P["1"]["pat"]; record_box("gif", b); time.sleep(2); move(*inner(b, .2, .2)); move(*inner(b, .3, .3)); time.sleep(.5); click(*spot(win(REC), "Stop Recording")); f = fresh_file("gif", k, 25); im = Image.open(f) if f else None
    ok("GIF recording", im and im.n_frames > 5, im and (im.size, im.n_frames)); clean()


@step
def countdown():
    k = len(files("mp4")); setting(rec_countdown=True); record_box("video", P["1"]["pat"]); time.sleep(1.2); press("esc"); time.sleep(1.5)
    ok("Esc stops the countdown", not wins(REC) and len(files("mp4")) == k, [w["title"] for w in wins("Glint")]); setting(rec_countdown=False)
    k = len(files("png")); g("self-timer"); win(SEL); time.sleep(.3); b = P["1"]["pat"]; drag(b[0], b[1], b[0] + 500, b[1] + 300); time.sleep(.4); w = win(SEL, .5)
    if w and any("Start" in c["name"] for c in controls(w)): click(*spot(w, "Start.*"))
    t = time.time(); f = fresh_file("png", k, 10); ok("the self-timer captures after 5 seconds", f and 4 < time.time() - t < 8, f"{time.time() - t:.1f} s"); clean()


# --- Settings and the agent --------------------------------------------------------------
class CDS(ctypes.Structure): _fields_ = [("d", ctypes.c_size_t), ("n", W.DWORD), ("p", ctypes.c_void_p)]
def agent():
    """The hidden window of the test agent."""
    for parent in (-3, 0):
        h = 0
        while h := win32gui.FindWindowEx(parent, h, None, None):
            if win32gui.GetClassName(h).startswith("GlintAgent"): return h
def setting(**k):
    p = DATA + "/settings.json"; s = json.load(open(p, encoding="utf-8")); s.update(k); json.dump(s, open(p, "w", encoding="utf-8")); g("settings-changed")
    b = b"settings-changed"; c = CDS(0x474c4e54, len(b), ctypes.cast(ctypes.c_char_p(b), ctypes.c_void_p)); r = ctypes.c_size_t(); u.SendMessageTimeoutW(W.HWND(agent()), 0x4A, None, ctypes.byref(c), 2, 2000, ctypes.byref(r)); time.sleep(.5)


@step
def editor():
    f, a, _ = shoot(P["1"]["pat"]); img = load(f); card(); press("ctrl+e"); w = win("Annotate", 8); ok("Ctrl+E on the card opens the editor", w)
    if not w: return
    time.sleep(.8); cx, cy = w["x"] + w["w"] / 2, w["y"] + w["h"] / 2; click(*spot(w, "Arrow")); drag(cx - 200, cy - 120, cx + 160, cy + 60); time.sleep(.3)
    click(*spot(w, "Text")); click(cx - 150, cy + 130); time.sleep(.3); typed("Größe 12 äöüß @"); time.sleep(.3); press("esc"); time.sleep(.2)
    s = seq(); press("ctrl+c"); c = changed(s, 5); d = clip(cb.CF_DIB) if c else None; got = dib_image(d) if d else None
    if got is not None: Image.fromarray(got.astype(np.uint8)).save(OUT + "/edited.png")
    ok("the arrow and the text are in the copied picture", got is not None and .002 < 1 - equal(got, img) < .4, got is not None and f"{1 - equal(got, img):.1%} of the pixels changed" or f"clipboard changed: {c}, windows {[x['title'] for x in wins('Glint')]}")
    w = win("Annotate", 1)
    if not w: return ok("  the editor stays open after Ctrl+C", False)
    for _ in range(3): press("ctrl+z")
    time.sleep(.3); s = seq(); press("ctrl+shift+c"); d = clip(cb.CF_DIB) if changed(s, 5) else None; ok("  Ctrl+Z removes them", d and equal(dib_image(d), img) > .999, d and f"{equal(dib_image(d), img):.2%}")
    win32gui.MoveWindow(w["handle"], 60, 800, int(w["w"]), int(w["h"]), True); time.sleep(.6); w = win("Annotate"); i = len(EVENTS)
    drag(*spot(w, "Drag the picture.*"), *inner(P["1"]["drop"], .9, .2), secs=.8, hold=.15); e = since(i, "drop", 5)
    ok("the picture can be dragged from the editor into a web page", e and e["files"] and e["files"][0].get("w") == img.shape[1], e and e["files"]); w = win("Annotate", 1)
    if w: click(*spot(w, "Close")); time.sleep(.6)
    ok("  the editor closes", gone("Annotate", 3), [x["title"] for x in wins("")]); clean()


@step
def pins():
    b = P["1"]["pat"]; small = (b[0], b[1], 500, 400); shoot(small); card(); press("ctrl+p"); w = win("Glint Pin"); ok("Ctrl+P on the card makes a pin", w)
    if w:
        time.sleep(.5); x, y = w["x"] + w["w"] / 2, w["y"] + w["h"] / 2; drag(x, y, x + 300, y + 200); time.sleep(.3); v = win("Glint Pin")
        ok("  the mouse moves the pin", v and abs(v["x"] - w["x"] - 300) < 12 and abs(v["y"] - w["y"] - 200) < 12, v and (v["x"] - w["x"], v["y"] - w["y"])); press("esc"); ok("  Esc closes the pin", gone("Glint Pin", 2))
    clean(); shoot(small); clean(); g("pin-clipboard"); ok("Pin from Clipboard", win("Glint Pin")); g("pins-close"); gone("Glint Pin"); g("open-clipboard"); w = win("Annotate", 6); ok("Annotate from Clipboard", w)
    if w: time.sleep(.5); click(*spot(w, "Close")); time.sleep(.5)
    clean()


class NID(ctypes.Structure): _fields_ = [("cb", W.DWORD), ("h", W.HWND), ("id", W.UINT), ("guid", ctypes.c_byte * 16)]
def tray_place():
    n = NID(ctypes.sizeof(NID), agent(), 1); r = W.RECT(); hr = ctypes.windll.shell32.Shell_NotifyIconGetRect(ctypes.byref(n), ctypes.byref(r)); print("      tray icon", hex(hr & 0xffffffff), (r.left, r.top, r.right, r.bottom)); return (r.left + r.right) / 2, (r.top + r.bottom) / 2


@step
def tray():
    # The full-screen page hides the taskbar.
    folder(); win32gui.ShowWindow(CH["1"], win32con.SW_MINIMIZE); time.sleep(.8); click(*in_folder()); time.sleep(.3)
    try:
        old = visible_windows("#32768"); p = tray_place(); click(*p, 1); m = await_window("#32768", old, 3)
        if not m:   # The icon is in the hidden part of the tray, and the place is the button that opens it.
            press("esc"); click(*p); time.sleep(1); click(*tray_place(), 1); m = await_window("#32768", old, 3)
        ok("a right click on the tray icon opens the menu", m)
        if m:
            time.sleep(.4); r = win32gui.GetWindowRect(m); Image.fromarray(grab((r[0], r[1], r[2] - r[0], r[3] - r[1])).astype(np.uint8)).save(OUT + "/tray_menu.png")
            press("up"); press("up"); press("enter"); w = win("Glint Settings", 6); ok("  the menu item Settings opens the settings", w)
            if w: click(*spot(w, "Close")); time.sleep(.4)
    finally: press("esc"); win32gui.ShowWindow(CH["1"], win32con.SW_RESTORE); time.sleep(1.2); place("1")


@step
def quiet():
    before = wnf_quiet(); setting(rec_dnd=True); record_box("video", P["1"]["pat"]); time.sleep(2.5); during = wnf_quiet(); g("record-stop"); time.sleep(3); after = wnf_quiet()
    ok('"Do not disturb" is on only during the recording', during != before and before == after, f"before {before}, during {during}, after {after}"); setting(rec_dnd=False); clean()


def answer(d, path):
    """Puts the path into the file dialog of Windows and selects its main button."""
    time.sleep(1); v = []; win32gui.EnumChildWindows(d, lambda h, _: v.append(h) if win32gui.GetClassName(h) == "Edit" and win32gui.IsWindowVisible(h) else None, None)
    u.SendMessageW(W.HWND(v[0]), 0x0C, 0, ctypes.c_wchar_p(path.replace("/", "\\"))); time.sleep(.3); win32gui.PostMessage(d, win32con.WM_COMMAND, 1, 0)


@step
def dialogs():
    pic = OUT + "/open me.png"; Image.new("RGB", (640, 400), (30, 120, 200)).save(pic); old = visible_windows("#32770"); g("open"); d = await_window("#32770", old, 10); ok("Open File shows the dialog of Windows", d); w = None
    if d: answer(d, pic); w = win("Annotate", 8); ok("  the file opens in the editor", w)
    if w:
        time.sleep(.6); out = OUT + "/saved copy.png"; old = visible_windows("#32770"); click(*spot(w, r"Save as\.\.\.")); d = await_window("#32770", old, 10)
        if d: answer(d, out); time.sleep(1.8)
        ok("Save As writes the file", os.path.exists(out) and Image.open(out).size == (640, 400), os.path.exists(out)); w = win("Annotate", 1)
        if w: click(*spot(w, "Close")); time.sleep(.5)
    clean()


@step
def microphone():
    setting(rec_mic="default", rec_split_audio=True); k = len(files("mp4")); record_box("video", P["1"]["pat"]); time.sleep(3.5); g("record-stop"); f = fresh_file("mp4", k, 20); time.sleep(1); setting(rec_mic="", rec_split_audio=False)
    n = len([s for s in streams(f) if s["codec_type"] == "audio"]) if f else 0; lv = [float(np.sqrt((tones(f, 1000, i)[2] ** 2).mean())) for i in range(n)]
    if f: shutil.rmtree(os.path.dirname(f), ignore_errors=True)   # The program measures only the loudness.
    ok("microphone recording", n == 2 and max(lv) > 0, f"{n} sound tracks, loudness {[f'{x:.6f}' for x in lv]}"); clean()


def main():
    shutil.rmtree(OUT, ignore_errors=True); os.makedirs(DATA); os.makedirs(DROP); keep_clipboard()
    json.dump({"welcomed": True, "language": "en", "launch_at_login": False, "rec_keys": True, "keys_all": True, "rec_countdown": False, "rec_dnd": False, "sounds": True, "rec_remember": False, "aio_remember": False, "export_dir": OUT + "/export"}, open(DATA + "/settings.json", "w"))
    mine = os.path.exists(MINE) and b"glint.exe" in run("tasklist", "/FI", "IMAGENAME eq glint.exe")
    # Only one Glint can have the shortcuts.
    if mine: subprocess.run([MINE, "quit?ask=0"]); time.sleep(1.5)
    subprocess.Popen([EXE, "--agent"], env=ENV); time.sleep(1.5); t0 = time.time()
    try:
        stage(serve()); threading.Thread(target=watch, daemon=True).start()
        for n in sorted(P, reverse=True):
            time.sleep(.5); i = len(EVENTS); focus_page("text", n); e = since(i, "pointerdown", 3, lambda e: e["n"] == n)
            if not e or e["at"] != "text": raise RuntimeError(f"the mouse does not hit the page {n}: {e}")
        for f in STEPS:
            if ONLY and f.__name__ not in ONLY or f.__name__ in NOT or f is microphone and not ONLY: continue
            print(f"--- {f.__name__} ({time.time() - t0:.0f} s)", flush=True)
            for attempt in range(4):
                mark = len(RESULT); FOREIGN.clear()
                try: f()
                except Stopped: raise
                except Disturbed as e: print("      stopped, because this program is in front:", e)
                except Exception as e: ok(f"step {f.__name__}", False, repr(e)); traceback.print_exc(limit=3, file=sys.stdout)
                if len(RESULT) > mark and all(r[0] for r in RESULT[mark:]): break
                # A new process has no open windows from the step that failed.
                if PAINT: run("taskkill", "/F", "/PID", str(PAINT[0])); PAINT.clear(); del MORE[1:]
                g("quit?ask=0"); time.sleep(1.2); subprocess.Popen([EXE, "--agent"], env=ENV); time.sleep(1.2)
                if not FOREIGN or attempt == 3: break
                print(f"      other programs were in front: {sorted(set(FOREIGN))}. The step runs again.", flush=True); del RESULT[mark:]; time.sleep(1.5); focus_page()
    except Stopped as e: print("STOPPED:", e)
    except Exception: traceback.print_exc(file=sys.stdout)
    finally:
        if PAINT: run("taskkill", "/F", "/PID", str(PAINT[0]))
        up(0); up(1); [key(VKS[k], False) for k in ("ctrl", "shift", "alt")]; g("quit?ask=0")
        save = [e for e in EVENTS if e['kind'] != 'value']; json.dump(save, open(OUT + '/events.json', 'w'))
        for p in PROCS: subprocess.run(["taskkill", "/F", "/T", "/PID", str(p.pid)], capture_output=True)
        if EX and win32gui.IsWindow(EX[0]): win32gui.PostMessage(EX[0], win32con.WM_CLOSE, 0, 0)
        try: restore_clipboard()
        except Exception as e: print("clipboard not restored:", e)
        if mine: time.sleep(1); subprocess.Popen(["explorer.exe", MINE.replace("/", "\\")])
        bad = [r for r in RESULT if not r[0]]; print(f"\n{len(RESULT)} checks, {len(bad)} FAIL, {time.time() - t0:.0f} s")
        for r in bad: print("FAIL", r[1], "|", r[2])


if __name__ == "__main__": main()
