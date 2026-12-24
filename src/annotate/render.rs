//! Draws a document. The editor and the export use the same functions.

use super::background::{self, Background, Fill, Placement};
use super::doc::*;
use crate::gfx::*;
use crate::lang::en;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

// --- Text ---

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    /// A contrasting line around the letters.
    Outline,
    /// Contrasting letters on a box in the object color.
    Filled,
    /// Letters in the object color on a white box.
    Light,
    /// Letters in the object color on a dark box.
    Dark,
}
pub struct TextLook {
    pub name: &'static str,
    pub family: &'static str,
    pub weight: u16,
    pub look: Look,
}
const fn tl(name: &'static str, family: &'static str, weight: u16, look: Look) -> TextLook {
    TextLook { name, family, weight, look }
}
pub const TEXT_STYLES: [TextLook; 7] = [
    tl(en("Standard"), "Segoe UI Variable Display", 700, Look::Plain),
    tl(en("Outline"), "Segoe UI Variable Display", 800, Look::Outline),
    tl(en("Filled Box"), "Segoe UI Variable Display", 650, Look::Filled),
    tl(en("Light Box"), "Segoe UI Variable Display", 650, Look::Light),
    tl(en("Monospace"), "Cascadia Mono", 600, Look::Dark),
    tl(en("Serif"), "Georgia", 700, Look::Plain),
    tl(en("Handwriting"), "Segoe Print", 700, Look::Plain),
];
pub fn text_look(style: u32) -> &'static TextLook {
    &TEXT_STYLES[style as usize % TEXT_STYLES.len()]
}

/// Space between the letters and the edge of the text box.
pub fn text_pad(style: u32, size: f32) -> Pt {
    match text_look(style).look {
        Look::Plain | Look::Outline => pt(size * 0.14, size * 0.04),
        _ => pt(size * 0.42, size * 0.2),
    }
}

pub fn text_layout(c: &Canvas, text: &str, style: u32, size: f32, wrap: Option<f32>) -> Option<IDWriteTextLayout> {
    let l = text_look(style);
    let st = ts(size, Color::WHITE).w(l.weight).font(l.family);
    let st = if wrap.is_some() { st.wrap() } else { st.top() };
    let w = wrap.map_or(1e5, |w| (w - text_pad(style, size).x * 2.0).max(size * 0.5));
    c.layout(text, &st, w, 1e5)
}

/// Measures a text object and stores the box in the object.
pub fn measure(c: &Canvas, o: &mut Obj) {
    if let Shape::Text { at, text, style, size, wrap, limit, area } = &mut o.shape {
        let l = text_look(*style);
        let st = ts(*size, Color::WHITE).w(l.weight).font(l.family);
        let max = wrap.or(*limit);
        let st = if max.is_some() { st.wrap() } else { st.top() };
        let pad = text_pad(*style, *size);
        let s = if text.is_empty() || text.ends_with('\n') { format!("{text} ") } else { text.clone() };
        let (w, h) = c.measure(&s, &st, max.map_or(1e5, |w| (w - pad.x * 2.0).max(*size * 0.5)));
        let w = wrap.unwrap_or((w + pad.x * 2.0).min(limit.unwrap_or(f32::MAX)));
        *area = rect(at.x, at.y, w, h + pad.y * 2.0);
    }
}

/// Keeps a text inside `page` after a change of its content or its font. A line that is too long
/// continues on the next line. Near the right and the lower edge, the text moves back.
pub fn keep_inside(c: &Canvas, o: &mut Obj, page: Rect) {
    let Shape::Text { wrap, limit, .. } = &mut o.shape else { return };
    let fixed = wrap.is_some();
    *limit = None;
    // The limit of an earlier crop belongs to the old content.
    o.clip = None;
    measure(c, o);
    let Shape::Text { at, size, limit, area, .. } = &mut o.shape else { return };
    // A text that the user moved out of the picture stays there.
    if !page.inset(-*size).contains(*at) {
        return;
    }
    let page = page.inset((*size * 0.3).min(page.w().min(page.h()) * 0.05));
    if !fixed && area.r > page.r {
        // Less space than for some words is not sufficient for a paragraph.
        let room = (page.r - at.x).max(area.w().min(*size * 10.0)).min(page.w());
        *limit = Some(room);
        at.x = at.x.min(page.r - room);
        measure(c, o);
    }
    let Shape::Text { at, area, .. } = &mut o.shape else { return };
    if area.b > page.b {
        at.y = (page.b - area.h()).max(page.t);
        measure(c, o);
    }
}

/// Black or white, whichever is readable on `c`.
pub fn contrast(c: Color) -> Color {
    if c.luma() > 0.68 {
        rgb(0x1a1a1c)
    } else {
        Color::WHITE
    }
}

fn draw_text(c: &Canvas, o: &Obj, halo: Option<(Color, f32)>) {
    let Shape::Text { at, text, style, size, wrap, limit, area } = &o.shape else { return };
    let look = text_look(*style).look;
    let pad = text_pad(*style, *size);
    if halo.is_some() {
        return;
    }
    let round = *size * 0.28;
    let fg = match look {
        Look::Filled => {
            c.fill_round(*area, round, o.color);
            contrast(o.color)
        }
        Look::Light => {
            c.fill_round(*area, round, Color::WHITE);
            if o.color.luma() > 0.9 {
                rgb(0x1a1a1c)
            } else {
                o.color
            }
        }
        Look::Dark => {
            c.fill_round(*area, round, rgb(0x1b1c20));
            if o.color.luma() < 0.12 {
                Color::WHITE
            } else {
                o.color
            }
        }
        _ => o.color,
    };
    let Some(l) = text_layout(c, text, *style, *size, wrap.or(*limit)) else { return };
    let org = *at + pad;
    if look == Look::Outline {
        let edge = if o.color.luma() > 0.6 { rgb(0x1a1a1c) } else { Color::WHITE };
        let w = (*size * 0.075).max(1.0);
        for i in 0..20 {
            let a = i as f32 / 20.0 * std::f32::consts::TAU;
            c.draw_layout(&l, org + pt(a.cos() * w, a.sin() * w), edge);
        }
    }
    c.draw_layout(&l, org, fg);
}

// --- Lines and arrows ---

fn curve(c: &Canvas, a: Pt, b: Pt, bend: Option<Pt>, more: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry1> {
    c.path(true, |s| unsafe {
        s.BeginFigure(a.v(), D2D1_FIGURE_BEGIN_HOLLOW);
        match bend {
            None => s.AddLine(b.v()),
            Some(m) => s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: control(a, m, b).v(), point2: b.v() }),
        }
        s.EndFigure(D2D1_FIGURE_END_OPEN);
        more(s);
    })
}

/// The direction of the line at its end.
fn end_dir(a: Pt, b: Pt, bend: Option<Pt>) -> Pt {
    (b - bend.map_or(a, |m| control(a, m, b))).norm()
}

fn turned(v: Pt, deg: f32) -> Pt {
    let (s, k) = deg.to_radians().sin_cos();
    pt(v.x * k - v.y * s, v.x * s + v.y * k)
}

pub const ARROW_STYLES: [&str; 4] = [en("Classic"), en("Tapered"), en("Solid"), en("Double")];

/// An arrow with a filled head. The shaft can get wider from the start to the head.
fn solid_arrow(a: Pt, b: Pt, bend: Option<Pt>, w: f32, taper: bool) -> Vec<Pt> {
    let pts = sample(a, b, Some(bend.unwrap_or(a.lerp(b, 0.5))), 28);
    let mut run = vec![0.0f32];
    for p in pts.windows(2) {
        run.push(run[run.len() - 1] + p[0].dist(p[1]));
    }
    let total = run[run.len() - 1].max(0.01);
    let head = (w * if taper { 4.6 } else { 3.9 } + 3.0).min(total * 0.6);
    let wing = head * if taper { 0.46 } else { 0.56 };
    let notch = if taper { head * 0.16 } else { 0.0 };
    let half = |t: f32| if taper { w * (0.16 + 0.5 * t) } else { w * 0.5 };
    let stop = total - head + notch;
    let (mut left, mut right) = (vec![], vec![]);
    let mut end = a;
    for i in 0..pts.len() {
        let done = run[i] >= stop;
        let p = if done && i > 0 {
            let q = (stop - run[i - 1]) / (run[i] - run[i - 1]).max(1e-3);
            pts[i - 1].lerp(pts[i], q)
        } else {
            pts[i]
        };
        let d = if i + 1 < pts.len() { pts[i + 1] - pts[i] } else { pts[i] - pts[i - 1] };
        let n = d.norm().perp();
        let h = half((run[i].min(stop) / stop.max(0.01)).clamp(0.0, 1.0)).min(wing * 0.8);
        left.push(p + n * h);
        right.push(p - n * h);
        end = p;
        if done {
            break;
        }
    }
    let dir = (b - end).norm();
    let n = dir.perp();
    let base = b - dir * head;
    left.push(base + n * wing);
    left.push(b);
    left.push(base - n * wing);
    right.reverse();
    left.extend(right);
    left
}

fn draw_arrow(c: &Canvas, o: &Obj, color: Color, grow: f32) {
    let Shape::Arrow { a, b, bend, style } = &o.shape else { return };
    let w = o.width;
    let len = a.dist(*b);
    if len < 0.5 {
        return;
    }
    if *style == 1 || *style == 2 {
        let pts = solid_arrow(*a, *b, *bend, w * 1.15, *style == 1);
        if let Some(g) = c.poly(&pts, true) {
            c.fill_geo(&g, color);
            if grow > 0.0 || color.a >= 0.999 {
                c.stroke_geo(&g, w * 0.3 + grow * 2.0, color);
            }
        }
        return;
    }
    let head = (w * 3.3 + 5.0).min(len * 0.55);
    let g = curve(c, *a, *b, *bend, |s| unsafe {
        let wings = |tip: Pt, dir: Pt| {
            s.BeginFigure((tip - turned(dir, 38.0) * head).v(), D2D1_FIGURE_BEGIN_HOLLOW);
            s.AddLine(tip.v());
            s.AddLine((tip - turned(dir, -38.0) * head).v());
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        };
        wings(*b, end_dir(*a, *b, *bend));
        if *style == 3 {
            wings(*a, end_dir(*b, *a, *bend));
        }
    });
    if let Some(g) = g {
        c.stroke_geo(&g, w + grow * 2.0, color);
    }
}

/// A smooth curve through all points.
pub fn smooth_path(c: &Canvas, pts: &[Pt]) -> Option<ID2D1PathGeometry1> {
    if pts.len() < 3 {
        return c.poly(pts, false);
    }
    c.path(true, |s| unsafe {
        s.BeginFigure(pts[0].v(), D2D1_FIGURE_BEGIN_HOLLOW);
        for i in 0..pts.len() - 1 {
            let p0 = pts[i.saturating_sub(1)];
            let (p1, p2) = (pts[i], pts[i + 1]);
            let p3 = pts[(i + 2).min(pts.len() - 1)];
            s.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: (p1 + (p2 - p0) * (1.0 / 6.0)).v(),
                point2: (p2 - (p3 - p1) * (1.0 / 6.0)).v(),
                point3: p2.v(),
            });
        }
        s.EndFigure(D2D1_FIGURE_END_OPEN);
    })
}

/// Removes points that do not change the form of a stroke.
pub fn simplify(pts: &[Pt], tol: f32) -> Vec<Pt> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let (mut best, mut at) = (0.0, 0);
    for (i, p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = path_dist(*p, &[a, b]);
        if d > best {
            (best, at) = (d, i);
        }
    }
    if best <= tol {
        return vec![a, b];
    }
    let mut l = simplify(&pts[..=at], tol);
    l.pop();
    l.extend(simplify(&pts[at..], tol));
    l
}

// --- Counters ---

pub const COUNTER_FORMATS: [&str; 4] = ["1, 2, 3", "A, B, C", "a, b, c", "I, II, III"];

pub fn counter_label(n: u32, style: u32) -> String {
    let letters = |base: u8| {
        let mut k = n.max(1);
        let mut s = vec![];
        while k > 0 {
            k -= 1;
            s.push((base + (k % 26) as u8) as char);
            k /= 26;
        }
        s.iter().rev().collect::<String>()
    };
    match style % 4 {
        1 => letters(b'A'),
        2 => letters(b'a'),
        3 if n > 0 && n < 4000 => {
            let mut k = n;
            let mut s = String::new();
            for (v, r) in [
                (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I"),
            ] {
                while k >= v {
                    s += r;
                    k -= v;
                }
            }
            s
        }
        _ => n.to_string(),
    }
}

fn draw_counter(c: &Canvas, o: &Obj, color: Color, grow: f32) {
    let Shape::Counter { at, n, style } = &o.shape else { return };
    let r = counter_radius(o.width);
    if grow > 0.0 {
        return c.circle(*at, r + grow, color);
    }
    let light = *style >= 4;
    let fg = if light {
        c.circle(*at, r, Color::WHITE);
        c.stroke_circle(*at, r - r * 0.09, r * 0.18, color);
        if color.luma() > 0.9 { rgb(0x1a1a1c) } else { color }
    } else {
        c.circle(*at, r, color);
        contrast(color)
    };
    let s = counter_label(*n, *style);
    let k = match s.chars().count() {
        1 => 1.28,
        2 => 1.05,
        3 => 0.8,
        _ => 0.62,
    };
    let st = ts(r * k, fg).w(700).center().font("Segoe UI Variable Display");
    c.text(&s, Rect::centered(*at, r * 4.0, r * 2.0).offset(0.0, -r * 0.02), &st);
}

// --- Objects ---

/// Draws an object of the top layer. With `halo`, draws only a larger form in that color.
pub fn draw_ink(c: &Canvas, o: &Obj, halo: Option<(Color, f32)>) {
    let (color, grow) = halo.unwrap_or((o.color, 0.0));
    let w = o.width + grow * 2.0;
    let round = o.width * 0.9;
    match &o.shape {
        Shape::Rect { r, filled: true } => c.fill_round(r.inset(-grow), 2.0 + grow, color),
        Shape::Rect { r, filled: false } => c.stroke_round(*r, round, w, color),
        Shape::Ellipse { r, filled: true } => c.ellipse(r.inset(-grow), color),
        Shape::Ellipse { r, filled: false } => c.stroke_ellipse(*r, w, color),
        Shape::Line { a, b, bend } => {
            if let Some(g) = curve(c, *a, *b, *bend, |_| {}) {
                c.stroke_geo(&g, w, color);
            }
        }
        Shape::Arrow { .. } => draw_arrow(c, o, color, grow),
        Shape::Text { .. } => draw_text(c, o, halo),
        Shape::Counter { .. } => draw_counter(c, o, color, grow),
        Shape::Pencil { pts } => {
            if pts.len() == 1 {
                c.circle(pts[0], w / 2.0, color);
            } else if let Some(g) = smooth_path(c, pts) {
                c.stroke_geo(&g, w, color);
            }
        }
        _ => {}
    }
}

fn draw_highlight(c: &Canvas, st: &State, o: &Obj) {
    let Shape::Highlight { pts, bars } = &o.shape else { return };
    let dark = is_dark(st, o.bounds());
    let col = if dark { o.color.alpha(0.38 * o.color.a) } else { o.color.mix(Color::WHITE, 0.42).alpha(1.0) };
    let body = || {
        if bars.is_empty() {
            let w = highlight_width(o.width);
            if let Some(g) = if pts.len() == 1 { c.poly(&[pts[0], pts[0] + pt(0.1, 0.0)], false) } else { smooth_path(c, pts) } {
                c.stroke_geo(&g, w, col);
            }
        } else {
            for b in bars {
                c.fill_round(*b, (b.h() * 0.16).min(8.0), col);
            }
        }
    };
    if dark {
        body()
    } else {
        c.darken(body)
    }
}

/// True if the image is dark in this area.
fn is_dark(st: &State, r: Rect) -> bool {
    let (mut sum, mut n) = (0.0, 0.0);
    for y in 0..9 {
        for x in 0..25 {
            let p = pt(r.l + r.w() * (x as f32 + 0.5) / 25.0, r.t + r.h() * (y as f32 + 0.5) / 9.0);
            sum += pixel(st, st.doc.objs.len(), p.x as i32, p.y as i32).luma();
            n += 1.0;
        }
    }
    sum / n < 0.42
}

/// The color at a position, with the pictures that are below the object `z`.
pub fn pixel(st: &State, z: usize, x: i32, y: i32) -> Color {
    let p = pt(x as f32 + 0.5, y as f32 + 0.5);
    for o in st.doc.objs[..z.min(st.doc.objs.len())].iter().rev() {
        if let Shape::Picture { r, img } = &o.shape {
            if r.contains(p) && o.clip.is_none_or(|c| c.contains(p)) {
                if let Some(i) = st.pics.get(*img) {
                    let c = i.pixel(((p.x - r.l) / r.w() * i.w as f32) as i32, ((p.y - r.t) / r.h() * i.h as f32) as i32);
                    if c.a > 0.5 {
                        return c;
                    }
                }
            }
        }
    }
    if st.base_part().contains(p) {
        st.base.pixel(x, y)
    } else {
        st.doc.fill
    }
}

// --- Redaction ---

/// Averages the area in square cells. The result does not contain the original pixels.
fn cells(st: &State, z: usize, r: Rect, cell: f32, noise: f32, seed: u32) -> Image {
    let (w, h) = ((r.w() / cell).ceil().max(1.0) as usize, (r.h() / cell).ceil().max(1.0) as usize);
    let mut px = Vec::with_capacity(w * h * 4);
    let mut rng = seed.wrapping_mul(0x9e37_79b9) | 1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng as f32 / u32::MAX as f32 - 0.5
    };
    let n = (cell.ceil() as usize).clamp(1, 12);
    // The last cell of a row can be narrower. Its samples stay inside the area.
    let at = |from: f32, to: f32, cell_no: usize, i: usize| {
        let a = from + cell_no as f32 * cell;
        let len = (to - a).min(cell);
        ((a + (i as f32 + 0.5) / n as f32 * len).floor() as i32).min(to.ceil() as i32 - 1)
    };
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f32; 3];
            for j in 0..n {
                for i in 0..n {
                    let c = pixel(st, z, at(r.l, r.r, x, i), at(r.t, r.b, y, j));
                    s[0] += c.b;
                    s[1] += c.g;
                    s[2] += c.r;
                }
            }
            let d = next() * noise;
            for v in s {
                px.push(((v / (n * n) as f32 + d + next() * noise * 0.3).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            px.push(255);
        }
    }
    Image::new(w as u32, h as u32, px)
}

thread_local! {
    static HIDDEN: RefCell<Vec<(u64, Image)>> = const { RefCell::new(vec![]) };
    static BALANCE: RefCell<Vec<(u64, Rect)>> = const { RefCell::new(vec![]) };
    static EDGES: RefCell<Vec<(u64, Color)>> = const { RefCell::new(vec![]) };
}

fn hash(parts: &[f32], ids: &[u64]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.iter().for_each(|p| p.to_bits().hash(&mut h));
    ids.hash(&mut h);
    h.finish()
}
fn cached<T: Clone>(list: &'static std::thread::LocalKey<RefCell<Vec<(u64, T)>>>, key: u64, max: usize, make: impl FnOnce() -> T) -> T {
    if let Some(v) = list.with(|l| l.borrow().iter().find(|x| x.0 == key).map(|x| x.1.clone())) {
        return v;
    }
    let v = make();
    list.with(|l| {
        let mut l = l.borrow_mut();
        if l.len() >= max {
            l.remove(0);
        }
        l.push((key, v.clone()));
    });
    v
}

fn draw_redact(c: &Canvas, st: &State, z: usize, o: &Obj) {
    let Shape::Redact { r, mode, strength, seed } = &o.shape else { return };
    let r = r.round();
    if r.is_empty() {
        return;
    }
    if *mode == Redact::BlackOut {
        return c.fill(r, o.color.alpha(1.0));
    }
    let s = st.doc.scale;
    let cell = match mode {
        Redact::Pixelate => ((5.0 + strength * 15.0) * s).round(),
        Redact::SecureBlur => (4.0 + strength * 9.0) * s,
        _ => (1.5 + strength * 6.5) * s,
    };
    let mut ids = vec![st.base.id, *seed as u64, z as u64];
    let mut nums = vec![r.l, r.t, r.r, r.b, cell, *mode as u32 as f32];
    nums.extend(st.doc.cut.iter().flat_map(|c| [c.l, c.t, c.r, c.b]));
    for q in &st.doc.objs[..z] {
        if let Shape::Picture { r: pr, img } = &q.shape {
            if pr.intersects(&r) {
                nums.extend([pr.l, pr.t, pr.r, pr.b]);
                nums.extend(q.clip.iter().flat_map(|c| [c.l, c.t, c.r, c.b]));
                ids.push(st.pics.get(*img).map_or(0, |i| i.id));
            }
        }
    }
    let img = cached(&HIDDEN, hash(&nums, &ids), 48, || {
        let noise = match mode {
            Redact::Pixelate => 0.07,
            Redact::SecureBlur => 0.10,
            _ => 0.0,
        };
        let i = cells(st, z, r, cell, noise, *seed);
        if *mode == Redact::Pixelate {
            i
        } else {
            smooth(&i)
        }
    });
    let dst = rect(r.l, r.t, img.w as f32 * cell, img.h as f32 * cell);
    c.clip(r, || {
        if *mode == Redact::Pixelate {
            c.image_pixels(&img, dst)
        } else {
            // The half cell at the border has no neighbor. A larger copy hides it.
            c.image(&img, dst.inset2(-cell, -cell), 1.0);
            c.image_mode(&img, dst, 1.0, Some(D2D1_INTERPOLATION_MODE_LINEAR))
        }
    });
}

/// Two box blur passes with a radius of two cells.
fn smooth(i: &Image) -> Image {
    let (w, h) = (i.w as usize, i.h as usize);
    let mut a = i.px.clone();
    for pass in 0..4 {
        let hor = pass % 2 == 0;
        let src = a.clone();
        for y in 0..h {
            for x in 0..w {
                for k in 0..3 {
                    let mut s = 0u32;
                    for d in 0..5usize {
                        let q = if hor {
                            ((x + d).saturating_sub(2).min(w - 1), y)
                        } else {
                            (x, (y + d).saturating_sub(2).min(h - 1))
                        };
                        s += src[(q.1 * w + q.0) * 4 + k] as u32;
                    }
                    a[(y * w + x) * 4 + k] = (s / 5) as u8;
                }
            }
        }
    }
    Image::new(i.w, i.h, a)
}

// --- Spotlight ---

fn spot_geo(c: &Canvas, r: Rect, ellipse: bool, radius: f32) -> Option<ID2D1Geometry> {
    if !ellipse {
        return c.round_geo(r, radius);
    }
    let e = D2D1_ELLIPSE { point: r.center().v(), radiusX: r.w() / 2.0, radiusY: r.h() / 2.0 };
    unsafe { c.g.factory.CreateEllipseGeometry(&e).ok()?.cast().ok() }
}

/// Darkens `area` except for the spotlights.
fn draw_spotlights(c: &Canvas, st: &State, area: Rect) {
    let spots: Vec<(Rect, bool)> = st
        .doc
        .objs
        .iter()
        .filter_map(|o| if let Shape::Spotlight { r, ellipse } = &o.shape { Some((*r, *ellipse)) } else { None })
        .collect();
    if spots.is_empty() {
        return;
    }
    let s = st.doc.scale;
    // Two passes make a soft step around each spotlight.
    let a = 1.0 - (1.0 - st.doc.dim.clamp(0.0, 0.95)).sqrt();
    for grow in [0.0, 5.0 * s] {
        let mut geo = c.round_geo(area, 0.0);
        for (r, ell) in &spots {
            let (Some(g), Some(q)) = (&geo, spot_geo(c, r.inset(-grow), *ell, 9.0 * s + grow)) else { continue };
            let cut = c.path(false, |sink| unsafe {
                let sink: &ID2D1SimplifiedGeometrySink = sink;
                let _ = g.CombineWithGeometry(&q, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, sink);
            });
            geo = cut.and_then(|g| g.cast().ok());
        }
        if let Some(g) = geo {
            c.fill_geo(&g, rgba(0, a));
        }
    }
}

// --- Complete document ---

/// The part of the document that is visible in the output.
pub fn visible(st: &State) -> Rect {
    let a = st.doc.area;
    if !st.doc.bg.active() || !st.doc.bg.balance {
        return a;
    }
    let key = hash(&[a.l, a.t, a.r, a.b], &[st.base.id]);
    cached(&BALANCE, key, 6, || background::balanced(&st.base, a).unwrap_or(a))
}

pub fn placement(st: &State) -> (Placement, Rect) {
    let v = visible(st);
    (st.doc.bg.place(v.w(), v.h()), v)
}

/// The complete output with the background, in positions of the document.
pub fn page(st: &State) -> Rect {
    let (p, v) = placement(st);
    let off = p.content.tl() - v.tl();
    rect(-off.x, -off.y, p.w, p.h)
}

/// The image, pictures, redactions, spotlights and highlights inside `area`.
pub fn draw_content(c: &Canvas, st: &State, area: Rect) {
    let base = st.base.rect();
    // Without a hidden part inside the area, no clip is necessary.
    let within = |clip: Option<Rect>, body: &dyn Fn()| match clip {
        Some(r) if r.union(&area) != r => c.clip(r, body),
        _ => body(),
    };
    if st.base_part().union(&area) != st.base_part() {
        c.fill(area, st.doc.fill);
    }
    // Large magnification shows the real pixels.
    let m = c.transform();
    within(st.doc.cut, &|| {
        if m.M11.abs() * c.px_scale() > 2.9 {
            c.image_pixels(&st.base, base);
        } else {
            c.image(&st.base, base, 1.0);
        }
    });
    for (z, o) in st.doc.objs.iter().enumerate() {
        match &o.shape {
            Shape::Picture { r, img } => {
                if let Some(i) = st.pics.get(*img) {
                    within(o.clip, &|| c.image(i, *r, 1.0));
                }
            }
            Shape::Redact { .. } => within(o.clip, &|| draw_redact(c, st, z, o)),
            _ => {}
        }
    }
    for o in &st.doc.objs {
        within(o.clip, &|| draw_highlight(c, st, o));
    }
    draw_spotlights(c, st, area);
}

/// Records the objects of the top layer, with one list for each run of objects that have the
/// same visible part. Counters are always above the other objects.
pub fn record_ink(c: &Canvas, st: &State, offset: Pt) -> Vec<(Option<Rect>, ID2D1CommandList)> {
    let is_counter = |o: &Obj| matches!(o.shape, Shape::Counter { .. });
    let mut v: Vec<&Obj> = st.doc.objs.iter().filter(|o| o.is_ink() && o.in_sight()).collect();
    v.sort_by_key(|o| is_counter(o));
    let list = |run: &[&Obj]| {
        let l = c.record(|| c.with(scale_translate(1.0, offset.x, offset.y), || run.iter().for_each(|o| draw_ink(c, o, None))))?;
        Some((run[0].clip.map(|r| r.offset(offset.x, offset.y)), l))
    };
    v.chunk_by(|a, b| a.clip == b.clip).filter_map(list).collect()
}

/// The shadow of the objects: blur, distance and color.
pub fn ink_shadow(st: &State) -> Option<(f32, f32, Color)> {
    let s = st.doc.scale;
    st.doc.shadows.then_some((2.6 * s, 1.4 * s, rgba(0, 0.34)))
}

pub fn edge_of(st: &State) -> Color {
    let a = visible(st).intersect(&st.base_part());
    let key = hash(&[a.l, a.t, a.r, a.b], &[st.base.id]);
    cached(&EDGES, key, 6, || background::edge_color(&st.base.crop(a)))
}

/// Draws the output with its top left corner at (0, 0).
/// Do not call this inside a clip or a layer.
pub fn draw(c: &Canvas, st: &State) {
    let (p, v) = placement(st);
    let off = p.content.tl() - v.tl();
    let ink = record_ink(c, st, off);
    let bg = &st.doc.bg;
    let body = || c.with(scale_translate(1.0, off.x, off.y), || c.clip(v, || draw_content(c, st, v)));
    if bg.active() {
        bg.draw_fill(c, rect(0.0, 0.0, p.w, p.h), Some(&st.base));
        let edge = if p.card != p.content { edge_of(st) } else { Color::WHITE };
        bg.draw_card(c, &p, edge, body);
    } else {
        body();
    }
    let shadow = ink_shadow(st);
    for (part, l) in ink {
        let page = rect(0.0, 0.0, p.w, p.h);
        match part {
            Some(r) => c.clip(r.intersect(&page), || p.clip(c, || c.draw_list(&l, shadow))),
            None => c.clip(page, || c.draw_list(&l, shadow)),
        }
    }
}

/// The size of the final image.
pub fn out_size(st: &State) -> (f32, f32) {
    let (p, _) = placement(st);
    st.doc.bg.exact().unwrap_or((p.w, p.h))
}

/// Renders the final image.
pub fn flatten(st: &State) -> Result<Image, String> {
    let plain = st.doc.objs.is_empty() && !st.doc.bg.active();
    if plain && st.doc.area == st.base.rect() && st.doc.cut.is_none() {
        return Ok(st.base.clone());
    }
    let r = st.doc.area.round();
    if plain && r.intersect(&st.base_part()) == r {
        return Ok(st.base.crop(r).with_scale(st.base.scale()));
    }
    let (p, _) = placement(st);
    let img = render_image(p.w.round() as u32, p.h.round() as u32, |c| draw(c, st)).map_err(|e| e.to_string())?;
    let (w, h) = out_size(st);
    Ok(img.resize(w.round() as u32, h.round() as u32).with_scale(st.base.scale()))
}

/// The radius of window corners in Windows 11, for a monitor with a scale of 100 %.
const WINDOW_RADIUS: f32 = 8.0;

/// Cuts the corners of a window picture. They are not a part of the window.
pub fn round_window(img: &Image, scale: f32) -> Image {
    let r = rect(0.0, 0.0, img.w as f32, img.h as f32);
    render_image(img.w, img.h, |c| c.clip_round(r, WINDOW_RADIUS * scale, || c.image(img, r, 1.0))).unwrap_or_else(|_| img.clone())
}

/// The look of a window screenshot from the settings: space and a shadow, on the wallpaper or
/// on a transparent background.
pub fn window_look(img: &Image, scale: f32, plain: bool) -> Background {
    let s = crate::settings::get();
    let wall = s.window_wallpaper && !plain;
    let fill = match (wall, s.window_shadow) {
        (true, _) => Fill::Desktop,
        (false, true) => Fill::Color(Color::CLEAR),
        (false, false) => return Background::default(),
    };
    let pad = if wall { 16.0 + s.window_padding * 130.0 } else { 34.0 } * scale;
    let shadow = if s.window_shadow { 190.0 * scale } else { 0.0 };
    Background::in_pixels(fill, img.w as f32, img.h as f32, pad, shadow, WINDOW_RADIUS * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(counter_label(3, 0), "3");
        assert_eq!(counter_label(27, 1), "AA");
        assert_eq!(counter_label(2, 2), "b");
        assert_eq!(counter_label(14, 3), "XIV");
        assert_eq!(counter_label(0, 0), "0");
    }

    #[test]
    fn simplify_keeps_corners() {
        let p = [pt(0.0, 0.0), pt(5.0, 0.1), pt(10.0, 0.0), pt(10.0, 10.0)];
        assert_eq!(simplify(&p, 0.5), vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0)]);
    }

    #[test]
    fn pixelate_hides_the_source() {
        let mut px = vec![];
        for i in 0..64 * 64u32 {
            let v = if (i / 3) % 2 == 0 { 0 } else { 255 };
            px.extend_from_slice(&[v, v, v, 255]);
        }
        let img = Image::new(64, 64, px);
        let st = State { doc: Doc { area: img.rect(), ..Default::default() }, base: img, pics: vec![] };
        let c = cells(&st, 0, rect(0.0, 0.0, 64.0, 64.0), 16.0, 0.05, 7);
        assert_eq!((c.w, c.h), (4, 4));
        assert!(c.px.chunks(4).all(|p| p[0] > 60 && p[0] < 200));
    }

    #[test]
    fn redaction_has_no_empty_cells() {
        let img = Image::solid(240, 30, rgb(0xf0f0f0));
        let st = State { doc: Doc { area: img.rect(), ..Default::default() }, base: img, pics: vec![] };
        for w in 20..200 {
            for cell in [6.75, 7.1, 12.0, 16.5, 25.0] {
                let c = cells(&st, 0, rect(3.0, 2.0, w as f32, 21.0), cell, 0.0, 1);
                assert!(c.px.chunks(4).all(|p| p[..3] == [0xf0; 3]), "width {w}, cell {cell}");
            }
        }
    }
}
