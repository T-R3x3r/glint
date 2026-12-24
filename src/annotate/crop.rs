//! The crop mode: cut the image, enlarge the canvas, rotate and flip.

use super::background;
use super::doc::*;
use super::editor::*;
use super::picker::{checker, ColorPop, Pick};
use super::render::{draw_content, ink_shadow, record_ink};
use crate::gfx::*;
use crate::lang::{en, tr};
use crate::settings;
use crate::ui::window::caption_buttons;
use crate::ui::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const RATIOS: [(&str, Option<(f32, f32)>); 11] = [
    (en("Freeform"), None),
    (en("Original"), Some((0.0, 0.0))),
    (en("Square 1:1"), Some((1.0, 1.0))),
    ("4:3", Some((4.0, 3.0))),
    ("3:2", Some((3.0, 2.0))),
    ("16:9", Some((16.0, 9.0))),
    ("16:10", Some((16.0, 10.0))),
    ("5:4", Some((5.0, 4.0))),
    ("4:5", Some((4.0, 5.0))),
    ("9:16", Some((9.0, 16.0))),
    ("2:1", Some((2.0, 1.0))),
];

pub struct Crop {
    pub r: Rect,
    ratio: usize,
    portrait: bool,
    fields: (String, String),
    /// Vertical and horizontal positions where the frame snaps.
    lines: (Vec<f32>, Vec<f32>),
    lines_for: u64,
    drag: Option<(Option<Handle>, Pt, Rect)>,
    /// The part of the document that the view shows. It does not change during a drag.
    view: Rect,
    pop: Option<ColorPop>,
    before: State,
    snapped: (Option<f32>, Option<f32>),
}

/// Finds long straight edges in the image. The frame can snap to them.
fn find_edges(img: &Image) -> (Vec<f32>, Vec<f32>) {
    let (w, h) = (img.w as usize, img.h as usize);
    if w < 8 || h < 8 {
        return (vec![], vec![]);
    }
    let (sx, sy) = ((w / 300).max(1), (h / 300).max(1));
    let differs = |a: usize, b: usize| (0..3).map(|k| (img.px[a + k] as i32 - img.px[b + k] as i32).abs()).sum::<i32>() > 18;
    let strong = |n: usize, m: usize, step: usize, at: &dyn Fn(usize, usize) -> usize| {
        let total = m.div_ceil(step) as f32;
        let mut v: Vec<(usize, f32)> = vec![];
        for i in 1..n {
            let hits = (0..m).step_by(step).filter(|j| differs(at(i - 1, *j), at(i, *j))).count() as f32 / total;
            if hits > 0.42 {
                match v.last_mut() {
                    Some(l) if i - l.0 < 4 => {
                        if hits > l.1 {
                            *l = (i, hits);
                        }
                    }
                    _ => v.push((i, hits)),
                }
            }
        }
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(40);
        v.into_iter().map(|x| x.0 as f32).collect::<Vec<f32>>()
    };
    (strong(w, h, sy, &|x, y| (y * w + x) * 4), strong(h, w, sx, &|y, x| (y * w + x) * 4))
}

impl Editor {
    pub fn start_crop(&mut self) {
        self.end_edit();
        self.sel.clear();
        self.pop = Pop::None;
        self.gesture = Gesture::None;
        let r = self.st.doc.area;
        let mut c = Crop {
            r,
            ratio: 0,
            portrait: false,
            fields: Default::default(),
            lines: Default::default(),
            lines_for: 0,
            drag: None,
            view: r,
            pop: None,
            before: self.st.clone(),
            snapped: (None, None),
        };
        self.prepare_crop(&mut c);
        self.crop = Some(c);
    }

    fn prepare_crop(&self, c: &mut Crop) {
        let base = self.st.base.rect();
        c.view = self.pictures().fold(base.union(&c.r), |a, r| a.union(&r));
        if c.lines_for != self.st.base.id {
            c.lines = find_edges(&self.st.base);
            c.lines_for = self.st.base.id;
        }
        for r in self.pictures().chain([base]) {
            c.lines.0.extend([r.l, r.r, r.center().x]);
            c.lines.1.extend([r.t, r.b, r.center().y]);
        }
        if let Some(b) = background::balanced(&self.st.base, base) {
            c.lines.0.extend([b.l, b.r]);
            c.lines.1.extend([b.t, b.b]);
        }
    }
    fn pictures(&self) -> impl Iterator<Item = Rect> + '_ {
        self.st.doc.objs.iter().filter_map(|o| if let Shape::Picture { r, .. } = o.shape { Some(r) } else { None })
    }

    pub fn crop_ui(&mut self, ui: &mut Ui, stage: Rect) {
        let Some(mut c) = self.crop.take() else { return };
        let th = ui.th;
        let s = ui.c.px_scale();
        // --- View ---
        let m = 40.0;
        let k = ((stage.w() - m * 2.0) / c.view.w()).min((stage.h() - m * 2.0) / c.view.h()).min(1.0 / s);
        let o = stage.center() - c.view.center() * k;
        let o = pt((o.x * s).round() / s, (o.y * s).round() / s);
        let to = |p: Pt| o + p * k;
        let to_rect = |r: Rect| Rect::from_pts(to(r.tl()), to(r.br()));
        let from = |p: Pt| (p - o) * (1.0 / k);
        let full = c.view.inset(-m / k * 0.9);

        checker(ui.c, stage, 12.0, th.dark);
        let mut st = self.st.clone();
        st.doc.area = c.r.union(&c.view);
        // Parts that an earlier crop removed are visible, because this crop can restore them.
        st.doc.cut = None;
        st.doc.objs.iter_mut().for_each(|o| o.clip = None);
        let content = c.r;
        let cv = ui.c;
        let mut ink = vec![];
        cv.with(scale_translate(k, o.x, o.y), || ink = record_ink(cv, &st, Pt::default()));
        cv.clip(stage, || {
            cv.with(scale_translate(k, o.x, o.y), || {
                // The canvas color is visible only inside the frame.
                cv.clip(content, || cv.fill(content, st.doc.fill));
                let keep = st.doc.fill;
                st.doc.fill = Color::CLEAR;
                cv.clip(st.doc.area, || draw_content(cv, &st, st.doc.area));
                st.doc.fill = keep;
                for (part, l) in &ink {
                    let draw = || cv.draw_list(l, ink_shadow(&st));
                    match part {
                        Some(r) => cv.clip(*r, draw),
                        None => draw(),
                    }
                }
            });
        });

        // --- Pointer ---
        let frame = to_rect(c.r);
        let area = ui.interact(id("crop-stage"), stage);
        let near = |p: Pt| {
            let mouse = p;
            let hot = |h: &Handle| {
                let q = handle_pos(&frame, *h);
                if CORNERS.contains(h) {
                    (q.x - mouse.x).abs() < 16.0 && (q.y - mouse.y).abs() < 16.0
                } else if matches!(h, Handle::T | Handle::B) {
                    (q.y - mouse.y).abs() < 9.0 && mouse.x > frame.l && mouse.x < frame.r
                } else {
                    (q.x - mouse.x).abs() < 9.0 && mouse.y > frame.t && mouse.y < frame.b
                }
            };
            CORNERS.iter().chain(&EDGES).copied().find(hot)
        };
        let cursor = |h: Option<Handle>| match h {
            Some(Handle::Tl | Handle::Br) => Cursor::SizeNWSE,
            Some(Handle::Tr | Handle::Bl) => Cursor::SizeNESW,
            Some(Handle::T | Handle::B) => Cursor::SizeNS,
            Some(_) => Cursor::SizeWE,
            None => Cursor::Move,
        };
        let p = from(ui.i.mouse);
        let ratio = self.crop_ratio(&c);
        if area.pressed {
            let h = near(ui.i.mouse);
            c.drag = if h.is_some() || frame.contains(ui.i.mouse) {
                Some((h, p, c.r))
            } else {
                // A drag outside the frame draws a new one. It starts at the edge of the picture
                // when the pointer is next to the picture.
                let q = c.view.clamp_pt(p);
                Some((Some(Handle::Br), q, Rect::from_pts(q, q)))
            };
        }
        c.snapped = (None, None);
        if let Some((h, start, r0)) = c.drag {
            let snap = settings::get().crop_snap && !ui.i.ctrl;
            let tol = 7.0 / k;
            let near_line = |v: f32, l: &[f32]| l.iter().copied().filter(|x| (x - v).abs() < tol).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
            let d = p - start;
            match h {
                None => {
                    let mut r = r0.offset(d.x, d.y);
                    if ui.i.shift {
                        r = if d.x.abs() > d.y.abs() { r0.offset(d.x, 0.0) } else { r0.offset(0.0, d.y) };
                    }
                    if snap {
                        if let Some(x) = near_line(r.l, &c.lines.0) {
                            r = r.offset(x - r.l, 0.0);
                            c.snapped.0 = Some(x);
                        } else if let Some(x) = near_line(r.r, &c.lines.0) {
                            r = r.offset(x - r.r, 0.0);
                            c.snapped.0 = Some(x);
                        }
                        if let Some(y) = near_line(r.t, &c.lines.1) {
                            r = r.offset(0.0, y - r.t);
                            c.snapped.1 = Some(y);
                        } else if let Some(y) = near_line(r.b, &c.lines.1) {
                            r = r.offset(0.0, y - r.b);
                            c.snapped.1 = Some(y);
                        }
                    }
                    c.r = r.clamp_into(&full).round();
                }
                Some(h) => {
                    let corner = handle_pos(&r0, h) + d;
                    let mut q = full.clamp_pt(corner);
                    if snap {
                        if let Some(x) = near_line(q.x, &c.lines.0) {
                            q.x = x;
                            if !matches!(h, Handle::T | Handle::B) {
                                c.snapped.0 = Some(x);
                            }
                        }
                        if let Some(y) = near_line(q.y, &c.lines.1) {
                            q.y = y;
                            if !matches!(h, Handle::L | Handle::R) {
                                c.snapped.1 = Some(y);
                            }
                        }
                    }
                    let k2 = ratio.or(ui.i.shift.then(|| r0.w() / r0.h().max(1.0)));
                    let r = resize_rect(r0, h, q, k2, ui.i.alt).round();
                    if r.w() >= 4.0 && r.h() >= 4.0 {
                        c.r = r;
                    }
                }
            }
            ui.cursor = cursor(h);
            if !ui.i.down {
                c.drag = None;
                c.view = self.pictures().fold(self.st.base.rect().union(&c.r), |a, r| a.union(&r));
                ui.animating = true;
            }
        } else if area.hover {
            let h = near(ui.i.mouse);
            ui.cursor = if h.is_none() && !frame.contains(ui.i.mouse) { Cursor::Cross } else { cursor(h) };
        }

        // --- Frame ---
        let f = to_rect(c.r);
        let shade = rgba(0, if th.dark { 0.55 } else { 0.45 });
        let sr = stage;
        for q in [
            Rect { b: f.t, ..sr },
            Rect { t: f.b, ..sr },
            Rect { l: sr.l, r: f.l, t: f.t, b: f.b },
            Rect { l: f.r, r: sr.r, t: f.t, b: f.b },
        ] {
            if !q.is_empty() {
                ui.c.fill(q.intersect(&sr), shade);
            }
        }
        for i in 1..3 {
            let t = i as f32 / 3.0;
            for col in [(rgba(0, 0.25), 1.5), (rgba(0xffffff, 0.55), 1.0 / s)] {
                ui.c.line_flat(pt(f.l + f.w() * t, f.t), pt(f.l + f.w() * t, f.b), col.1, col.0);
                ui.c.line_flat(pt(f.l, f.t + f.h() * t), pt(f.r, f.t + f.h() * t), col.1, col.0);
            }
        }
        ui.c.stroke(f, 2.4, rgba(0, 0.25));
        ui.c.stroke(f, 1.2, Color::WHITE);
        let guide = rgb(0xffcc00);
        if let Some(x) = c.snapped.0 {
            ui.c.line_flat(pt(to(pt(x, 0.0)).x, sr.t), pt(to(pt(x, 0.0)).x, sr.b), 1.0, guide);
        }
        if let Some(y) = c.snapped.1 {
            ui.c.line_flat(pt(sr.l, to(pt(0.0, y)).y), pt(sr.r, to(pt(0.0, y)).y), 1.0, guide);
        }
        let long = 18.0f32.min(f.w() / 3.0).min(f.h() / 3.0);
        for h in CORNERS {
            let q = handle_pos(&f, h);
            let (sx, sy) = (if q.x < f.center().x { 1.0 } else { -1.0 }, if q.y < f.center().y { 1.0 } else { -1.0 });
            let e = q - pt(sx, sy) * 1.6;
            for (w, col) in [(6.0, rgba(0, 0.35)), (4.2, Color::WHITE)] {
                if let Some(g) = ui.c.poly(&[e + pt(long * sx, 0.0), e, e + pt(0.0, long * sy)], false) {
                    ui.c.stroke_geo(&g, w, col);
                }
            }
        }
        for h in EDGES {
            let q = handle_pos(&f, h);
            let v = matches!(h, Handle::L | Handle::R);
            let d = if v { pt(0.0, 8.0) } else { pt(8.0, 0.0) };
            for (w, col) in [(6.0, rgba(0, 0.35)), (4.2, Color::WHITE)] {
                ui.c.line(q - d, q + d, w, col);
            }
        }
        let label = format!("{:.0} × {:.0}", c.r.w(), c.r.h());
        if c.drag.is_some() {
            crate::ui::glass::hint(ui, pt(f.center().x, f.b.min(sr.b - 34.0) + 20.0), &label, 1.0);
        }

        // --- Tool bar ---
        let (mut apply, mut cancel) = (false, false);
        let bar = rect(0.0, 0.0, ui.size.w(), BAR);
        ui.bar(bar);
        ui.c.fill(rect(0.0, BAR - 1.0, bar.w(), 1.0), th.line);
        ui.caption(bar);
        let cw = caption_buttons(ui, bar);
        let cy = BAR / 2.0;
        let mut right = bar.w() - cw - 10.0;
        let mut btn = |ui: &mut Ui, name: &str, label: &str, kind: Kind| {
            let w = ui.button_width(label).max(64.0);
            right -= w;
            let r = rect(right, cy - 16.0, w, 32.0);
            right -= 6.0;
            ui.button(id(name), r, label, kind).clicked
        };
        apply |= btn(ui, "crop-ok", tr("Crop"), Kind::Primary);
        cancel |= btn(ui, "crop-cancel", tr("Cancel"), Kind::Normal);
        if btn(ui, "crop-revert", tr("Revert to Original"), Kind::Normal) {
            c.r = self.st.base.rect();
            (c.ratio, c.portrait) = (0, false);
            self.prepare_crop(&mut c);
        }
        let mut x = 14.0;
        ui.name_next(tr("Crop"));
        ui.icon_button(id("crop"), rect(x, cy - 16.0, 38.0, 32.0), ib("crop", "").on(true).size(17.0));
        x += 50.0;
        let names: Vec<&str> = RATIOS.iter().map(|r| tr(r.0)).collect();
        // "4:3" becomes "3:4" when the user exchanges the width and the height.
        let turned = names[c.ratio].split_once(':').filter(|_| c.portrait && c.ratio > 2).map(|(a, b)| format!("{b}:{a}"));
        ui.name_next(tr("Aspect ratio"));
        if let Some(n) = ui.dropdown(id("crop-ratio"), rect(x, cy - 16.0, 126.0, 32.0), turned.as_deref().unwrap_or(names[c.ratio]), &names, Some(c.ratio)) {
            (c.ratio, c.portrait) = (n, false);
            if let Some(q) = self.crop_ratio(&c) {
                let b = c.r;
                let (w, h) = if b.w() / b.h() > q { (b.h() * q, b.h()) } else { (b.w(), b.w() / q) };
                c.r = Rect::centered(b.center(), w, h).round();
            }
        }
        x += 134.0;
        let st = ts(14.0, th.text).center();
        let (wf, hf) = (rect(x, cy - 16.0, 62.0, 32.0), rect(x + 90.0, cy - 16.0, 62.0, 32.0));
        let typing = ui.m.focus == Some(id("crop-w")) || ui.m.focus == Some(id("crop-h"));
        if !typing {
            c.fields = (format!("{:.0}", c.r.w()), format!("{:.0}", c.r.h()));
        }
        ui.name_next(tr("Width"));
        let (cw2, sw, _) = ui.text_field(id("crop-w"), wf, &mut c.fields.0, "", Some(st));
        ui.name_next(tr("Height"));
        let (ch2, sh, _) = ui.text_field(id("crop-h"), hf, &mut c.fields.1, "", Some(st));
        let sw_r = rect(wf.r, cy - 16.0, 28.0, 32.0);
        if ui.icon_button(id("crop-swap"), sw_r, ib("arrow-left-right", tr("Swap width and height")).size(14.0)).clicked {
            c.portrait = !c.portrait && c.ratio > 0;
            c.r = Rect::centered(c.r.center(), c.r.h(), c.r.w()).round();
        }
        if cw2 || ch2 {
            let w = c.fields.0.trim().parse::<f32>().unwrap_or(0.0).clamp(0.0, 16000.0);
            let h = c.fields.1.trim().parse::<f32>().unwrap_or(0.0).clamp(0.0, 16000.0);
            let q = self.crop_ratio(&c);
            let (w, h) = match q {
                Some(q) if cw2 => (w, w / q),
                Some(q) => (h * q, h),
                None => (w, h),
            };
            if w >= 1.0 && h >= 1.0 {
                c.r = rect(c.r.l, c.r.t, w.round(), h.round());
                c.view = c.view.union(&c.r);
            }
        }
        apply |= sw || sh;
        x = hf.r + 14.0;
        // The color for the canvas outside the image.
        let q = rect(x, cy - 16.0, 38.0, 32.0);
        let o2 = ui.interact(id("crop-color"), q);
        ui.raised(q, RADIUS, th.ctl.mix(th.ctl_hover, o2.h).mix(th.ctl_press, o2.p), 1.0);
        ui.c.circle(q.center(), 8.5, self.st.doc.fill);
        ui.c.stroke_circle(q.center(), 8.0, 1.0, if th.dark { rgba(0xffffff, 0.25) } else { rgba(0, 0.18) });
        ui.tooltip(&o2, q, tr("Canvas Color"));
        if o2.pressed {
            c.pop = if c.pop.is_some() { None } else { Some(ColorPop::new(self.st.doc.fill)) };
        }
        x = q.r + 10.0;
        for (n, (icon, tip)) in [
            ("rotate-ccw", tr("Rotate Left")),
            ("rotate-cw", tr("Rotate Right")),
            ("flip-horizontal", tr("Flip Horizontal")),
            ("flip-vertical", tr("Flip Vertical")),
        ]
        .into_iter()
        .enumerate()
        {
            if x + 36.0 < right && ui.icon_button(idn("crop-turn", n), rect(x, cy - 16.0, 34.0, 32.0), ib(icon, tip)).clicked {
                let area = self.st.doc.area;
                self.st.doc.area = c.r;
                self.turn(n);
                c.r = self.st.doc.area;
                // The saved area turns too, so that Cancel can restore the old state.
                self.st.doc.area = area;
                self.prepare_crop(&mut c);
            }
            x += 36.0;
        }

        // --- Bottom bar ---
        let foot = rect(0.0, ui.size.h() - FOOT, ui.size.w(), FOOT);
        ui.bar(foot);
        ui.c.fill(rect(0.0, foot.t, foot.w(), 1.0), th.line);
        ui.caption(foot);
        let mut snap = settings::get().crop_snap;
        let w = 27.0 + ui.c.measure(tr("Snap to edges"), &ts(14.0, th.text), 0.0).0.ceil();
        if ui.checkbox(id("crop-snap"), rect(18.0, foot.t + 13.0, w, 24.0), tr("Snap to edges"), &mut snap) {
            settings::update(|s| s.crop_snap = snap);
        }
        let hint = tr("Hold Ctrl to turn off snapping. Drag past the image to enlarge the canvas.");
        ui.c.text(hint, rect(w + 38.0, foot.t, foot.w() - w - 60.0, foot.h()), &ts(12.0, th.text3));

        if let Some(p) = &mut c.pop {
            match p.ui(ui, q, self.st.doc.fill) {
                Pick::Color(v) => self.st.doc.fill = v,
                Pick::Close => c.pop = None,
                _ => {}
            }
        }
        if ui.m.focus.is_none() {
            apply |= ui.key(VK_RETURN, "");
            if ui.key(VK_ESCAPE, "")
                && c.pop.take().is_none() {
                    cancel = true;
                }
            for (vk, d) in [(VK_LEFT, pt(-1.0, 0.0)), (VK_RIGHT, pt(1.0, 0.0)), (VK_UP, pt(0.0, -1.0)), (VK_DOWN, pt(0.0, 1.0))] {
                let n = if ui.key(vk, "") { 1.0 } else if ui.key(vk, "s") { 10.0 } else { continue };
                c.r = c.r.offset(d.x * n, d.y * n);
            }
        }

        // The canvas color follows the image until the user selects one.
        let base = self.st.base.rect();
        let outside = c.r.union(&base) != base;
        if outside && self.st.doc.fill == Color::WHITE && c.before.doc.fill == Color::WHITE && c.pop.is_none() {
            self.st.doc.fill = background::edge_color(&self.st.base);
        }

        if cancel {
            self.st = c.before;
            ui.animating = true;
        } else if apply && c.r.w() >= 1.0 && c.r.h() >= 1.0 {
            self.st.crop(c.r.round());
            self.fit = true;
            ui.animating = true;
        } else {
            self.crop = Some(c);
        }
    }

    fn crop_ratio(&self, c: &Crop) -> Option<f32> {
        let (w, h) = RATIOS[c.ratio].1?;
        let k = if w == 0.0 { self.st.base.w as f32 / self.st.base.h as f32 } else { w / h };
        Some(if c.portrait { 1.0 / k } else { k })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_of_a_box() {
        let (w, h) = (120u32, 80u32);
        let mut px = vec![];
        for y in 0..h {
            for x in 0..w {
                let v = if (30..90).contains(&x) && (20..60).contains(&y) { 20 } else { 240 };
                px.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let (x, y) = find_edges(&Image::new(w, h, px));
        assert!(x.contains(&30.0) && x.contains(&90.0));
        assert!(y.contains(&20.0) && y.contains(&60.0));
    }
}
