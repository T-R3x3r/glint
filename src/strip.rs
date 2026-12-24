//! The capture history: a translucent strip across the screen with all recent captures.

use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{app, capture, clipboard, cloud, look, pin, quick, shot, toast, util};
use std::collections::HashMap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const H: f32 = 384.0;
const CELL_W: f32 = 272.0;
const CELL_H: f32 = 182.0;
const GAP: f32 = 30.0;

struct Strip {
    all: Vec<Entry>,
    /// 0 all, 1 screenshots, 2 videos, 3 GIFs.
    filter: usize,
    sel: usize,
    thumbs: HashMap<String, Option<Image>>,
    /// The links of the uploaded captures that did not change since then.
    links: HashMap<String, Option<cloud::Link>>,
    /// The screen content below the strip.
    behind: Option<Image>,
    leave: bool,
    dragged: bool,
}

pub fn is_open() -> bool {
    window::find::<Strip>().is_some()
}

pub fn toggle() {
    if let Some(w) = window::find::<Strip>() {
        w.with::<Strip, _>(|s| s.leave = true);
        w.invalidate();
        return;
    }
    let m = window::monitor_at(window::cursor_pos());
    let h = (H * m.scale).round();
    let r = rect(m.rect.l, (m.rect.center().y - h / 2.0).round(), m.rect.w(), h);
    // The blur needs only a small copy of the screen.
    let behind = capture::screen(r, false).ok().map(|i| i.resize((i.w / 6).max(1), (i.h / 6).max(1)));
    let s = Strip { all: history::list(), filter: 0, sel: 0, thumbs: HashMap::new(), links: HashMap::new(), behind, leave: false, dragged: false };
    let o = Opts { title: "Glint History".into(), activate: true, exclude: true, ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(s)) {
        crate::log!("history window: {e}");
    }
}

impl Strip {
    fn shown(&self) -> Vec<usize> {
        let ok = |e: &Entry| match self.filter {
            0 => true,
            1 => e.media == Media::Image,
            2 => e.media == Media::Video,
            _ => e.media == Media::Gif,
        };
        (0..self.all.len()).filter(|i| ok(&self.all[*i])).collect()
    }

    fn act(&mut self, ui: &mut Ui, n: usize, i: usize) {
        let Some(e) = self.all.get(i).cloned() else { return };
        match n {
            0 => {
                // With Ctrl, the history stays open for more captures.
                self.leave = !ui.i.ctrl;
                ui.defer(move || quick::show_entry(&e));
            }
            1 => {
                self.leave = true;
                ui.defer(move || {
                    let ok = match crate::files::load(&e.path()) {
                        Ok(img) if e.media == Media::Image => clipboard::copy_image(&img, None, Some(&e.path())),
                        _ => clipboard::copy_files(&[e.path()]),
                    };
                    if ok {
                        toast::show("check", tr("Copied to clipboard"), "");
                    }
                });
            }
            2 => {
                self.leave = true;
                ui.defer(move || match e.media {
                    Media::Image => crate::annotate::open_entry(e, None),
                    _ => crate::studio::open_entry(e),
                });
            }
            3 => {
                self.leave = true;
                ui.defer(move || {
                    if let Ok(img) = crate::files::load(&e.path()) {
                        pin::open(img, Some(e.path()), None);
                    }
                });
            }
            4 => {
                self.leave = true;
                ui.defer(move || {
                    let mut e = e;
                    match shot::save_copy(&mut e) {
                        Ok(p) => {
                            quick::saved(&e);
                            toast::show("check", tr("Saved"), &p.to_string_lossy());
                        }
                        Err(m) if m.is_empty() => {}
                        Err(m) => toast::error(tr("The file could not be saved"), &m),
                    }
                });
            }
            5 => {
                self.leave = true;
                ui.defer(move || util::reveal(&e.path()));
            }
            6 => {
                self.all.remove(i);
                self.sel = self.sel.min(self.shown().len().saturating_sub(1));
                ui.defer(move || {
                    quick::close_id(&e.id);
                    e.trash();
                    toast::show("trash-2", tr("Moved to the Recycle Bin"), "");
                });
            }
            8 => {
                self.leave = true;
                let link = self.links.get(&e.id).cloned().flatten();
                ui.defer(move || match link {
                    Some(l) if l.copy() => toast::show_long("cloud-check", tr("Link copied"), l.short()),
                    _ => cloud::upload(&e, None),
                });
            }
            _ => ui.defer(move || look::open(&e.path())),
        }
        ui.animating = true;
    }

    /// Loads the thumbnails that the strip needs next, some for each frame.
    fn load(&mut self, ui: &mut Ui, want: Vec<String>) {
        let miss: Vec<String> = want.into_iter().filter(|w| !self.thumbs.contains_key(w)).take(3).collect();
        if miss.is_empty() {
            return;
        }
        let h = ui.win;
        app::defer(move || {
            let Some(w) = window::get(h) else { return };
            for m in miss {
                let img = history::load(&m).and_then(|e| e.thumb().or_else(|| crate::files::load(&e.path()).ok().map(|i| history::small(&i))));
                w.with::<Strip, _>(|s| s.thumbs.insert(m, img));
            }
            w.invalidate();
        });
    }
}

impl View for Strip {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let Event::Deactivated = e {
            if window::find::<look::Look>().is_none() {
                self.leave = true;
                w.invalidate();
            }
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let t = ui.anim_from(id("in"), 0.0, if self.leave { 0.0 } else { 1.0 }, 18.0);
        if self.leave && t < 0.01 {
            ui.close = true;
            return;
        }
        let win = ui.win;
        ui.defer(move || {
            if let Some(w) = window::get(win) {
                w.set_alpha(t);
            }
        });
        let full = ui.size;
        let c = ui.c;
        let white = |a: f32| rgba(0xffffff, a);
        match &self.behind {
            Some(i) => c.blurred(i, full, full, 0.0, 11.0),
            None => c.fill(full, rgb(0x202022)),
        }
        c.fill(full, rgba(0x0c0c10, 0.6));
        c.fill(rect(0.0, 0.0, full.w(), 1.0), white(0.28));
        c.fill(rect(0.0, full.b - 1.0, full.w(), 1.0), white(0.28));

        // --- Filter ---
        let names = [tr("All"), tr("Screenshots"), tr("Videos"), tr("GIFs")];
        let st = ts(14.0, Color::WHITE).w(600);
        let ws: Vec<f32> = names.iter().map(|n| c.measure(n, &st, 0.0).0.ceil() + 32.0).collect();
        let mut x = full.center().x - (ws.iter().sum::<f32>() + 8.0 * 3.0) / 2.0;
        for (i, n) in names.iter().enumerate() {
            let r = rect(x, 24.0, ws[i], 30.0);
            x += ws[i] + 8.0;
            let o = ui.interact(idn("filter", i), r);
            ui.node(o.id, r, Role::Radio, n).on = Some(self.filter == i);
            let on = ui.anim(idn("filter-on", i), if self.filter == i { 1.0 } else { 0.0 }, 24.0);
            c.fill_round(r, RADIUS, white(0.1 + 0.06 * o.h).mix(ui.th.accent, on));
            c.hairline_round(r, RADIUS, white(0.1 * (1.0 - on)));
            c.text(n, r, &ts(14.0, Color::WHITE.mix(ui.th.on_accent, on)).w(600).center());
            if o.clicked || ui.key(VIRTUAL_KEY(b'1' as u16 + i as u16), "") {
                self.filter = i;
                self.sel = 0;
                ui.anim_set(id("pos"), 0.0);
            }
        }

        // --- Thumbnails ---
        let list = self.shown();
        let n = list.len();
        if n == 0 {
            let r = rect(0.0, 130.0, full.w(), 90.0);
            c.icon("history", Rect { b: r.t + 44.0, ..r }, 34.0, white(0.5));
            let none = match self.filter {
                _ if self.all.is_empty() => tr("No captures yet"),
                1 => tr("No screenshots"),
                2 => tr("No videos"),
                _ => tr("No GIFs"),
            };
            c.text(none, Rect { t: r.t + 50.0, b: r.t + 74.0, ..r }, &ts(14.0, white(0.7)).center());
        }
        if n > 0 {
            for (vk, d) in [(VK_LEFT, -1i32), (VK_RIGHT, 1), (VK_UP, -1), (VK_DOWN, 1), (VK_PRIOR, -5), (VK_NEXT, 5)] {
                if ui.key(vk, "") {
                    self.sel = (self.sel as i32 + d).clamp(0, n as i32 - 1) as usize;
                }
            }
            if ui.key(VK_HOME, "") {
                self.sel = 0;
            }
            if ui.key(VK_END, "") {
                self.sel = n - 1;
            }
            let w = ui.i.wheel.y + ui.i.wheel.x;
            if w != 0.0 {
                let d = if w > 0.0 { -1 } else { 1 };
                self.sel = (self.sel as i32 + d).clamp(0, n as i32 - 1) as usize;
            }
            self.sel = self.sel.min(n - 1);
        }
        let pos = ui.anim(id("pos"), self.sel as f32, 13.0);
        let top = 82.0;
        let mut act = None;
        let mut want = vec![];
        let span = (full.w() / 2.0 / (CELL_W + GAP)).ceil() as i32 + 1;
        for (k, i) in list.iter().enumerate() {
            if (k as i32 - pos.round() as i32).abs() > span {
                continue;
            }
            let e = &self.all[*i];
            want.push(e.id.clone());
            let r = rect(full.center().x - CELL_W / 2.0 + (k as f32 - pos) * (CELL_W + GAP), top, CELL_W, CELL_H);
            let o = ui.interact(idn("item", k), r);
            ui.node(o.id, r, Role::Radio, &e.file).on = Some(self.sel == k);
            let on = ui.anim(idn("item-on", k), if self.sel == k { 1.0 } else { 0.0 }, 22.0);
            c.shadow(r, PANEL_RADIUS, 22.0, 6.0, rgba(0, 0.4));
            match self.thumbs.get(&e.id) {
                Some(Some(img)) => {
                    c.fill_round(r, PANEL_RADIUS, rgb(0x232326));
                    c.image_cover(img, r, PANEL_RADIUS, 1.0);
                }
                Some(None) => {
                    c.fill_round(r, PANEL_RADIUS, white(0.1));
                    c.icon("file", r, 30.0, white(0.4));
                }
                None => c.fill_round(r, PANEL_RADIUS, white(0.08)),
            }
            c.hairline_round(r, PANEL_RADIUS, white(0.16));
            if on > 0.01 {
                c.stroke_round(r.inset(-3.5), PANEL_RADIUS + 3.5, 3.0, ui.th.accent.alpha(on));
            }
            if e.media != Media::Image {
                let s = if e.media == Media::Gif { "GIF".to_string() } else { util::clock(e.secs) };
                let bw = c.measure(&s, &ts(12.0, Color::WHITE).w(600), 0.0).0 + 34.0;
                let b = rect(r.l + 10.0, r.b - 32.0, bw, 22.0);
                c.fill_round(b, RADIUS, rgba(0, 0.6));
                c.icon(if e.media == Media::Gif { "f-gif" } else { "f-video" }, rect(b.l + 6.0, b.t, 14.0, 22.0), 13.0, white(0.95));
                c.text(&s, Rect { l: b.l + 25.0, ..b }, &ts(12.0, white(0.95)).w(600));
            }
            if o.pressed {
                self.sel = k;
                self.dragged = false;
            }
            if o.double {
                act = Some((2, *i));
            }
            if o.held && !self.dragged && ui.drag_total().len() > 8.0 {
                // The user drags the file into another app.
                self.dragged = true;
                ui.m.active = None;
                let (e, h) = (e.clone(), ui.win);
                let img = self.thumbs.get(&e.id).cloned().flatten();
                ui.defer(move || {
                    let prev = img.map(|i| clipboard::drag_preview(&i)).unwrap_or_else(clipboard::thumbnail_placeholder);
                    let ok = clipboard::drag_files(h, &[e.path()], &prev);
                    if let Some(w) = window::get(h) {
                        w.release_mouse();
                        if ok {
                            w.with::<Strip, _>(|s| s.leave = true);
                            w.invalidate();
                        }
                    }
                });
            }
        }
        self.load(ui, want);

        // --- The selected capture ---
        if let Some(i) = list.get(self.sel).copied() {
            let e = self.all[i].clone();
            let info = format!("{}   ·   {} × {}   ·   {}", e.file, e.w, e.h, util::ago(e.created));
            c.text(&info, rect(full.w() * 0.2, top + CELL_H + 12.0, full.w() * 0.6, 20.0), &ts(12.0, white(0.66)).center());
            let y = top + CELL_H + 42.0;
            let image = e.media == Media::Image;
            let load = || cloud::link(&e).filter(|l| l.1 && !l.0.url.is_empty()).map(|l| l.0);
            let linked = self.links.entry(e.id.clone()).or_insert_with(load).is_some();
            let up = if linked { ("link", tr("Copy link\tCtrl+U")) } else { ("cloud-up", tr("Upload and copy the link\tCtrl+U")) };
            let btns: Vec<(usize, &'static str, &'static str)> = vec![
                (1, "copy", tr("Copy\tCtrl+C")),
                (2, if image { "pencil" } else { "scissors" }, if image { tr("Annotate\tCtrl+E") } else { tr("Edit\tCtrl+E") }),
                (3, "pin", tr("Pin to the Screen\tCtrl+P")),
                (4, "download", tr("Save\tCtrl+S")),
                (8, up.0, up.1),
                (5, "folder-open", tr("Show in File Explorer")),
                (6, "trash-2", tr("Delete\tDel")),
            ];
            let cloud = linked || cloud::target().is_some();
            let btns: Vec<_> = btns.into_iter().filter(|b| (b.0 != 3 || image) && (b.0 != 8 || cloud)).collect();
            let rw = (c.measure(tr("Restore"), &ts(14.0, Color::WHITE), 0.0).0.ceil() + 55.0).max(118.0);
            let total = rw + 14.0 + btns.len() as f32 * 42.0;
            let mut x = full.center().x - total / 2.0;
            let r = rect(x, y, rw, 34.0);
            let o = ui.interact(id("restore"), r);
            ui.node(o.id, r, Role::Button, tr("Restore"));
            let ink = ui.th.on_accent;
            c.fill_round(r, RADIUS, ui.th.accent.mix(ui.th.accent_hover, o.h).mix(ui.th.accent_press, o.p));
            c.icon("corner-down-left", rect(r.l + 14.0, r.t, 18.0, r.h()), 16.0, ink);
            c.text(tr("Restore"), Rect { l: r.l + 39.0, ..r }, &ts(14.0, ink));
            ui.tooltip(&o, r, tr("Show as a card. Hold Ctrl to restore more than one\tEnter"));
            if o.clicked || ui.key(VK_RETURN, "") || ui.key(VK_RETURN, "c") {
                act = Some((0, i));
            }
            x += rw + 14.0;
            for (n, icon, tip) in btns {
                let r = rect(x, y, 34.0, 34.0);
                x += 42.0;
                if ui.icon_button(idn("strip-act", n), r, ib(icon, tip).bg()).clicked {
                    act = Some((n, i));
                }
            }
            for (n, on) in [
                (1, ui.key_ch('C', "c")),
                (2, ui.key_ch('E', "c")),
                (3, image && ui.key_ch('P', "c")),
                (4, ui.key_ch('S', "c")),
                (8, cloud && ui.key_ch('U', "c")),
                (6, ui.key(VK_DELETE, "")),
                (7, ui.key(VK_SPACE, "")),
            ] {
                if on {
                    act = Some((n, i));
                }
            }
        }
        if let Some((n, i)) = act {
            self.act(ui, n, i);
        }
        if ui.key(VK_ESCAPE, "") {
            self.leave = true;
        }
        ui.animating |= self.leave;
    }
}
