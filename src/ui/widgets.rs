//! The standard controls: buttons, toggles, sliders, fields and swatches.

use super::access::{Nudge, Role};
use super::core::*;
use super::edit;
use super::menu::MenuItem;
use crate::gfx::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Ghost,
}

pub struct IconBtn {
    pub icon: &'static str,
    pub tip: &'static str,
    pub size: f32,
    pub active: bool,
    pub bg: bool,
    pub enabled: bool,
    pub radius: f32,
}

pub fn ib(icon: &'static str, tip: &'static str) -> IconBtn {
    IconBtn { icon, tip, size: 16.0, active: false, bg: false, enabled: true, radius: 99.0 }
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
    pub fn radius(self, radius: f32) -> Self {
        IconBtn { radius, ..self }
    }
}

impl Ui<'_> {
    pub fn icon_button(&mut self, id: Id, r: Rect, b: IconBtn) -> Resp {
        let mut o = self.interact(id, r);
        let on = self.anim(id ^ 0x33, if b.active { 1.0 } else { 0.0 }, 24.0);
        let th = self.th;
        if !b.enabled {
            o.clicked = false;
            o.h = 0.0;
        }
        let base = if b.bg { th.ctl } else { th.ctl.alpha(0.0) };
        let hov = base.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p);
        let fill = hov.mix(th.accent.mix(th.accent_hover, o.h), on);
        self.c.fill_round(r, b.radius, fill);
        let col = th.text.mix(Color::WHITE, on).alpha(if b.enabled { 1.0 } else { 0.35 });
        let s = b.size * (1.0 - 0.06 * o.p);
        self.c.icon(b.icon, r, s, col);
        let on = b.active.then_some(true);
        let n = self.node(id, r, Role::Button, b.tip.split('\t').next().unwrap_or(""));
        n.enabled &= b.enabled;
        n.on = on;
        self.tooltip(&o, r, b.tip);
        o
    }

    pub fn button(&mut self, id: Id, r: Rect, label: &str, kind: Kind) -> Resp {
        self.button_icon(id, r, label, None, kind)
    }
    pub fn button_icon(&mut self, id: Id, r: Rect, label: &str, icon: Option<&'static str>, kind: Kind) -> Resp {
        let o = self.interact(id, r);
        self.node(id, r, Role::Button, label);
        let th = self.th;
        let (bg, fg) = match kind {
            Kind::Primary => (th.accent.mix(th.accent_hover, o.h).mix(rgb(0x0062d6), o.p), Color::WHITE),
            Kind::Normal => (th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), th.text),
            Kind::Ghost => (th.ctl_hover.alpha(o.h).mix(th.ctl_press, o.p), th.text),
        };
        let fg = if self.enabled { fg } else { fg.alpha(0.4) };
        self.c.fill_round(r, (r.h() / 2.0).min(if kind == Kind::Ghost { 6.0 } else { 7.0 }), bg);
        let st = ts(13.0, fg).w(if kind == Kind::Primary { 600 } else { 500 }).center();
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
        let r = Rect::centered(at.center(), 38.0, 22.0);
        let r = r.offset(at.r - r.r, 0.0);
        let o = self.interact(id, r);
        if o.clicked && self.enabled {
            *v = !*v;
        }
        self.node(id, r, Role::Check, "").on = Some(*v);
        let t = self.anim(id ^ 0x44, if *v { 1.0 } else { 0.0 }, 20.0);
        let th = self.th;
        let k = if self.enabled { 1.0 } else { 0.4 };
        self.c.fill_round(r, 11.0, th.track.mix(th.accent, t).alpha(k));
        let w = 18.0 + 4.0 * o.p;
        let x = r.l + 2.0 + (r.w() - 4.0 - w) * t;
        let kn = rect(x, r.t + 2.0, w, 18.0);
        self.c.shadow(kn, 9.0, 5.0, 1.0, rgba(0, 0.25 * k));
        self.c.fill_round(kn, 9.0, Color::WHITE.alpha(k));
        o.clicked && self.enabled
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
        let b = rect(r.l, r.center().y - 8.0, 16.0, 16.0).round();
        self.c.fill_round(b, 4.5, th.track.mix(th.ctl_hover, o.h * 0.5).mix(th.accent, t).alpha(k));
        if t > 0.01 {
            self.c.icon_w("check", b, 12.0, Color::WHITE.alpha(t * k), 3.6);
        }
        if !label.is_empty() {
            self.c.text(label, Rect { l: b.r + 8.0, ..r }, &ts(13.0, th.text.alpha(k)));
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
        let (kw, kh) = (18.0, 14.0);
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
        let x = r.l + (r.w() - kw) * t;
        self.c.fill_round(tr, 2.0, th.track.alpha(k));
        self.c.fill_round(Rect { r: x + kw / 2.0, ..tr }, 2.0, th.accent.alpha(k));
        for i in 0..ticks {
            let tx = r.l + kw / 2.0 + (r.w() - kw) * i as f32 / (ticks - 1) as f32;
            self.c.fill(rect(tx - 0.5, y + 9.0, 1.0, 3.0), th.text3.alpha(0.6 * k));
        }
        let kn = Rect::centered(pt(x + kw / 2.0, y), kw, kh);
        self.c.shadow(kn, kh / 2.0, 5.0, 1.0, rgba(0, 0.35 * k));
        self.c.fill_round(kn, kh / 2.0, th.knob.mix(Color::WHITE, o.h).alpha(k));
        changed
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
        let gap = 6.0;
        let w = (r.w() - gap * (n - 1) as f32) / n as f32;
        let mut out = None;
        for (i, label) in items.iter().enumerate() {
            let b = rect(r.l + (w + gap) * i as f32, r.t, w, r.h());
            let o = self.interact(id ^ idn("seg", i), b);
            let n = self.node(o.id, b, Role::Radio, label);
            (n.on, n.group) = (Some(i == sel), id);
            let t = self.anim(id ^ idn("segon", i), if i == sel { 1.0 } else { 0.0 }, 24.0);
            let base = th.ctl.mix(th.ctl_hover, o.h).mix(th.accent.mix(th.accent_hover, o.h), t);
            self.c.fill_round(b, 7.0, base);
            self.c.text(label, b, &ts(13.0, th.text.mix(Color::WHITE, t)).w(500).center());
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
        self.c.fill_round(r, 7.0, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p).alpha(k));
        self.c.text(label, Rect { l: r.l + 10.0, r: r.r - 26.0, ..r }, &ts(13.0, th.text.alpha(k)).w(500));
        self.c.icon("chevron-down", Rect { l: r.r - 24.0, r: r.r - 6.0, ..r }, 13.0, th.text2.alpha(k));
        if o.pressed && self.enabled {
            let list = items
                .iter()
                .enumerate()
                .map(|(i, s)| if s.is_empty() { MenuItem::sep() } else { MenuItem::new(s).check(sel == Some(i)) })
                .collect();
            self.open_menu(id, r, list, r.w());
        }
        self.menu_pick(id)
    }

    /// A single-line text field. Returns (changed, submitted, focused).
    pub fn text_field(&mut self, id: Id, r: Rect, s: &mut String, placeholder: &str, st: Option<TextStyle>) -> (bool, bool, bool) {
        let th = self.th;
        let st = st.unwrap_or(ts(13.0, th.text));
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
        self.c.fill_round(r, 7.0, th.field);
        self.c.hairline_round(r, 7.0, th.line);
        if f > 0.01 {
            self.c.stroke_round(r.inset(0.75), 6.5, 1.5, th.accent.alpha(f));
        }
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
        let named = if self.m.name_next.is_empty() { format!("Color {}", color.hex()) } else { String::new() };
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
        self.node(id, Rect::centered(c, radius * 2.0 + 6.0, radius * 2.0 + 6.0), Role::Button, "More colors");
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
