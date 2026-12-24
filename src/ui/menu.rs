//! Popup menus in the style of the app. A menu is a small window that closes when it
//! loses the focus.

use super::access::Role;
use super::core::*;
use super::widgets::RADIUS;
use super::window::{self, Backdrop, Event, Opts, View, Win};
use crate::gfx::*;
use crate::lang;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Default)]
pub struct MenuItem {
    pub label: String,
    pub icon: Option<&'static str>,
    pub shortcut: String,
    pub checked: bool,
    /// The entry is one value of a list. The current value has a colored mark at the left edge
    /// in place of a check mark.
    pub value: bool,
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
        MenuItem { shortcut: lang::keys(k), ..self }
    }
    pub fn check(self, on: bool) -> MenuItem {
        MenuItem { checked: on, ..self }
    }
    /// An entry of a list from which the user selects one value.
    pub fn pick(self, on: bool) -> MenuItem {
        MenuItem { checked: on, value: true, ..self }
    }
    pub fn enable(self, on: bool) -> MenuItem {
        MenuItem { disabled: !on, ..self }
    }
    fn height(&self) -> f32 {
        if self.sep {
            9.0
        } else {
            32.0
        }
    }
}

type Done = Box<dyn FnOnce(Option<usize>)>;

struct MenuView {
    items: Vec<MenuItem>,
    hot: Option<usize>,
    done: Option<Done>,
    key_nav: bool,
    /// The last entry that the keyboard moved into the window.
    shown: Option<usize>,
    has_marks: bool,
}

const PAD: f32 = 4.0;

/// Opens a menu near `anchor` (screen pixels). `done` receives the selected index.
pub fn open(anchor: Rect, items: Vec<MenuItem>, min_w: f32, done: impl FnOnce(Option<usize>) + 'static) {
    let mon = window::monitor_at(anchor.center());
    let s = mon.scale;
    let has_marks = items.iter().any(|i| i.checked && !i.value || i.icon.is_some());
    let w = crate::gfx::render_measure(|c| {
        let width = |i: &MenuItem| {
            let l = c.measure(&i.label, &ts(14.0, Color::WHITE), 0.0).0;
            let k = if i.shortcut.is_empty() { 0.0 } else { c.measure(&i.shortcut, &ts(12.0, Color::WHITE), 0.0).0 + 26.0 };
            l + k
        };
        items.iter().map(width).fold(0.0, f32::max)
    });
    let w = (w + 2.0 * PAD + 26.0 + if has_marks { 27.0 } else { 0.0 }).max(min_w).min(460.0);
    let h = items.iter().map(|i| i.height()).sum::<f32>() + PAD * 2.0;
    // On a low screen, the user scrolls the menu.
    let room = mon.work.inset(4.0);
    let (pw, ph) = ((w * s).ceil(), (h * s).ceil().min(room.h()));
    let mut r = rect(anchor.l, anchor.b + 4.0 * s, pw, ph);
    if r.b > mon.work.b {
        let up = anchor.t - 4.0 * s - ph;
        r = rect(r.l, if up >= mon.work.t { up } else { mon.work.b - ph }, pw, ph);
    }
    let r = r.clamp_into(&room);
    let view = MenuView { items, hot: None, done: Some(Box::new(done)), key_nav: false, shown: None, has_marks };
    let o = Opts { activate: true, round: true, backdrop: Backdrop::Acrylic, exclude: crate::record::active(), ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(view)) {
        crate::log!("menu: {e}");
    }
}

/// Closes the open menu without a selection.
pub fn close() {
    if let Some(w) = window::find::<MenuView>() {
        w.close();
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
        let alpha = if th.dark { 0.78 } else { 0.82 };
        ui.c.clear(th.popover.alpha(if super::window::has_backdrop() { alpha } else { 1.0 }));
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
        let size = ui.size;
        if let Some(h) = self.hot.filter(|h| self.key_nav && *h != self.shown.unwrap_or(n)) {
            let t: f32 = self.items[..h].iter().map(|i| i.height()).sum();
            let at = *ui.m.scroll.get(&id("menu")).unwrap_or(&0.0);
            // The entry and a part of the entry beside it are in the window.
            let low = t + self.items[h].height() + PAD * 2.0 + 16.0 - size.h();
            ui.m.scroll.insert(id("menu"), at.clamp(low, (t - 16.0).max(low)).max(0.0));
            self.shown = self.hot;
        }
        let mut pick = None;
        ui.scroll_area(id("menu"), size, |ui, top| {
            pick = self.list(ui, top + PAD);
            self.items.iter().map(|i| i.height()).sum::<f32>() + PAD * 2.0
        });
        if ui.key(VK_ESCAPE, "") {
            ui.close = true;
        }
        if let Some(p) = pick {
            self.finish(Some(p));
            ui.close = true;
        }
    }
}

impl MenuView {
    /// Draws the entries. The result is the entry that the user selects.
    fn list(&mut self, ui: &mut Ui, mut y: f32) -> Option<usize> {
        let th = ui.th;
        let usable = |i: &MenuItem| !i.disabled && !i.sep;
        let mut pick = None;
        for (k, it) in self.items.iter().enumerate() {
            let r = rect(PAD, y, ui.size.w() - PAD * 2.0, it.height());
            y += it.height();
            if it.sep {
                // The line goes from edge to edge.
                ui.c.fill(rect(0.0, r.center().y.floor(), ui.size.w(), 1.0), th.line);
                continue;
            }
            if it.header {
                ui.c.text(&it.label, r.inset2(11.0, 0.0), &ts(12.0, th.text2).w(600));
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
            let hot = self.hot == Some(k);
            let current = it.value && it.checked;
            let q = r.inset2(0.0, 1.0);
            if hot || current {
                let press = hot && o.held;
                ui.c.fill_round(q, RADIUS, if press { th.subtle_press } else { th.subtle });
            }
            if current {
                ui.c.fill_round(Rect::centered(pt(q.l + 1.5, q.center().y), 3.0, 16.0), 1.5, th.accent);
            }
            let fg = th.text.alpha(if it.disabled { 0.4 } else { 1.0 });
            let mut tr = r.inset2(11.0, 0.0);
            if self.has_marks {
                let m = tr.cut_l(16.0);
                tr.l += 11.0;
                if it.checked {
                    ui.c.icon("check", m, 16.0, fg);
                } else if let Some(i) = it.icon {
                    ui.c.icon(i, m, 16.0, fg);
                }
            }
            ui.c.text(&it.label, tr, &ts(14.0, fg));
            if !it.shortcut.is_empty() {
                ui.c.text(&it.shortcut, tr, &ts(12.0, th.text3.alpha(if it.disabled { 0.6 } else { 1.0 })).right());
            }
            if o.clicked && usable(it) {
                pick = Some(k);
            }
        }
        pick
    }
}
