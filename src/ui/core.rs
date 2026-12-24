//! Immediate-mode UI core: input state, per-window memory, hit testing and animation.

use super::access::{Node, Nudge, Role};
use super::theme::Theme;
use crate::gfx::*;
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub type Id = u64;

/// Hashes a widget name to an id (FNV-1a).
pub const fn id(s: &str) -> Id {
    let b = s.as_bytes();
    let mut h = 0xcbf29ce484222325u64;
    let mut i = 0;
    while i < b.len() {
        h = (h ^ b[i] as u64).wrapping_mul(0x100000001b3);
        i += 1;
    }
    h
}
/// Derives an id for item `n` of a list.
pub const fn idn(s: &str, n: usize) -> Id {
    (id(s) ^ (n as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15)).wrapping_mul(0x100000001b3)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Key {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub repeat: bool,
}

#[derive(Default, Clone)]
pub struct Input {
    pub mouse: Pt,
    pub inside: bool,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub double: bool,
    pub rpressed: bool,
    pub rreleased: bool,
    pub mpressed: bool,
    pub mdown: bool,
    /// Wheel movement in notches. Positive values scroll up and left.
    pub wheel: Pt,
    pub keys: Vec<Key>,
    pub text: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub space: bool,
    pub focused: bool,
}

impl Input {
    /// True for a frame with a button or a key. Views can change their state after a part of the
    /// frame is drawn, thus another frame must show the result.
    pub fn acted(&self) -> bool {
        let button = self.pressed || self.released || self.rpressed || self.rreleased || self.mpressed;
        button || !self.keys.is_empty() || !self.text.is_empty()
    }
    /// Clears the values that are valid for one frame only.
    pub fn end_frame(&mut self) {
        self.pressed = false;
        self.released = false;
        self.double = false;
        self.rpressed = false;
        self.rreleased = false;
        self.mpressed = false;
        self.wheel = Pt::default();
        self.keys.clear();
        self.text.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    IBeam,
    Cross,
    SizeWE,
    SizeNS,
    SizeNWSE,
    SizeNESW,
    Move,
    Grab,
}

#[derive(Default, Clone)]
pub struct EditState {
    pub caret: usize,
    pub anchor: usize,
    pub blink_at: f64,
    /// Earlier and later texts with their selections.
    pub undo: Vec<(String, usize, usize)>,
    pub redo: Vec<(String, usize, usize)>,
    /// The position after the last typed letter. Letters in a row are one undo step.
    pub typed: Option<usize>,
}

#[derive(Default)]
pub struct Mem {
    anims: HashMap<Id, f32>,
    pub active: Option<Id>,
    pub press_at: Pt,
    last_mouse: Pt,
    /// The topmost widget below the pointer in the last frame and in the frame in progress.
    /// Only this widget receives a press.
    hot: Option<Id>,
    hot_next: Option<Id>,
    pub focus: Option<Id>,
    /// The control with the keyboard focus. Text fields use `focus` instead.
    pub kb: Option<Id>,
    /// The controls of the last frame and of the frame in progress.
    pub nodes_last: Vec<Node>,
    pub(super) nodes: Vec<Node>,
    pub(super) name_next: String,
    /// Requests of a screen reader: operate a control, change a slider, replace the text of a field.
    pub(super) act: Option<Id>,
    pub(super) nudge: Option<(Id, Nudge)>,
    pub(super) typed: Option<(Id, String)>,
    /// The field that gets the focus in the next frame.
    pub focus_next: Option<Id>,
    /// The field that selects its complete text when it draws the next time.
    pub select: Option<Id>,
    /// Popovers of the last frame and the frame in progress: (layer, rectangle).
    overlays: Vec<(u32, Rect)>,
    overlays_next: Vec<(u32, Rect)>,
    pub scroll: HashMap<Id, f32>,
    pub menu_result: Option<(Id, usize)>,
    pub menu_open: bool,
    pub menu_closed: Option<(Id, Instant)>,
    pub edits: HashMap<Id, EditState>,
    tip_hover: Option<(Id, f64)>,
    pub hit_rects: Vec<Rect>,
    pub caption_rects: Vec<Rect>,
    pub max_button: Option<Rect>,
    start: Option<Instant>,
    last: f64,
    /// The ids of the frame in progress. Two widgets with one id animate without an end.
    #[cfg(debug_assertions)]
    seen: std::collections::HashSet<Id>,
}

pub struct MenuRequest {
    pub id: Id,
    pub anchor: Rect,
    pub items: Vec<super::menu::MenuItem>,
    pub min_w: f32,
}

pub struct Ui<'a> {
    pub c: &'a Canvas,
    pub i: &'a Input,
    pub m: &'a mut Mem,
    pub th: &'static Theme,
    pub size: Rect,
    pub dt: f32,
    pub now: f64,
    pub cursor: Cursor,
    pub animating: bool,
    pub wake: Option<f64>,
    pub clip: Rect,
    pub layer: u32,
    pub enabled: bool,
    pub menu: Option<MenuRequest>,
    pub deferred: Vec<Box<dyn FnOnce()>>,
    pub close: bool,
    pub caret_at: Option<Rect>,
    tip: Option<(String, Rect)>,
    pub win: isize,
    /// The Tab key goes through all controls and not only through text fields.
    pub nav: bool,
    /// The window has the Mica material of the system. Its surfaces stay transparent.
    pub mica: bool,
    /// The scroll area in progress.
    pub(super) area: Option<(Id, Rect)>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Resp {
    pub id: Id,
    pub hover: bool,
    pub held: bool,
    pub pressed: bool,
    pub clicked: bool,
    pub released: bool,
    pub double: bool,
    pub rclicked: bool,
    /// Mouse movement since the last frame while the widget is held.
    pub drag: Pt,
    pub h: f32,
    pub p: f32,
}

impl<'a> Ui<'a> {
    pub fn new(c: &'a Canvas, i: &'a Input, m: &'a mut Mem, th: &'static Theme, size: Rect, win: isize) -> Ui<'a> {
        let start = *m.start.get_or_insert_with(Instant::now);
        let now = start.elapsed().as_secs_f64();
        let dt = ((now - m.last) as f32).clamp(0.001, 0.05);
        m.last = now;
        m.hit_rects.clear();
        m.caption_rects.clear();
        #[cfg(debug_assertions)]
        m.seen.clear();
        m.max_button = None;
        m.overlays = std::mem::take(&mut m.overlays_next);
        m.nodes.clear();
        m.name_next.clear();
        if let Some(f) = m.focus_next.take() {
            m.focus = Some(f);
            m.kb = None;
            m.select = Some(f);
        }
        m.hot = m.hot_next.take();
        if i.pressed {
            m.press_at = i.mouse;
            m.last_mouse = i.mouse;
        }
        Ui {
            c,
            i,
            m,
            th,
            size,
            dt,
            now,
            cursor: Cursor::Arrow,
            animating: false,
            wake: None,
            clip: size,
            layer: 0,
            enabled: true,
            menu: None,
            deferred: vec![],
            close: false,
            caret_at: None,
            tip: None,
            win,
            nav: false,
            mica: false,
            area: None,
        }
    }

    /// Call one time after the view finished its frame.
    pub fn finish(&mut self) {
        self.draw_tooltip();
        // A press on another control ends the input in a text field, and also a popover that
        // closes with its field. The text editor on a picture is not a field: it continues
        // while the user changes the style of the text.
        let focus = self.m.focus;
        let field = |v: &[Node]| v.iter().any(|n| Some(n.id) == focus && n.role == Role::Field);
        let (here, before) = (field(&self.m.nodes), field(&self.m.nodes_last));
        let other = self.i.pressed && (self.m.active.is_none() || here && self.m.active != focus);
        if other || before && !here {
            self.m.focus = None;
        }
        if self.i.released || (!self.i.down && !self.i.pressed) {
            self.m.active = None;
        }
        self.m.last_mouse = self.i.mouse;
        self.navigate();
    }

    pub fn wake_in(&mut self, seconds: f64) {
        self.wake = Some(self.wake.map_or(seconds, |w| w.min(seconds)));
    }
    pub fn defer(&mut self, f: impl FnOnce() + 'static) {
        self.deferred.push(Box::new(f));
    }

    /// Moves a stored value toward `target` and returns it. `speed` is in 1/seconds.
    pub fn anim(&mut self, id: Id, target: f32, speed: f32) -> f32 {
        let v = self.m.anims.entry(id).or_insert(target);
        let d = target - *v;
        if d.abs() < 0.002 {
            *v = target;
        } else {
            *v += d * (1.0 - (-speed * self.dt).exp());
            self.animating = true;
        }
        *v
    }
    /// Like `anim`, but the value starts at `from` when the id is new.
    pub fn anim_from(&mut self, id: Id, from: f32, target: f32, speed: f32) -> f32 {
        self.m.anims.entry(id).or_insert(from);
        self.anim(id, target, speed)
    }
    pub fn anim_set(&mut self, id: Id, v: f32) {
        self.m.anims.insert(id, v);
    }

    /// True if no popover of a higher layer covers the point.
    pub fn reachable(&self, p: Pt) -> bool {
        !self.m.overlays.iter().any(|(l, r)| *l > self.layer && r.contains(p))
    }
    pub fn hovering(&self, r: Rect) -> bool {
        self.i.inside && self.enabled && r.contains(self.i.mouse) && self.clip.contains(self.i.mouse) && self.reachable(self.i.mouse)
    }

    /// Input for a widget. A widget lies on top of all widgets that asked before it.
    pub fn interact(&mut self, id: Id, r: Rect) -> Resp {
        self.interact_z(id, r, false)
    }
    /// Input for a background: it lies below all widgets that asked before it.
    pub fn interact_below(&mut self, id: Id, r: Rect) -> Resp {
        self.interact_z(id, r, true)
    }
    fn interact_z(&mut self, id: Id, r: Rect, below: bool) -> Resp {
        #[cfg(debug_assertions)]
        if !self.m.seen.insert(id) {
            crate::log!("two widgets have the id {id:x} at {r:?}");
        }
        self.m.hit_rects.push(r.intersect(&self.clip));
        let over = self.hovering(r);
        if over && !(below && self.m.hot_next.is_some()) {
            self.m.hot_next = Some(id);
        }
        let top = self.m.hot.is_none_or(|h| h == id);
        let free = self.m.active.is_none() || self.m.active == Some(id);
        let mut o = Resp { id, hover: over && free, ..Default::default() };
        if over && top && self.i.pressed && self.m.active.is_none() {
            self.m.active = Some(id);
            o.pressed = true;
            o.double = self.i.double;
        }
        if self.m.active == Some(id) {
            o.held = self.i.down;
            o.drag = self.i.mouse - self.m.last_mouse;
            if self.i.released {
                o.released = true;
                o.clicked = over;
            }
        }
        if self.activated(id) {
            o.pressed = true;
            o.clicked = true;
        }
        o.rclicked = over && self.i.rpressed;
        o.h = self.anim(id ^ 0x11, if o.hover { 1.0 } else { 0.0 }, 22.0);
        o.p = self.anim(id ^ 0x22, if o.held && over { 1.0 } else { 0.0 }, 30.0);
        o
    }

    /// Fills a toolbar or a side bar. The Mica material of the window replaces the color.
    pub fn bar(&mut self, r: Rect) {
        if self.mica {
            self.c.clip(r, || self.c.clear(Color::CLEAR));
        } else {
            self.c.fill(r, self.th.bar);
        }
    }

    /// Marks an area without its own action. A press there does not move the window.
    pub fn block(&mut self, r: Rect) {
        self.m.hit_rects.push(r.intersect(&self.clip));
    }

    /// Total mouse movement since the button was pressed.
    pub fn drag_total(&self) -> Pt {
        self.i.mouse - self.m.press_at
    }

    /// Marks an area that moves the window. Widgets on top of it stay clickable.
    pub fn caption(&mut self, r: Rect) {
        self.m.caption_rects.push(r);
    }

    /// Consumes a key press. `mods` contains any of the letters c (Ctrl), s (Shift), a (Alt).
    pub fn key(&self, vk: VIRTUAL_KEY, mods: &str) -> bool {
        self.key_ev(vk, mods).is_some()
    }
    pub fn key_ev(&self, vk: VIRTUAL_KEY, mods: &str) -> Option<Key> {
        if mods.is_empty() && self.key_is_taken(vk) {
            return None;
        }
        let (c, s, a) = (mods.contains('c'), mods.contains('s'), mods.contains('a'));
        self.i.keys.iter().copied().find(|k| k.vk == vk.0 && k.ctrl == c && k.shift == s && k.alt == a)
    }
    /// Same as `key`, for a letter or a digit.
    pub fn key_ch(&self, ch: char, mods: &str) -> bool {
        self.key(VIRTUAL_KEY(ch.to_ascii_uppercase() as u16), mods)
    }

    /// Runs `f` on a layer above the current one. `r` blocks input for lower layers.
    pub fn popover(&mut self, r: Rect, f: impl FnOnce(&mut Ui)) {
        self.layer += 1;
        let clip = std::mem::replace(&mut self.clip, self.size);
        self.m.overlays_next.push((self.layer, r));
        f(self);
        self.clip = clip;
        self.layer -= 1;
    }
    /// True when the user pressed a mouse button outside `r`.
    pub fn pressed_outside(&self, r: Rect) -> bool {
        (self.i.pressed || self.i.rpressed) && !r.contains(self.i.mouse)
    }

    /// Shows an explanation near a control. The text before a tab character is also the name of
    /// the control, the text after it is a shortcut.
    pub fn tooltip(&mut self, r: &Resp, at: Rect, text: &str) {
        if !text.is_empty() && r.id != 0 {
            self.node(r.id, at, Role::Button, text.split('\t').next().unwrap_or(text));
        }
        if !r.hover || r.held || text.is_empty() {
            if self.m.tip_hover.is_some_and(|t| t.0 == r.id) && !r.hover {
                self.m.tip_hover = None;
            } else if r.held && r.hover {
                // A press hides the tooltip until the pointer enters the widget again.
                self.m.tip_hover = Some((r.id, f64::INFINITY));
            }
            return;
        }
        match self.m.tip_hover {
            Some((id, since)) if id == r.id && since == f64::INFINITY => {}
            Some((id, since)) if id == r.id => {
                if self.now - since > 0.55 {
                    self.tip = Some((text.to_string(), at));
                } else {
                    self.wake_in(0.56 - (self.now - since));
                }
            }
            _ => {
                self.m.tip_hover = Some((r.id, self.now));
                self.wake_in(0.56);
            }
        }
    }
    /// Shows an explanation without a delay and also during a press.
    pub fn explain(&mut self, r: &Resp, at: Rect, text: &str) {
        self.node(r.id, at, Role::Button, text.split('\t').next().unwrap_or(text));
        if r.hover {
            self.tip = Some((text.to_string(), at));
        }
    }
    fn draw_tooltip(&mut self) {
        let Some((text, at)) = self.tip.take() else { return };
        let (main, key) = text.split_once('\t').unwrap_or((&text, ""));
        let th = self.th;
        let st = ts(12.0, th.text);
        let ks = ts(12.0, th.text3);
        let (w1, _) = self.c.measure(main, &st, 0.0);
        let w2 = if key.is_empty() { 0.0 } else { self.c.measure(key, &ks, 0.0).0 + 8.0 };
        let (w, h) = (w1 + w2 + 18.0, 28.0);
        let mut r = rect(at.center().x - w / 2.0, at.b + 7.0, w, h);
        if r.b > self.size.b - 2.0 {
            r = rect(r.l, at.t - h - 7.0, w, h);
        }
        let r = r.clamp_into(&self.size.inset(4.0)).round();
        self.c.shadow(r, 4.0, 10.0, 3.0, rgba(0, if th.dark { 0.35 } else { 0.18 }));
        self.c.fill_round(r, 4.0, th.popover);
        self.c.hairline_round(r, 4.0, th.popover_line);
        self.c.text(main, rect(r.l + 9.0, r.t, w1 + 2.0, h), &st);
        if !key.is_empty() {
            self.c.text(key, rect(r.l + 9.0 + w1 + 8.0, r.t, w2 + 2.0, h), &ks);
        }
    }

    /// Runs `f` with all units `k` times larger. Overlays that span monitors use this to
    /// draw a panel at the scale of one monitor.
    pub fn scaled(&mut self, k: f32, f: impl FnOnce(&mut Ui)) {
        let q = 1.0 / k;
        let mut i = self.i.clone();
        i.mouse = i.mouse * q;
        let (press, last) = (self.m.press_at, self.m.last_mouse);
        self.m.press_at = press * q;
        self.m.last_mouse = last * q;
        let hits = std::mem::take(&mut self.m.hit_rects);
        let caps = std::mem::take(&mut self.m.caption_rects);
        let next = std::mem::take(&mut self.m.overlays_next);
        let nodes = self.m.nodes.len();
        for o in &mut self.m.overlays {
            o.1 = o.1.scale(q);
        }
        let old = self.c.px_scale();
        self.c.set_scale(old * k);
        let mut u = Ui {
            c: self.c,
            i: &i,
            m: &mut *self.m,
            th: self.th,
            size: self.size.scale(q),
            dt: self.dt,
            now: self.now,
            cursor: self.cursor,
            animating: self.animating,
            wake: self.wake,
            clip: self.clip.scale(q),
            layer: self.layer,
            enabled: self.enabled,
            menu: None,
            deferred: vec![],
            close: self.close,
            caret_at: None,
            tip: None,
            win: self.win,
            nav: self.nav,
            mica: self.mica,
            area: self.area.map(|a| (a.0, a.1.scale(q))),
        };
        f(&mut u);
        u.draw_tooltip();
        let (cursor, animating, wake, menu, deferred, close, caret) =
            (u.cursor, u.animating, u.wake, u.menu.take(), std::mem::take(&mut u.deferred), u.close, u.caret_at);
        self.c.set_scale(old);
        self.cursor = cursor;
        self.animating = animating;
        self.wake = wake;
        self.close = close;
        self.deferred.extend(deferred);
        if let Some(mut m) = menu {
            m.anchor = m.anchor.scale(k);
            self.menu = Some(m);
        }
        if let Some(c) = caret {
            self.caret_at = Some(c.scale(k));
        }
        for n in &mut self.m.nodes[nodes..] {
            n.r = n.r.scale(k);
            n.area = n.area.map(|a| (a.0, a.1.scale(k)));
        }
        self.m.press_at = press;
        self.m.last_mouse = last;
        for o in &mut self.m.overlays {
            o.1 = o.1.scale(k);
        }
        let inner = std::mem::replace(&mut self.m.hit_rects, hits);
        self.m.hit_rects.extend(inner.into_iter().map(|r| r.scale(k)));
        let inner = std::mem::replace(&mut self.m.caption_rects, caps);
        self.m.caption_rects.extend(inner.into_iter().map(|r| r.scale(k)));
        let inner = std::mem::replace(&mut self.m.overlays_next, next);
        self.m.overlays_next.extend(inner.into_iter().map(|(l, r)| (l, r.scale(k))));
    }

    /// Runs `f` with drawing and input clipped to `r`.
    pub fn clipped(&mut self, r: Rect, f: impl FnOnce(&mut Ui)) {
        let old = self.clip;
        self.clip = old.intersect(&r);
        let c = self.c;
        c.clip(r, || f(self));
        self.clip = old;
    }

    /// A vertical scroll area. `f` draws the content with its top at the given y and
    /// returns the content height.
    pub fn scroll_area(&mut self, id: Id, r: Rect, f: impl FnOnce(&mut Ui, f32) -> f32) {
        let target = *self.m.scroll.get(&id).unwrap_or(&0.0);
        let cur = self.anim(id ^ 0x5c, target, 26.0);
        let mut content = 0.0;
        let outer = self.area.replace((id, r));
        self.clipped(r, |ui| content = f(ui, (r.t - cur).round()));
        self.area = outer;
        let max = (content - r.h()).max(0.0);
        let mut t = target;
        if self.hovering(r) && self.i.wheel.y != 0.0 {
            t -= self.i.wheel.y * 64.0;
        }
        t = t.clamp(0.0, max);
        if max > 0.0 {
            let bar_h = (r.h() * r.h() / content).max(28.0);
            let span = r.h() - bar_h - 8.0;
            let y = r.t + 4.0 + span * (cur / max).clamp(0.0, 1.0);
            let hot = rect(r.r - 12.0, r.t, 12.0, r.h());
            let o = self.interact(id ^ 0x77, hot);
            if o.held {
                t = ((self.i.mouse.y - r.t - 4.0 - bar_h / 2.0) / span.max(1.0) * max).clamp(0.0, max);
            }
            let near = self.hovering(r);
            let show = self.anim(id ^ 0x78, if near || o.held { 1.0 } else { 0.35 }, 10.0);
            let w = 2.0 + 4.0 * o.h.max(o.p);
            self.c.fill_round(rect(r.r - w - 3.0, y, w, bar_h), w / 2.0, self.th.strong.alpha(show));
        }
        if t != target {
            self.animating = true;
        }
        self.m.scroll.insert(id, t);
    }
}
