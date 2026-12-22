//! The drawing area of the annotation window: view, selection, tools and text input.

use super::background;
use super::doc::*;
use super::editor::*;
use super::picker::checker;
use super::render::{self, *};
use crate::gfx::*;
use crate::settings;
use crate::ui::{edit, *};
use std::cell::Cell;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// The text input of the text object that the user edits.
pub const EDIT: Id = id("stage-text");
const HALO: Color = rgba(0x3d9bff, 0.45);

thread_local! {
    /// The view of the last frame: origin on the screen, units per output pixel and the
    /// offset from document to output positions. Only one window draws at a time.
    static VIEW: Cell<(Pt, f32, Pt)> = const { Cell::new((Pt { x: 0.0, y: 0.0 }, 1.0, Pt { x: 0.0, y: 0.0 })) };
}

impl Editor {
    pub fn to_screen(&self, _ui: &Ui, p: Pt) -> Pt {
        let (o, k, off) = VIEW.get();
        o + (p + off) * k
    }
    pub fn from_screen_raw(&self, p: Pt) -> Pt {
        let (o, k, off) = VIEW.get();
        (p - o) * (1.0 / k) - off
    }

    pub fn set_zoom(&mut self, z: f32) {
        self.zoom = z.clamp(0.05, 16.0);
        self.fit = false;
    }
    pub fn zoom_by(&mut self, k: f32) {
        self.set_zoom(self.zoom * k)
    }

    /// Calculates the view and handles scrolling and zooming.
    fn view(&mut self, ui: &mut Ui, r: Rect) {
        let s = ui.c.px_scale();
        let (p, v) = placement(&self.st);
        let off = p.content.tl() - v.tl();
        if self.fit {
            let m = 34.0;
            let z = ((r.w() - m * 2.0) * s / p.w).min((r.h() - m * 2.0) * s / p.h);
            let snapped = if z >= 1.0 { 1.0 } else { z };
            self.zoom = snapped.clamp(0.02, 16.0);
            self.pan = pt(p.w / 2.0, p.h / 2.0);
        }
        let over = ui.hovering(r);
        if over && ui.i.wheel != Pt::default() {
            let w = ui.i.wheel;
            if ui.i.ctrl {
                let at = (ui.i.mouse - r.center()) * (s / self.zoom) + self.pan;
                self.set_zoom(self.zoom * 1.12f32.powf(w.y));
                self.pan = at - (ui.i.mouse - r.center()) * (s / self.zoom);
            } else if !self.fit || p.w * self.zoom / s > r.w() || p.h * self.zoom / s > r.h() {
                self.fit = false;
                let d = if ui.i.shift { pt(w.y, 0.0) } else { w };
                self.pan = self.pan - d * (90.0 * s / self.zoom);
            }
        }
        if !self.fit {
            // At least a part of the image stays visible.
            let half = pt(r.w(), r.h()) * (0.5 * s / self.zoom);
            let m = 60.0 * s / self.zoom;
            self.pan.x = self.pan.x.clamp(m.min(p.w / 2.0) - half.x, p.w - m.min(p.w / 2.0) + half.x);
            self.pan.y = self.pan.y.clamp(m.min(p.h / 2.0) - half.y, p.h - m.min(p.h / 2.0) + half.y);
        }
        let k = self.zoom / s;
        let o = r.center() - self.pan * k;
        // The origin is on a full screen pixel, thus the image is sharp at 100 %.
        let o = pt((o.x * s).round() / s, (o.y * s).round() / s);
        VIEW.set((o, k, off));
    }

    pub fn stage(&mut self, ui: &mut Ui, r: Rect) {
        self.view(ui, r);
        self.input(ui, r);
        let (o, k, _) = VIEW.get();
        let (p, _) = placement(&self.st);
        let out = rect(o.x, o.y, p.w * k, p.h * k);
        let th = ui.th;
        let c = ui.c;
        if !self.st.doc.bg.active() {
            c.shadow(out, 0.0, 22.0, 5.0, rgba(0, if th.dark { 0.5 } else { 0.2 }));
        }
        let clear_bg = matches!(self.st.doc.bg.fill, background::Fill::Color(k) if k.a < 1.0);
        if clear_bg || (self.st.base.maybe_alpha() && !self.st.doc.bg.active()) {
            c.clip(r, || checker(c, out.intersect(&r.inset(-20.0)), 9.0, th.dark));
        }
        c.with(scale_translate(k, o.x, o.y), || draw(c, &self.st));
        ui.clipped(r, |ui| self.overlay(ui, r));
    }

    /// Selection marks, handles and hints above the image.
    fn overlay(&mut self, ui: &mut Ui, r: Rect) {
        let (o, k, off) = VIEW.get();
        let c = ui.c;
        let to = |p: Pt| o + (p + off) * k;
        let to_rect = |q: Rect| Rect::from_pts(to(q.tl()), to(q.br()));
        let th = ui.th;
        let single = self.sel.len() == 1;
        let drawing = matches!(self.gesture, Gesture::Draw { .. } | Gesture::Smart { .. });
        for sid in &self.sel {
            let Some(obj) = self.st.obj(*sid) else { continue };
            if drawing {
                continue;
            }
            match &obj.shape {
                Shape::Line { .. } | Shape::Arrow { .. } | Shape::Pencil { .. } => {
                    // The object is drawn again above its halo.
                    c.with(scale_translate(k, o.x + off.x * k, o.y + off.y * k), || {
                        draw_ink(c, obj, Some((HALO, 2.6 / k)));
                        draw_ink(c, obj, None);
                    });
                }
                Shape::Counter { at, .. } => {
                    let q = counter_radius(obj.width) * k;
                    c.stroke_circle(to(*at), q + 2.5, 2.0, th.accent);
                }
                Shape::Highlight { .. } => c.stroke_round(to_rect(obj.bounds()).inset(-2.0), 4.0, 1.5, th.accent),
                _ => {
                    let q = to_rect(obj.frame().unwrap_or(obj.bounds()));
                    c.stroke(q, 3.0, rgba(0xffffff, 0.35));
                    c.stroke(q, 1.5, th.accent);
                }
            }
            if single {
                for (h, p) in obj.handles() {
                    let at = to(p);
                    match h {
                        Handle::Bend => {
                            handle(c, at, 5.0, obj.color.alpha(1.0));
                        }
                        Handle::Size if matches!(obj.shape, Shape::Text { .. }) => {
                            let q = Rect::centered(at, 9.0, 9.0);
                            c.fill_round(q.inset(-1.5), 3.0, Color::WHITE);
                            c.fill_round(q, 2.0, th.accent);
                        }
                        _ => handle(c, at, 5.6, th.accent),
                    }
                }
            }
        }
        if let Gesture::Marquee { from, .. } = &self.gesture {
            let q = Rect::from_pts(to(*from), ui.i.mouse);
            c.fill(q, th.accent.alpha(0.14));
            c.stroke(q, 1.0, th.accent);
        }
        self.text_input(ui);

        let inside = ui.hovering(r);
        // A preview of the next counter follows the pointer.
        if self.tool == Tool::Counter && inside && matches!(self.gesture, Gesture::None) && self.dropper.is_none() && ui.cursor == Cursor::Cross {
            let n = self.st.doc.start.unwrap_or(self.st.next_number());
            let s = settings::get();
            let at = self.from_screen_raw(ui.i.mouse);
            let g = Obj { id: 0, shape: Shape::Counter { at, n, style: s.counter_style }, color: s.color, width: self.stroke() };
            c.opacity(0.4, || c.with(scale_translate(k, o.x + off.x * k, o.y + off.y * k), || draw_ink(c, &g, None)));
        }
        if self.dropper.is_some() && inside {
            self.dropper_glass(ui);
        }
        if let Some(p) = self.drop_at {
            let a = to_rect(self.st.doc.area);
            c.fill(r, rgba(0, 0.25));
            let q = {
                let d = self.from_screen_raw(p);
                let area = self.st.doc.area;
                if area.inset2(area.w() * 0.14, area.h() * 0.14).contains(d) {
                    a
                } else if (d.x - area.r) / area.w() > (d.y - area.b) / area.h() {
                    rect(a.r, a.t, 90.0, a.h())
                } else {
                    rect(a.l, a.b, a.w(), 70.0)
                }
            };
            c.fill_round(q.inset(2.0), 8.0, th.accent.alpha(0.25));
            c.stroke_round(q.inset(3.0), 7.0, 2.5, th.accent);
            crate::ui::glass::hint(ui, pt(r.center().x, r.t + 40.0), "Drop to combine the images", 1.0);
        }
    }

    // --- Pointer ---

    /// The topmost object at the position. Large objects do not block the drawing tools.
    fn hit(&self, p: Pt, k: f32) -> Option<u32> {
        let tol = 4.0 / k;
        let select = self.tool == Tool::Select;
        let free = matches!(self.tool, Tool::Pencil | Tool::Highlight);
        let order = |o: &&Obj| match o.shape {
            Shape::Counter { .. } => 0,
            Shape::Picture { .. } | Shape::Redact { .. } => 3,
            Shape::Spotlight { .. } => 4,
            Shape::Highlight { .. } => 2,
            _ => 1,
        };
        let mut v: Vec<&Obj> = self.st.doc.objs.iter().rev().collect();
        v.sort_by_key(order);
        v.into_iter()
            .find(|o| {
                let chosen = self.sel.contains(&o.id);
                let area = matches!(
                    o.shape,
                    Shape::Picture { .. } | Shape::Spotlight { .. } | Shape::Redact { .. } | Shape::Highlight { .. }
                ) || matches!(o.shape, Shape::Rect { filled: true, .. } | Shape::Ellipse { filled: true, .. });
                let same = match self.tool {
                    Tool::Redact => matches!(o.shape, Shape::Redact { .. }),
                    Tool::Spotlight => matches!(o.shape, Shape::Spotlight { .. }),
                    Tool::RectFill => matches!(o.shape, Shape::Rect { filled: true, .. }),
                    _ => false,
                };
                let text_only = self.tool == Tool::Text && !matches!(o.shape, Shape::Text { .. });
                let allowed = select || (chosen && !text_only) || (!free && !text_only && (!area || same));
                allowed && o.hit(p, tol)
            })
            .map(|o| o.id)
    }

    fn input(&mut self, ui: &mut Ui, r: Rect) {
        let (_, k, _) = VIEW.get();
        let stage = ui.interact(id("stage"), r);
        let m = self.from_screen_raw(ui.i.mouse);
        let (shift, alt, ctrl) = (ui.i.shift, ui.i.alt, ui.i.ctrl);

        // Panning
        let pan = ui.i.space && self.edit.is_none() || ui.i.mdown;
        if let Gesture::Pan { pan } = self.gesture {
            if ui.i.down || ui.i.mdown {
                self.fit = false;
                self.pan = pan - (ui.i.mouse - ui.m.press_at) * (1.0 / k);
                ui.cursor = Cursor::Grab;
                return;
            }
            self.gesture = Gesture::None;
        }
        if pan && stage.hover && !matches!(self.gesture, Gesture::Draw { .. }) {
            ui.cursor = Cursor::Grab;
            if stage.pressed || ui.i.mpressed {
                ui.m.press_at = ui.i.mouse;
                self.gesture = Gesture::Pan { pan: self.pan };
            }
            return;
        }

        if let Some(for_side) = self.dropper {
            if stage.hover {
                ui.cursor = Cursor::Hidden;
            }
            if stage.pressed {
                let c = self.pixel_at(m);
                self.dropper = None;
                if for_side {
                    let bg = &mut self.st.doc.bg;
                    if let Some(s) = &mut self.side {
                        s.picked(bg, c);
                    }
                } else {
                    self.set_color(c);
                }
            }
            return;
        }

        if stage.hover && stage.rclicked {
            self.end_edit();
            let old = self.tool;
            self.tool = Tool::Select;
            let h = self.hit(m, k);
            self.tool = old;
            match h {
                Some(i) if !self.sel.contains(&i) => self.sel = vec![i],
                None => self.sel.clear(),
                _ => {}
            }
            self.context_menu(ui);
            return;
        }

        // Pointer form
        let over_handle = self.handle_at(ui.i.mouse);
        let over = if ctrl { None } else { self.hit(m, k) };
        if stage.hover && matches!(self.gesture, Gesture::None) {
            ui.cursor = match over_handle {
                Some(h) => handle_cursor(h),
                None if self.edit.is_some() && self.edit == over => Cursor::IBeam,
                None if over.is_some() => Cursor::Move,
                None => match self.tool {
                    Tool::Select => Cursor::Arrow,
                    Tool::Text => Cursor::IBeam,
                    _ => Cursor::Cross,
                },
            };
        } else if !matches!(self.gesture, Gesture::None) {
            ui.cursor = match self.gesture {
                Gesture::Move { .. } => Cursor::Move,
                Gesture::Handle { h, .. } => handle_cursor(h),
                Gesture::Marquee { .. } => Cursor::Arrow,
                _ => Cursor::Cross,
            };
        }

        if stage.pressed {
            self.press(ui, &stage, m, over_handle, over);
        } else if !matches!(self.gesture, Gesture::None) {
            self.drag(ui, m, shift, alt, k);
            if !ui.i.down {
                self.release(ui);
            }
        }
    }

    fn handle_at(&self, mouse: Pt) -> Option<Handle> {
        if self.sel.len() != 1 {
            return None;
        }
        let o = self.st.obj(self.sel[0])?;
        let (org, k, off) = VIEW.get();
        let mut v = o.handles();
        v.reverse();
        v.into_iter().find(|(_, p)| (org + (*p + off) * k).dist(mouse) < 9.0).map(|h| h.0)
    }

    fn press(&mut self, ui: &mut Ui, stage: &Resp, m: Pt, handle: Option<Handle>, over: Option<u32>) {
        if let (Some(e), None) = (self.edit, handle) {
            if over == Some(e) {
                // The text input handles this event.
                return;
            }
            self.end_edit();
            if self.tool == Tool::Text && over.is_none() {
                self.sel.clear();
                return;
            }
        }
        if let (Some(h), Some(o)) = (handle, self.sel.first().and_then(|i| self.st.obj(*i))) {
            if h == Handle::Bend && stage.double {
                let sid = o.id;
                if let Some(Shape::Line { bend, .. } | Shape::Arrow { bend, .. }) = self.st.obj_mut(sid).map(|o| &mut o.shape) {
                    *bend = None;
                }
                return;
            }
            self.gesture = Gesture::Handle { h, obj: o.clone() };
            return;
        }
        if let Some(i) = over {
            let is_text = matches!(self.st.obj(i).map(|o| &o.shape), Some(Shape::Text { .. }));
            if is_text && (stage.double || self.tool == Tool::Text) {
                self.sel = vec![i];
                self.begin_edit(ui, i);
                return;
            }
            if ui.i.shift && self.tool == Tool::Select {
                if self.sel.contains(&i) {
                    self.sel.retain(|x| *x != i);
                    return;
                }
                self.sel.push(i);
            } else if !self.sel.contains(&i) {
                self.sel = vec![i];
            }
            let objs = self.st.doc.objs.iter().filter(|o| self.sel.contains(&o.id)).cloned().collect();
            self.gesture = Gesture::Move { from: m, objs, moved: false, dup: false };
            return;
        }
        let s = settings::get();
        let k = self.st.doc.scale;
        self.sel.clear();
        match self.tool {
            Tool::Select => self.gesture = Gesture::Marquee { from: m, keep: vec![] },
            Tool::Text => {
                let size = s.text_size * k;
                let pad = text_pad(s.text_style, size);
                let shape = Shape::Text {
                    at: m - pt(pad.x, size * 0.68),
                    text: String::new(),
                    style: s.text_style,
                    size,
                    wrap: None,
                    area: Rect::from_pts(m, m + pt(size, size)),
                };
                let n = self.st.add(shape, s.color, 0.0);
                self.sel = vec![n];
                self.begin_edit(ui, n);
            }
            Tool::Counter => {
                let n = self.st.doc.start.take().unwrap_or(self.st.next_number());
                let w = self.stroke();
                let i = self.st.add(Shape::Counter { at: m, n, style: s.counter_style }, s.color, w);
                self.gesture = Gesture::Draw { id: Some(i), from: m };
            }
            Tool::Pencil => {
                let w = self.stroke();
                let i = self.st.add(Shape::Pencil { pts: vec![m] }, s.color, w);
                self.gesture = Gesture::Draw { id: Some(i), from: m };
            }
            Tool::Highlight => {
                let w = self.stroke();
                let smart = s.smart_highlight && !ui.i.ctrl && self.line_at(m).is_some();
                let i = self.st.add(Shape::Highlight { pts: vec![m], bars: vec![] }, s.hl_color, w);
                self.gesture = if smart { Gesture::Smart { id: i, from: m } } else { Gesture::Draw { id: Some(i), from: m } };
            }
            _ => self.gesture = Gesture::Draw { id: None, from: m },
        }
    }

    /// The index of the text line at the position.
    fn line_at(&self, p: Pt) -> Option<usize> {
        let l = self.lines.as_ref()?;
        l.iter().position(|l| l.rect.inset2(-l.rect.h() * 0.7, -l.rect.h() * 0.3).contains(p))
    }

    fn drag(&mut self, ui: &mut Ui, m: Pt, shift: bool, alt: bool, k: f32) {
        let s = settings::get();
        let w = self.stroke();
        match &mut self.gesture {
            Gesture::Draw { id: slot, from } => {
                let from = *from;
                let free = matches!(self.tool, Tool::Pencil | Tool::Highlight);
                if !free && self.tool != Tool::Counter && slot.is_none() && (m - from).len() * k < 3.0 {
                    return;
                }
                let area = |ratio: bool| {
                    let mut to = m;
                    if ratio {
                        let d = m - from;
                        let q = d.x.abs().max(d.y.abs());
                        to = from + pt(q * d.x.signum(), q * d.y.signum());
                    }
                    if alt {
                        Rect::from_pts(from - (to - from), to)
                    } else {
                        Rect::from_pts(from, to)
                    }
                };
                let end = if shift { snap_angle(from, m) } else { m };
                let shape = match self.tool {
                    Tool::Rect => Shape::Rect { r: area(shift), filled: false },
                    Tool::RectFill => Shape::Rect { r: area(shift), filled: true },
                    Tool::Ellipse => Shape::Ellipse { r: area(shift), filled: s.ellipse_fill },
                    Tool::Line => Shape::Line { a: from, b: end, bend: None },
                    Tool::Arrow if s.inverse_arrow => Shape::Arrow { a: end, b: from, bend: None, style: s.arrow_style },
                    Tool::Arrow => Shape::Arrow { a: from, b: end, bend: None, style: s.arrow_style },
                    Tool::Redact => {
                        let seed = slot.unwrap_or(self.st.doc.next).wrapping_mul(7919);
                        Shape::Redact { r: area(shift), mode: REDACTS[s.redact_mode as usize % 4].0, strength: s.redact_strength, seed }
                    }
                    Tool::Spotlight => Shape::Spotlight { r: area(shift), ellipse: s.spot_ellipse },
                    Tool::Counter => {
                        let Some(Shape::Counter { n, style, .. }) = slot.and_then(|i| self.st.obj(i)).map(|o| &o.shape) else { return };
                        Shape::Counter { at: m, n: *n, style: *style }
                    }
                    Tool::Pencil | Tool::Highlight => {
                        let Some(o) = slot.and_then(|i| self.st.obj_mut(i)) else { return };
                        if let Shape::Pencil { pts } | Shape::Highlight { pts, .. } = &mut o.shape {
                            if shift {
                                pts.truncate(1);
                                pts.push(snap_angle(from, m));
                            } else if pts.last().is_none_or(|p| p.dist(m) * k > 1.2) {
                                pts.push(m);
                            }
                        }
                        return;
                    }
                    _ => return,
                };
                let color = if self.tool == Tool::Redact { s.redact_color } else { s.color };
                match *slot {
                    Some(i) => {
                        if let Some(o) = self.st.obj_mut(i) {
                            o.shape = shape;
                        }
                    }
                    None => {
                        let i = self.st.add(shape, color, w);
                        *slot = Some(i);
                        self.sel = vec![i];
                    }
                }
            }
            Gesture::Move { from, objs, moved, dup } => {
                let mut d = m - *from;
                if !*moved && d.len() * k < 3.0 {
                    return;
                }
                *moved = true;
                if alt && !*dup {
                    // The originals stay and the copies move.
                    *dup = true;
                    self.sel.clear();
                    let mut fresh = vec![];
                    for o in objs.iter() {
                        if let Some(q) = self.st.obj_mut(o.id) {
                            *q = o.clone();
                        }
                        let i = self.st.add(o.shape.clone(), o.color, o.width);
                        self.sel.push(i);
                        fresh.push(Obj { id: i, ..o.clone() });
                    }
                    *objs = fresh;
                }
                if shift {
                    if d.x.abs() > d.y.abs() {
                        d.y = 0.0;
                    } else {
                        d.x = 0.0;
                    }
                }
                let snap = objs.iter().any(|o| matches!(o.shape, Shape::Picture { .. } | Shape::Redact { .. }));
                let d = if snap { pt(d.x.round(), d.y.round()) } else { d };
                for o in objs.iter() {
                    if let Some(q) = self.st.obj_mut(o.id) {
                        *q = o.moved(d);
                    }
                }
            }
            Gesture::Handle { h, obj } => {
                let n = obj.drag_handle(*h, m, shift, alt);
                if let Some(q) = self.st.obj_mut(obj.id) {
                    *q = n;
                }
            }
            Gesture::Marquee { from, keep } => {
                let q = Rect::from_pts(*from, m);
                self.sel = keep.clone();
                for o in &self.st.doc.objs {
                    if q.intersects(&o.bounds()) && !self.sel.contains(&o.id) {
                        self.sel.push(o.id);
                    }
                }
            }
            Gesture::Smart { id: i, from } => {
                let (i, from) = (*i, *from);
                let bars = self.text_bars(from, m);
                if let Some(Shape::Highlight { bars: b, .. }) = self.st.obj_mut(i).map(|o| &mut o.shape) {
                    *b = bars;
                }
            }
            _ => {}
        }
        ui.animating |= false;
    }

    /// The bars that cover the text between two positions.
    fn text_bars(&self, a: Pt, b: Pt) -> Vec<Rect> {
        let Some(lines) = &self.lines else { return vec![] };
        let Some(first) = self.line_at(a) else { return vec![] };
        let grow = |r: &Rect| r.inset2(-r.h() * 0.16, -r.h() * 0.17);
        let fr = lines[first].rect;
        // Lines of the same column between the two positions.
        let near = |r: &Rect| r.l < fr.r + fr.h() * 2.0 && r.r > fr.l - fr.h() * 2.0;
        let mut rows: Vec<Rect> = lines.iter().map(|l| l.rect).filter(near).collect();
        rows.sort_by(|x, y| x.t.total_cmp(&y.t));
        let row_of = |y: f32| {
            let d = |r: &Rect| if y < r.t { r.t - y } else if y > r.b { y - r.b } else { 0.0 };
            rows.iter().enumerate().min_by(|x, z| d(x.1).total_cmp(&d(z.1))).map_or(0, |x| x.0)
        };
        let (mut i, mut j) = (row_of(a.y), row_of(b.y));
        let (mut p, mut q) = (a, b);
        if j < i {
            std::mem::swap(&mut i, &mut j);
            std::mem::swap(&mut p, &mut q);
        }
        let mut out = vec![];
        for (n, r) in rows.iter().enumerate().take(j + 1).skip(i) {
            let g = grow(r);
            let (mut l, mut e) = (g.l, g.r);
            if i == j {
                l = p.x.min(q.x);
                e = p.x.max(q.x);
            } else if n == i {
                l = p.x;
            } else if n == j {
                e = q.x;
            }
            // The first letter is included when the pointer started close to it.
            if (l - g.l).abs() < r.h() * 0.8 {
                l = g.l;
            }
            if (e - g.r).abs() < r.h() * 0.5 {
                e = g.r;
            }
            let bar = Rect { l: l.clamp(g.l, g.r), r: e.clamp(g.l, g.r), ..g };
            if bar.w() > 1.0 {
                out.push(bar);
            }
        }
        out
    }

    fn release(&mut self, ui: &mut Ui) {
        let s = settings::get();
        match std::mem::replace(&mut self.gesture, Gesture::None) {
            Gesture::Draw { id: Some(i), .. } => {
                let k = self.zoom.max(0.05);
                if let Some(o) = self.st.obj_mut(i) {
                    if let Shape::Pencil { pts } | Shape::Highlight { pts, .. } = &mut o.shape {
                        let tol = if s.smooth_drawing { 1.6 } else { 0.5 };
                        *pts = simplify(pts, tol / k);
                    }
                }
                self.expand(i);
            }
            Gesture::Smart { id: i, .. } => {
                let empty = matches!(self.st.obj(i).map(|o| &o.shape), Some(Shape::Highlight { bars, .. }) if bars.is_empty());
                if empty {
                    self.st.doc.objs.retain(|o| o.id != i);
                }
            }
            Gesture::Move { objs, moved, .. } => {
                if moved && objs.iter().any(|o| matches!(o.shape, Shape::Picture { .. })) {
                    self.st.fit_area();
                } else if moved {
                    objs.iter().for_each(|o| self.expand(o.id));
                }
            }
            Gesture::Handle { obj, .. } => {
                if matches!(obj.shape, Shape::Picture { .. }) {
                    self.st.fit_area();
                } else {
                    self.expand(obj.id);
                }
            }
            _ => {}
        }
        ui.animating = true;
    }

    /// Enlarges the visible area when an object crosses its edge and the settings allow it.
    fn expand(&mut self, i: u32) {
        if !settings::get().auto_expand {
            return;
        }
        let Some(b) = self.st.obj(i).filter(|o| o.is_ink()).map(|o| o.bounds()) else { return };
        let a = self.st.doc.area;
        let u = a.union(&b.inset(-16.0 * self.st.doc.scale)).round();
        if a.union(&b) != a {
            if self.st.doc.fill == Color::WHITE {
                self.st.doc.fill = background::edge_color(&self.st.base);
            }
            self.st.doc.area = u;
            self.st.doc.core = u;
        }
    }

    // --- Text ---

    pub fn begin_edit(&mut self, ui: &mut Ui, i: u32) {
        self.edit = Some(i);
        ui.m.focus = Some(EDIT);
        if let Some(Shape::Text { text, .. }) = self.st.obj(i).map(|o| &o.shape) {
            edit::select_all(ui, EDIT, text);
        }
    }

    /// Inserts text at the caret of the text object.
    pub fn type_text(&mut self, ui: &mut Ui, s: &str) {
        let Some(i) = self.edit else { return };
        ui.m.focus = Some(EDIT);
        if let Some(Shape::Text { text, .. }) = self.st.obj_mut(i).map(|o| &mut o.shape) {
            edit::insert(ui, EDIT, text, s);
        }
    }

    fn text_input(&mut self, ui: &mut Ui) {
        let Some(i) = self.edit else { return };
        let (o, k, off) = VIEW.get();
        let on_handle = self.handle_at(ui.i.mouse).is_some();
        let Some(obj) = self.st.obj_mut(i) else {
            self.edit = None;
            return;
        };
        let color = obj.color;
        let Shape::Text { at, text, style, size, wrap, area } = &mut obj.shape else { return };
        let org = *at + text_pad(*style, *size);
        let Some(l) = text_layout(ui.c, text, *style, *size, *wrap) else { return };
        if ui.m.focus == Some(EDIT) {
            edit::handle_keys(ui, EDIT, text, Some(&l), true);
        }
        let Some(l) = text_layout(ui.c, text, *style, *size, *wrap) else { return };
        let scr = Rect::from_pts(o + (area.tl() + off) * k, o + (area.br() + off) * k);
        // The handles of the text box stay usable during the input.
        let hit = if on_handle && ui.m.active != Some(EDIT) { Rect::EMPTY } else { scr };
        let r = ui.interact(EDIT, hit);
        let local = (ui.i.mouse - o) * (1.0 / k) - off - org;
        if r.pressed {
            ui.m.focus = Some(EDIT);
        }
        edit::handle_mouse(ui, EDIT, &r, text, &l, local);
        if r.hover {
            ui.cursor = Cursor::IBeam;
        }
        let caret = match text_look(*style).look {
            Look::Filled => contrast(color),
            _ => color,
        };
        let c = ui.c;
        let old = c.transform();
        c.set_transform(scale_translate(k, o.x + (off.x + org.x) * k, o.y + (off.y + org.y) * k) * old);
        edit::draw_selection(ui, EDIT, &l, Pt::default(), rgba(0x3d9bff, 0.35));
        edit::draw_caret(ui, EDIT, &l, Pt::default(), caret, 1.8 / k);
        c.set_transform(old);
        if let Some(q) = ui.caret_at {
            ui.caret_at = Some(q.scale(k).offset(o.x + (off.x + org.x) * k, o.y + (off.y + org.y) * k));
        }
        // The emoji button above the text box
        let b = pt(scr.center().x, scr.t - 20.0);
        let q = ui.interact(id("emoji-btn"), Rect::centered(b, 26.0, 26.0));
        c.shadow(Rect::centered(b, 22.0, 22.0), 11.0, 7.0, 2.0, rgba(0, 0.35));
        c.circle(b, 11.0, Color::WHITE);
        c.circle(b, 9.6, ui.th.accent.mix(ui.th.accent_hover, q.h));
        c.icon_w("smile", Rect::centered(b, 20.0, 20.0), 14.0, Color::WHITE, 2.4);
        ui.tooltip(&q, Rect::centered(b, 26.0, 26.0), "Emoji");
        if q.clicked {
            self.pop = if matches!(self.pop, Pop::Emoji) { Pop::None } else { Pop::Emoji };
            ui.m.focus = Some(EDIT);
        }
        let done = ui.key(VK_ESCAPE, "") && !matches!(self.pop, Pop::Emoji) || ui.key(VK_RETURN, "c");
        if done {
            self.end_edit();
            ui.m.focus = None;
        }
    }

    // --- Color from the image ---

    fn pixel_at(&self, p: Pt) -> Color {
        let (x, y) = (p.x.floor() as i32, p.y.floor() as i32);
        render::pixel(&self.st, self.st.doc.objs.len(), x, y).alpha(1.0)
    }

    fn dropper_glass(&self, ui: &mut Ui) {
        let c = ui.c;
        let p = self.from_screen_raw(ui.i.mouse);
        let (px, py) = (p.x.floor(), p.y.floor());
        let n = 5;
        let cell = 11.0;
        let r = cell * (n as f32 + 0.5);
        let at = ui.i.mouse;
        c.shadow(Rect::centered(at, r * 2.0, r * 2.0), r, 18.0, 5.0, rgba(0, 0.45));
        c.clip_round(Rect::centered(at, r * 2.0, r * 2.0), r, || {
            for y in -n..=n {
                for x in -n..=n {
                    let col = self.pixel_at(pt(px + x as f32, py + y as f32));
                    c.fill(Rect::centered(at + pt(x as f32, y as f32) * cell, cell + 0.4, cell + 0.4), col);
                }
            }
        });
        let col = self.pixel_at(p);
        c.stroke_circle(at, r, 3.0, Color::WHITE);
        c.stroke(Rect::centered(at, cell, cell), 1.5, if col.luma() > 0.5 { Color::BLACK } else { Color::WHITE });
        crate::ui::glass::hint(ui, at + pt(0.0, r + 22.0), &col.hex(), 1.0);
    }
}

fn handle(c: &Canvas, at: Pt, r: f32, col: Color) {
    c.shadow(Rect::centered(at, r * 2.0, r * 2.0), r, 5.0, 1.0, rgba(0, 0.4));
    c.circle(at, r + 1.6, Color::WHITE);
    c.circle(at, r, col);
}

fn handle_cursor(h: Handle) -> Cursor {
    match h {
        Handle::Tl | Handle::Br | Handle::Size => Cursor::SizeNWSE,
        Handle::Tr | Handle::Bl => Cursor::SizeNESW,
        Handle::T | Handle::B => Cursor::SizeNS,
        Handle::L | Handle::R | Handle::WrapL | Handle::WrapR => Cursor::SizeWE,
        _ => Cursor::Hand,
    }
}
