//! Popup menus in the style of the app. A menu is a small window that closes when it
//! loses the focus.

use super::access::Role;
use super::core::*;
use super::window::{self, Backdrop, Event, Opts, View, Win};
use crate::gfx::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Default)]
pub struct MenuItem {
    pub label: String,
    pub icon: Option<&'static str>,
    pub shortcut: String,
    pub checked: bool,
    pub disabled: bool,
    pub sep: bool,
    pub header: bool,
}

impl MenuItem {
    pub fn new(label: &str) -> MenuItem {
        MenuItem { label: label.into(), ..Default::default() }
    }
    pub fn sep() -> MenuItem {
        MenuItem { sep: true, ..Default::default() }
    }
    pub fn header(label: &str) -> MenuItem {
        MenuItem { header: true, disabled: true, label: label.into(), ..Default::default() }
    }
    pub fn icon(self, i: &'static str) -> MenuItem {
        MenuItem { icon: Some(i), ..self }
    }
    pub fn key(self, k: &str) -> MenuItem {
        MenuItem { shortcut: k.into(), ..self }
    }
    pub fn check(self, on: bool) -> MenuItem {
        MenuItem { checked: on, ..self }
    }
    pub fn enable(self, on: bool) -> MenuItem {
        MenuItem { disabled: !on, ..self }
    }
    fn height(&self) -> f32 {
        if self.sep {
            9.0
        } else {
            30.0
        }
    }
}

type Done = Box<dyn FnOnce(Option<usize>)>;

struct MenuView {
    items: Vec<MenuItem>,
    hot: Option<usize>,
    done: Option<Done>,
    key_nav: bool,
    has_marks: bool,
}

const PAD: f32 = 5.0;

/// Opens a menu near `anchor` (screen pixels). `done` receives the selected index.
pub fn open(anchor: Rect, items: Vec<MenuItem>, min_w: f32, done: impl FnOnce(Option<usize>) + 'static) {
    let mon = window::monitor_at(anchor.center());
    let s = mon.scale;
    let has_marks = items.iter().any(|i| i.checked || i.icon.is_some());
    let w = crate::gfx::render_measure(|c| {
        let width = |i: &MenuItem| {
            let l = c.measure(&i.label, &ts(13.0, Color::WHITE), 0.0).0;
            let k = if i.shortcut.is_empty() { 0.0 } else { c.measure(&i.shortcut, &ts(12.0, Color::WHITE), 0.0).0 + 26.0 };
            l + k
        };
        items.iter().map(width).fold(0.0, f32::max)
    });
    let w = (w + 2.0 * PAD + 22.0 + if has_marks { 26.0 } else { 0.0 }).max(min_w).min(460.0);
    let h = items.iter().map(|i| i.height()).sum::<f32>() + PAD * 2.0;
    let (pw, ph) = ((w * s).ceil(), (h * s).ceil());
    let mut r = rect(anchor.l, anchor.b + 4.0 * s, pw, ph);
    if r.b > mon.work.b {
        let up = anchor.t - 4.0 * s - ph;
        r = rect(r.l, if up >= mon.work.t { up } else { mon.work.b - ph }, pw, ph);
    }
    let r = r.clamp_into(&mon.work.inset(4.0));
    let view = MenuView { items, hot: None, done: Some(Box::new(done)), key_nav: false, has_marks };
    let o = Opts { activate: true, round: true, backdrop: Backdrop::Acrylic, exclude: crate::record::active(), ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(view)) {
        crate::log!("menu: {e}");
    }
}

impl MenuView {
    fn finish(&mut self, pick: Option<usize>) {
        if let Some(d) = self.done.take() {
            crate::app::defer(move || d(pick));
        }
    }
}

impl View for MenuView {
    fn event(&mut self, w: &Win, e: Event) -> bool {
        match e {
            Event::Deactivated => {
                self.finish(None);
                w.close();
            }
            Event::Destroyed => self.finish(None),
            _ => {}
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let th = ui.th;
        let alpha = if th.dark { 0.72 } else { 0.8 };
        ui.c.clear(th.popover.alpha(if super::window::has_backdrop() { alpha } else { 1.0 }));
        let mut y = PAD;
        let usable = |i: &MenuItem| !i.disabled && !i.sep;
        let n = self.items.len();
        for (vk, dir) in [(VK_DOWN, 1isize), (VK_UP, -1)] {
            if ui.key(vk, "") {
                self.key_nav = true;
                // The first key press starts at the current choice.
                let from = self.hot.or_else(|| self.items.iter().position(|i| i.checked));
                let mut k = from.map_or(if dir > 0 { -1 } else { n as isize }, |h| h as isize);
                for _ in 0..n {
                    k = (k + dir).rem_euclid(n as isize);
                    if usable(&self.items[k as usize]) {
                        self.hot = Some(k as usize);
                        break;
                    }
                }
            }
        }
        // A letter goes to the next entry that starts with it.
        if let Some(c) = ui.i.text.chars().last().filter(|c| !c.is_whitespace()) {
            let from = self.hot.map_or(0, |h| h + 1);
            let starts = |i: &MenuItem| usable(i) && i.label.to_lowercase().starts_with(&c.to_lowercase().to_string());
            if let Some(k) = (0..n).map(|k| (from + k) % n).find(|k| starts(&self.items[*k])) {
                self.key_nav = true;
                self.hot = Some(k);
            }
        }
        ui.m.kb = self.hot.map(|h| idn("mi", h));
        let mut pick = None;
        for (k, it) in self.items.iter().enumerate() {
            let r = rect(PAD, y, ui.size.w() - PAD * 2.0, it.height());
            y += it.height();
            if it.sep {
                ui.c.fill(rect(r.l + 6.0, r.center().y.floor(), r.w() - 12.0, 1.0), th.line);
                continue;
            }
            if it.header {
                ui.c.text(&it.label, r.inset2(9.0, 0.0), &ts(11.5, th.text2).w(600));
                continue;
            }
            let o = ui.interact(idn("mi", k), r);
            let on = it.checked.then_some(true);
            let node = ui.node(o.id, r, Role::MenuItem, &it.label);
            (node.on, node.enabled, node.tab) = (on, !it.disabled, false);
            if o.hover && usable(it) && (!self.key_nav || o.drag != Pt::default() || o.pressed) {
                self.hot = Some(k);
            } else if !self.key_nav && self.hot == Some(k) && !o.hover {
                self.hot = None;
            }
            let on = self.hot == Some(k);
            if on {
                ui.c.fill_round(r, 5.0, th.accent);
            }
            let a = if it.disabled { 0.4 } else { 1.0 };
            let fg = if on { Color::WHITE } else { th.text.alpha(a) };
            let mut tr = r.inset2(9.0, 0.0);
            if self.has_marks {
                let m = tr.cut_l(16.0);
                tr.l += 9.0;
                if it.checked {
                    ui.c.icon_w("check", m, 14.0, fg, 2.4);
                } else if let Some(i) = it.icon {
                    ui.c.icon(i, m, 15.0, fg);
                }
            }
            ui.c.text(&it.label, tr, &ts(13.0, fg));
            if !it.shortcut.is_empty() {
                ui.c.text(&it.shortcut, tr, &ts(12.0, if on { fg.alpha(0.8) } else { th.text3 }).right());
            }
            if o.clicked && usable(it) {
                pick = Some(k);
            }
        }
        if ui.key(VK_ESCAPE, "") {
            ui.close = true;
        }
        if let Some(p) = pick {
            self.finish(Some(p));
            ui.close = true;
        }
    }
}
