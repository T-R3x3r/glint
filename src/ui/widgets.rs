//! The standard controls: buttons, toggles, sliders, fields and swatches.

use super::access::{Nudge, Role};
use super::core::*;
use super::edit;
use super::menu::MenuItem;
use crate::gfx::*;
use crate::lang::tr;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
}

pub struct IconBtn {
    pub icon: &'static str,
    pub tip: &'static str,
    pub size: f32,
    pub active: bool,
    pub bg: bool,
    pub enabled: bool,
    /// The button selects a page. The current page has a mark at its left edge.
    pub page: bool,
}

pub fn ib(icon: &'static str, tip: &'static str) -> IconBtn {
    IconBtn { icon, tip, size: 16.0, active: false, bg: false, enabled: true, page: false }
}
impl IconBtn {
    pub fn size(self, size: f32) -> Self {
        IconBtn { size, ..self }
    }
    pub fn on(self, active: bool) -> Self {
        IconBtn { active, ..self }
    }
    pub fn bg(self) -> Self {
        IconBtn { bg: true, ..self }
    }
    pub fn enabled(self, enabled: bool) -> Self {
        IconBtn { enabled, ..self }
    }
    pub fn page(self, active: bool) -> Self {
        IconBtn { page: true, active, ..self }
    }
}

/// The corner radius of controls.
pub const RADIUS: f32 = 4.0;
/// The corner radius of panels, popovers and cards.
pub const PANEL_RADIUS: f32 = 8.0;

impl Ui<'_> {
    /// The background of a button: a fill with a thin edge that is stronger at one side.
    pub fn raised(&mut self, r: Rect, radius: f32, fill: Color, line: f32) {
        let th = self.th;
        self.c.fill_round(r, radius, fill);
        if line > 0.01 {
            self.c.hairline_round(r, radius, th.ctl_line.alpha(line));
            let px = 1.0 / self.c.px_scale();
            let y = if th.dark { r.t } else { r.b - px };
            self.c.fill(rect(r.l + radius, y, r.w() - radius * 2.0, px), th.ctl_edge.alpha(line * 0.6));
        }
    }
    /// The short line in the accent color that marks the current one of some controls.
    pub fn mark_below(&mut self, r: Rect, w: f32, t: f32) {
        if t > 0.01 {
            let w = w * t;
            self.c.fill_round(rect(r.center().x - w / 2.0, r.b - 3.0, w, 3.0), 1.5, self.th.accent.alpha(t));
        }
    }

    pub fn icon_button(&mut self, id: Id, r: Rect, b: IconBtn) -> Resp {
        let mut o = self.interact(id, r);
        let on = self.anim(id ^ 0x33, if b.active && !b.page { 1.0 } else { 0.0 }, 24.0);
        let th = self.th;
        if !b.enabled {
            o.clicked = false;
            o.h = 0.0;
        }
        let base = if b.bg {
            th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p)
        } else {
            th.subtle.alpha(o.h).mix(th.subtle_press, o.p)
        };
        let fill = base.mix(th.accent.mix(th.accent_hover, o.h).mix(th.accent_press, o.p), on);
        if b.page && b.active {
            self.list_entry(r, o.h, o.p, true);
        } else {
            self.raised(r, RADIUS, fill, if b.bg { 1.0 - on } else { 0.0 });
        }
        let col = th.text.mix(th.on_accent, on).alpha(if b.enabled { 1.0 - 0.2 * o.p } else { 0.36 });
        self.c.icon(b.icon, r, b.size, col);
        let on = b.active.then_some(true);
        let n = self.node(id, r, Role::Button, b.tip.split('\t').next().unwrap_or(""));
        n.enabled &= b.enabled;
        n.on = on;
        self.tooltip(&o, r, b.tip);
        o
    }

    /// The width that a button needs for its text.
    /// The places of the buttons at the lower right side of a dialog, from right to left.
    pub fn dialog_buttons<const N: usize>(&self, right: f32, y: f32, labels: [&str; N]) -> [Rect; N] {
        let mut x = right + 8.0;
        labels.map(|s| {
            let w = self.button_width(s).max(90.0);
            x -= w + 8.0;
            rect(x, y, w, 32.0)
        })
    }
    pub fn button_width(&self, text: &str) -> f32 {
        self.c.measure(text, &ts(14.0, self.th.text), 0.0).0.ceil() + 24.0
    }
    /// The background of an entry in a list from which the user selects one value.
    pub fn list_entry(&mut self, r: Rect, h: f32, p: f32, on: bool) {
        let th = self.th;
        let fill = if on { th.subtle } else { th.subtle.alpha(h) };
        self.c.fill_round(r, RADIUS, fill.mix(th.subtle_press, p));
        if on {
            self.c.fill_round(Rect::centered(pt(r.l + 1.5, r.center().y), 3.0, 16.0), 1.5, th.accent);
        }
    }

    pub fn button(&mut self, id: Id, r: Rect, label: &str, kind: Kind) -> Resp {
        self.button_icon(id, r, label, None, kind)
    }
    pub fn button_icon(&mut self, id: Id, r: Rect, label: &str, icon: Option<&'static str>, kind: Kind) -> Resp {
        let o = self.interact(id, r);
        self.node(id, r, Role::Button, label);
        let th = self.th;
        let (bg, fg, line) = match kind {
            Kind::Primary => (th.accent.mix(th.accent_hover, o.h).mix(th.accent_press, o.p), th.on_accent, 0.0),
            Kind::Normal => (th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), th.text, 1.0),
        };
        let fg = fg.alpha(if self.enabled { 1.0 - 0.25 * o.p } else { 0.4 });
        self.raised(r, RADIUS, bg, line);
        let st = ts(14.0, fg).center();
        match icon {
            None => self.c.text(label, r, &st),
            Some(i) => {
                let (w, _) = self.c.measure(label, &st, 0.0);
                let x = r.center().x - (w + 22.0) / 2.0;
                self.c.icon(i, rect(x, r.t, 16.0, r.h()), 15.0, fg);
                self.c.text(label, rect(x + 22.0, r.t, w + 2.0, r.h()), &TextStyle { align: Align::Left, ..st });
            }
        }
        o
    }

    pub fn toggle(&mut self, id: Id, at: Rect, v: &mut bool) -> bool {
        let r = Rect::centered(at.center(), 40.0, 20.0);
        let r = r.offset(at.r - r.r, 0.0);
        let o = self.interact(id, r);
        if o.clicked && self.enabled {
            *v = !*v;
        }
        self.node(id, r, Role::Check, "").on = Some(*v);
        self.switch(id, r, *v, o.h, o.p);
        o.clicked && self.enabled
    }

    /// Draws a switch of 40 x 20 units. The knob grows below the pointer and during a press.
    pub fn switch(&mut self, id: Id, r: Rect, v: bool, h: f32, p: f32) {
        let t = self.anim(id ^ 0x44, if v { 1.0 } else { 0.0 }, 22.0);
        let th = self.th;
        let k = if self.enabled { 1.0 } else { 0.4 };
        let off = th.subtle.mix(th.ctl_hover, h).mix(th.ctl_press, p);
        let on = th.accent.mix(th.accent_hover, h).mix(th.accent_press, p);
        self.c.fill_round(r, 10.0, off.mix(on, t).alpha(k));
        if t < 0.99 {
            self.c.stroke_round(r.inset(0.5), 9.5, 1.0, th.strong.alpha((1.0 - t) * k));
        }
        let size = 12.0 + 2.0 * h;
        let w = size + 3.0 * p;
        let x = r.l + 10.0 + 20.0 * t - w / 2.0 + if v { -1.5 * p } else { 1.5 * p };
        self.c.fill_round(rect(x, r.center().y - size / 2.0, w, size), size / 2.0, th.text2.mix(th.on_accent, t).alpha(k));
    }

    pub fn checkbox(&mut self, id: Id, r: Rect, label: &str, v: &mut bool) -> bool {
        let o = self.interact(id, r);
        if o.clicked && self.enabled {
            *v = !*v;
        }
        self.node(id, r, Role::Check, label).on = Some(*v);
        let t = self.anim(id ^ 0x44, if *v { 1.0 } else { 0.0 }, 28.0);
        let th = self.th;
        let k = if self.enabled { 1.0 } else { 0.4 };
        let b = rect(r.l, r.center().y - 9.0, 18.0, 18.0).round();
        let off = th.subtle.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p);
        let on = th.accent.mix(th.accent_hover, o.h).mix(th.accent_press, o.p);
        self.c.fill_round(b, RADIUS, off.mix(on, t).alpha(k));
        if t < 0.99 {
            self.c.stroke_round(b.inset(0.5), RADIUS - 0.5, 1.0, th.strong.alpha((1.0 - t) * k));
        }
        if t > 0.01 {
            self.c.icon_bold("check", b, 13.0, th.on_accent.alpha(t * k));
        }
        if !label.is_empty() {
            self.c.text(label, Rect { l: b.r + 8.0, ..r }, &ts(14.0, th.text.alpha(k)));
        }
        o.clicked && self.enabled
    }

    /// A horizontal slider. Returns true while the value changes.
    pub fn slider(&mut self, id: Id, r: Rect, v: &mut f32, min: f32, max: f32, step: f32) -> bool {
        self.slider_ticks(id, r, v, min, max, step, 0)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn slider_ticks(&mut self, id: Id, r: Rect, v: &mut f32, min: f32, max: f32, step: f32, ticks: usize) -> bool {
        let o = self.interact(id, r.inset2(0.0, 0.0));
        let th = self.th;
        let kw = 18.0;
        let mut changed = false;
        if (o.held || (o.pressed && self.i.pressed)) && self.enabled {
            let t = ((self.i.mouse.x - r.l - kw / 2.0) / (r.w() - kw)).clamp(0.0, 1.0);
            let mut n = min + (max - min) * t;
            if step > 0.0 {
                n = (n / step).round() * step;
            }
            n = n.clamp(min, max);
            changed = n != *v;
            *v = n;
        }
        let one = step.max((max - min) / 50.0);
        let n = match self.slider_nudge(id) {
            Nudge::Steps(n) => *v + one * n,
            Nudge::To(n) => n,
        };
        if n != *v && self.enabled {
            let n = if step > 0.0 { (n / step).round() * step } else { n }.clamp(min, max);
            changed = n != *v;
            *v = n;
        }
        self.node(id, r, Role::Slider, "").range = Some((*v, min, max));
        let t = ((*v - min) / (max - min)).clamp(0.0, 1.0);
        let y = r.center().y;
        let k = if self.enabled { 1.0 } else { 0.4 };
        let tr = rect(r.l, y - 2.0, r.w(), 4.0);
        let x = r.l + (r.w() - kw) * t + kw / 2.0;
        self.c.fill_round(tr, 2.0, th.strong.alpha(0.8 * k));
        self.c.fill_round(Rect { r: x, ..tr }, 2.0, th.accent.alpha(k));
        for i in 0..ticks {
            let tx = r.l + kw / 2.0 + (r.w() - kw) * i as f32 / (ticks - 1) as f32;
            self.c.fill(rect(tx - 0.5, y + 10.0, 1.0, 3.0), th.text3.alpha(0.8 * k));
        }
        self.knob(pt(x, y), kw / 2.0, o.h, o.p, k);
        changed
    }

    /// Draws the round grip of a slider with a dot in the accent color.
    pub fn knob(&mut self, at: Pt, radius: f32, h: f32, p: f32, k: f32) {
        let th = self.th;
        let line = if th.dark { rgba(0xffffff, 0.10) } else { rgba(0, 0.16) };
        self.c.shadow(Rect::centered(at, radius * 2.0, radius * 2.0), radius, 3.0, 1.0, rgba(0, 0.18 * k));
        self.c.circle(at, radius, th.knob);
        self.c.stroke_circle(at, radius - 0.5, 1.0, line);
        self.c.circle(at, radius * (0.56 + 0.12 * h - 0.14 * p), th.accent.mix(th.knob, 1.0 - k));
    }

    /// Adds the keyboard and screen reader functions to a slider with its own look.
    pub fn slider_keys(&mut self, id: Id, r: Rect, name: &str, v: &mut f32, min: f32, max: f32) -> bool {
        let n = match self.slider_nudge(id) {
            Nudge::Steps(n) => *v + (max - min) / 50.0 * n,
            Nudge::To(n) => n,
        };
        let changed = n != *v && self.enabled;
        if changed {
            *v = n.clamp(min, max);
        }
        self.node(id, r, Role::Slider, name).range = Some((*v, min, max));
        changed
    }

    pub fn segmented(&mut self, id: Id, r: Rect, items: &[&str], sel: usize) -> Option<usize> {
        let th = self.th;
        let n = items.len().max(1);
        let w = r.w() / n as f32;
        let mut out = None;
        self.c.fill_round(r, RADIUS, th.subtle);
        self.c.hairline_round(r, RADIUS, th.ctl_line);
        for (i, label) in items.iter().enumerate() {
            let b = rect(r.l + w * i as f32, r.t, w, r.h());
            let o = self.interact(id ^ idn("seg", i), b);
            let n = self.node(o.id, b, Role::Radio, label);
            (n.on, n.group) = (Some(i == sel), id);
            let t = self.anim(id ^ idn("segon", i), if i == sel { 1.0 } else { 0.0 }, 24.0);
            let a = if self.enabled { 1.0 } else { 0.4 };
            if t < 0.99 {
                self.c.fill_round(b.inset(3.0), RADIUS - 1.0, th.subtle.mix(th.subtle_press, o.p).alpha(o.h * (1.0 - t)));
            }
            if t > 0.01 {
                self.raised(b, RADIUS, if th.dark { rgba(0xffffff, 0.09) } else { Color::WHITE }.alpha(t), t);
                self.mark_below(b, 16.0, t * a);
            }
            self.c.text(label, b, &ts(14.0, th.text2.mix(th.text, t.max(o.h)).alpha(a)).center());
            if o.clicked && i != sel {
                out = Some(i);
            }
        }
        out
    }

    /// Opens a popup menu below `anchor`. The result arrives in `menu_pick` on a later frame.
    pub fn open_menu(&mut self, id: Id, anchor: Rect, items: Vec<MenuItem>, min_w: f32) {
        if self.m.menu_closed.is_some_and(|(i, t)| i == id && t.elapsed().as_millis() < 220) {
            return;
        }
        self.menu = Some(super::core::MenuRequest { id, anchor, items, min_w });
    }
    /// The entry that the user selected in the menu with this id.
    pub fn menu_pick(&mut self, id: Id) -> Option<usize> {
        match self.m.menu_result {
            Some((i, n)) if i == id => {
                self.m.menu_result = None;
                Some(n)
            }
            _ => None,
        }
    }

    pub fn dropdown(&mut self, id: Id, r: Rect, label: &str, items: &[&str], sel: Option<usize>) -> Option<usize> {
        let o = self.interact(id, r);
        self.node(id, r, Role::Menu, "").text = label.to_string();
        let th = self.th;
        let k = if self.enabled { 1.0 } else { 0.4 };
        self.raised(r, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p).alpha(k), k);
        self.c.text(label, Rect { l: r.l + 11.0, r: r.r - 28.0, ..r }, &ts(14.0, th.text.alpha(k)));
        self.c.icon("chevron-down", Rect { l: r.r - 26.0, r: r.r - 8.0, ..r }.offset(0.0, 1.5 * o.p), 14.0, th.text2.alpha(k));
        if o.pressed && self.enabled {
            let list = items
                .iter()
                .enumerate()
                .map(|(i, s)| if s.is_empty() { MenuItem::sep() } else { MenuItem::new(s).pick(sel == Some(i)) })
                .collect();
            self.open_menu(id, r, list, r.w());
        }
        self.menu_pick(id)
    }

    /// A single-line text field. Returns (changed, submitted, focused).
    pub fn text_field(&mut self, id: Id, r: Rect, s: &mut String, placeholder: &str, st: Option<TextStyle>) -> (bool, bool, bool) {
        let th = self.th;
        let st = st.unwrap_or(ts(14.0, th.text));
        let o = self.interact(id, r);
        if o.hover {
            self.cursor = Cursor::IBeam;
        }
        if o.pressed && self.m.focus != Some(id) {
            self.m.focus = Some(id);
            edit::select_all(self, id, s);
        }
        self.node(id, r, Role::Field, placeholder).text = s.clone();
        let focus = self.m.focus == Some(id);
        if focus && self.m.select == Some(id) {
            self.m.select = None;
            edit::select_all(self, id, s);
        }
        let f = self.anim(id ^ 0x55, if focus { 1.0 } else { 0.0 }, 24.0);
        self.c.fill_round(r, RADIUS, th.field.mix(th.ctl_hover, o.h * (1.0 - f)).mix(th.field_focus, f));
        self.c.hairline_round(r, RADIUS, th.ctl_line);
        // The lower edge is a line that becomes the accent color with the focus.
        let line = 1.0 + f;
        self.c.clip(Rect { t: r.b - line, ..r }, || {
            self.c.fill_round(r, RADIUS, th.strong.mix(th.accent, f));
        });
        let inner = r.inset2(9.0, 0.0);
        let (mut changed, mut submit) = (false, false);
        if let Some((_, t)) = self.m.typed.take_if(|t| t.0 == id) {
            *s = t;
            changed = true;
            self.m.focus_next = Some(id);
            self.animating = true;
        }
        if focus {
            changed |= edit::handle_keys(self, id, s, None, false);
            if self.key(VK_RETURN, "") {
                submit = true;
                self.m.focus = None;
            }
            if self.key(VK_ESCAPE, "") {
                self.m.focus = None;
            }
        }
        let mut st2 = st;
        st2.wrap = false;
        let avail = if st.align == Align::Left { 1e4 } else { inner.w() };
        if let Some(l) = self.c.layout(s, &st2, avail, r.h()) {
            let mut scroll = 0.0;
            if focus && st.align == Align::Left {
                let c = self.m.edits.get(&id).map_or(0, |e| e.caret);
                let cx = edit::caret_rect(&l, c).l;
                scroll = (cx - inner.w() + 2.0).max(0.0);
            }
            let org = pt(inner.l - scroll, r.t);
            let mouse = self.i.mouse - org;
            if focus && !(o.pressed && self.m.edits.get(&id).is_some_and(|e| e.caret != e.anchor)) {
                edit::handle_mouse(self, id, &o, s, &l, mouse);
            }
            self.clipped(inner.inset2(-2.0, 0.0), |ui| {
                if focus {
                    edit::draw_selection(ui, id, &l, org, th.accent.alpha(0.4));
                }
                if s.is_empty() && !placeholder.is_empty() {
                    ui.c.text(placeholder, inner, &TextStyle { color: th.text3, ..st });
                }
                ui.c.draw_layout(&l, org, st.color);
                if focus {
                    edit::draw_caret(ui, id, &l, org, th.accent, 1.5);
                }
            });
        }
        (changed, submit, focus)
    }

    /// A round color button.
    pub fn swatch(&mut self, id: Id, c: Pt, radius: f32, color: Color, selected: bool) -> Resp {
        let o = self.interact(id, Rect::centered(c, radius * 2.0 + 6.0, radius * 2.0 + 6.0));
        let named = if self.m.name_next.is_empty() { trf!("Color {0}", color.hex()) } else { String::new() };
        self.node(id, Rect::centered(c, radius * 2.0 + 6.0, radius * 2.0 + 6.0), Role::Radio, &named).on = Some(selected);
        let s = self.anim(id ^ 0x66, if selected { 1.0 } else { 0.0 }, 24.0);
        let r = radius * (1.0 + 0.12 * o.h * (1.0 - s) - 0.16 * s);
        if s > 0.01 {
            self.c.stroke_circle(c, radius + 1.2, 1.8, self.th.accent.alpha(s));
        }
        self.c.circle(c, r, color);
        self.c.stroke_circle(c, r - 0.5, 1.0, if self.th.dark { rgba(0xffffff, 0.16) } else { rgba(0, 0.14) });
        o
    }

    /// The multicolor button that opens the color picker.
    pub fn wheel_swatch(&mut self, id: Id, c: Pt, radius: f32, selected: bool) -> Resp {
        let o = self.interact(id, Rect::centered(c, radius * 2.0 + 6.0, radius * 2.0 + 6.0));
        self.node(id, Rect::centered(c, radius * 2.0 + 6.0, radius * 2.0 + 6.0), Role::Button, tr("More colors"));
        color_wheel(self.c, c, radius * (1.0 + 0.1 * o.h));
        if selected {
            self.c.stroke_circle(c, radius + 2.0, 1.8, self.th.accent);
        }
        o
    }
}

/// A disc with all hues around a white center.
pub fn color_wheel(c: &Canvas, at: Pt, r: f32) {
    const N: usize = 36;
    for i in 0..N {
        let a0 = i as f32 / N as f32 * std::f32::consts::TAU;
        let a1 = (i as f32 + 1.25) / N as f32 * std::f32::consts::TAU;
        let p = |a: f32| pt(at.x + a.cos() * r, at.y + a.sin() * r);
        if let Some(g) = c.poly(&[at, p(a0), p((a0 + a1) / 2.0), p(a1)], true) {
            c.fill_geo(&g, Color::from_hsv(i as f32 / N as f32, 0.85, 1.0));
        }
    }
    unsafe {
        use windows::Win32::Graphics::Direct2D::Common::*;
        use windows::Win32::Graphics::Direct2D::*;
        let rt: &ID2D1RenderTarget = &c.dc;
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: Color::WHITE.d2d() },
            D2D1_GRADIENT_STOP { position: 0.8, color: Color::WHITE.alpha(0.0).d2d() },
        ];
        let Ok(coll) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
        if let Ok(b) = rt.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: at.v(),
                gradientOriginOffset: Default::default(),
                radiusX: r,
                radiusY: r,
            },
            None,
            &coll,
        ) {
            c.dc.FillEllipse(&D2D1_ELLIPSE { point: at.v(), radiusX: r, radiusY: r }, &b);
        }
    }
}
