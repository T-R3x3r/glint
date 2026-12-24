//! Captures that stay on top of all windows.

use crate::gfx::*;
use crate::history;
use crate::lang::{self, tr};
use crate::ui::window::{self, Opts, View, Win};
use crate::ui::*;
use crate::{annotate, app, clipboard, files, quick, settings, shot, toast, util};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

struct Pin {
    img: Image,
    path: Option<PathBuf>,
    zoom: f32,
    opacity: f32,
    locked: bool,
    drag_from: Option<(Pt, Rect)>,
    size_from: Option<(Pt, Rect, u8)>,
    /// The size or opacity label stays visible until this time.
    label_until: f64,
    label_opacity: bool,
    closing: bool,
}

/// Pins an image. `at` is the original position on the screen, if it is known.
pub fn open(img: Image, path: Option<PathBuf>, at: Option<Rect>) {
    let m = window::monitor_at(at.map_or(window::cursor_pos(), |r| r.center()));
    let (w, h) = (img.w as f32, img.h as f32);
    let fit = ((m.work.w() * 0.8) / w).min((m.work.h() * 0.8) / h).min(1.0);
    let n = count() as f32;
    let r = match at {
        Some(r) if fit >= 1.0 => rect(r.l, r.t, w, h),
        _ => {
            let c = m.work.center();
            let d = n * 24.0 * m.scale;
            Rect::centered(pt(c.x + d, c.y + d), w * fit, h * fit).round()
        }
    };
    let v = Pin {
        img,
        path,
        zoom: fit,
        opacity: 1.0,
        locked: false,
        drag_from: None,
        size_from: None,
        label_until: 0.0,
        label_opacity: false,
        closing: false,
    };
    let s = settings::get();
    let o = Opts { round: s.pin_round, shadow: Some(s.pin_shadow), click_focus: true, title: "Glint Pin".into(), ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(v)) {
        crate::log!("pin: {e}");
    }
}

/// Uses the new path after the user gave the capture another name.
pub fn renamed(old: &Path, new: &Path) {
    each(|w| {
        w.with::<Pin, _>(|p| {
            if p.path.as_deref() == Some(old) {
                p.path = Some(new.to_path_buf());
            }
        });
    });
}
/// The pins of a changed capture continue to show the old picture. Thus they no longer belong to it.
pub fn separate(path: &Path) {
    each(|w| {
        w.with::<Pin, _>(|p| {
            p.path.take_if(|p| p == path);
        });
    });
}
/// Whether a pin shows the capture in this folder.
pub fn shows(dir: &Path) -> bool {
    window::all().iter().any(|w| w.with::<Pin, _>(|p| p.path.as_ref().is_some_and(|p| p.starts_with(dir))) == Some(true))
}
fn each(f: impl Fn(&Win)) {
    for w in window::all().iter().filter(|w| w.is::<Pin>()) {
        f(w);
    }
}
pub fn close_all() {
    each(|w| w.close());
}
pub fn toggle_all() {
    let any = window::all().iter().any(|w| w.is::<Pin>() && w.visible());
    each(|w| if any { w.hide() } else { w.show() });
}
/// Removes the click-through state from all pins.
pub fn unlock_all() {
    each(|w| {
        w.set_click_through(false);
        w.with::<Pin, _>(|p| p.locked = false);
    });
}
pub fn count() -> usize {
    window::all().iter().filter(|w| w.is::<Pin>()).count()
}

impl Pin {
    /// Changes the size. The point `anchor` (0 to 1 in both directions) keeps its place.
    fn resize(&mut self, win: isize, zoom: f32, anchor: Pt) {
        // A very thin picture needs a larger scale before the user can see it.
        let min = 24.0 / self.img.w.min(self.img.h) as f32;
        let z = zoom.clamp(min, min.max(6.0));
        self.zoom = z;
        let (w, h) = ((self.img.w as f32 * z).round(), (self.img.h as f32 * z).round());
        app::defer(move || {
            if let Some(win) = window::get(win) {
                let r = win.screen_rect();
                win.set_rect(rect(r.l + (r.w() - w) * anchor.x, r.t + (r.h() - h) * anchor.y, w, h));
            }
        });
    }
    fn lock(&mut self, win: isize) {
        self.locked = true;
        app::defer(move || {
            if let Some(w) = window::get(win) {
                w.set_click_through(true);
            }
            toast::show("lock", tr("Pin locked"), tr("Clicks now go to the window below. Unlock it from the tray menu."));
        });
    }
    /// The file of the capture. The user can delete it from the history while the pin is open.
    fn file(&self) -> Option<PathBuf> {
        self.path.clone().filter(|p| p.exists())
    }
    fn save(&self) -> Result<PathBuf, String> {
        if let Some(mut e) = self.path.as_ref().and_then(|p| history::of_file(p)) {
            let r = shot::save_copy(&mut e);
            if r.is_ok() {
                app::defer(move || quick::saved(&e));
            }
            return r;
        }
        let p = util::unique_path(&settings::get().export_path().join(format!("{}.png", shot::next_name("", ""))));
        files::save(&self.img, &p).map(|_| p)
    }

    fn drag(&mut self, ui: &mut Ui, body: &Resp) {
        let win = ui.win;
        let r = ui.size;
        let mouse = window::cursor_pos();
        let m = ui.i.mouse;
        let grip = 14.0f32.min(r.w() / 4.0);
        let near = |x: f32, e: f32| (x - e).abs() < grip;
        let corner = match (near(m.x, r.l), near(m.x, r.r), near(m.y, r.t), near(m.y, r.b)) {
            (true, _, true, _) => Some(0u8),
            (_, true, true, _) => Some(1),
            (_, true, _, true) => Some(2),
            (true, _, _, true) => Some(3),
            _ => None,
        };
        let shown = self.size_from.map(|x| x.2).or(corner.filter(|_| self.drag_from.is_none()));
        if let Some(k) = shown {
            ui.cursor = if k % 2 == 0 { Cursor::SizeNWSE } else { Cursor::SizeNESW };
        }
        if body.pressed {
            let wr = window::get(win).map(|w| w.screen_rect()).unwrap_or_default();
            match corner {
                Some(k) => self.size_from = Some((mouse, wr, k)),
                None => self.drag_from = Some((mouse, wr)),
            }
        }
        if body.held {
            if let Some((p, wr)) = self.drag_from {
                let d = mouse - p;
                ui.defer(move || {
                    if let Some(w) = window::get(win) {
                        w.set_pos(pt(wr.l + d.x, wr.t + d.y));
                    }
                });
            }
            if let Some((p, wr, k)) = self.size_from {
                let d = mouse - p;
                let sx = if k == 0 || k == 3 { -1.0 } else { 1.0 };
                let sy = if k < 2 { -1.0 } else { 1.0 };
                let kx = (wr.w() + d.x * sx) / wr.w();
                let ky = (wr.h() + d.y * sy) / wr.h();
                let z = wr.w() / self.img.w as f32 * kx.max(ky);
                self.resize(win, z, pt(if sx < 0.0 { 1.0 } else { 0.0 }, if sy < 0.0 { 1.0 } else { 0.0 }));
                self.label(ui.now, false);
            }
        }
        if body.released || !ui.i.down {
            self.drag_from = None;
            self.size_from = None;
        }
        if body.double && corner.is_none() {
            self.resize(win, 1.0, pt(0.5, 0.5));
        }
    }
    /// Drags the picture as a file into another app.
    fn drag_out(&mut self, ui: &mut Ui) {
        ui.m.active = None;
        let (win, img, path) = (ui.win, self.img.clone(), self.file());
        ui.defer(move || {
            let p = match path.filter(|p| p.exists()) {
                Some(p) => p,
                None => {
                    let p = app::data_dir().join("Temp").join("Pin.png");
                    if let Err(m) = files::save(&img, &p) {
                        return toast::error(tr("The image could not be created"), &m);
                    }
                    p
                }
            };
            let ok = clipboard::drag_files(win, &[p], &clipboard::drag_preview(&img));
            let keep = util::alt_down();
            if let Some(w) = window::get(win) {
                w.release_mouse();
                if ok && !keep {
                    w.with::<Pin, _>(|p| p.closing = true);
                }
            }
        });
    }
    fn label(&mut self, now: f64, opacity: bool) {
        self.label_until = now + 1.2;
        self.label_opacity = opacity;
    }

    fn overlay(&mut self, ui: &mut Ui, h: f32) {
        let r = ui.size;
        let q = 24.0;
        if chip(ui, id("x"), rect(r.l + 8.0, r.t + 8.0, q, q), "x", tr("Close\tEsc"), h).clicked {
            self.closing = true;
        }
        if chip(ui, id("lock"), rect(r.r - 8.0 - q, r.t + 8.0, q, q), "lock-open", tr("Lock: clicks go to the window below"), h).clicked {
            self.lock(ui.win);
        }
        if r.w() > 90.0 && r.h() > 80.0 {
            let at = Rect::centered(pt(r.center().x, r.b - 8.0 - q / 2.0), 46.0, q);
            let o = chip(ui, id("grip"), at, "grip-horizontal", tr("Drag Me: into another app. Alt keeps the pin."), h);
            if o.held && ui.drag_total().len() > 4.0 {
                self.drag_out(ui);
            }
        }
        if r.w() > 150.0 {
            let show_opacity = self.label_opacity && self.label_until > ui.now;
            let v = if show_opacity { self.opacity } else { self.zoom };
            let text = lang::percent(v * 100.0);
            let st = ts(12.0, rgba(0xffffff, 0.95 * h)).w(600).center();
            let icon = if show_opacity { 16.0 } else { 0.0 };
            let w = ui.c.measure(&text, &st, 0.0).0 + 18.0 + icon;
            let b = Rect::centered(pt(r.center().x, r.t + 8.0 + q / 2.0), w, 22.0);
            ui.c.fill_round(b, RADIUS, rgba(0x202020, 0.8 * h));
            if show_opacity {
                ui.c.icon("droplet", rect(b.l + 7.0, b.t, 13.0, b.h()), 12.0, rgba(0xffffff, 0.8 * h));
            }
            ui.c.text(&text, Rect { l: b.l + icon, ..b }, &st);
        }
    }

    fn commands(&mut self, ui: &mut Ui, body: &Resp) {
        let win = ui.win;
        if body.rclicked {
            let i = MenuItem::new;
            let list = vec![
                i(tr("Copy")).icon("copy").key("Ctrl+C"),
                i(tr("Save")).icon("download").key("Ctrl+S"),
                i(tr("Annotate...")).icon("pencil").key("Ctrl+E"),
                i(tr("Copy Text (OCR)")).icon("scan-text"),
                MenuItem::sep(),
                i(tr("Actual Size")).icon("scaling").key("Ctrl+0"),
                i(tr("Lock (click-through)")).icon("lock"),
                MenuItem::sep(),
                i(tr("Close")).icon("x").key("Esc"),
                i(tr("Close All")).icon("circle-x"),
            ];
            let m = ui.i.mouse;
            ui.open_menu(id("ctx"), rect(m.x, m.y, 1.0, 1.0), list, 0.0);
        }
        let mut pick = ui.menu_pick(id("ctx"));
        for (k, n) in [('C', 0), ('S', 1), ('E', 2), ('0', 5), ('W', 8)] {
            if ui.key_ch(k, "c") {
                pick = Some(n);
            }
        }
        if ui.key(VK_ESCAPE, "") {
            pick = Some(8);
        }
        match pick {
            Some(0) => {
                if clipboard::copy_image(&self.img, None, self.file().as_deref()) {
                    ui.defer(|| toast::show("check", tr("Copied to clipboard"), ""));
                }
            }
            Some(1) => {
                let r = self.save();
                ui.defer(move || match r {
                    Ok(p) => toast::show("check", tr("Saved"), &p.to_string_lossy()),
                    Err(m) if m.is_empty() => {}
                    Err(m) => toast::error(tr("The pin could not be saved"), &m),
                });
            }
            Some(2) => {
                let (img, p) = (self.img.clone(), self.file());
                self.closing = true;
                ui.defer(move || match p.as_ref().and_then(|p| history::of_file(p)) {
                    Some(e) => annotate::open_entry(e, None),
                    None => annotate::open_image(img, tr("Pin")),
                });
            }
            Some(3) => {
                let img = self.img.clone();
                ui.defer(move || crate::ocr::capture(img, 1.0, None));
            }
            Some(5) => self.resize(win, 1.0, pt(0.5, 0.5)),
            Some(6) => self.lock(win),
            Some(8) => self.closing = true,
            Some(9) => ui.defer(close_all),
            _ => {}
        }
        // Arrow keys move the pin by one pixel, or by ten with Shift.
        for (vk, dx, dy) in [(VK_LEFT, -1.0, 0.0), (VK_RIGHT, 1.0, 0.0), (VK_UP, 0.0, -1.0), (VK_DOWN, 0.0, 1.0)] {
            for (md, k) in [("", 1.0), ("s", 10.0)] {
                if ui.key(vk, md) {
                    ui.defer(move || {
                        if let Some(w) = window::get(win) {
                            let r = w.screen_rect();
                            w.set_pos(pt(r.l + dx * k, r.t + dy * k));
                        }
                    });
                }
            }
        }
    }
}

impl View for Pin {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let win = ui.win;
        let r = ui.size;
        let c = ui.c;
        let s = settings::get();
        let a = ui.anim_from(id("a"), 0.0, if self.closing { 0.0 } else { self.opacity }, 20.0);
        ui.defer(move || {
            if let Some(w) = window::get(win) {
                w.set_alpha(a);
            }
        });
        if self.closing && a < 0.02 {
            ui.close = true;
        }
        let px = 1.0 / c.px_scale();
        let rad = if s.pin_round { 8.0 } else { 0.0 };
        c.clip_round(r, rad, || {
            if (self.zoom - 1.0).abs() < 0.001 {
                c.image_pixels(&self.img, r);
            } else {
                c.image(&self.img, r, 1.0);
            }
        });
        if s.pin_border {
            c.stroke_round(r.inset(1.0), rad, 2.0, ui.th.accent.alpha(0.9));
        } else {
            c.stroke_round(r.inset(px / 2.0), rad, px, rgba(0x808080, 0.35));
        }

        let inside = ui.i.inside && !self.locked;
        let h = ui.anim(id("h"), if inside && self.drag_from.is_none() { 1.0 } else { 0.0 }, 18.0);
        let body = ui.interact(id("body"), r);
        self.drag(ui, &body);

        // The wheel changes the opacity. With Ctrl it changes the size.
        if ui.i.wheel.y != 0.0 && inside {
            if ui.i.ctrl {
                self.resize(win, self.zoom * 1.08f32.powf(ui.i.wheel.y), pt(0.5, 0.5));
            } else {
                self.opacity = (self.opacity + ui.i.wheel.y * 0.08).clamp(0.15, 1.0);
            }
            self.label(ui.now, !ui.i.ctrl);
            ui.animating = true;
        }
        if self.label_until > ui.now {
            ui.wake_in(self.label_until - ui.now + 0.01);
        }
        if h > 0.01 && r.w() > 70.0 && r.h() > 40.0 {
            self.overlay(ui, h);
        }
        if ui.i.mpressed {
            self.closing = true;
        }
        self.commands(ui, &body);
        if self.closing {
            ui.animating = true;
        }
    }
}

fn chip(ui: &mut Ui, wid: Id, r: Rect, icon: &'static str, tip: &'static str, a: f32) -> Resp {
    let o = ui.interact(wid, r);
    ui.c.fill_round(r, RADIUS, rgba(0x202020, 0.8 * a).mix(rgba(0x3a3a3a, 0.95 * a), o.h));
    ui.c.hairline_round(r, RADIUS, rgba(0xffffff, 0.12 * a));
    ui.c.icon(icon, r, 13.0, rgba(0xffffff, 0.95 * a));
    ui.tooltip(&o, r, tip);
    if o.hover {
        ui.cursor = Cursor::Arrow;
    }
    o
}
