//! The editable document: a base image, a visible area and objects on top.
//! All positions are pixels of the base image.

use super::background::Background;
use crate::gfx::*;
use crate::lang::en;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub enum Redact {
    Pixelate,
    SecureBlur,
    SmoothBlur,
    BlackOut,
}
pub const REDACTS: [(Redact, &str, &str); 4] = [
    (Redact::Pixelate, en("Pixelate"), "f-pixelate"),
    (Redact::SecureBlur, en("Secure Blur"), "droplet"),
    (Redact::SmoothBlur, en("Smooth Blur"), "blend"),
    (Redact::BlackOut, en("Black Out"), "f-blackout"),
];

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub enum Shape {
    Rect { r: Rect, filled: bool },
    Ellipse { r: Rect, filled: bool },
    Line { a: Pt, b: Pt, bend: Option<Pt> },
    /// `bend` is the point in the middle of the curve.
    Arrow { a: Pt, b: Pt, bend: Option<Pt>, style: u32 },
    /// `area` is the measured text box. `wrap` is the fixed width that the user set. Without it,
    /// the box is as wide as the text, up to `limit`.
    Text {
        at: Pt,
        text: String,
        style: u32,
        size: f32,
        wrap: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<f32>,
        area: Rect,
    },
    Redact { r: Rect, mode: Redact, strength: f32, seed: u32 },
    Spotlight { r: Rect, ellipse: bool },
    Counter { at: Pt, n: u32, style: u32 },
    Pencil { pts: Vec<Pt> },
    /// A free stroke, or bars that cover lines of text.
    Highlight { pts: Vec<Pt>, bars: Vec<Rect> },
    /// `img` is an index into `State::pics`.
    Picture { r: Rect, img: usize },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Obj {
    pub id: u32,
    pub shape: Shape,
    pub color: Color,
    /// Stroke width in image pixels.
    pub width: f32,
    /// The part of the document that shows the object. A crop cuts the marks together with the
    /// image, and the cut parts must not come back in the space of a background. The limit ends
    /// when the user moves the object or changes its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Rect>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Doc {
    /// The visible part. It can be larger than the base image.
    pub area: Rect,
    /// The visible part without the pictures that were added later.
    pub core: Rect,
    /// The part of the base image that the last crop kept. The rest stays hidden when the
    /// visible area becomes larger again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<Rect>,
    /// The color of the area that the base image does not cover.
    pub fill: Color,
    pub objs: Vec<Obj>,
    pub bg: Background,
    /// Darkness around the spotlights, 0 to 1.
    pub dim: f32,
    pub shadows: bool,
    /// The scale factor of the monitor on which the image was captured.
    pub scale: f32,
    pub next: u32,
    /// The number that the user set for the next counter.
    pub start: Option<u32>,
}

impl Default for Doc {
    fn default() -> Self {
        Doc {
            area: Rect::EMPTY,
            core: Rect::EMPTY,
            cut: None,
            fill: Color::WHITE,
            objs: vec![],
            bg: Background::default(),
            dim: 0.55,
            shadows: true,
            scale: 1.0,
            next: 1,
            start: None,
        }
    }
}

/// One step of the undo history. Images are shared, thus a copy is cheap.
#[derive(Clone)]
pub struct State {
    pub doc: Doc,
    pub base: Image,
    pub pics: Vec<Image>,
}

impl PartialEq for State {
    fn eq(&self, o: &Self) -> bool {
        self.base.id == o.base.id
            && self.pics.len() == o.pics.len()
            && self.pics.iter().zip(&o.pics).all(|(a, b)| a.id == b.id)
            && self.doc == o.doc
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Handle {
    Tl,
    T,
    Tr,
    R,
    Br,
    B,
    Bl,
    L,
    Start,
    End,
    Bend,
    /// Left and right edge of a text box.
    WrapL,
    WrapR,
    /// Changes the size of a text or a counter.
    Size,
}

pub const CORNERS: [Handle; 4] = [Handle::Tl, Handle::Tr, Handle::Br, Handle::Bl];
pub const EDGES: [Handle; 4] = [Handle::T, Handle::R, Handle::B, Handle::L];

pub fn handle_pos(r: &Rect, h: Handle) -> Pt {
    let c = r.center();
    match h {
        Handle::Tl => r.tl(),
        Handle::T => pt(c.x, r.t),
        Handle::Tr => pt(r.r, r.t),
        Handle::R | Handle::WrapR => pt(r.r, c.y),
        Handle::B => pt(c.x, r.b),
        Handle::Bl => pt(r.l, r.b),
        Handle::L | Handle::WrapL => pt(r.l, c.y),
        _ => r.br(),
    }
}

/// Moves one corner or edge of a rectangle. `ratio` keeps the width divided by the height.
pub fn resize_rect(r: Rect, h: Handle, p: Pt, ratio: Option<f32>, center: bool) -> Rect {
    let mut o = r;
    let left = matches!(h, Handle::Tl | Handle::L | Handle::Bl);
    let right = matches!(h, Handle::Tr | Handle::R | Handle::Br);
    let top = matches!(h, Handle::Tl | Handle::T | Handle::Tr);
    let bottom = matches!(h, Handle::Bl | Handle::B | Handle::Br);
    if left {
        o.l = p.x;
    }
    if right {
        o.r = p.x;
    }
    if top {
        o.t = p.y;
    }
    if bottom {
        o.b = p.y;
    }
    if let Some(k) = ratio {
        let (w, h2) = (o.w(), o.h());
        let corner = (left || right) && (top || bottom);
        if corner {
            let nw = w.abs().max(h2.abs() * k);
            let nh = nw / k;
            let (sx, sy) = (if w < 0.0 { -1.0 } else { 1.0 }, if h2 < 0.0 { -1.0 } else { 1.0 });
            if left {
                o.l = o.r - nw * sx;
            } else {
                o.r = o.l + nw * sx;
            }
            if top {
                o.t = o.b - nh * sy;
            } else {
                o.b = o.t + nh * sy;
            }
        } else if left || right {
            let nh = w.abs() / k;
            let c = r.center().y;
            (o.t, o.b) = (c - nh / 2.0, c + nh / 2.0);
        } else {
            let nw = h2.abs() * k;
            let c = r.center().x;
            (o.l, o.r) = (c - nw / 2.0, c + nw / 2.0);
        }
    }
    if center {
        let c = r.center();
        let (hw, hh) = (
            if left { c.x - o.l } else if right { o.r - c.x } else { o.w() / 2.0 },
            if top { c.y - o.t } else if bottom { o.b - c.y } else { o.h() / 2.0 },
        );
        o = Rect { l: c.x - hw, t: c.y - hh, r: c.x + hw, b: c.y + hh };
    }
    o.norm()
}

/// Turns the end of a line to the nearest step of 45 degrees.
pub fn snap_angle(a: Pt, b: Pt) -> Pt {
    let d = b - a;
    let step = std::f32::consts::FRAC_PI_4;
    let ang = (d.y.atan2(d.x) / step).round() * step;
    let len = d.x * ang.cos() + d.y * ang.sin();
    a + pt(ang.cos() * len, ang.sin() * len)
}

/// The control point of the quadratic curve that passes `m` in its middle.
pub fn control(a: Pt, m: Pt, b: Pt) -> Pt {
    m * 2.0 - (a + b) * 0.5
}
pub fn curve_at(a: Pt, c: Pt, b: Pt, t: f32) -> Pt {
    a.lerp(c, t).lerp(c.lerp(b, t), t)
}
/// Points on a straight or bent line.
pub fn sample(a: Pt, b: Pt, bend: Option<Pt>, n: usize) -> Vec<Pt> {
    match bend {
        None => vec![a, b],
        Some(m) => {
            let c = control(a, m, b);
            (0..=n).map(|i| curve_at(a, c, b, i as f32 / n as f32)).collect()
        }
    }
}

fn seg_dist(p: Pt, a: Pt, b: Pt) -> f32 {
    let d = b - a;
    let l2 = d.x * d.x + d.y * d.y;
    if l2 < 1e-6 {
        return p.dist(a);
    }
    let q = p - a;
    let t = ((q.x * d.x + q.y * d.y) / l2).clamp(0.0, 1.0);
    p.dist(a + d * t)
}
pub fn path_dist(p: Pt, pts: &[Pt]) -> f32 {
    if pts.len() == 1 {
        return p.dist(pts[0]);
    }
    pts.windows(2).map(|w| seg_dist(p, w[0], w[1])).fold(f32::MAX, f32::min)
}

fn bounds_of(pts: &[Pt]) -> Rect {
    let Some(f) = pts.first() else { return Rect::EMPTY };
    let mut r = Rect::from_pts(*f, *f);
    for p in pts {
        r = r.union(&Rect::from_pts(*p, *p));
    }
    r
}

/// The radius of a counter for a stroke width.
pub fn counter_radius(width: f32) -> f32 {
    width * 2.6 + 5.0
}
/// The stroke width of the highlighter is larger than that of the other tools.
pub fn highlight_width(width: f32) -> f32 {
    width * 4.0
}

/// A map from old to new positions: a scale and an offset, plus a rotation or a mirror.
#[derive(Clone, Copy)]
pub enum Map {
    Scale(f32, f32),
    /// Clockwise quarter turns of an image with this size.
    Turn(u32, f32, f32),
    FlipH(f32),
    FlipV(f32),
    Move(Pt),
}
impl Map {
    pub fn pt(&self, p: Pt) -> Pt {
        match *self {
            Map::Scale(x, y) => pt(p.x * x, p.y * y),
            Map::Turn(q, w, h) => match q % 4 {
                1 => pt(h - p.y, p.x),
                2 => pt(w - p.x, h - p.y),
                3 => pt(p.y, w - p.x),
                _ => p,
            },
            Map::FlipH(w) => pt(w - p.x, p.y),
            Map::FlipV(h) => pt(p.x, h - p.y),
            Map::Move(d) => p + d,
        }
    }
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::from_pts(self.pt(r.tl()), self.pt(r.br()))
    }
    fn size(&self) -> f32 {
        match *self {
            Map::Scale(x, y) => (x * y).abs().sqrt(),
            _ => 1.0,
        }
    }
}

impl Obj {
    pub fn is_ink(&self) -> bool {
        !matches!(self.shape, Shape::Redact { .. } | Shape::Spotlight { .. } | Shape::Picture { .. } | Shape::Highlight { .. })
    }

    /// The part of a rectangle that the clip of the object keeps.
    fn kept(&self, r: &Rect) -> Rect {
        self.clip.map_or(*r, |c| c.intersect(r))
    }

    /// The rectangle with resize handles, for shapes that have one.
    pub fn frame(&self) -> Option<Rect> {
        match &self.shape {
            Shape::Rect { r, .. } | Shape::Ellipse { r, .. } | Shape::Redact { r, .. } | Shape::Spotlight { r, .. } => Some(*r),
            Shape::Picture { r, .. } => Some(self.kept(r)),
            Shape::Text { area, .. } => Some(*area),
            _ => None,
        }
    }

    pub fn bounds(&self) -> Rect {
        let w = self.width / 2.0;
        match &self.shape {
            Shape::Rect { r, filled } | Shape::Ellipse { r, filled } => {
                if *filled {
                    *r
                } else {
                    r.inset(-w)
                }
            }
            Shape::Redact { r, .. } | Shape::Spotlight { r, .. } => *r,
            Shape::Picture { r, .. } => self.kept(r),
            Shape::Line { a, b, bend } => bounds_of(&sample(*a, *b, *bend, 12)).inset(-w),
            Shape::Arrow { a, b, bend, .. } => bounds_of(&sample(*a, *b, *bend, 12)).inset(-w * 3.0),
            Shape::Text { area, .. } => *area,
            Shape::Counter { at, .. } => {
                let r = counter_radius(self.width);
                Rect::centered(*at, r * 2.0, r * 2.0)
            }
            Shape::Pencil { pts } => bounds_of(pts).inset(-w),
            Shape::Highlight { pts, bars } => {
                if bars.is_empty() {
                    bounds_of(pts).inset(-highlight_width(self.width) / 2.0)
                } else {
                    bars.iter().skip(1).fold(bars[0], |a, b| a.union(b))
                }
            }
        }
    }

    /// True if the point touches the object. `tol` is extra distance in image pixels.
    pub fn hit(&self, p: Pt, tol: f32) -> bool {
        if self.clip.is_some_and(|c| !c.contains(p)) {
            return false;
        }
        let w = self.width / 2.0 + tol;
        match &self.shape {
            Shape::Rect { r, filled } => r.inset(-w).contains(p) && (*filled || !r.inset(w).norm_or_empty().contains(p)),
            Shape::Ellipse { r, filled } => {
                let q = |d: f32| {
                    let (a, b) = (r.w() / 2.0 + d, r.h() / 2.0 + d);
                    let c = p - r.center();
                    a > 0.0 && b > 0.0 && (c.x / a).powi(2) + (c.y / b).powi(2) <= 1.0
                };
                q(w) && (*filled || !q(-w))
            }
            Shape::Redact { r, .. } | Shape::Spotlight { r, .. } | Shape::Picture { r, .. } => r.inset(-tol).contains(p),
            Shape::Line { a, b, bend } => path_dist(p, &sample(*a, *b, *bend, 16)) <= w,
            Shape::Arrow { a, b, bend, .. } => {
                path_dist(p, &sample(*a, *b, *bend, 16)) <= w || p.dist(*b) <= self.width * 2.0 + tol
            }
            Shape::Text { area, .. } => area.inset(-tol).contains(p),
            Shape::Counter { at, .. } => p.dist(*at) <= counter_radius(self.width) + tol,
            Shape::Pencil { pts } => path_dist(p, pts) <= w,
            Shape::Highlight { pts, bars } => {
                if bars.is_empty() {
                    path_dist(p, pts) <= highlight_width(self.width) / 2.0 + tol
                } else {
                    bars.iter().any(|b| b.inset(-tol).contains(p))
                }
            }
        }
    }

    /// False if a crop removed all parts of the object.
    pub fn in_sight(&self) -> bool {
        self.clip.is_none_or(|c| !c.intersect(&self.bounds()).is_empty())
    }

    pub fn map(&mut self, m: Map) {
        let k = m.size();
        self.width *= k;
        self.clip = self.clip.map(|c| m.rect(c));
        match &mut self.shape {
            Shape::Rect { r, .. }
            | Shape::Ellipse { r, .. }
            | Shape::Redact { r, .. }
            | Shape::Spotlight { r, .. }
            | Shape::Picture { r, .. } => *r = m.rect(*r),
            Shape::Line { a, b, bend } | Shape::Arrow { a, b, bend, .. } => {
                *a = m.pt(*a);
                *b = m.pt(*b);
                *bend = bend.map(|p| m.pt(p));
            }
            Shape::Text { at, size, wrap, limit, area, .. } => match m {
                Map::Turn(..) | Map::FlipH(_) | Map::FlipV(_) => {
                    // The text stays readable. Only its center moves with the image.
                    let c = m.pt(area.center());
                    let d = c - area.center();
                    *at = *at + d;
                    *area = area.offset(d.x, d.y);
                }
                _ => {
                    *at = m.pt(*at);
                    *area = m.rect(*area);
                    *size *= k;
                    *wrap = wrap.map(|w| w * k);
                    *limit = limit.map(|w| w * k);
                }
            },
            Shape::Counter { at, .. } => *at = m.pt(*at),
            Shape::Pencil { pts } => pts.iter_mut().for_each(|p| *p = m.pt(*p)),
            Shape::Highlight { pts, bars } => {
                pts.iter_mut().for_each(|p| *p = m.pt(*p));
                bars.iter_mut().for_each(|b| *b = m.rect(*b));
            }
        }
    }
    pub fn moved(&self, d: Pt) -> Obj {
        let mut o = self.clone();
        o.map(Map::Move(d));
        if !matches!(o.shape, Shape::Picture { .. }) {
            o.clip = None;
        }
        o
    }

    pub fn handles(&self) -> Vec<(Handle, Pt)> {
        match &self.shape {
            Shape::Rect { r, .. }
            | Shape::Ellipse { r, .. }
            | Shape::Redact { r, .. }
            | Shape::Spotlight { r, .. } => CORNERS.iter().map(|h| (*h, handle_pos(r, *h))).collect(),
            Shape::Picture { r, .. } => {
                let r = self.kept(r);
                CORNERS.iter().map(|h| (*h, handle_pos(&r, *h))).collect()
            }
            Shape::Line { a, b, bend } | Shape::Arrow { a, b, bend, .. } => {
                let m = bend.unwrap_or(a.lerp(*b, 0.5));
                vec![(Handle::Start, *a), (Handle::End, *b), (Handle::Bend, m)]
            }
            Shape::Text { area, .. } => vec![
                (Handle::WrapL, handle_pos(area, Handle::WrapL)),
                (Handle::WrapR, handle_pos(area, Handle::WrapR)),
                (Handle::Size, area.br()),
            ],
            Shape::Counter { at, .. } => {
                let r = counter_radius(self.width);
                vec![(Handle::Size, *at + pt(r, r) * std::f32::consts::FRAC_1_SQRT_2)]
            }
            _ => vec![],
        }
    }

    /// Returns the object after `h` was moved to `p`. `self` is the object before the drag.
    pub fn drag_handle(&self, h: Handle, p: Pt, shift: bool, alt: bool) -> Obj {
        let mut o = Obj { clip: None, ..self.clone() };
        match &mut o.shape {
            Shape::Picture { r, .. } => {
                // The user holds the part that a crop kept. The hidden part follows it.
                let a = self.kept(r);
                let b = resize_rect(a, h, p, if shift { None } else { Some(a.w() / a.h().max(1.0)) }, alt);
                let (kx, ky) = (b.w() / a.w().max(1.0), b.h() / a.h().max(1.0));
                let follow = |p: Pt| pt(b.l + (p.x - a.l) * kx, b.t + (p.y - a.t) * ky);
                *r = Rect::from_pts(follow(r.tl()), follow(r.br()));
                o.clip = self.clip.map(|_| b);
            }
            Shape::Rect { r, .. } | Shape::Ellipse { r, .. } | Shape::Redact { r, .. } | Shape::Spotlight { r, .. } => {
                *r = resize_rect(*r, h, p, if shift { Some(1.0) } else { None }, alt);
            }
            Shape::Line { a, b, bend } | Shape::Arrow { a, b, bend, .. } => match h {
                Handle::Bend => {
                    let mid = a.lerp(*b, 0.5);
                    let dir = (*b - *a).norm().perp();
                    let q = p - mid;
                    let off = q.x * dir.x + q.y * dir.y;
                    // A small distance snaps back to a straight line.
                    *bend = if off.abs() < a.dist(*b) * 0.02 + 2.0 { None } else { Some(p) };
                }
                _ => {
                    // The bend keeps its position relative to the ends.
                    let (a0, b0) = (*a, *b);
                    let fixed = if h == Handle::Start { b0 } else { a0 };
                    let q = if shift { snap_angle(fixed, p) } else { p };
                    if h == Handle::Start {
                        *a = q;
                    } else {
                        *b = q;
                    }
                    if let Some(m) = bend {
                        let len = a0.dist(b0).max(1.0);
                        let (u, v) = ((b0 - a0).norm(), (b0 - a0).norm().perp());
                        let d = *m - a0.lerp(b0, 0.5);
                        let (du, dv) = ((d.x * u.x + d.y * u.y) / len, (d.x * v.x + d.y * v.y) / len);
                        let nl = a.dist(*b).max(1.0);
                        let (nu, nv) = ((*b - *a).norm(), (*b - *a).norm().perp());
                        *m = a.lerp(*b, 0.5) + nu * (du * nl) + nv * (dv * nl);
                    }
                }
            },
            Shape::Text { at, size, wrap, limit, area, .. } => match h {
                Handle::WrapR => *wrap = Some((p.x - area.l).max(*size * 1.5)),
                Handle::WrapL => {
                    let w = (area.r - p.x).max(*size * 1.5);
                    let d = (area.r - w) - area.l;
                    *wrap = Some(w);
                    at.x += d;
                    area.l += d;
                }
                _ => {
                    let k = ((p.x - area.l) / area.w().max(1.0)).max((p.y - area.t) / area.h().max(1.0)).clamp(0.05, 40.0);
                    let ns = (*size * k).clamp(6.0, 1200.0);
                    *wrap = wrap.map(|w| w * ns / *size);
                    *limit = limit.map(|w| w * ns / *size);
                    *size = ns;
                }
            },
            Shape::Counter { at, .. } => {
                let r = at.dist(p).max(8.0);
                o.width = ((r - 5.0) / 2.6).clamp(1.0, 80.0);
            }
            _ => {}
        }
        o
    }
}

impl Rect {
    /// An empty rectangle instead of one with a negative size.
    fn norm_or_empty(self) -> Rect {
        if self.r < self.l || self.b < self.t {
            Rect::EMPTY
        } else {
            self
        }
    }
}

impl State {
    pub fn new(base: Image, scale: f32) -> State {
        let s = crate::settings::get();
        let doc = Doc { area: base.rect(), core: base.rect(), scale: scale.max(0.5), shadows: s.object_shadow, dim: s.spotlight_dim, ..Default::default() };
        State { doc, base, pics: vec![] }
    }
    pub fn obj(&self, id: u32) -> Option<&Obj> {
        self.doc.objs.iter().find(|o| o.id == id)
    }
    pub fn obj_mut(&mut self, id: u32) -> Option<&mut Obj> {
        self.doc.objs.iter_mut().find(|o| o.id == id)
    }
    pub fn add(&mut self, shape: Shape, color: Color, width: f32) -> u32 {
        let id = self.doc.next;
        self.doc.next += 1;
        self.doc.objs.push(Obj { id, shape, color, width, clip: None });
        id
    }
    /// The number for the next counter.
    pub fn next_number(&self) -> u32 {
        let last = self.doc.objs.iter().rev().filter(|o| o.in_sight()).find_map(|o| match o.shape {
            Shape::Counter { n, .. } => Some(n),
            _ => None,
        });
        last.map_or(1, |n| n + 1)
    }
    /// Makes `area` the visible part. The marks on the image are cut with it.
    pub fn crop(&mut self, area: Rect) {
        self.doc.area = area;
        self.doc.core = area;
        self.doc.cut = Some(area).filter(|a| a.union(&self.base.rect()) != *a);
        for o in self.doc.objs.iter_mut().filter(|o| !matches!(o.shape, Shape::Spotlight { .. })) {
            o.clip = Some(area);
        }
    }
    /// The part of the base image that no crop removed.
    pub fn base_part(&self) -> Rect {
        let r = self.base.rect();
        self.doc.cut.map_or(r, |c| c.intersect(&r))
    }
    pub fn map_all(&mut self, m: Map) {
        self.doc.objs.iter_mut().for_each(|o| o.map(m));
        self.doc.area = m.rect(self.doc.area);
        self.doc.core = m.rect(self.doc.core);
        self.doc.cut = self.doc.cut.map(|c| m.rect(c));
    }
    /// Makes the visible area as large as the image and all added pictures. Parts that a crop
    /// removed do not count.
    pub fn fit_area(&mut self) {
        let pics = self.doc.objs.iter().filter(|o| matches!(o.shape, Shape::Picture { .. }) && o.in_sight());
        self.doc.area = pics.fold(self.doc.core, |a, o| a.union(&o.bounds())).round();
    }
    /// Rotates the image and everything on it clockwise.
    pub fn turn(&mut self, q: u32) {
        let (w, h) = (self.base.w as f32, self.base.h as f32);
        self.base = self.base.rotate(q);
        for i in 0..self.pics.len() {
            self.pics[i] = self.pics[i].rotate(q);
        }
        self.map_all(Map::Turn(q, w, h));
    }
    pub fn flip(&mut self, horizontal: bool) {
        let m = if horizontal { Map::FlipH(self.base.w as f32) } else { Map::FlipV(self.base.h as f32) };
        self.base = self.base.flip(horizontal);
        for i in 0..self.pics.len() {
            self.pics[i] = self.pics[i].flip(horizontal);
        }
        self.map_all(m);
    }
    /// Scales the document so that the visible area gets the given width.
    pub fn resize(&mut self, w: f32, h: f32) {
        let (kx, ky) = (w / self.doc.area.w().max(1.0), h / self.doc.area.h().max(1.0));
        let (nw, nh) = ((self.base.w as f32 * kx).round().max(1.0), (self.base.h as f32 * ky).round().max(1.0));
        let m = Map::Scale(nw / self.base.w as f32, nh / self.base.h as f32);
        let plain = self.doc.core == self.doc.area;
        self.base = self.base.resize(nw as u32, nh as u32);
        self.map_all(m);
        let a = self.doc.area.round();
        self.doc.area = rect(a.l, a.t, w, h);
        self.doc.core = if plain { self.doc.area } else { self.doc.core.round() };
        self.doc.cut = self.doc.cut.map(|c| c.round());
    }
    /// Adds a picture next to the visible area and enlarges the area.
    pub fn append(&mut self, img: Image, below: bool) -> u32 {
        let a = self.doc.area;
        let (w, h) = (img.w as f32, img.h as f32);
        let r = if below {
            let k = a.w() / w;
            rect(a.l, a.b, a.w(), (h * k).round())
        } else {
            let k = a.h() / h;
            rect(a.r, a.t, (w * k).round(), a.h())
        };
        self.doc.area = a.union(&r);
        self.pics.push(img);
        let img = self.pics.len() - 1;
        self.add(Shape::Picture { r, img }, Color::WHITE, 0.0)
    }
    /// Adds a picture with its center at `at`.
    pub fn place(&mut self, img: Image, at: Pt) -> u32 {
        let a = self.doc.area;
        let k = (a.w() * 0.9 / img.w as f32).min(a.h() * 0.9 / img.h as f32).min(1.0);
        let r = Rect::centered(at, (img.w as f32 * k).round(), (img.h as f32 * k).round()).round();
        self.pics.push(img);
        let img = self.pics.len() - 1;
        self.add(Shape::Picture { r, img }, Color::WHITE, 0.0)
    }
    pub fn output_size(&self) -> (u32, u32) {
        let p = self.doc.bg.place(self.doc.area.w(), self.doc.area.h());
        (p.w.round().max(1.0) as u32, p.h.round().max(1.0) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_four_times_is_identity() {
        let m = |q, w, h, p| Map::Turn(q, w, h).pt(p);
        let p = pt(3.0, 8.0);
        let a = m(1, 40.0, 20.0, p);
        let b = m(1, 20.0, 40.0, a);
        let c = m(1, 40.0, 20.0, b);
        assert_eq!(m(1, 20.0, 40.0, c), p);
        assert_eq!(m(2, 40.0, 20.0, p), b);
    }

    #[test]
    fn corner_drag_keeps_ratio() {
        let r = rect(10.0, 10.0, 40.0, 20.0);
        let o = resize_rect(r, Handle::Br, pt(90.0, 20.0), Some(2.0), false);
        assert_eq!((o.w(), o.h()), (80.0, 40.0));
        assert_eq!(o.tl(), r.tl());
        let o = resize_rect(r, Handle::Tl, pt(20.0, 0.0), None, false);
        assert_eq!(o, Rect { l: 20.0, t: 0.0, r: 50.0, b: 30.0 });
    }

    #[test]
    fn outline_is_hollow() {
        let o = Obj { id: 1, shape: Shape::Rect { r: rect(0.0, 0.0, 100.0, 100.0), filled: false }, color: Color::BLACK, width: 4.0, clip: None };
        assert!(o.hit(pt(1.0, 50.0), 2.0));
        assert!(!o.hit(pt(50.0, 50.0), 2.0));
    }

    #[test]
    fn crop_cuts_the_marks() {
        let img = Image::new(100, 100, vec![255; 40_000]);
        let doc = Doc { area: img.rect(), ..Default::default() };
        let mut st = State { doc, base: img, pics: vec![] };
        let bar = |l: f32| Shape::Rect { r: rect(l, 10.0, 40.0, 10.0), filled: true };
        st.add(bar(5.0), Color::BLACK, 4.0);
        st.add(bar(55.0), Color::BLACK, 4.0);
        st.crop(rect(0.0, 0.0, 30.0, 100.0));
        assert!(st.doc.objs[0].hit(pt(20.0, 15.0), 0.0));
        assert!(!st.doc.objs[0].hit(pt(35.0, 15.0), 0.0));
        assert!(st.doc.objs[0].in_sight() && !st.doc.objs[1].in_sight());
        // The complete mark comes back after a move and after a larger crop.
        assert!(st.doc.objs[0].moved(pt(1.0, 0.0)).hit(pt(40.0, 15.0), 0.0));
        st.crop(rect(0.0, 0.0, 100.0, 100.0));
        assert!(st.doc.objs.iter().all(|o| o.in_sight()));
    }

    #[test]
    fn a_crop_of_added_pictures_stays() {
        let img = |w: u32, h: u32| Image::new(w, h, vec![255; (w * h * 4) as usize]);
        let base = img(100, 100);
        let mut st = State { doc: Doc { area: base.rect(), core: base.rect(), ..Default::default() }, base, pics: vec![] };
        let a = st.append(img(100, 100), true);
        assert_eq!(st.doc.area, rect(0.0, 0.0, 100.0, 200.0));
        st.crop(rect(20.0, 0.0, 80.0, 150.0));
        st.fit_area();
        assert_eq!(st.doc.area, rect(20.0, 0.0, 80.0, 150.0));
        assert_eq!(st.base_part(), rect(20.0, 0.0, 80.0, 100.0));
        // Another picture makes the area larger only for itself.
        let b = st.append(img(80, 40), true);
        st.fit_area();
        assert_eq!(st.doc.area, rect(20.0, 0.0, 80.0, 190.0));
        st.doc.objs.retain(|o| o.id != b);
        st.fit_area();
        assert_eq!(st.doc.area, rect(20.0, 0.0, 80.0, 150.0));
        // A moved picture has the size that the crop gave it.
        let o = st.obj(a).unwrap().moved(pt(0.0, 30.0));
        assert_eq!(o.bounds(), rect(20.0, 130.0, 80.0, 50.0));
        let o = o.drag_handle(Handle::Br, pt(180.0, 230.0), false, false);
        assert_eq!(o.bounds(), rect(20.0, 130.0, 160.0, 100.0));
        let Shape::Picture { r, .. } = o.shape else { panic!() };
        assert_eq!(r, rect(-20.0, 130.0, 200.0, 200.0));
        // A larger crop brings all parts back.
        st.crop(rect(0.0, 0.0, 100.0, 200.0));
        assert_eq!(st.obj(a).unwrap().bounds(), rect(0.0, 100.0, 100.0, 100.0));
        assert_eq!(st.base_part(), st.base.rect());
    }

    #[test]
    fn bend_follows_the_end() {
        let s = Shape::Arrow { a: pt(0.0, 0.0), b: pt(100.0, 0.0), bend: Some(pt(50.0, 20.0)), style: 0 };
        let o = Obj { id: 1, shape: s, color: Color::BLACK, width: 4.0, clip: None };
        let n = o.drag_handle(Handle::End, pt(200.0, 0.0), false, false);
        let Shape::Arrow { bend: Some(m), .. } = n.shape else { panic!() };
        assert!((m.x - 100.0).abs() < 0.01 && (m.y - 40.0).abs() < 0.01);
    }
}
