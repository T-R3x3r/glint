//! The full-screen overlay that selects an area or a window. All capture modes use it.
//! The overlay is one window over all monitors. Its units are screen pixels; panels are
//! drawn at the scale of the monitor below them.

use crate::capture::{self, WindowInfo};
use crate::gfx::*;
use crate::lang::{en, tr};
use crate::shot::{self, Held, Shot};
use crate::ui::window::{self, Opts, View, Win};
use crate::ui::*;
use crate::{app, countdown, ocr, record, scroll, settings, toast};
use std::cell::{OnceCell, RefCell};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Area,
    Window,
    Timer,
    Ocr,
    Scrolling,
    Record,
    AllInOne,
    /// The user takes a color from the screen.
    Color,
}

#[derive(Clone, Default)]
pub struct Request {
    /// Replaces the steps after a capture from the settings.
    pub action: Option<String>,
    pub breaks: Option<bool>,
    /// A preset area in screen pixels.
    pub area: Option<Rect>,
    /// The window that waits for a color.
    pub color_for: isize,
}

/// A copy of the screen that another thread makes. Large screens need up to 100 ms for this.
/// The overlay does not wait: it is excluded from the copy and is transparent until then.
pub struct Picture {
    got: OnceCell<Option<Image>>,
    from: mpsc::Receiver<Option<Image>>,
}

impl Picture {
    fn copy(r: Rect, cursor: bool) -> Picture {
        let (tx, from) = mpsc::channel();
        std::thread::spawn(move || {
            let img = capture::screen(r, cursor);
            if let Err(e) = &img {
                crate::log!("screen capture: {e}");
            }
            let _ = tx.send(img.ok());
            crate::testing::mark("screen copied");
            app::post(|| {
                if let Some(w) = window::find::<Select>() {
                    w.invalidate();
                }
            });
        });
        Picture { got: OnceCell::new(), from }
    }
    /// The picture, if it is complete.
    fn now(&self) -> Option<&Image> {
        if self.got.get().is_none() {
            if let Ok(i) = self.from.try_recv() {
                let _ = self.got.set(i);
            }
        }
        self.got.get().and_then(Option::as_ref)
    }
    /// Waits until the picture is complete.
    fn wait(&self) -> Option<&Image> {
        self.got.get_or_init(|| self.from.recv_timeout(Duration::from_secs(3)).ok().flatten()).as_ref()
    }
}

/// The screen content and the windows at the moment of the request.
pub struct Frozen {
    img: Picture,
    rect: Rect,
    windows: Vec<WindowInfo>,
}

pub fn freeze() -> Frozen {
    let rect = window::virtual_screen();
    Frozen { img: Picture::copy(rect, settings::get().shot_cursor), rect, windows: capture::windows() }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    New(Pt),
    Move(Pt, Rect),
    /// Edge bits: 1 left, 2 top, 4 right, 8 bottom.
    Resize(u8, Pt, Rect),
}

/// The items of the All-In-One bar: icon, name, width and key.
const AIO: [(&str, &str, f32, char); 7] = [
    ("scan", en("Area"), 66.0, 'A'),
    ("monitor", en("Fullscreen"), 82.0, 'F'),
    ("app-window", en("Window"), 72.0, 'W'),
    ("arrow-down", en("Scrolling"), 76.0, 'S'),
    ("timer", en("Timer"), 66.0, 'T'),
    ("type", "OCR", 64.0, 'O'),
    ("video", en("Recording"), 82.0, 'R'),
];
const AIO_TIPS: [&str; 7] = [
    en("Capture Area"),
    en("Capture Fullscreen"),
    en("Capture Window"),
    en("Scrolling Capture"),
    en("Self-Timer"),
    en("Capture Text"),
    en("Record Screen"),
];

struct Select {
    mode: Mode,
    req: Request,
    img: Picture,
    /// The complete overlay, starting at 0, 0.
    all: Rect,
    /// The time when the overlay took the keyboard. This occurs when the screen copy is
    /// complete. Open menus of other apps close at that moment and are still in the picture.
    focused: Option<Instant>,
    org: Pt,
    windows: Vec<WindowInfo>,
    mons: Vec<(Rect, f32)>,
    sel: Option<Rect>,
    before: Option<Rect>,
    drag: Drag,
    last_mouse: Pt,
    /// Window selection instead of a free area.
    pick: bool,
    hover: Option<usize>,
    ratio: Option<(f32, f32)>,
    fields: [String; 2],
    done: bool,
    title: (String, String),
}

pub fn open(mode: Mode, req: Request, f: Option<Frozen>) {
    if window::find::<Select>().is_some() {
        return;
    }
    let f = f.unwrap_or_else(freeze);
    let org = f.rect.tl();
    let s = settings::get();
    let mons: Vec<(Rect, f32)> =
        window::monitors().iter().map(|m| (m.rect.offset(-org.x, -org.y), m.scale)).collect();
    let windows = f
        .windows
        .into_iter()
        .map(|w| WindowInfo { rect: w.rect.offset(-org.x, -org.y), ..w })
        .collect();
    let all = f.rect.offset(-org.x, -org.y);
    let local = |r: Rect| Some(r.offset(-org.x, -org.y).intersect(&all).round()).filter(|r| r.w() >= 8.0 && r.h() >= 8.0);
    let sel = match mode {
        _ if req.area.is_some() => req.area.and_then(local),
        Mode::AllInOne if s.aio_remember => s.last_area.and_then(local),
        Mode::Record if s.rec_remember => s.last_rec_area.and_then(local),
        _ => None,
    };
    let focused = f.img.now().is_some();
    let v = Select {
        mode,
        req,
        img: f.img,
        all,
        focused: None,
        org,
        windows,
        mons,
        sel,
        before: None,
        drag: Drag::None,
        last_mouse: Pt::default(),
        pick: mode == Mode::Window,
        hover: None,
        ratio: None,
        fields: Default::default(),
        done: false,
        title: Default::default(),
    };
    let o = Opts {
        activate: focused,
        click_focus: true,
        exclude: true,
        scale: Some(1.0),
        title: "Glint Selection".into(),
        ..Opts::popup(f.rect)
    };
    if let Err(e) = window::open(o, Box::new(v)) {
        crate::log!("selection: {e}");
    }
}

/// Lets the user select an area and gives the image to `f`.
pub fn pick_image(f: impl FnOnce(Image) + 'static) {
    shot::on_pick(f);
    open(Mode::Area, Request { action: Some("pick".into()), ..Default::default() }, None);
}

thread_local! {
    /// The last result of `pick_color`: the window that asked, and the color.
    static COLOR: RefCell<Option<(isize, Option<Color>)>> = const { RefCell::new(None) };
}
/// Lets the user take a color from the screen. `picked_color` gives the result.
pub fn pick_color(win: isize) {
    let rect = window::virtual_screen();
    let f = Frozen { img: Picture::copy(rect, false), rect, windows: vec![] };
    COLOR.set(None);
    if !is_open() {
        open(Mode::Color, Request { color_for: win, ..Default::default() }, Some(f));
    }
    if !is_open() {
        COLOR.set(Some((win, None)));
    }
}
/// The end of a color selection for this window. The inner value is empty after a cancel.
pub fn picked_color(win: isize) -> Option<Option<Color>> {
    COLOR.with(|c| c.borrow_mut().take_if(|c| c.0 == win)).map(|c| c.1)
}

pub fn is_open() -> bool {
    window::find::<Select>().is_some()
}

impl Select {
    /// The mode keeps the selection on the screen for corrections.
    fn adjustable(&self) -> bool {
        matches!(self.mode, Mode::Scrolling | Mode::Record | Mode::AllInOne)
    }
    /// The overlay shows the running screen and not the frozen picture.
    fn live(&self) -> bool {
        matches!(self.mode, Mode::Record | Mode::Scrolling) || (self.mode != Mode::Color && !settings::get().freeze)
    }
    fn monitor(&self, p: Pt) -> (Rect, f32) {
        let near = |r: &Rect| r.clamp_pt(p).dist(p);
        self.mons
            .iter()
            .copied()
            .min_by(|a, b| near(&a.0).total_cmp(&near(&b.0)))
            .unwrap_or((self.all, 1.0))
    }
    fn screen(&self, r: Rect) -> Rect {
        r.offset(self.org.x, self.org.y)
    }

    fn pixels(&self, r: Rect) -> Option<Image> {
        if self.live() {
            capture::screen(self.screen(r), settings::get().shot_cursor).ok()
        } else {
            self.img.wait().map(|i| i.crop(r))
        }
    }

    /// The topmost window at the center of the area gives the app name for the file.
    fn describe(&mut self, r: Rect) {
        let c = r.center();
        if let Some(w) = self.windows.iter().find(|w| w.rect.contains(c)) {
            self.title = (w.title.clone(), w.app.clone());
        }
    }

    fn finish_area(&mut self, ui: &mut Ui, mode: Mode) {
        let Some(r) = self.sel.map(|r| r.round()).filter(|r| r.w() >= 1.0 && r.h() >= 1.0) else { return };
        self.describe(r);
        let scr = self.screen(r);
        let scale = self.monitor(r.center()).1;
        if mode == Mode::Record {
            settings::update(|s| s.last_rec_area = Some(scr));
        } else {
            settings::update(|s| s.last_area = Some(scr));
        }
        self.done = true;
        ui.close = true;
        let req = self.req.clone();
        let held = Held { plain: ui.i.shift, copy: ui.i.ctrl };
        let (title, app_name) = self.title.clone();
        match mode {
            Mode::Timer => ui.defer(move || {
                let secs = settings::get().timer_secs;
                countdown::run(scr, secs, move |go| {
                    if !go {
                        return;
                    }
                    if let Ok(img) = capture::screen(scr, settings::get().shot_cursor) {
                        let s = Shot { img, app: app_name, title, scale, rect: Some(scr), bg: Default::default(), held };
                        shot::deliver(s, req.action.as_deref());
                    }
                });
            }),
            Mode::Ocr => {
                let Some(img) = self.pixels(r) else { return ui.defer(no_access) };
                ui.defer(move || ocr::capture(img, scale, req.breaks));
            }
            Mode::Scrolling => ui.defer(move || scroll::start(scr, req.action)),
            Mode::Record => {}
            _ => {
                let Some(img) = self.pixels(r) else { return ui.defer(no_access) };
                ui.defer(move || {
                    let s = Shot { img, app: app_name, title, scale, rect: Some(scr), bg: Default::default(), held };
                    shot::deliver(s, req.action.as_deref())
                });
            }
        }
    }

    fn finish_window(&mut self, ui: &mut Ui, i: usize) {
        let w = self.windows[i].clone();
        let action = self.req.action.clone();
        let fallback = self.img.wait().map(|i| i.crop(w.rect));
        let scr = self.screen(w.rect);
        self.done = true;
        ui.close = true;
        let held = Held { plain: ui.i.shift, copy: ui.i.ctrl };
        // The overlay has the keyboard, thus the title bar of the window is not active now.
        // The copy of the screen shows the window as it was at the moment of the request.
        let s = settings::get();
        let copied = s.freeze && !s.shot_cursor && w.clear && w.rect.intersect(&self.all) == w.rect;
        crate::testing::mark(if copied { "window from the screen copy" } else { "window captured alone" });
        ui.defer(move || capture_window(w, scr, fallback, copied, action, held));
    }

    fn start_recording(&mut self, ui: &mut Ui, kind: record::Kind) {
        let Some(r) = self.sel else { return };
        self.finish_area(ui, Mode::Record);
        let scr = self.screen(r.round());
        ui.defer(move || record::start(scr, kind));
    }

    // --- Mouse ---

    fn grip(&self, p: Pt, k: f32) -> u8 {
        let Some(r) = self.sel else { return 0 };
        let g = 9.0 * k;
        if !r.inset(-g).contains(p) {
            return 0;
        }
        let mut b = 0;
        let (gx, gy) = (g.min(r.w() / 3.0), g.min(r.h() / 3.0));
        if p.x < r.l + gx {
            b |= 1;
        }
        if p.y < r.t + gy {
            b |= 2;
        }
        if p.x > r.r - gx {
            b |= 4;
        }
        if p.y > r.b - gy {
            b |= 8;
        }
        b
    }

    fn mouse(&mut self, ui: &mut Ui, body: &Resp) {
        let m = pt(ui.i.mouse.x.floor(), ui.i.mouse.y.floor());
        let k = self.monitor(m).1;
        let all = self.all;
        let grip = if self.adjustable() && !self.pick { self.grip(m, k) } else { 0 };

        if self.mode == Mode::Color {
            ui.cursor = Cursor::Cross;
            if body.pressed || ui.key(VK_RETURN, "") {
                if let Some(i) = self.img.wait() {
                    COLOR.set(Some((self.req.color_for, Some(i.pixel(m.x as i32, m.y as i32).alpha(1.0)))));
                }
                self.done = true;
                ui.close = true;
            }
            return;
        }

        if self.pick {
            self.hover = if body.hover || body.held { self.windows.iter().position(|w| w.rect.contains(m)) } else { None };
            ui.cursor = Cursor::Arrow;
            if body.clicked {
                if let Some(i) = self.hover {
                    let r = self.windows[i].rect.intersect(&all);
                    match self.mode {
                        Mode::Record | Mode::Scrolling => (self.sel, self.pick) = (Some(r), false),
                        Mode::Ocr | Mode::Timer => {
                            self.sel = Some(r);
                            self.finish_area(ui, self.mode);
                        }
                        _ => self.finish_window(ui, i),
                    }
                }
            }
            return;
        }

        if body.pressed {
            self.before = self.sel;
            self.drag = match self.sel {
                Some(r) if grip != 0 => Drag::Resize(grip, m, r),
                Some(r) if self.adjustable() && r.contains(m) => Drag::Move(m, r),
                _ => Drag::New(m),
            };
        }
        if body.held {
            self.drag_to(ui, m, &all);
        }
        if body.released {
            let was = std::mem::replace(&mut self.drag, Drag::None);
            let tiny = ui.drag_total().len() < 4.0;
            if let Drag::New(_) = was {
                if tiny {
                    self.sel = if self.adjustable() { self.before } else { None };
                } else if !self.adjustable() {
                    self.finish_area(ui, self.mode);
                }
            }
        }
        if body.double && self.mode == Mode::AllInOne && self.sel.is_some_and(|r| r.contains(m)) {
            self.finish_area(ui, Mode::Area);
        }
        self.last_mouse = m;

        let g = if let Drag::Resize(g, ..) = self.drag { g } else { grip };
        ui.cursor = match (self.drag, g) {
            (Drag::New(_), _) | (_, 0) if !(self.adjustable() && self.sel.is_some_and(|r| r.contains(m)) && self.drag == Drag::None) => {
                if matches!(self.drag, Drag::Move(..)) {
                    Cursor::Move
                } else {
                    Cursor::Cross
                }
            }
            (_, 0) => Cursor::Move,
            (_, 1 | 4) => Cursor::SizeWE,
            (_, 2 | 8) => Cursor::SizeNS,
            (_, 3 | 12) => Cursor::SizeNWSE,
            _ => Cursor::SizeNESW,
        };
    }

    fn drag_to(&mut self, ui: &Ui, m: Pt, all: &Rect) {
        match self.drag {
            Drag::New(mut a) => {
                if ui.i.space {
                    a = a + (m - self.last_mouse);
                    self.drag = Drag::New(a);
                }
                // Shift gives a square.
                let ratio = self.ratio.or(ui.i.shift.then_some((1.0, 1.0)));
                let mut r = drawn(a, m, ratio, ui.i.alt, all);
                if ratio.is_none() && !ui.i.alt && !ui.i.space {
                    let g = if m.x < a.x { 1 } else { 4 } | if m.y < a.y { 2 } else { 8 };
                    self.snap(ui, &mut r, g, m);
                }
                self.sel = Some(r.intersect(all));
            }
            Drag::Move(p, r) => {
                let mut d = m - p;
                if ui.i.shift {
                    if d.x.abs() > d.y.abs() {
                        d.y = 0.0
                    } else {
                        d.x = 0.0
                    }
                }
                self.sel = Some(r.offset(d.x, d.y).clamp_into(all));
            }
            Drag::Resize(g, p, r) => {
                let d = m - p;
                let mut n = r;
                if g & 1 != 0 {
                    n.l += d.x;
                }
                if g & 2 != 0 {
                    n.t += d.y;
                }
                if g & 4 != 0 {
                    n.r += d.x;
                }
                if g & 8 != 0 {
                    n.b += d.y;
                }
                if ui.i.alt {
                    if g & 5 != 0 {
                        let x = if g & 1 != 0 { -d.x } else { d.x };
                        n.l = r.l - x;
                        n.r = r.r + x;
                    }
                    if g & 10 != 0 {
                        let y = if g & 2 != 0 { -d.y } else { d.y };
                        n.t = r.t - y;
                        n.b = r.b + y;
                    }
                }
                let ratio = self.ratio.or(if ui.i.shift { Some((r.w(), r.h())) } else { None });
                if ratio.is_none() && !ui.i.alt {
                    self.snap(ui, &mut n, g, m);
                }
                if let Some(q) = ratio {
                    n = resized(r, n.norm(), g, q, ui.i.alt, all);
                }
                let n = n.norm().intersect(all);
                if n.w() >= 2.0 && n.h() >= 2.0 {
                    self.sel = Some(n);
                }
            }
            Drag::None => {}
        }
    }

    /// Moves the edges in `g` to a window edge or a screen edge that is very near. Ctrl stops this.
    fn snap(&self, ui: &Ui, r: &mut Rect, g: u8, m: Pt) {
        if !self.adjustable() || ui.i.ctrl {
            return;
        }
        let near = 7.0 * self.monitor(m).1;
        // An edge counts only where no other window covers it.
        let free = |i: usize, p: Pt| self.windows.iter().position(|w| w.rect.inset(-1.0).contains(p)) == Some(i);
        let find = |v: f32, vertical: bool| {
            let screens = self.mons.iter().flat_map(|(q, _)| if vertical { [q.l, q.r] } else { [q.t, q.b] });
            let windows = self.windows.iter().enumerate().flat_map(|(i, w)| {
                let q = w.rect;
                let edges = if vertical {
                    [(q.l, pt(q.l, m.y)), (q.r, pt(q.r - 1.0, m.y))]
                } else {
                    [(q.t, pt(m.x, q.t)), (q.b, pt(m.x, q.b - 1.0))]
                };
                edges.map(|(e, p)| if free(i, p) { e } else { f32::NAN })
            });
            let d = |e: &f32| (e - v).abs();
            screens.chain(windows).filter(|e| d(e) <= near).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap_or(v)
        };
        if g & 1 != 0 {
            r.l = find(r.l, true);
        }
        if g & 4 != 0 {
            r.r = find(r.r, true);
        }
        if g & 2 != 0 {
            r.t = find(r.t, false);
        }
        if g & 8 != 0 {
            r.b = find(r.b, false);
        }
    }

    // --- Keys ---

    fn keys(&mut self, ui: &mut Ui, body: &Resp) {
        if ui.m.focus.is_some() {
            return;
        }
        if ui.key(VK_ESCAPE, "") {
            if self.pick && self.mode != Mode::Window {
                self.pick = false;
            } else {
                self.done = true;
                ui.close = true;
            }
        }
        if body.rclicked {
            self.done = true;
            ui.close = true;
        }
        if ui.key(VK_SPACE, "") && self.drag == Drag::None && self.mode != Mode::Color {
            let first = ui.i.keys.iter().any(|k| k.vk == VK_SPACE.0 && !k.repeat);
            if first {
                self.pick = !self.pick;
                self.hover = None;
            }
        }
        if ui.key(VK_RETURN, "") && self.sel.is_some() {
            match self.mode {
                Mode::AllInOne => self.finish_area(ui, Mode::Area),
                Mode::Record => self.start_recording(ui, record::Kind::Video),
                m => self.finish_area(ui, m),
            }
        }
        if self.mode == Mode::Record && self.sel.is_some() {
            if ui.key(VK_RETURN, "a") {
                self.start_recording(ui, record::Kind::Gif);
            }
            if ui.key(VK_RETURN, "s") {
                self.start_recording(ui, record::Kind::Studio);
            }
        }
        if self.mode == Mode::AllInOne {
            if let Some(n) = AIO.iter().position(|i| ui.key_ch(i.3, "")) {
                self.pick = false;
                return self.start_mode(ui, n);
            }
            if ui.key_ch('C', "c") && self.sel.is_some() {
                self.req.action = Some("copy".into());
                self.finish_area(ui, Mode::Area);
            }
        } else if ui.key_ch('F', "") && self.adjustable() {
            self.ratio = None;
            self.sel = Some(self.monitor(ui.i.mouse).0);
        }
        const ARROWS: [(VIRTUAL_KEY, f32, f32); 4] =
            [(VK_LEFT, -1.0, 0.0), (VK_RIGHT, 1.0, 0.0), (VK_UP, 0.0, -1.0), (VK_DOWN, 0.0, 1.0)];
        // Without a finished selection, the arrow keys move the pointer.
        if !self.pick && (!self.adjustable() || self.sel.is_none() || self.drag != Drag::None) {
            for (vk, dx, dy) in ARROWS {
                let far = ui.i.keys.iter().filter(|q| q.vk == vk.0).map(|q| if q.ctrl { 10.0 } else { 1.0 }).sum::<f32>();
                if far > 0.0 {
                    let h = ui.win;
                    ui.defer(move || window::nudge_pointer(h, pt(dx * far, dy * far)));
                }
            }
            return;
        }
        // Arrow keys move the selection. With Ctrl they move the right and lower edges.
        if let Some(r) = self.sel.filter(|_| self.adjustable()) {
            let all = self.all;
            for (vk, dx, dy) in ARROWS {
                for (md, k, size) in [("", 1.0, false), ("s", 10.0, false), ("c", 1.0, true), ("cs", 10.0, true)] {
                    if ui.key(vk, md) {
                        let n = if let (true, Some((w, h))) = (size, self.ratio) {
                            let nw = if dx != 0.0 { r.w() + dx * k } else { (r.h() + dy * k) * w / h };
                            let q = within(pt(nw.max(8.0), nw.max(8.0) * h / w), pt(all.r - r.l, all.b - r.t));
                            rect(r.l, r.t, q.x, q.y)
                        } else if size {
                            Rect { r: (r.r + dx * k).max(r.l + 2.0), b: (r.b + dy * k).max(r.t + 2.0), ..r }.intersect(&all)
                        } else {
                            r.offset(dx * k, dy * k).clamp_into(&all)
                        };
                        self.sel = Some(n);
                    }
                }
            }
        }
    }

    // --- Drawing ---

    fn draw(&mut self, ui: &mut Ui) {
        let c = ui.c;
        let full = self.all;
        if let Some(img) = self.img.now().filter(|_| !self.live()) {
            c.image_pixels(img, full);
        }
        if self.img.got.get().is_some() {
            let first = self.focused.is_none();
            let t = *self.focused.get_or_insert_with(Instant::now);
            // Another app can keep the keyboard or take it back. Without the keyboard, Esc
            // does not close the overlay. Thus the overlay tries again for some time.
            if t.elapsed().as_secs_f32() < 1.5 && !crate::testing::headless() {
                ui.wake_in(0.05);
                ui.defer(move || {
                    if let Some(w) = window::find::<Select>().filter(|_| first || !app::in_front()) {
                        app::force_foreground(w.hwnd);
                    }
                });
            }
        }
        let k = self.monitor(ui.i.mouse).1;
        let veil = ui.anim_from(id("veil"), 0.0, if self.adjustable() && !self.pick { 0.5 } else { 0.0 }, 16.0);
        match self.sel.filter(|_| !self.pick) {
            Some(r) if self.adjustable() => {
                let d = rgba(0, veil);
                c.fill(Rect { b: r.t, ..full }, d);
                c.fill(Rect { t: r.b, ..full }, d);
                c.fill(Rect { l: 0.0, t: r.t, r: r.l, b: r.b }, d);
                c.fill(Rect { l: r.r, t: r.t, r: full.r, b: r.b }, d);
                let k = self.monitor(r.center()).1;
                c.stroke(r.inset(-0.5), 1.0, rgba(0xffffff, 0.55));
                if !matches!(self.drag, Drag::New(_)) {
                    handles(c, r, k);
                }
            }
            Some(r) => {
                c.fill(r, rgba(0x969696, 0.2));
                c.stroke(r.inset(-1.5), 1.0, rgba(0, 0.28));
                c.stroke(r.inset(-0.5), 1.0, rgba(0xffffff, 0.92));
            }
            None => {
                if veil > 0.0 {
                    c.fill(full, rgba(0, veil));
                }
            }
        }

        if self.pick {
            self.draw_pick(ui, k);
        } else {
            let s = settings::get();
            let color = self.mode == Mode::Color;
            let lines = !color && (s.crosshair == "on" || (s.crosshair == "key" && ui.i.ctrl));
            let free = !self.adjustable() || self.sel.is_none();
            if lines && free && ui.i.inside {
                let m = pt(ui.i.mouse.x.floor() + 0.5, ui.i.mouse.y.floor() + 0.5);
                for (off, col) in [(1.0, rgba(0, 0.35)), (0.0, rgba(0xffffff, 0.75))] {
                    c.line_flat(pt(full.l, m.y + off), pt(full.r, m.y + off), 1.0, col);
                    c.line_flat(pt(m.x + off, full.t), pt(m.x + off, full.b), 1.0, col);
                }
            }
            let dragging = self.drag != Drag::None;
            let img = self.img.now().filter(|_| (s.magnifier || color) && free && ui.i.inside);
            if let Some(img) = img {
                self.draw_magnifier(ui, k, img);
            } else if dragging && !matches!(self.drag, Drag::Move(..)) && !self.adjustable() {
                if let Some(r) = self.sel {
                    let t = format!("{} × {}", r.w() as i32, r.h() as i32);
                    label(ui, &t, ui.i.mouse, k, full);
                }
            }
        }
    }

    fn draw_pick(&mut self, ui: &mut Ui, k: f32) {
        let c = ui.c;
        let Some(i) = self.hover else { return };
        let (r, app, title) = {
            let w = &self.windows[i];
            (w.rect.intersect(&self.all), w.app.clone(), w.title.clone())
        };
        let key = |n: &str| id(n) ^ 0x71;
        let a = Rect {
            l: ui.anim(key("l"), r.l, 30.0),
            t: ui.anim(key("t"), r.t, 30.0),
            r: ui.anim(key("r"), r.r, 30.0),
            b: ui.anim(key("b"), r.b, 30.0),
        };
        let rad = 8.0 * k;
        c.fill_round(a, rad, ui.th.accent.alpha(0.3));
        c.stroke_round(a.inset(-k), rad + k, 2.0 * k, ui.th.accent);
        let name = if title.is_empty() { app.clone() } else { title };
        let name: String = if name.chars().count() > 60 { name.chars().take(58).chain("…".chars()).collect() } else { name };
        ui.scaled(k, |ui| {
            let a = a.scale(1.0 / k);
            let st = ts(14.0, Color::WHITE).w(600).center();
            let size = format!("{} × {}", r.w() as i32, r.h() as i32);
            let s2 = ts(12.0, rgba(0xffffff, 0.7)).center();
            let w = ui.c.measure(&name, &st, 0.0).0.max(ui.c.measure(&size, &s2, 0.0).0) + 32.0;
            let b = Rect::centered(a.center(), w, 50.0).round();
            glass::panel(ui.c, b, PANEL_RADIUS, None);
            ui.c.text(&name, Rect { t: b.t + 7.0, b: b.t + 27.0, ..b }, &st);
            ui.c.text(&size, Rect { t: b.t + 25.0, b: b.b - 5.0, ..b }, &s2);
        });
    }

    fn draw_magnifier(&self, ui: &mut Ui, k: f32, img: &Image) {
        const CELLS: i32 = 17;
        let c = ui.c;
        let m = pt(ui.i.mouse.x.floor(), ui.i.mouse.y.floor());
        let z = (8.0 * k).round();
        let size = CELLS as f32 * z;
        let info = 44.0 * k;
        let mon = self.monitor(m).0;
        let mut o = pt(m.x + 22.0 * k, m.y + 22.0 * k);
        if o.x + size + 8.0 > mon.r {
            o.x = m.x - 22.0 * k - size;
        }
        if o.y + size + info + 8.0 > mon.b {
            o.y = m.y - 22.0 * k - size - info;
        }
        let r = rect(o.x.round(), o.y.round(), size, size);
        let rad = PANEL_RADIUS * k;
        let whole = Rect { b: r.b + info, ..r };
        c.shadow(whole, rad, 22.0 * k, 6.0 * k, rgba(0, 0.4));
        let half = CELLS / 2;
        c.clip_round(whole, rad, || {
            c.fill(whole, rgb(0x2c2c2c));
            for y in 0..CELLS {
                for x in 0..CELLS {
                    let (px, py) = (m.x as i32 + x - half, m.y as i32 + y - half);
                    let inside = px >= 0 && py >= 0 && px < img.w as i32 && py < img.h as i32;
                    let col = if inside { img.pixel(px, py) } else { rgb(0x101010) };
                    c.fill(rect(r.l + x as f32 * z, r.t + y as f32 * z, z, z), col);
                }
            }
            for i in 1..CELLS {
                let p = i as f32 * z;
                c.fill(rect(r.l + p, r.t, 1.0, size), rgba(0x808080, 0.16));
                c.fill(rect(r.l, r.t + p, size, 1.0), rgba(0x808080, 0.16));
            }
            let mid = half as f32 * z;
            c.fill(rect(r.l + mid, r.t, z, mid), ui.th.accent.alpha(0.25));
            c.fill(rect(r.l + mid, r.t + mid + z, z, mid), ui.th.accent.alpha(0.25));
            c.fill(rect(r.l, r.t + mid, mid, z), ui.th.accent.alpha(0.25));
            c.fill(rect(r.l + mid + z, r.t + mid, mid, z), ui.th.accent.alpha(0.25));
            c.stroke(rect(r.l + mid, r.t + mid, z, z), k.max(1.0) * 1.5, Color::WHITE);
        });
        c.hairline_round(whole, rad, rgba(0xffffff, 0.22));
        let col = img.pixel(m.x as i32, m.y as i32);
        let line = match self.sel.filter(|_| self.drag != Drag::None) {
            Some(s) => format!("{} × {}", s.w() as i32, s.h() as i32),
            None => format!("X {}   Y {}", (m.x + self.org.x) as i32, (m.y + self.org.y) as i32),
        };
        let row = |n: f32| rect(r.l + 12.0 * k, r.b + 5.0 * k + n * 17.0 * k, size - 24.0 * k, 17.0 * k);
        c.text(&line, row(0.0), &ts(12.0 * k, rgba(0xffffff, 0.92)).w(600));
        let r1 = row(1.0);
        c.fill_round(rect(r1.l, r1.center().y - 5.0 * k, 10.0 * k, 10.0 * k), 2.0 * k, col);
        c.hairline_round(rect(r1.l, r1.center().y - 5.0 * k, 10.0 * k, 10.0 * k), 2.0 * k, rgba(0xffffff, 0.3));
        c.text(&col.hex(), Rect { l: r1.l + 16.0 * k, ..r1 }, &ts(12.0 * k, rgba(0xffffff, 0.65)));
        if ui.key_ch('C', "") {
            let h = col.hex();
            ui.defer(move || {
                crate::clipboard::copy_text(&h);
                toast::show("pipette", tr("Color copied"), &h);
            });
        }
    }

    // --- Panels ---

    /// Finds the best place for a panel of the given size next to the selection.
    fn place(&self, w: f32, h: f32, inside_first: bool) -> (Rect, f32) {
        let at = self.sel.map_or(self.last_mouse, |r| r.center());
        let (mon, k) = self.monitor(at);
        let (pw, ph, gap) = (w * k, h * k, 16.0 * k);
        let area = mon.inset(12.0 * k);
        let Some(r) = self.sel else {
            return (rect(mon.center().x - pw / 2.0, mon.b - ph - 110.0 * k, pw, ph).round(), k);
        };
        let x = r.center().x - pw / 2.0;
        let fits_inside = r.w() > pw + 40.0 * k && r.h() > ph + 40.0 * k;
        let p = if inside_first && fits_inside {
            Rect::centered(r.center(), pw, ph)
        } else if r.b + gap + ph <= area.b {
            rect(x, r.b + gap, pw, ph)
        } else if r.t - gap - ph >= area.t {
            rect(x, r.t - gap - ph, pw, ph)
        } else if r.r + gap + pw <= area.r {
            rect(r.r + gap, r.center().y - ph / 2.0, pw, ph)
        } else if r.l - gap - pw >= area.l {
            rect(r.l - gap - pw, r.center().y - ph / 2.0, pw, ph)
        } else {
            rect(x, r.b - ph - gap, pw, ph)
        };
        (p.clamp_into(&area).round(), k)
    }

    fn size_fields(&mut self, ui: &mut Ui, at: Rect, fw: f32) {
        let sel = self.sel.unwrap_or_default();
        let vals = [sel.w(), sel.h()];
        let mut changed = None;
        for i in 0..2 {
            let wid = idn("size", i);
            let r = rect(at.l + i as f32 * (fw + 20.0), at.center().y - 13.0, fw, 26.0);
            if ui.m.focus != Some(wid) {
                self.fields[i] = format!("{}", vals[i] as i32);
            }
            let st = ts(14.0, rgba(0xffffff, 0.95)).w(600).center();
            ui.name_next([tr("Width"), tr("Height")][i]);
            let (_, submit, focus) = ui.text_field(wid, r, &mut self.fields[i], "", Some(st));
            if submit || (focus && ui.key(VK_TAB, "")) {
                changed = self.fields[i].trim().parse::<f32>().ok().map(|v| (i, v));
                if submit {
                    ui.m.focus = None;
                }
            }
            if focus && ui.i.keys.iter().any(|k| k.vk == VK_UP.0 || k.vk == VK_DOWN.0) {
                let up = ui.i.keys.iter().any(|k| k.vk == VK_UP.0);
                let step = if ui.i.shift { 10.0 } else { 1.0 };
                changed = Some((i, vals[i] + if up { step } else { -step }));
                self.fields[i] = format!("{}", (vals[i] + if up { step } else { -step }) as i32);
            }
        }
        ui.c.text("×", rect(at.l + fw, at.t, 20.0, at.h()), &ts(14.0, rgba(0xffffff, 0.5)).center());
        if let Some((i, v)) = changed {
            let (mut w, mut h) = (vals[0], vals[1]);
            if i == 0 {
                w = v;
                if let Some((a, b)) = self.ratio {
                    h = (w * b / a).round();
                }
            } else {
                h = v;
                if let Some((a, b)) = self.ratio {
                    w = (h * a / b).round();
                }
            }
            self.set_size(w, h);
        }
    }

    fn set_size(&mut self, w: f32, h: f32) {
        let all = self.all;
        let c = self.sel.map_or(self.last_mouse, |r| r.center());
        let q = if self.ratio.is_some() {
            let k = (8.0 / w.max(0.1)).max(8.0 / h.max(0.1)).max(1.0);
            within(pt(w, h) * k, pt(all.w(), all.h()))
        } else {
            pt(w.clamp(8.0, all.w()), h.clamp(8.0, all.h()))
        };
        self.sel = Some(rect((c.x - q.x / 2.0).round(), (c.y - q.y / 2.0).round(), q.x, q.y).clamp_into(&all));
    }

    const CROPS: [(&'static str, f32, f32); 17] = [
        (en("Freeform"), 0.0, 0.0),
        ("", 0.0, 0.0),
        ("1:1", 1.0, 1.0),
        ("4:3", 4.0, 3.0),
        ("3:2", 3.0, 2.0),
        ("16:9", 16.0, 9.0),
        ("16:10", 16.0, 10.0),
        ("9:16", 9.0, 16.0),
        ("5:4", 5.0, 4.0),
        ("4:5", 4.0, 5.0),
        ("", 0.0, 0.0),
        ("640 × 480", 640.0, 480.0),
        ("1280 × 720", 1280.0, 720.0),
        ("1920 × 1080", 1920.0, 1080.0),
        ("1080 × 1080", 1080.0, 1080.0),
        ("1080 × 1920", 1080.0, 1920.0),
        ("2560 × 1440", 2560.0, 1440.0),
    ];

    fn crop_menu(&mut self, ui: &mut Ui, r: Rect, chevron: bool) {
        let wid = id("crop");
        let o = ui.interact(wid, r);
        let on = self.ratio.is_some();
        cell_hover(ui, r, &o);
        let col = if on { ui.th.accent } else { rgba(0xffffff, 0.72 + 0.28 * o.h) };
        if chevron {
            ui.c.icon("crop", rect(r.l + 8.0, r.t, 20.0, r.h()), 18.0, col);
            ui.c.icon("chevron-down", rect(r.l + 30.0, r.t, 14.0, r.h()), 12.0, col.alpha(0.8));
        } else {
            ui.c.icon("crop", r, 20.0, col);
        }
        ui.tooltip(&o, r, tr("Aspect ratio and size"));
        if o.pressed {
            let items = Self::CROPS
                .iter()
                .enumerate()
                .map(|(i, (n, a, b))| {
                    if n.is_empty() {
                        return MenuItem::sep();
                    }
                    let now = match self.ratio {
                        None => i == 0,
                        Some(q) => i < 10 && q == (*a, *b),
                    };
                    MenuItem::new(tr(n)).pick(now)
                })
                .collect();
            ui.open_menu(wid, r, items, 130.0);
        }
        if let Some(n) = ui.menu_pick(wid) {
            let (_, a, b) = Self::CROPS[n];
            match n {
                0 => self.ratio = None,
                1..=9 => {
                    self.ratio = Some((a, b));
                    let s = self.sel.unwrap_or(Rect::centered(self.last_mouse, 800.0, 600.0));
                    let q = s.fit(a, b);
                    self.set_size(q.w().round(), q.h().round());
                }
                _ => {
                    self.ratio = None;
                    self.set_size(a, b);
                }
            }
        }
    }

    fn aio_bar(&mut self, ui: &mut Ui) {
        // Some languages have longer names.
        let widths = AIO.map(|i| i.2.max(ui.c.measure(tr(i.1), &ts(12.0, Color::WHITE), 0.0).0.ceil() + 14.0));
        let inner: f32 = widths.iter().sum::<f32>() + 2.0 * 9.0 + 10.0;
        let h = 62.0;
        let (w1, w2) = (inner, 214.0);
        let (p, k) = self.place(w1 + 18.0 + w2, h, false);
        let img = self.img.now().cloned();
        let back = self.all.scale(1.0 / k);
        let mut act = None;
        ui.popover(p, |ui| {
            ui.scaled(k, |ui| {
                let p = p.scale(1.0 / k);
                let a = ui.anim_from(id("bar"), 0.0, 1.0, 14.0);
                let p = p.offset(0.0, (1.0 - a) * 10.0);
                let bar = rect(p.l, p.t, w1, h);
                glass::panel(ui.c, bar, PANEL_RADIUS, img.as_ref().map(|i| (i, back)));
                let mut x = bar.l + 5.0;
                for (i, (icon, name, _, key)) in AIO.iter().enumerate() {
                    let w = widths[i];
                    if i == 5 || i == 6 {
                        ui.c.fill(rect(x + 4.0, bar.t + 11.0, 1.0, h - 22.0), rgba(0xffffff, 0.1));
                        x += 9.0;
                    }
                    let r = rect(x, bar.t + 5.0, w, h - 10.0);
                    x += w;
                    let o = ui.interact(idn("aio", i), r);
                    ui.c.fill_round(r, RADIUS, press(&o));
                    let col = rgba(0xffffff, 0.97);
                    let at = Rect { b: r.t + 31.0, t: r.t + 4.0, ..r };
                    if *name == "OCR" {
                        ui.c.text("Aa", at, &ts(17.0, col).w(600).center());
                    } else {
                        ui.c.icon(icon, at, 19.0, col);
                    }
                    ui.c.text(tr(name), Rect { t: r.t + 29.0, b: r.b - 3.0, ..r }, &ts(12.0, rgba(0xffffff, 0.62 + 0.3 * o.h)).center());
                    if o.hover {
                        ui.cursor = Cursor::Arrow;
                    }
                    ui.tooltip(&o, Rect { t: bar.t, b: bar.b, ..r }, &format!("{}\t{key}", tr(AIO_TIPS[i])));
                    if o.clicked {
                        act = Some(i);
                    }
                }
                let b2 = rect(bar.r + 18.0, p.t, w2, h);
                glass::panel(ui.c, b2, PANEL_RADIUS, img.as_ref().map(|i| (i, back)));
                self.size_fields(ui, Rect { l: b2.l + 16.0, ..b2 }, 54.0);
                ui.c.fill(rect(b2.r - 63.0, b2.t + 11.0, 1.0, h - 22.0), rgba(0xffffff, 0.1));
                self.crop_menu(ui, rect(b2.r - 57.0, b2.t + 10.0, 50.0, h - 20.0), true);
            });
        });
        if let Some(n) = act {
            self.start_mode(ui, n);
        }
    }

    /// Runs the item `n` of the All-In-One bar.
    fn start_mode(&mut self, ui: &mut Ui, n: usize) {
        match n {
            0 => self.finish_area(ui, Mode::Area),
            1 => {
                self.sel = Some(self.monitor(self.sel.map_or(ui.i.mouse, |r| r.center())).0);
                self.finish_area(ui, Mode::Area);
            }
            2 => {
                self.pick = true;
                self.hover = None;
            }
            3 => self.mode = Mode::Scrolling,
            4 => self.finish_area(ui, Mode::Timer),
            5 => self.finish_area(ui, Mode::Ocr),
            _ => self.mode = Mode::Record,
        }
        ui.animating = true;
    }

    fn scroll_bar(&mut self, ui: &mut Ui) {
        let label = tr("Start Capture");
        let w = render_width(ui.c, label);
        let (p, k) = self.place(w, 34.0, false);
        let mut go = false;
        ui.popover(p, |ui| {
            ui.scaled(k, |ui| {
                go = glass::pill(ui, id("scroll"), p.scale(1.0 / k), Some("arrow-down"), label, true).clicked;
            });
        });
        if go {
            self.finish_area(ui, Mode::Scrolling);
        }
    }

    fn rec_panel(&mut self, ui: &mut Ui) {
        const W: f32 = 304.0;
        const H: f32 = 98.0 + 12.0 + 98.0 + 12.0 + 50.0;
        let (p, k) = self.place(W, H, true);
        let img = self.img.now().cloned();
        let back = self.all.scale(1.0 / k);
        let mut kind = None;
        ui.popover(p, |ui| {
            ui.scaled(k, |ui| {
                let p = p.scale(1.0 / k);
                let a = ui.anim_from(id("rec"), 0.0, 1.0, 14.0);
                let p = p.offset(0.0, (1.0 - a) * 10.0);
                let b1 = rect(p.l, p.t, W, 98.0);
                glass::panel(ui.c, b1, PANEL_RADIUS, img.as_ref().map(|i| (i, back)));
                self.rec_options(ui, b1);

                let b2 = rect(p.l, b1.b + 12.0, W, 98.0);
                glass::panel(ui.c, b2, PANEL_RADIUS, img.as_ref().map(|i| (i, back)));
                let line = rgba(0xffffff, 0.09);
                ui.c.fill(rect(b2.l, b2.t + 48.5, W, 1.0), line);
                let rows = [
                    ("f-gif", tr("Record GIF"), "Alt", record::Kind::Gif, rect(b2.l, b2.t, W, 49.0)),
                    ("f-video", tr("Record Video"), "", record::Kind::Video, rect(b2.l, b2.t + 49.0, W, 49.0)),
                ];
                let b3 = rect(p.l, b2.b + 12.0, W, 50.0);
                glass::panel(ui.c, b3, PANEL_RADIUS, img.as_ref().map(|i| (i, back)));
                for (i, (icon, name, key, kd, r)) in rows.into_iter().enumerate() {
                    let o = ui.interact(idn("rec", i), r);
                    ui.node(o.id, r, Role::Button, name);
                    let hr = r.inset2(4.0, 4.0);
                    ui.c.fill_round(hr, RADIUS, press(&o));
                    ui.c.icon(icon, rect(r.l + 16.0, r.t, 26.0, r.h()), 24.0, Color::WHITE);
                    ui.c.text(name, Rect { l: r.l + 54.0, ..r }, &ts(14.0, rgba(0xffffff, 0.97)).w(600));
                    ui.c.icon("corner-down-left", rect(r.r - 38.0, r.t, 20.0, r.h()), 15.0, rgba(0xffffff, 0.5));
                    if !key.is_empty() {
                        ui.c.text(key, Rect { r: r.r - 42.0, ..r }, &ts(12.0, rgba(0xffffff, 0.5)).right());
                    }
                    if o.clicked {
                        kind = Some(kd);
                    }
                }
                let o = ui.interact(id("studio"), b3);
                ui.node(o.id, b3, Role::Button, tr("Record in Studio Mode"));
                ui.c.fill_round(b3.inset(4.0), RADIUS, press(&o));
                ui.c.icon("f-clapper", rect(b3.l + 16.0, b3.t, 26.0, b3.h()), 22.0, Color::WHITE);
                ui.c.text(tr("Record in Studio Mode"), Rect { l: b3.l + 54.0, ..b3 }, &ts(14.0, rgba(0xffffff, 0.97)).w(600));
                let q = Rect::centered(pt(b3.r - 27.0, b3.center().y), 20.0, 20.0);
                // The question mark lies on top of the button and only shows the explanation.
                let help = ui.interact(id("studio-help"), q.inset(-7.0));
                ui.c.circle(q.center(), 10.0, rgba(0xffffff, 0.2 + 0.2 * help.h));
                ui.c.text("?", q, &ts(12.0, rgba(0xffffff, 0.9)).w(600).center());
                ui.explain(&help, q, tr("Zooms, smooth cursor, background, sound and cuts after the recording\tShift+Enter"));
                if o.clicked {
                    kind = Some(record::Kind::Studio);
                }
                if p.inset(0.0).contains(ui.i.mouse) && ui.cursor != Cursor::IBeam {
                    ui.cursor = Cursor::Arrow;
                }
            });
        });
        if let Some(kd) = kind {
            self.start_recording(ui, kd);
        }
    }

    fn rec_options(&mut self, ui: &mut Ui, b: Rect) {
        let s = settings::get();
        let line = rgba(0xffffff, 0.09);
        let cw = b.w() / 5.0;
        ui.c.fill(rect(b.l, b.t + 48.5, b.w(), 1.0), line);
        ui.c.fill(rect(b.l + cw, b.t, 1.0, 98.0), line);
        ui.c.fill(rect(b.r - cw, b.t, 1.0, 98.0), line);
        for i in 2..4 {
            ui.c.fill(rect(b.l + cw * i as f32, b.t + 49.0, 1.0, 49.0), line);
        }
        let top = |i: f32, n: f32| rect(b.l + cw * i, b.t, cw * n, 48.0);
        // Settings.
        let r = top(0.0, 1.0);
        let o = ui.interact(id("opts"), r);
        cell_hover(ui, r, &o);
        ui.c.icon("sliders-horizontal", r, 19.0, rgba(0xffffff, 0.75 + 0.25 * o.h));
        ui.tooltip(&o, r, tr("Recording settings"));
        if o.pressed {
            let i = MenuItem::new;
            let mut items = vec![MenuItem::header(tr("Frame rate"))];
            items.extend(record::FRAME_RATES.iter().map(|n| i(&format!("{n} fps")).pick(s.rec_fps == *n)));
            items.extend([
                MenuItem::sep(),
                i(tr("Show cursor")).check(s.rec_cursor),
                i(tr("Show recording controls")).check(s.rec_controls),
                i(tr("Dim the screen outside the area")).check(s.rec_dim),
                i(tr("Countdown before the start")).check(s.rec_countdown),
                i(tr("Remember the last selection")).check(s.rec_remember),
                MenuItem::sep(),
                i(tr("All Recording Settings...")).icon("settings"),
            ]);
            ui.open_menu(id("opts"), r, items, 0.0);
        }
        // The first entry is the header. A line follows the frame rates.
        let rates = record::FRAME_RATES.len();
        match ui.menu_pick(id("opts")) {
            Some(n) if (1..=rates).contains(&n) => settings::update(|s| s.rec_fps = record::FRAME_RATES[n - 1]),
            Some(n) => match n - rates {
                2 => settings::update(|s| s.rec_cursor = !s.rec_cursor),
                3 => settings::update(|s| s.rec_controls = !s.rec_controls),
                4 => settings::update(|s| s.rec_dim = !s.rec_dim),
                5 => settings::update(|s| s.rec_countdown = !s.rec_countdown),
                6 => settings::update(|s| s.rec_remember = !s.rec_remember),
                _ => {
                    ui.close = true;
                    ui.defer(|| crate::prefs::open("recording"));
                }
            },
            None => {}
        }
        // Size.
        let r = top(1.0, 3.0);
        self.size_fields(ui, Rect { l: r.l + 11.0, ..r }, 54.0);
        let f = Rect::centered(pt(r.r - 22.0, r.center().y), 26.0, 26.0);
        let o = ui.interact(id("full"), f);
        ui.c.icon("maximize", f, 17.0, rgba(0xffffff, 0.55 + 0.45 * o.h));
        ui.tooltip(&o, f, tr("Record the complete screen\tF"));
        if o.clicked {
            let (m, _) = self.monitor(self.sel.map_or(self.last_mouse, |r| r.center()));
            self.ratio = None;
            self.sel = Some(m);
        }
        self.crop_menu(ui, top(4.0, 1.0), false);

        // Sources and overlays.
        let cell = |i: usize| rect(b.l + cw * i as f32, b.t + 49.0, cw, 49.0);
        let r = cell(0);
        let on = !s.rec_mic.is_empty();
        if source(ui, id("mic"), r, if on { "mic" } else { "mic-off" }, on, tr("Microphone")).pressed {
            let mut items = vec![MenuItem::new(tr("Do not record the microphone")).pick(!on), MenuItem::sep()];
            let list = record::audio::microphones();
            items.push(MenuItem::new(tr("Default microphone")).pick(s.rec_mic == "default").enable(!list.is_empty()));
            items.extend(list.iter().map(|(i, n)| MenuItem::new(n).pick(*i == s.rec_mic)));
            ui.open_menu(id("mic"), r, items, 200.0);
        }
        if let Some(n) = ui.menu_pick(id("mic")) {
            let list = record::audio::microphones();
            let v = match n {
                0 => String::new(),
                2 => "default".into(),
                _ => list.get(n - 3).map(|x| x.0.clone()).unwrap_or_default(),
            };
            settings::update(|s| s.rec_mic = v);
        }
        let r = cell(1);
        if source(ui, id("sys"), r, if s.rec_sys_audio { "volume-2" } else { "volume-x" }, s.rec_sys_audio, tr("Computer audio")).clicked {
            settings::update(|s| s.rec_sys_audio = !s.rec_sys_audio);
        }
        let r = cell(2);
        let on = !s.rec_camera.is_empty();
        if source(ui, id("cam"), r, if on { "video" } else { "video-off" }, on, tr("Camera")).pressed {
            let list = record::camera::list();
            let mut items = vec![MenuItem::new(tr("Do not record the camera")).pick(!on), MenuItem::sep()];
            if list.is_empty() {
                items.push(MenuItem::new(tr("No camera found")).enable(false));
            }
            items.extend(list.iter().map(|(i, n)| MenuItem::new(n).pick(*i == s.rec_camera)));
            ui.open_menu(id("cam"), r, items, 200.0);
        }
        if let Some(n) = ui.menu_pick(id("cam")) {
            let list = record::camera::list();
            let v = if n < 2 { String::new() } else { list.get(n - 2).map(|x| x.0.clone()).unwrap_or_default() };
            settings::update(|s| s.rec_camera = v);
        }
        if source(ui, id("clicks"), cell(3), "mouse-pointer-click", s.rec_clicks, tr("Highlight mouse clicks")).clicked {
            settings::update(|s| s.rec_clicks = !s.rec_clicks);
        }
        if source(ui, id("keys"), cell(4), "keyboard", s.rec_keys, tr("Show keystrokes")).clicked {
            settings::update(|s| s.rec_keys = !s.rec_keys);
        }
    }
}

/// Makes a size smaller until it fits into `room`. The ratio of its sides stays the same.
fn within(size: Pt, room: Pt) -> Pt {
    let k = (room.x.max(0.0) / size.x.max(0.1)).min(room.y.max(0.0) / size.y.max(0.1)).min(1.0);
    pt((size.x * k).round(), (size.y * k).round())
}

/// The area between the start of a drag and the pointer. With `alt`, the start is the center.
fn drawn(a: Pt, m: Pt, ratio: Option<(f32, f32)>, alt: bool, all: &Rect) -> Rect {
    // The pointer stops one pixel before the right and lower edge of the screen.
    let edge = |v: f32, end: f32| if v >= end - 1.0 { end } else { v };
    let d = pt(edge(m.x, all.r), edge(m.y, all.b)) - a;
    let mut size = pt(d.x.abs(), d.y.abs());
    if let Some((w, h)) = ratio {
        let (left, right, up, down) = (a.x - all.l, all.r - a.x, a.y - all.t, all.b - a.y);
        let room = if alt {
            pt(left.min(right), up.min(down))
        } else {
            pt(if d.x < 0.0 { left } else { right }, if d.y < 0.0 { up } else { down })
        };
        let long = size.x.max(size.y * w / h);
        size = within(pt(long, long * h / w), room);
    }
    if alt {
        return Rect { l: a.x - size.x, t: a.y - size.y, r: a.x + size.x, b: a.y + size.y };
    }
    Rect::from_pts(a, a + pt(size.x * d.x.signum(), size.y * d.y.signum()))
}

/// Gives the area `n` the ratio. `g` contains the edges of the old area `r` that move, and the
/// other edges stay. With `alt`, the center stays.
fn resized(r: Rect, n: Rect, g: u8, (w, h): (f32, f32), alt: bool, all: &Rect) -> Rect {
    let (nw, nh) = (n.w().max(8.0), n.h().max(8.0));
    let wide = g & 5 != 0 && (g & 10 == 0 || nw / nh > w / h);
    let size = if wide { pt(nw, nw * h / w) } else { pt(nh * w / h, nh) };
    if alt {
        let c = r.center();
        let q = within(size, pt((c.x - all.l).min(all.r - c.x), (c.y - all.t).min(all.b - c.y)) * 2.0);
        return rect((c.x - q.x / 2.0).round(), (c.y - q.y / 2.0).round(), q.x, q.y);
    }
    let (left, up) = (g & 1 != 0, g & 2 != 0);
    let q = within(size, pt(if left { r.r - all.l } else { all.r - r.l }, if up { r.b - all.t } else { all.b - r.t }));
    rect(if left { r.r - q.x } else { r.l }, if up { r.b - q.y } else { r.t }, q.x, q.y)
}

fn render_width(c: &Canvas, s: &str) -> f32 {
    glass::pill_width(c, true, s)
}

/// The fill of a button without a border: lighter below the pointer, darker while it is pressed.
fn press(o: &Resp) -> Color {
    rgba(0xffffff, 0.08 * o.h - 0.03 * o.p.min(o.h))
}

fn cell_hover(ui: &Ui, r: Rect, o: &Resp) {
    ui.c.fill_round(r.inset2(5.0, 5.0), RADIUS, press(o));
}

/// An on/off cell of the recording panel.
fn source(ui: &mut Ui, wid: Id, r: Rect, icon: &'static str, on: bool, tip: &str) -> Resp {
    let o = ui.interact(wid, r);
    let t = ui.anim(wid ^ 0x99, if on { 1.0 } else { 0.0 }, 20.0);
    ui.c.fill_round(r.inset(6.0), RADIUS, rgba(0xffffff, 0.08 * o.h.max(o.p) + 0.08 * t));
    ui.c.icon(icon, r, 20.0, rgba(0xffffff, 0.45 + 0.2 * o.h).mix(Color::WHITE, t));
    let state = if on { tr("On") } else { tr("Off") };
    ui.tooltip(&o, r, &format!("{tip}: {state}"));
    o
}

/// White corner brackets and edge bars around an adjustable selection.
fn handles(c: &Canvas, r: Rect, k: f32) {
    let t = (3.0 * k).round();
    let len = (16.0 * k).min(r.w() / 4.0).min(r.h() / 4.0).max(t);
    let w = Color::WHITE;
    let o = r.inset(-t);
    let sh = rgba(0, 0.35);
    let bar = |r: Rect| {
        c.fill(r.inset(-0.75), sh);
    };
    let corners = [
        (rect(o.l, o.t, len, t), rect(o.l, o.t, t, len)),
        (rect(o.r - len, o.t, len, t), rect(o.r - t, o.t, t, len)),
        (rect(o.l, o.b - t, len, t), rect(o.l, o.b - len, t, len)),
        (rect(o.r - len, o.b - t, len, t), rect(o.r - t, o.b - len, t, len)),
    ];
    let m = r.center();
    let mut edges = vec![];
    if r.w() > 90.0 * k {
        edges.push(rect((m.x - len / 2.0).round(), o.t, len, t));
        edges.push(rect((m.x - len / 2.0).round(), o.b - t, len, t));
    }
    if r.h() > 90.0 * k {
        edges.push(rect(o.l, (m.y - len / 2.0).round(), t, len));
        edges.push(rect(o.r - t, (m.y - len / 2.0).round(), t, len));
    }
    for (a, b) in &corners {
        bar(*a);
        bar(*b);
    }
    edges.iter().for_each(|e| bar(*e));
    for (a, b) in &corners {
        c.fill(*a, w);
        c.fill(*b, w);
    }
    edges.iter().for_each(|e| c.fill(*e, w));
}

/// A small text label next to the pointer.
fn label(ui: &Ui, text: &str, at: Pt, k: f32, all: Rect) {
    let st = ts(12.0 * k, rgba(0xffffff, 0.96)).w(600).center();
    let (w, _) = ui.c.measure(text, &st, 0.0);
    let r = rect(at.x + 14.0 * k, at.y + 14.0 * k, w + 16.0 * k, 24.0 * k).clamp_into(&all.inset(4.0)).round();
    ui.c.fill_round(r, RADIUS * k, rgba(0x202020, 0.86));
    ui.c.text(text, r, &st);
}

impl View for Select {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, _w: &Win, e: window::Event) -> bool {
        if let (window::Event::Destroyed, Mode::Color) = (e, self.mode) {
            let h = self.req.color_for;
            COLOR.with(|c| {
                c.borrow_mut().get_or_insert((h, None));
            });
            if let Some(w) = window::get(h) {
                w.show();
                w.invalidate();
            }
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        if self.done {
            ui.close = true;
            return;
        }
        if self.mode == Mode::AllInOne && self.sel.is_none() && self.drag == Drag::None {
            // A centered start area makes all buttons usable at once.
            let m = self.monitor(ui.i.mouse).0;
            self.sel = Some(Rect::centered(m.center(), m.w() * 0.5, m.h() * 0.5).round());
        }
        let body = ui.interact(id("canvas"), ui.size);
        self.mouse(ui, &body);
        self.keys(ui, &body);
        self.draw(ui);
        if self.done {
            return;
        }
        let idle = self.drag == Drag::None;
        if !self.pick && self.adjustable() {
            if self.sel.is_none() && idle {
                let (m, k) = self.monitor(ui.i.mouse);
                let text = match self.mode {
                    Mode::Scrolling => tr("Drag to capture the scrolling part of the screen."),
                    _ => tr("Drag to select the area to record. Press Space to select a window."),
                };
                let a = ui.anim_from(id("hint"), 0.0, 1.0, 14.0);
                ui.scaled(k, |ui| glass::hint(ui, m.scale(1.0 / k).center(), text, a));
            } else if self.sel.is_some() && !matches!(self.drag, Drag::New(_)) {
                match self.mode {
                    Mode::AllInOne => self.aio_bar(ui),
                    Mode::Scrolling => self.scroll_bar(ui),
                    _ => self.rec_panel(ui),
                }
            }
        }
        if self.pick && self.hover.is_none() {
            let (m, k) = self.monitor(ui.i.mouse);
            ui.scaled(k, |ui| glass::hint(ui, m.scale(1.0 / k).center(), tr("Click a window to select it."), 1.0));
        }
    }
}

/// Captures a window. A background from the settings goes behind the window. `copy` is the part
/// of a screen copy with the window. It comes first with `copied`, and else only after an error.
fn capture_window(w: WindowInfo, scr: Rect, copy: Option<Image>, copied: bool, action: Option<String>, held: Held) {
    let _keep = app::KeepAlive::new();
    let scale = window::monitor_at(scr.center()).scale;
    let live = if copied && copy.is_some() { Err(windows::core::Error::empty()) } else { capture::window(w.hwnd) };
    let img = match live {
        Ok(i) => i,
        Err(e) => {
            if !copied {
                crate::log!("window capture: {e}");
            }
            match copy.or_else(|| capture::screen(scr, false).ok()) {
                Some(i) => i,
                None => return toast::error(tr("The window could not be captured"), &e.to_string()),
            }
        }
    };
    let bg = crate::annotate::window_look(&img, scale, held.plain);
    let img = crate::annotate::round_window(&img, scale);
    shot::deliver(Shot { img, app: w.app, title: w.title, scale, rect: None, bg, held }, action.as_deref());
}

/// Captures a complete monitor at once.
pub fn capture_fullscreen(at: Pt, frozen: Option<Frozen>, action: Option<String>) {
    let m = window::monitor_at(at);
    let img = match frozen {
        Some(f) => f.img.wait().map(|i| i.crop(m.rect.offset(-f.rect.l, -f.rect.t))),
        None => capture::screen(m.rect, settings::get().shot_cursor).ok(),
    };
    match img {
        Some(img) => {
            let (app, title) = (tr("Screen").into(), tr("Fullscreen").into());
            let s = Shot { img, app, title, scale: m.scale, rect: Some(m.rect), bg: Default::default(), held: Default::default() };
            shot::deliver(s, action.as_deref())
        }
        None => no_access(),
    }
}

fn no_access() {
    toast::error(tr("The screen could not be captured"), tr("Windows did not give access to the screen content."));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ratio_stays_at_the_edge_of_the_screen() {
        let all = rect(0.0, 0.0, 2880.0, 1620.0);
        let wide = Some((16.0, 9.0));
        let ratio = |r: Rect| r.w() / r.h();
        let inside = |r: Rect| r.l >= all.l && r.t >= all.t && r.r <= all.r && r.b <= all.b;
        let r = drawn(pt(2000.0, 1450.0), pt(2600.0, 1610.0), wide, false, &all);
        assert_eq!((r.l, r.t, r.w(), r.h()), (2000.0, 1450.0, 302.0, 170.0));
        for (a, m) in [((2700.0, 200.0), (2879.0, 900.0)), ((300.0, 300.0), (0.0, 0.0)), ((100.0, 800.0), (700.0, 0.0))] {
            for alt in [false, true] {
                let r = drawn(pt(a.0, a.1), pt(m.0, m.1), wide, alt, &all);
                assert!(inside(r) && (ratio(r) - 16.0 / 9.0).abs() < 0.02, "{r:?}");
            }
        }
        // Without a ratio, the pointer selects the last pixel of the screen.
        let r = drawn(pt(100.0, 100.0), pt(2879.0, 1619.0), None, false, &all);
        assert_eq!((r.r, r.b), (2880.0, 1620.0));

        let old = rect(1000.0, 1000.0, 320.0, 180.0);
        for g in [1, 2, 4, 8, 3, 6, 9, 12] {
            for alt in [false, true] {
                let r = resized(old, rect(200.0, 200.0, 2600.0, 1400.0), g, (16.0, 9.0), alt, &all);
                assert!(inside(r) && (ratio(r) - 16.0 / 9.0).abs() < 0.02, "{g} {alt} {r:?}");
            }
        }
    }
}
