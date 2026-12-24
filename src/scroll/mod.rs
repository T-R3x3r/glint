//! Scrolling capture: the user scrolls the content of an area and the app joins the pictures.

mod stitch;

use crate::capture::{window_app, window_title};
use crate::gfx::*;
use crate::lang::tr;
use crate::record::bar::Dim;
use crate::record::engine::Eye;
use crate::shot::{self, Shot};
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{app, testing, toast, util};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stitch::{Axis, Step, Stitch};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The space around the content of each small window, for the shadows.
const PAD: f32 = 16.0;
const PILL_H: f32 = 30.0;
/// The short side of the preview picture.
const SIDE: f32 = 132.0;

const AUTO_OFF: u32 = 0;
const AUTO_DOWN: u32 = 1;
const AUTO_RIGHT: u32 = 2;

/// The state that the worker thread and the windows use together.
#[derive(Default)]
struct Shared {
    quit: AtomicBool,
    /// The user wants the result.
    done: AtomicBool,
    auto: AtomicU32,
    /// The user scrolled too fast.
    lost: AtomicBool,
    moved: AtomicBool,
    full: AtomicBool,
    preview: Mutex<Option<(Image, Axis)>>,
}

struct Session {
    sh: Arc<Shared>,
    windows: Vec<isize>,
    _dim: Option<Dim>,
    _keep: app::KeepAlive,
}

thread_local! {
    static RUN: RefCell<Option<Session>> = const { RefCell::new(None) };
}

pub fn active() -> bool {
    RUN.with(|r| r.borrow().is_some())
}

/// Starts the capture of the area `r` in screen pixels.
pub fn start(r: Rect, action: Option<String>) {
    if active() {
        return;
    }
    let m = window::monitor_at(r.center());
    let r = r.intersect(&m.rect).round();
    if r.w() < 40.0 || r.h() < 40.0 {
        return toast::error(tr("The area is too small"), tr("Select a larger part of the window."));
    }
    let k = m.scale;
    // The dark window comes first, so that all other windows are above it.
    let full = r == m.rect;
    let dim = (!testing::headless() && !full).then(|| Dim::new(r, true, k));
    let sh = Arc::new(Shared::default());
    let mut windows = vec![];
    let mut add = |title: &str, r: Rect, through: bool, part: Part| {
        let o = Opts { title: title.into(), exclude: true, click_through: through, ..Opts::popup(r.round()) };
        match window::open(o, Box::new(Hud { sh: sh.clone(), part })) {
            Ok(w) => windows.push(w.hwnd.0 as isize),
            Err(e) => crate::log!("scrolling capture: {e}"),
        }
    };

    // The preview grows upward on the left side of the area, or on the side with free space.
    let (side, gap, p) = (SIDE * k, 24.0 * k, PAD * k);
    let bottom = r.b.min(m.work.b - 8.0 * k);
    let top = m.work.t + 8.0 * k;
    let x = if r.l - gap - side >= m.rect.l + 8.0 * k {
        r.l - gap - side
    } else if r.r + gap + side <= m.rect.r - 8.0 * k {
        r.r + gap
    } else {
        r.l + 16.0 * k
    };
    add("Glint Scroll Preview", Rect { l: x, t: top, r: x + side, b: bottom }.inset(-p), true, Part::Preview { area: r });

    let (bw, bh) = (300.0 * k, (PILL_H + 50.0) * k);
    let below = r.b + 12.0 * k;
    let inside = below + PILL_H * k > m.work.b;
    let y = if inside { r.b.min(m.work.b) - (PILL_H + 14.0) * k } else { below };
    let bar = rect(r.center().x - bw / 2.0, y, bw, bh);
    add("Glint Scroll Buttons", bar.inset(-p), false, Part::Buttons);

    let up = if inside { (PILL_H + 26.0) * k } else { 0.0 };
    let aw = 124.0 * k;
    let auto = rect(r.center().x - aw / 2.0, r.b.min(m.work.b) - up - (PILL_H + 12.0) * k, aw, PILL_H * k);
    if r.w() > aw + 20.0 * k && r.h() > 120.0 * k {
        add("Glint Auto-Scroll", auto.inset(-p), false, Part::Auto(AUTO_DOWN));
        let (sw, sh) = (PILL_H * k, 52.0 * k);
        let right = rect(r.r - sw - 12.0 * k, r.center().y - sh / 2.0, sw, sh);
        add("Glint Auto-Scroll Right", right.inset(-p), false, Part::Auto(AUTO_RIGHT));
    }
    let keys = !testing::headless();
    if let Some(w) = windows.get(1).and_then(|h| window::get(*h)).filter(|_| keys) {
        unsafe {
            let _ = RegisterHotKey(Some(w.hwnd), 1, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
            let _ = RegisterHotKey(Some(w.hwnd), 2, HOT_KEY_MODIFIERS(0), VK_RETURN.0 as u32);
        }
    }

    // The window below the area gives the name of the picture.
    let at = POINT { x: r.center().x as i32, y: r.center().y as i32 };
    let target = unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) };
    let (name, title) = if testing::headless() { (String::new(), "Page".into()) } else { (window_app(target), window_title(target)) };
    let max = ((bottom - top) as usize, r.w() as usize);
    let sh2 = sh.clone();
    std::thread::spawn(move || {
        util::com_thread();
        let img = match work(&sh2, r, side as usize, max) {
            Ok(i) => i,
            Err(e) => {
                crate::log!("scrolling capture: {e}");
                None
            }
        };
        app::post(move || {
            // The windows must be closed before the result appears.
            RUN.with(|r| r.borrow_mut().take());
            if let Some(img) = img {
                shot::deliver(Shot { img, app: name, title, scale: k, rect: None, bg: Default::default(), held: Default::default() }, action.as_deref());
            }
        });
    });
    RUN.with(|r| *r.borrow_mut() = Some(Session { sh, windows, _dim: dim, _keep: app::KeepAlive::new() }));
}

impl Drop for Session {
    fn drop(&mut self) {
        self.sh.quit.store(true, Relaxed);
        self.windows.iter().filter_map(|h| window::get(*h)).for_each(|w| w.close());
    }
}

/// Stops the capture. With `keep`, the result becomes a normal screenshot.
fn finish(keep: bool) {
    RUN.with(|r| {
        if let Some(s) = r.borrow().as_ref() {
            s.sh.done.store(keep, Relaxed);
            s.sh.quit.store(true, Relaxed);
        }
    });
}

fn refresh() {
    let list = RUN.with(|r| r.borrow().as_ref().map(|s| s.windows.clone()).unwrap_or_default());
    list.iter().filter_map(|h| window::get(*h)).for_each(|w| w.invalidate());
}

/// Reads the area until the user stops the capture. Returns the joined picture.
fn work(sh: &Shared, area: Rect, side: usize, max: (usize, usize)) -> windows::core::Result<Option<Image>> {
    let g = Gfx::new()?;
    let c = Canvas::new(&g)?;
    let (w, h) = (area.w() as u32, area.h() as u32);
    let target = c.target_bitmap(w, h)?;
    let mut eye = Eye::open(&g, area, 60, false);
    let mut st: Option<Stitch> = None;
    let mut auto = Auto::new(area);
    let mut shown = Instant::now();
    let mut stale = true;
    while !sh.quit.load(Relaxed) {
        let changed = eye.update(&c, area) || testing::fake_scroll().is_some();
        if changed || st.is_none() {
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            c.begin(&target, 1.0);
            c.clear(Color::BLACK);
            match testing::fake_scroll() {
                Some((page, at)) => c.image_pixels(page, page.rect().offset(-at.0, -at.1)),
                None => eye.draw(&c, area, w as f32, h as f32),
            }
            c.end()?;
            c.read_back(&target, w, h, &mut px)?;
            let step = match &mut st {
                Some(s) => s.push(px),
                None => {
                    st = Some(Stitch::new(w, h, px));
                    Step::Moved
                }
            };
            match step {
                Step::Moved => {
                    stale = true;
                    auto.moved = Instant::now();
                    if st.as_ref().is_some_and(|s| s.axis().is_some()) {
                        sh.moved.store(true, Relaxed);
                    }
                }
                Step::Full
                    if !sh.full.swap(true, Relaxed) => {
                        sh.auto.store(AUTO_OFF, Relaxed);
                        app::post(|| toast::show("info", tr("The picture has the maximum size"), tr("Click Done to use it.")));
                    }
                _ => {}
            }
            let lost = step == Step::Lost;
            if sh.lost.swap(lost, Relaxed) != lost {
                app::post(refresh);
            }
        }
        if stale && shown.elapsed().as_millis() > 90 {
            if let Some(s) = &st {
                let axis = s.axis().unwrap_or(Axis::Vertical);
                let max = if axis == Axis::Vertical { max.0 } else { max.1 };
                *sh.preview.lock().unwrap() = Some((s.preview(side, max), axis));
                app::post(refresh);
            }
            stale = false;
            shown = Instant::now();
        }
        auto.tick(sh);
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(st.filter(|_| sh.done.load(Relaxed)).map(|s| s.finish()))
}

/// Turns the mouse wheel in regular steps. The app below the pointer gets these events.
struct Auto {
    area: Rect,
    next: Instant,
    /// The time of the last movement.
    moved: Instant,
    on: bool,
}

impl Auto {
    fn new(area: Rect) -> Auto {
        Auto { area, next: Instant::now(), moved: Instant::now(), on: false }
    }
    fn tick(&mut self, sh: &Shared) {
        let mode = sh.auto.load(Relaxed);
        if mode == AUTO_OFF {
            self.on = false;
            return;
        }
        let now = Instant::now();
        if !self.on {
            self.on = true;
            self.moved = now;
            self.next = now + Duration::from_millis(180);
        }
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let away = !testing::headless() && !self.area.contains(pt(p.x as f32, p.y as f32));
        // The content does not move at its end.
        let end = now.duration_since(self.moved) > Duration::from_millis(1300);
        if away || end {
            sh.auto.store(AUTO_OFF, Relaxed);
            app::post(refresh);
            return;
        }
        if now < self.next || sh.lost.load(Relaxed) {
            return;
        }
        self.next = now + Duration::from_millis(70);
        if testing::headless() {
            testing::scroll_by(if mode == AUTO_DOWN { (0.0, 90.0) } else { (90.0, 0.0) });
            return;
        }
        // A small area needs small steps, otherwise two pictures have no common part.
        let size = if mode == AUTO_DOWN { self.area.h() } else { self.area.w() };
        let step = if size < 420.0 { 40 } else { 120 };
        let (flags, step) = if mode == AUTO_DOWN { (MOUSEEVENTF_WHEEL, -step) } else { (MOUSEEVENTF_HWHEEL, step) };
        let mi = MOUSEINPUT { mouseData: step as u32, dwFlags: flags, ..Default::default() };
        let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
        unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
    }
}

enum Part {
    Preview { area: Rect },
    Buttons,
    Auto(u32),
}

struct Hud {
    sh: Arc<Shared>,
    part: Part,
}

impl View for Hud {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let (Event::Destroyed, Part::Buttons) = (e, &self.part) {
            unsafe {
                let _ = UnregisterHotKey(Some(HWND(w.hwnd.0)), 1);
                let _ = UnregisterHotKey(Some(HWND(w.hwnd.0)), 2);
            }
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        match self.part {
            Part::Preview { area } => self.preview(ui, area),
            Part::Buttons => self.buttons(ui),
            Part::Auto(mode) => self.auto(ui, mode),
        }
    }
}

impl Hud {
    fn preview(&mut self, ui: &mut Ui, area: Rect) {
        let Some((img, axis)) = self.sh.preview.lock().unwrap().clone() else { return };
        let s = ui.c.px_scale();
        let r = ui.size.inset(PAD);
        let (w, h) = (img.w as f32 / s, img.h as f32 / s);
        if axis == Axis::Horizontal && ui.size.w() < area.w() / s {
            // The strip for a horizontal movement needs a wide window above the area.
            let win = ui.win;
            let p = PAD * s;
            let m = window::monitor_at(area.center());
            let side = SIDE * s;
            let gap = 16.0 * s;
            let t = if area.t - gap - side > m.work.t { area.t - gap - side } else { area.t + gap };
            let new = Rect { l: area.l, t, r: area.r, b: t + side }.inset(-p).round();
            ui.defer(move || {
                if let Some(w) = window::get(win) {
                    w.set_rect(new);
                }
            });
            return;
        }
        let q = if axis == Axis::Vertical { rect(r.r - w, r.b - h, w, h) } else { rect(r.l, r.b - h, w, h) };
        ui.c.shadow(q, 6.0, 16.0, 4.0, rgba(0, 0.4));
        ui.c.image_round(&img, q, 6.0, 1.0);
        ui.c.hairline_round(q, 6.0, rgba(0, 0.35));
        ui.c.hairline_round(q.inset(-1.0 / s), 6.5, rgba(0xffffff, 0.25));
    }

    fn buttons(&mut self, ui: &mut Ui) {
        let t = ui.anim_from(id("in"), 0.0, 1.0, 18.0);
        let r = ui.size.inset(PAD);
        let (a, b) = (glass::pill_width(ui.c, true, tr("Cancel")), glass::pill_width(ui.c, true, tr("Done")));
        let x = r.center().x - (a + b + 12.0) / 2.0;
        let y = r.t + 5.0 * (1.0 - t);
        let esc = ui.key(VK_ESCAPE, "");
        if glass::pill(ui, id("cancel"), rect(x, y, a, PILL_H), Some("x"), tr("Cancel"), false).clicked || esc {
            ui.defer(|| finish(false));
        }
        let enter = ui.key(VK_RETURN, "");
        if glass::pill(ui, id("done"), rect(x + a + 12.0, y, b, PILL_H), Some("check"), tr("Done"), true).clicked || enter {
            ui.defer(|| finish(true));
        }
        let lost = ui.anim(id("lost"), if self.sh.lost.load(Relaxed) { 1.0 } else { 0.0 }, 16.0);
        if lost > 0.01 {
            glass::hint(ui, pt(r.center().x, y + PILL_H + 30.0), tr("Too fast. Scroll back a little."), lost);
        }
    }

    fn auto(&mut self, ui: &mut Ui, mode: u32) {
        // The buttons are in the way after the user starts to scroll.
        let busy = self.sh.auto.load(Relaxed) != AUTO_OFF || self.sh.moved.load(Relaxed);
        let t = ui.anim_from(id("in"), 0.0, if busy { 0.0 } else { 1.0 }, 16.0);
        let win = ui.win;
        if busy && t < 0.01 {
            ui.defer(move || {
                if let Some(w) = window::get(win) {
                    w.hide();
                }
            });
            return;
        }
        let r = ui.size.inset(PAD);
        let c = ui.c;
        let mut hit = false;
        c.opacity(t, || {
            if mode == AUTO_DOWN {
                hit = glass::pill(ui, id("auto"), r, Some("f-play"), tr("Auto-Scroll"), true).clicked;
            } else {
                let o = ui.interact(id("auto"), r);
                ui.node(id("auto"), r, Role::Button, tr("Auto-Scroll to the Right"));
                ui.c.shadow(r, RADIUS, 12.0, 3.0, rgba(0, 0.35));
                ui.c.fill_round(r, RADIUS, rgba(0x2c2c2c, 0.97).mix(rgb(0x3a3a3a), o.h));
                ui.c.hairline_round(r, RADIUS, rgba(0xffffff, 0.12));
                ui.c.icon("arrow-right", r, 15.0, Color::WHITE);
                hit = o.clicked;
            }
        });
        if hit {
            self.sh.auto.store(mode, Relaxed);
            // The wheel events must reach the app below the button.
            ui.defer(move || {
                if let Some(w) = window::get(win) {
                    w.hide();
                }
                refresh();
            });
        }
    }
}
