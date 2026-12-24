//! The windows of a running recording: the dimmed surroundings, the control bar, the
//! camera picture and the live view of clicks and keys. None of them appears in the video.

use super::engine::{Config, Shared, PAUSE, WAIT};
use super::events::{click_view, keys_view};
use super::paint::{self, ClickStyle, KeyStyle};
use super::{discard, restart, stop, toggle_pause};
use crate::gfx::*;
use crate::lang::{en, tr};
use crate::ui::window::{self, Event, Monitor, Opts, View, Win};
use crate::ui::*;
use crate::{settings, testing, util};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const PAD: f32 = 26.0;
const BAR_H: f32 = 44.0;

/// All windows of one recording. They close with this value.
pub struct Windows {
    list: Vec<isize>,
    _dim: Option<Dim>,
}

impl Windows {
    pub fn open(cfg: &Config, sh: &Arc<Shared>, m: &Monitor) -> Windows {
        let s = settings::get();
        let k = m.scale;
        // The dark window comes first, so that all other windows are above it.
        let full = window::monitors().iter().any(|m| cfg.area.inset(-1.0).intersect(&m.rect) == m.rect);
        let dim = (!testing::headless() && !full).then(|| Dim::new(cfg.area, s.rec_dim, k));
        let mut list = vec![];
        let mut add = |o: Opts, v: Box<dyn View>| match window::open(o, v) {
            Ok(w) => list.push(w.hwnd.0 as isize),
            Err(e) => crate::log!("recording window: {e}"),
        };
        let popup = |t: &str, r: Rect| Opts { title: t.into(), exclude: true, ..Opts::popup(r) };
        if !cfg.camera.is_empty() {
            let r = camera_place(cfg.area, k, s.cam_size, &cfg.cam_shape);
            *sh.cam_rect.lock().unwrap() = Some(r);
            let p = (CAM_PAD * k).round();
            let v = Cam { sh: sh.clone(), shape: cfg.cam_shape.clone(), flip: cfg.cam_flip, area: cfg.area, grab: None, size: s.cam_size, full: false, small: r };
            add(popup("Glint Camera", r.inset(-p)), Box::new(v));
        }
        if let Some((style, all)) = cfg.keys {
            // The strip in which the label appears.
            let h = (cfg.area.h() * 0.45).min(190.0 * k).round();
            let mut r = cfg.area;
            if style.pos == 3 {
                r.b = r.t + h;
            } else {
                r.t = r.b - h;
            }
            let v = Keys { sh: sh.clone(), style, all };
            add(Opts { click_through: true, ..popup("Glint Keys", r) }, Box::new(v));
        }
        if let Some((style, anim)) = cfg.clicks {
            let q = (150.0 * k).round();
            let v = Clicks { sh: sh.clone(), style, anim, area: cfg.area, at: -1.0 };
            add(Opts { click_through: true, ..popup("Glint Clicks", rect(cfg.area.l, cfg.area.t, q, q)) }, Box::new(v));
        }
        if s.rec_controls {
            let w = if cfg.mic.is_empty() { 212.0 } else { 252.0 };
            let (pw, ph) = ((w + PAD * 2.0) * k, (BAR_H + PAD * 2.0) * k);
            let gap = 12.0 * k;
            let x = cfg.area.center().x - pw / 2.0;
            let inner = PAD * k;
            let below = cfg.area.b + gap - inner;
            let above = cfg.area.t - gap - ph + inner;
            let y = if below + ph - inner <= m.work.b {
                below
            } else if above + inner >= m.work.t {
                above
            } else {
                cfg.area.b.min(m.work.b) - ph + inner - 22.0 * k
            };
            let r = rect(x, y, pw, ph).clamp_into(&m.rect.inset(-inner)).round();
            let v = Bar { sh: sh.clone(), mic: !cfg.mic.is_empty(), grab: None };
            add(popup("Glint Recording", r), Box::new(v));
        }
        Windows { list, _dim: dim }
    }
}
impl Drop for Windows {
    fn drop(&mut self) {
        self.list.iter().filter_map(|h| window::get(*h)).for_each(|w| w.close());
    }
}

pub fn invalidate() {
    if let Some(w) = window::find::<Bar>() {
        w.invalidate();
    }
}

// --- Dimmed surroundings ---

/// Two click-through windows with a hole: a dark one and a thin light frame.
pub(crate) struct Dim(Vec<HWND>);

unsafe extern "system" fn plain_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(h, msg, wp, lp)
}

impl Dim {
    pub fn new(area: Rect, dark: bool, scale: f32) -> Dim {
        let class = w!("GlintDim");
        let mut v = vec![];
        unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default();
            for (name, color) in [(w!("GlintDim"), 0u32), (w!("GlintFrame"), 0x00ff_ffff)] {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(plain_proc),
                    hInstance: inst,
                    lpszClassName: PCWSTR(name.0),
                    hbrBackground: CreateSolidBrush(COLORREF(color)),
                    ..Default::default()
                };
                RegisterClassW(&wc);
            }
            let line = (1.5 * scale).round().max(1.0);
            let frame = area.inset(-line);
            let all = window::virtual_screen();
            let mut make = |class: PCWSTR, r: Rect, hole: Rect, alpha: u8| {
                let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
                let (x, y, w, h) = (r.l as i32, r.t as i32, r.w() as i32, r.h() as i32);
                let Ok(hw) = CreateWindowExW(ex, class, w!(""), WS_POPUP, x, y, w, h, None, None, Some(inst), None) else { return };
                let _ = SetLayeredWindowAttributes(hw, COLORREF(0), alpha, LWA_ALPHA);
                let outer = CreateRectRgn(0, 0, w, h);
                let inner = CreateRectRgn((hole.l - r.l) as i32, (hole.t - r.t) as i32, (hole.r - r.l) as i32, (hole.b - r.t) as i32);
                CombineRgn(Some(outer), Some(outer), Some(inner), RGN_DIFF);
                let _ = DeleteObject(inner.into());
                SetWindowRgn(hw, Some(outer), false);
                let _ = ShowWindow(hw, SW_SHOWNOACTIVATE);
                v.push(hw);
            };
            if dark {
                make(class, all, frame, 96);
            }
            make(w!("GlintFrame"), frame, area, if dark { 110 } else { 170 });
        }
        Dim(v)
    }
}
impl Drop for Dim {
    fn drop(&mut self) {
        for h in &self.0 {
            unsafe {
                let _ = DestroyWindow(*h);
            }
        }
    }
}

// --- Control bar ---

struct Bar {
    sh: Arc<Shared>,
    mic: bool,
    grab: Option<(Pt, Pt)>,
}

impl View for Bar {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let cmd = self.sh.cmd.load(Ordering::Relaxed);
        let (paused, wait) = (cmd == PAUSE, cmd == WAIT || !self.sh.ready.load(Ordering::Relaxed));
        let t = ui.anim_from(id("in"), 0.0, 1.0, 18.0);
        let r = ui.size.inset(PAD).offset(0.0, 6.0 * (1.0 - t));
        let bar = ui.interact(id("bar"), r);
        glass::panel(ui.c, r, PANEL_RADIUS, None);

        // Stop.
        let time = util::clock(self.sh.secs());
        let s = rect(r.l + 5.0, r.t + 5.0, 88.0, r.h() - 10.0);
        let o = ui.interact(id("stop"), s);
        let red = rgb(0xff453a);
        ui.c.fill_round(s, RADIUS, red.alpha(0.16 + 0.1 * o.h + 0.08 * o.p));
        let m = pt(s.l + 18.0, s.center().y);
        let pulse = if paused || wait { 0.4 } else { 0.75 + 0.25 * (ui.now as f32 * 3.0).sin() };
        if o.h > 0.5 || paused {
            ui.c.fill_round(Rect::centered(m, 11.0, 11.0), 2.0, red);
        } else {
            ui.c.circle(m, 5.5, red.alpha(pulse));
        }
        ui.c.text(&time, Rect { l: m.x + 13.0, ..s }, &ts(14.0, if paused { rgba(0xffffff, 0.55) } else { rgb(0xff6961) }).w(600));
        ui.tooltip(&o, s, tr("Stop Recording"));
        if o.clicked {
            ui.defer(stop);
        }

        let mut x = s.r + 5.0;
        let mut cell = || {
            let q = rect(x, r.t + 6.0, 34.0, r.h() - 12.0);
            x += 38.0;
            q
        };
        if self.mic {
            let q = cell();
            let off = self.sh.mic_muted.load(Ordering::Relaxed);
            let level = f32::from_bits(self.sh.mic_level.load(Ordering::Relaxed));
            if !off {
                let h = (q.h() - 8.0) * (level * 1.6).min(1.0);
                let f = Rect { t: q.b - 4.0 - h, b: q.b - 4.0, ..q.inset2(4.0, 0.0) };
                ui.c.fill_round(f, 3.0, rgba(0x6ccb5f, 0.4));
            }
            let icon = if off { "mic-off" } else { "mic" };
            if ui.icon_button(id("mic"), q, ib(icon, if off { tr("Turn On the Microphone") } else { tr("Mute the Microphone") })).clicked {
                self.sh.mic_muted.store(!off, Ordering::Relaxed);
            }
        }
        let (icon, tip) = if paused { ("play", tr("Resume")) } else { ("pause", tr("Pause")) };
        if ui.icon_button(id("pause"), cell(), ib(icon, tip).on(paused).enabled(!wait)).clicked {
            ui.defer(toggle_pause);
        }
        if ui.icon_button(id("again"), cell(), ib("rotate-ccw", tr("Restart Recording"))).clicked {
            ui.defer(restart);
        }
        if ui.icon_button(id("trash"), cell(), ib("trash-2", tr("Discard Recording"))).clicked {
            ui.defer(discard);
        }

        // The free area moves the bar.
        if bar.pressed {
            if let Some(w) = window::get(ui.win) {
                self.grab = Some((window::cursor_pos(), w.screen_rect().tl()));
            }
        }
        if !bar.held {
            self.grab = None;
        }
        if let (Some((from, at)), true) = (self.grab, bar.held) {
            let h = ui.win;
            ui.defer(move || {
                if let Some(w) = window::get(h) {
                    w.set_pos((at + (window::cursor_pos() - from)).round());
                }
            });
        }
        if wait || (!paused && self.mic) || o.h > 0.0 {
            ui.wake_in(0.05);
        } else if !paused {
            ui.wake_in(0.08);
        }
    }
}

// --- Camera ---

const CAM_PAD: f32 = 34.0;

/// The start position of the camera picture: the lower right corner of the area.
fn camera_place(area: Rect, k: f32, size: f32, shape: &str) -> Rect {
    let h = (110.0 + 220.0 * size) * k;
    let h = h.min(area.h() * 0.7).min(area.w() * 0.7 / paint::camera_ratio(shape));
    let w = h * paint::camera_ratio(shape);
    let m = (22.0 * k).min(area.h() * 0.06);
    rect(area.r - m - w, area.b - m - h, w, h).round()
}

struct Cam {
    sh: Arc<Shared>,
    shape: String,
    flip: bool,
    area: Rect,
    grab: Option<(Pt, Rect)>,
    size: f32,
    /// The picture covers the complete area.
    full: bool,
    /// The place of the small picture.
    small: Rect,
}

impl Cam {
    fn place(&self, ui: &mut Ui, r: Rect) {
        *self.sh.cam_rect.lock().unwrap() = Some(r);
        let (h, p) = (ui.win, (CAM_PAD * ui.c.px_scale()).round());
        ui.defer(move || {
            if let Some(w) = window::get(h) {
                w.set_rect(r.inset(-p));
            }
        });
    }
}

impl View for Cam {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let r = ui.size.inset(CAM_PAD);
        let k = ui.c.px_scale();
        let o = ui.interact(id("cam"), r);
        let frame = self.sh.cam_frame.lock().unwrap().clone();
        match &frame {
            Some(f) => paint::camera(ui.c, f, r, (&self.shape, f32::from_bits(self.sh.cam_full.load(Ordering::Relaxed))), self.flip, 1.0),
            None => {
                let rad = paint::camera_radius(&self.shape, r);
                ui.c.shadow(r, rad, 26.0, 8.0, rgba(0, 0.34));
                ui.c.fill_round(r, rad, rgb(0x2a2a2d));
                ui.c.icon("video", r, 30.0, rgba(0xffffff, 0.4));
            }
        }
        let Some(cur) = *self.sh.cam_rect.lock().unwrap() else { return };
        let full = ui.anim(id("full"), if self.full { 1.0 } else { 0.0 }, 14.0);
        self.sh.cam_full.store(full.to_bits(), Ordering::Relaxed);
        if full > 0.0 {
            let n = self.small.lerp(self.area, full).round();
            if n != cur {
                self.place(ui, n);
            }
        } else {
            self.small = cur;
        }
        if o.pressed && full == 0.0 {
            self.grab = Some((window::cursor_pos(), cur));
        }
        if o.clicked && ui.drag_total().len() < 4.0 {
            self.full = !self.full;
            ui.animating = true;
        }
        if !o.held {
            self.grab = None;
        }
        if let Some((from, at)) = self.grab {
            let d = window::cursor_pos() - from;
            let n = at.offset(d.x, d.y).clamp_into(&self.area.inset(6.0 * k)).round();
            if n != cur {
                self.place(ui, n);
            }
        }
        // The wheel changes the size.
        if o.hover && ui.i.wheel.y != 0.0 && full == 0.0 {
            self.size = (self.size + ui.i.wheel.y * 0.06).clamp(0.0, 1.0);
            let n = camera_place(self.area, k, self.size, &self.shape);
            let n = Rect::centered(cur.center(), n.w(), n.h()).clamp_into(&self.area).round();
            let s = self.size;
            ui.defer(move || {
                settings::update(|c| c.cam_size = s);
            });
            self.place(ui, n);
        }
        const SHAPES: [(&str, &str); 5] =
            [("rounded", en("Rounded")), ("circle", en("Circle")), ("square", en("Square")), ("rect", en("Rectangle")), ("vertical", en("Vertical"))];
        if o.rclicked && full == 0.0 {
            let items = SHAPES.iter().map(|s| MenuItem::new(tr(s.1)).pick(s.0 == self.shape)).collect();
            ui.open_menu(id("shape"), Rect::centered(ui.i.mouse, 1.0, 1.0), items, 130.0);
        }
        if let Some(n) = ui.menu_pick(id("shape")) {
            self.shape = SHAPES[n].0.into();
            *self.sh.cam_shape.lock().unwrap() = self.shape.clone();
            let h = cur.h();
            let n = Rect::centered(cur.center(), h * paint::camera_ratio(&self.shape), h).clamp_into(&self.area).round();
            let s = self.shape.clone();
            ui.defer(move || {
                settings::update(|c| c.cam_shape = s);
            });
            self.place(ui, n);
        }
        ui.tooltip(&o, r, if self.full { tr("Click to make the picture small") } else { tr("Click for full screen. Drag to move. Scroll to change the size. Right-click for the shape.") });
        ui.wake_in(0.03);
    }
}

// --- Live view of keys and clicks ---

struct Keys {
    sh: Arc<Shared>,
    style: KeyStyle,
    all: bool,
}
impl View for Keys {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let t = self.sh.secs() as f32;
        let v = keys_view(&self.sh.keys.lock().unwrap(), t, self.all);
        ui.wake_in(if v.is_some() { 0.016 } else { 0.06 });
        if let Some(v) = v {
            // The strip is a part of the area. The label must have the same place as in the video.
            let area = Rect { t: if self.style.pos == 3 { 0.0 } else { ui.size.b - ui.size.h() / 0.45 }, ..ui.size };
            paint::keys(ui.c, area, &v, &self.style, 1.0);
        }
    }
}

struct Clicks {
    sh: Arc<Shared>,
    style: ClickStyle,
    anim: bool,
    area: Rect,
    /// The time of the click that the window shows.
    at: f32,
}
impl View for Clicks {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, _: &Win, _: Event) -> bool {
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let t = self.sh.secs() as f32;
        let last = self.sh.clicks.lock().unwrap().last().copied();
        let Some((k, v)) = last.and_then(|k| Some((k, click_view(&k, t, self.anim)?))) else {
            ui.wake_in(0.03);
            return;
        };
        if k.t != self.at {
            self.at = k.t;
            let (h, p) = (ui.win, pt(self.area.l + k.x, self.area.t + k.y) - ui.size.center() * ui.c.px_scale());
            ui.defer(move || {
                if let Some(w) = window::get(h) {
                    w.set_pos(p.round());
                }
            });
        }
        paint::click(ui.c, ui.size.center(), &v, &self.style, 1.0);
        ui.wake_in(0.012);
    }
}
