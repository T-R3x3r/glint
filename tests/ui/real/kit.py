"""Tools for a test with the real mouse, the real keyboard and the real clipboard."""
import ctypes, ctypes.wintypes as W, glob, http.server, json, os, queue, re, shutil, subprocess, sys, threading, time
ctypes.windll.shcore.SetProcessDpiAwareness(2)
import numpy as np, win32api, win32clipboard as cb, win32con, win32gui, win32process
from PIL import Image, ImageGrab
HERE = os.path.dirname(os.path.abspath(__file__)).replace("\\", "/")
ROOT = os.path.abspath(HERE + "/../../..").replace("\\", "/")
EXE = os.environ.get("EXE", ROOT + "/target/release/glint.exe").replace("\\", "/")
OUT = ROOT + "/target/real"; DATA = OUT + "/data"; DROP = OUT + "/Test folder"
u = ctypes.windll.user32
VX, VY, VW, VH = [u.GetSystemMetrics(i) for i in (76, 77, 78, 79)]
SCREENS = sorted((m[2] for m in win32api.EnumDisplayMonitors()), key=lambda r: (r[0], r[1]) != (0, 0))[:2]   # The main screen comes first.

k32 = ctypes.windll.kernel32; k32.OpenProcess.restype = ctypes.c_void_p
# --- Input -------------------------------------------------------------------------------
class MI(ctypes.Structure): _fields_ = [("dx", W.LONG), ("dy", W.LONG), ("data", W.DWORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", ctypes.c_size_t)]
class KI(ctypes.Structure): _fields_ = [("vk", W.WORD), ("scan", W.WORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", ctypes.c_size_t)]
class UN(ctypes.Union): _fields_ = [("mi", MI), ("ki", KI)]
class IN(ctypes.Structure): _fields_ = [("type", W.DWORD), ("u", UN)]
class Stopped(Exception): pass
class Disturbed(Exception): pass
LAST = None
def pointer():
    p = W.POINT(); u.GetCursorPos(ctypes.byref(p)); return p.x, p.y
def guard():
    """The user stops the test with a movement of the mouse."""
    if LAST:
        x, y = pointer()
        if abs(x - LAST[0]) > 40 or abs(y - LAST[1]) > 40: raise Stopped(f"the mouse moved from {LAST} to {(x, y)}")
def put(*ins):
    a = (IN * len(ins))(*ins); n = u.SendInput(len(ins), a, ctypes.sizeof(IN))
    if n != len(ins): raise OSError("SendInput was blocked")
def mouse(flags, data=0, dx=0, dy=0): put(IN(0, UN(mi=MI(dx, dy, data & 0xffffffff, flags, 0, 0))))
def jump(x, y):
    global LAST
    x, y = round(x), round(y)
    mouse(0x8000 | 0x4000 | 1, 0, int(((x - VX) * 65536 + 32768) / VW), int(((y - VY) * 65536 + 32768) / VH)); LAST = (x, y)
def move(x, y, secs=0.18):
    guard(); a = pointer(); n = max(1, int(secs / 0.012))
    for i in range(1, n + 1):
        f = i / n; f = f * f * (3 - 2 * f); jump(a[0] + (x - a[0]) * f, a[1] + (y - a[1]) * f); time.sleep(0.012)
def down(b=0): mouse([2, 8][b])
def up(b=0): mouse([4, 16][b])
PAGES, MORE = {}, []   # The windows of the test pages, and other windows that the test can click.
def program(h):
    """The program file of a window."""
    p = k32.OpenProcess(0x1000, 0, win32process.GetWindowThreadProcessId(h)[1]); b = ctypes.create_unicode_buffer(600); n = W.DWORD(600)
    if p: k32.QueryFullProcessImageNameW(ctypes.c_void_p(p), 0, b, ctypes.byref(n)); k32.CloseHandle(ctypes.c_void_p(p))
    return b.value.replace("\\", "/")
def safe(x, y):
    """Makes sure that the next click goes to a window of this test, and not to one of the user."""
    for n in range(12):
        h = win32gui.GetAncestor(win32gui.WindowFromPoint((round(x), round(y))), 2); f = program(h)
        if h in PAGES.values() or h in MORE or f.lower() == EXE.lower(): return
        if f.endswith("/explorer.exe") and win32gui.GetClassName(h) != "CabinetWClass": return
        print("      another window is in front:", os.path.basename(f), win32gui.GetClassName(h), flush=True)
        for p in PAGES.values():
            for z in (-1, -2): win32gui.SetWindowPos(p, z, 0, 0, 0, 0, 0x13)
        for p in MORE:
            for z in (-1, -2): win32gui.SetWindowPos(p, z, 0, 0, 0, 0, 0x13)
        time.sleep(.3)
    raise Stopped("a window of another program stays in front")
def click(x, y, b=0): move(x, y); time.sleep(.05); safe(x, y); down(b); time.sleep(.05); up(b); time.sleep(.05)
def drag(x0, y0, x1, y1, secs=.35, hold=.05): move(x0, y0); time.sleep(.06); safe(x0, y0); down(); time.sleep(hold); move(x1, y1, secs); time.sleep(.08); up()
def wheel(n): mouse(0x800, n * 120)
VKS = {"ctrl": 0x11, "shift": 0x10, "alt": 0x12, "win": 0x5B, "esc": 0x1B, "enter": 0x0D, "space": 0x20, "del": 0x2E, "tab": 9, "print": 0x2C, "up": 0x26, "down": 0x28, "left": 0x25, "right": 0x27, "back": 8, "home": 0x24, "end": 0x23}
def vk(k): return VKS.get(k) or ord(k.upper())
def key(v, on):
    sc = u.MapVirtualKeyW(v, 0); ext = 1 if v in (0x2C, 0x2E, 0x26, 0x28, 0x25, 0x27, 0x24, 0x23, 0x5B) else 0
    put(IN(1, UN(ki=KI(v, sc, ext | (0 if on else 2), 0, 0))))
FOREIGN = []   # Programs of the user that came to the front.
def ours(h):
    if h in PAGES.values() or h in MORE: return True
    f = program(h).lower(); return f == EXE.lower() or f.endswith("/explorer.exe") and win32gui.GetClassName(h) != "CabinetWClass"
def watch():
    known = {}
    while True:
        h = win32gui.GetForegroundWindow()
        if h and h not in known: known[h] = ours(h)
        if h and not known[h]: known[h] = ours(h); known[h] or FOREIGN.append(os.path.basename(program(h)))
        time.sleep(.015)
def front():
    """Keys must not go to a window of the user."""
    h = win32gui.GetForegroundWindow()
    if h and not ours(h): time.sleep(.05); h = win32gui.GetForegroundWindow()
    if h and not ours(h): raise Disturbed(os.path.basename(program(h)))
def press(combo, wait=.12):
    guard(); front(); ks = [vk(k) for k in combo.split("+")]
    for k in ks: key(k, True); time.sleep(.012)
    for k in ks[::-1]: key(k, False); time.sleep(.012)
    time.sleep(wait)
def typed(text):
    """Types with the keys of the current keyboard layout, not as Unicode packets."""
    guard()
    for c in text:
        front(); r = u.VkKeyScanW(ord(c)); v, m = r & 255, r >> 8 & 255
        mods = [k for b, k in ((1, 0x10), (2, 0x11), (4, 0x12)) if m & b]
        for k in mods: key(k, True)
        key(v, True); key(v, False)
        for k in mods[::-1]: key(k, False)
        time.sleep(.025)

# --- The page ----------------------------------------------------------------------------
EVENTS, TODO = [], {"1": queue.Queue(), "2": queue.Queue()}
class Web(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def answer(self, body, kind):
        self.send_response(200); self.send_header("Content-Type", kind); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        if self.path.startswith("/next"):
            q = TODO[self.path[-1]]; out = []
            try: out.append(q.get(timeout=5))
            except queue.Empty: pass
            while not q.empty(): out.append(q.get())
            return self.answer(json.dumps(out).encode(), "application/json")
        self.answer(open(HERE + "/stage.html", "rb").read(), "text/html; charset=utf-8")
    def do_POST(self):
        e = json.loads(self.rfile.read(int(self.headers["Content-Length"]))); EVENTS.append(e); self.answer(b"ok", "text/plain")
def serve():
    http.server.ThreadingHTTPServer.handle_error = lambda *a: None; s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web); s.daemon_threads = True
    threading.Thread(target=s.serve_forever, daemon=True).start(); return s.server_address[1]
def page(do, n="1", **a): TODO[str(n)].put({"do": do, **a})
def since(i, kind, secs=4, test=lambda e: True):
    """Waits for an event of the page that came after the event number `i`."""
    t = time.time()
    while time.time() - t < secs:
        for e in EVENTS[i:]:
            if e["kind"] == kind and test(e): return e
        time.sleep(.03)

# --- Glint -------------------------------------------------------------------------------
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GLINT")} | {"GLINT_DATA_DIR": DATA}
def g(*a): return subprocess.run([EXE, *a], env=ENV)
def ask(q, name):
    f = f"{OUT}/{name}.json"
    if os.path.exists(f): os.remove(f)
    g(f"test?{q}&out={f}"); t = time.time()
    while time.time() - t < 3:
        try: return json.load(open(f, encoding="utf-8"))
        except (OSError, ValueError): time.sleep(.03)
    return []
def wins(title=""): return [w for w in ask("do=windows", "windows") if title in w["title"] and w["visible"]]
def win(title, secs=4):
    t = time.time()
    while time.time() - t < secs:
        w = wins(title)
        if w: return w[-1]
        time.sleep(.08)
def gone(title, secs=4):
    t = time.time()
    while time.time() - t < secs:
        if not wins(title): return True
        time.sleep(.1)
    return False
def controls(w): return ask(f"do=controls&win={w['handle']}", "controls")
def spot(w, name, role=None, nth=0):
    """The place of a control on the screen."""
    v = [c for c in controls(w) if (c["name"] == name or re.fullmatch(name, c["name"] or "")) and (role is None or c["role"] == role)]
    if len(v) <= nth: raise LookupError(f'no control "{name}" in "{w["title"]}": ' + ", ".join(c["name"] for c in controls(w))[:300])
    return w["x"] + v[nth]["x"] * w["scale"], w["y"] + v[nth]["y"] * w["scale"]
def files(ext): return sorted((f.replace("\\", "/") for f in glob.glob(DATA + "/History/*/*." + ext) if "thumb" not in os.path.basename(f)), key=os.path.getmtime)
def fresh_file(ext, n, secs=8):
    t = time.time()
    while time.time() - t < secs:
        f = files(ext)
        if len(f) > n and os.path.getsize(f[-1]) > 0: time.sleep(.25); return f[-1]
        time.sleep(.05)

# --- Screen and clipboard ----------------------------------------------------------------
def grab(box=None):
    x, y, w, h = box or (VX, VY, VW, VH)
    return np.asarray(ImageGrab.grab(bbox=(x, y, x + w, y + h), all_screens=True).convert("RGB")).astype(np.int16)
def load(f): return np.asarray(Image.open(f).convert("RGB")).astype(np.int16)
def equal(a, b): return 0.0 if a.shape != b.shape else float((np.abs(a - b).max(axis=2) <= 2).mean())
NAMES = {cb.CF_TEXT: "TEXT", cb.CF_UNICODETEXT: "UNICODETEXT", cb.CF_DIB: "DIB", cb.CF_DIBV5: "DIBV5", cb.CF_BITMAP: "BITMAP", cb.CF_HDROP: "HDROP"}
class Clip:
    def __enter__(self):
        for _ in range(40):
            try: cb.OpenClipboard(); return self
            except Exception: time.sleep(.03)
        raise OSError("the clipboard is busy")
    def __exit__(self, *a): cb.CloseClipboard()
def formats():
    with Clip():
        f, v = 0, []
        while f := cb.EnumClipboardFormats(f):
            v.append(NAMES.get(f) or cb.GetClipboardFormatName(f) if f >= 0xC000 or f in NAMES else str(f))
        return v
def clip(fmt):
    with Clip(): return cb.GetClipboardData(fmt) if cb.IsClipboardFormatAvailable(fmt) else None
def seq(): return u.GetClipboardSequenceNumber()
def changed(old, secs=4):
    t = time.time()
    while time.time() - t < secs:
        if seq() != old: time.sleep(.15); return True
        time.sleep(.03)
    return False
def dib_image(d):
    """A bottom-up or top-down 32-bit DIB as an array."""
    n, w, h = int.from_bytes(d[:4], "little"), int.from_bytes(d[4:8], "little", signed=True), int.from_bytes(d[8:12], "little", signed=True)
    a = np.frombuffer(d[n:n + w * abs(h) * 4], np.uint8).reshape(abs(h), w, 4)[:, :, 2::-1]
    return (a[::-1] if h > 0 else a).astype(np.int16)
SAVED = []
def keep_clipboard():
    """Keeps the content of the user. All formats that are blocks of memory come back later."""
    with Clip():
        f = 0
        while f := cb.EnumClipboardFormats(f):
            if f in (cb.CF_UNICODETEXT, cb.CF_DIB, cb.CF_DIBV5, cb.CF_HDROP) or f >= 0xC000:
                try:
                    d = raw_data(f)
                    if d is not None: SAVED.append((f, d))
                except Exception: pass
for fn, r, a in ((k32.GlobalLock, ctypes.c_void_p, [ctypes.c_void_p]), (k32.GlobalUnlock, W.BOOL, [ctypes.c_void_p]), (k32.GlobalSize, ctypes.c_size_t, [ctypes.c_void_p]), (k32.GlobalAlloc, ctypes.c_void_p, [W.UINT, ctypes.c_size_t]),
                 (u.GetClipboardData, ctypes.c_void_p, [W.UINT]), (u.SetClipboardData, ctypes.c_void_p, [W.UINT, ctypes.c_void_p])): fn.restype, fn.argtypes = r, a
def raw_data(f):
    h = u.GetClipboardData(f); p = h and k32.GlobalLock(h)
    if not p: return None
    d = ctypes.string_at(p, k32.GlobalSize(h)); k32.GlobalUnlock(h); return d
def restore_clipboard():
    with Clip():
        cb.EmptyClipboard()
        for f, d in SAVED:
            h = k32.GlobalAlloc(2, len(d)); p = k32.GlobalLock(h); ctypes.memmove(p, d, len(d)); k32.GlobalUnlock(h); u.SetClipboardData(f, h)

# --- Report ------------------------------------------------------------------------------
RESULT = []
def ok(name, good, note=""): RESULT.append((bool(good), name, str(note))); print("ok   " if good else "FAIL ", name, "|", note, flush=True); return good
def fore(): h = win32gui.GetForegroundWindow(); return win32gui.GetWindowText(h)
def visible_windows(cls=None):
    v = []
    win32gui.EnumWindows(lambda h, _: v.append(h) if win32gui.IsWindowVisible(h) and (cls is None or win32gui.GetClassName(h) == cls) else None, None); return v
def await_window(cls, old, secs=6):
    t = time.time()
    while time.time() - t < secs:
        v = [h for h in visible_windows(cls) if h not in old]
        if v: return v[0]
        time.sleep(.06)
def wnf_quiet():
    """The state of "Do not disturb": 0 off, 1 priority only, 2 alarms only."""
    name = ctypes.c_uint64(0xd83063ea3bf1c75); st, size, buf = W.ULONG(), W.ULONG(4), ctypes.c_uint32(99)
    r = ctypes.windll.ntdll.NtQueryWnfStateData(ctypes.byref(name), None, None, ctypes.byref(st), ctypes.byref(buf), ctypes.byref(size)); return buf.value if r == 0 else hex(r & 0xffffffff)
