//! Small geometry and color types that every module shares.

use serde::{Deserialize, Serialize};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows_numerics::Vector2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

pub const fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

impl Pt {
    pub fn v(self) -> Vector2 {
        Vector2 { X: self.x, Y: self.y }
    }
    pub fn round(self) -> Pt {
        pt(self.x.round(), self.y.round())
    }
    pub fn len(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    pub fn dist(self, o: Pt) -> f32 {
        (self - o).len()
    }
    pub fn norm(self) -> Pt {
        let l = self.len();
        if l < 1e-6 {
            pt(1.0, 0.0)
        } else {
            pt(self.x / l, self.y / l)
        }
    }
    pub fn perp(self) -> Pt {
        pt(-self.y, self.x)
    }
    pub fn lerp(self, o: Pt, t: f32) -> Pt {
        pt(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
}

impl std::ops::Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}
impl std::ops::Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}
impl std::ops::Mul<f32> for Pt {
    type Output = Pt;
    fn mul(self, k: f32) -> Pt {
        pt(self.x * k, self.y * k)
    }
}

/// A rectangle with float edges. `l <= r` and `t <= b` for normalized values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { l: x, t: y, r: x + w, b: y + h }
}

impl Rect {
    pub const EMPTY: Rect = Rect { l: 0.0, t: 0.0, r: 0.0, b: 0.0 };

    pub fn from_pts(a: Pt, b: Pt) -> Rect {
        Rect { l: a.x.min(b.x), t: a.y.min(b.y), r: a.x.max(b.x), b: a.y.max(b.y) }
    }
    pub fn centered(c: Pt, w: f32, h: f32) -> Rect {
        rect(c.x - w / 2.0, c.y - h / 2.0, w, h)
    }
    pub fn w(&self) -> f32 {
        self.r - self.l
    }
    pub fn h(&self) -> f32 {
        self.b - self.t
    }
    pub fn center(&self) -> Pt {
        pt((self.l + self.r) / 2.0, (self.t + self.b) / 2.0)
    }
    pub fn tl(&self) -> Pt {
        pt(self.l, self.t)
    }
    pub fn br(&self) -> Pt {
        pt(self.r, self.b)
    }
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.l && p.x < self.r && p.y >= self.t && p.y < self.b
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.l < o.r && o.l < self.r && self.t < o.b && o.t < self.b
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect { l: self.l + d, t: self.t + d, r: self.r - d, b: self.b - d }
    }
    pub fn inset2(&self, dx: f32, dy: f32) -> Rect {
        Rect { l: self.l + dx, t: self.t + dy, r: self.r - dx, b: self.b - dy }
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect { l: self.l + dx, t: self.t + dy, r: self.r + dx, b: self.b + dy }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        Rect { l: self.l.min(o.l), t: self.t.min(o.t), r: self.r.max(o.r), b: self.b.max(o.b) }
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let r = Rect { l: self.l.max(o.l), t: self.t.max(o.t), r: self.r.min(o.r), b: self.b.min(o.b) };
        Rect { r: r.r.max(r.l), b: r.b.max(r.t), ..r }
    }
    pub fn scale(&self, k: f32) -> Rect {
        Rect { l: self.l * k, t: self.t * k, r: self.r * k, b: self.b * k }
    }
    pub fn round(&self) -> Rect {
        Rect { l: self.l.round(), t: self.t.round(), r: self.r.round(), b: self.b.round() }
    }
    pub fn norm(&self) -> Rect {
        Rect::from_pts(pt(self.l, self.t), pt(self.r, self.b))
    }
    pub fn is_empty(&self) -> bool {
        self.w() <= 0.0 || self.h() <= 0.0
    }
    pub fn clamp_pt(&self, p: Pt) -> Pt {
        pt(p.x.clamp(self.l, self.r.max(self.l)), p.y.clamp(self.t, self.b.max(self.t)))
    }
    /// Moves the rectangle so that it is inside `o` where that is possible.
    pub fn clamp_into(&self, o: &Rect) -> Rect {
        let mut r = *self;
        if r.r > o.r {
            r = r.offset(o.r - r.r, 0.0);
        }
        if r.b > o.b {
            r = r.offset(0.0, o.b - r.b);
        }
        if r.l < o.l {
            r = r.offset(o.l - r.l, 0.0);
        }
        if r.t < o.t {
            r = r.offset(0.0, o.t - r.t);
        }
        r
    }
    pub fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.l, top: self.t, right: self.r, bottom: self.b }
    }
    /// Cuts `w` units from the left side and returns that part.
    pub fn cut_l(&mut self, w: f32) -> Rect {
        let r = Rect { r: self.l + w, ..*self };
        self.l += w;
        r
    }
    pub fn cut_r(&mut self, w: f32) -> Rect {
        let r = Rect { l: self.r - w, ..*self };
        self.r -= w;
        r
    }
    pub fn cut_t(&mut self, h: f32) -> Rect {
        let r = Rect { b: self.t + h, ..*self };
        self.t += h;
        r
    }
    pub fn cut_b(&mut self, h: f32) -> Rect {
        let r = Rect { t: self.b - h, ..*self };
        self.b -= h;
        r
    }
    /// The largest rectangle with the aspect ratio `w:h` that fits inside this one.
    pub fn fit(&self, w: f32, h: f32) -> Rect {
        let k = (self.w() / w).min(self.h() / h);
        Rect::centered(self.center(), w * k, h * k)
    }
    /// The smallest rectangle with the aspect ratio `w:h` that covers this one.
    pub fn cover(&self, w: f32, h: f32) -> Rect {
        let k = (self.w() / w).max(self.h() / h);
        Rect::centered(self.center(), w * k, h * k)
    }
}

/// An sRGB color with straight alpha. Components are in the range 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub const fn rgb(hex: u32) -> Color {
    Color {
        r: ((hex >> 16) & 255) as f32 / 255.0,
        g: ((hex >> 8) & 255) as f32 / 255.0,
        b: (hex & 255) as f32 / 255.0,
        a: 1.0,
    }
}
pub const fn rgba(hex: u32, a: f32) -> Color {
    let c = rgb(hex);
    Color { a, ..c }
}

impl Color {
    pub const CLEAR: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const WHITE: Color = rgb(0xffffff);
    pub const BLACK: Color = rgb(0);

    pub fn alpha(self, a: f32) -> Color {
        Color { a: self.a * a, ..self }
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color { r: l(self.r, o.r), g: l(self.g, o.g), b: l(self.b, o.b), a: l(self.a, o.a) }
    }
    pub fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }
    pub fn luma(self) -> f32 {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b
    }
    pub fn hex(self) -> String {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}", q(self.r), q(self.g), q(self.b))
    }
    pub fn parse_hex(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        if !s.is_ascii() {
            return None;
        }
        let full = match s.len() {
            3 => s.chars().flat_map(|c| [c, c]).collect::<String>(),
            6 => s.to_string(),
            _ => return None,
        };
        u32::from_str_radix(&full, 16).ok().map(rgb)
    }
    pub fn to_hsv(self) -> (f32, f32, f32) {
        let (mx, mn) = (self.r.max(self.g).max(self.b), self.r.min(self.g).min(self.b));
        let d = mx - mn;
        let h = if d < 1e-6 {
            0.0
        } else if mx == self.r {
            ((self.g - self.b) / d).rem_euclid(6.0) / 6.0
        } else if mx == self.g {
            ((self.b - self.r) / d + 2.0) / 6.0
        } else {
            ((self.r - self.g) / d + 4.0) / 6.0
        };
        (h, if mx < 1e-6 { 0.0 } else { d / mx }, mx)
    }
    pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
        let f = |n: f32| {
            let k = (n + h * 6.0).rem_euclid(6.0);
            v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
        };
        Color { r: f(5.0), g: f(3.0), b: f(1.0), a: 1.0 }
    }
}
