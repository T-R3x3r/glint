//! Draws the effects of a recording: clicks, keystrokes and the camera picture.

use super::events::{ClickView, KeysView};
use crate::gfx::*;

/// The style of the click effect.
#[derive(Clone, Copy)]
pub struct ClickStyle {
    pub color: Color,
    /// 0 to 1.
    pub size: f32,
    pub filled: bool,
}

/// `k` is the number of output pixels for each drawing unit.
pub fn click(c: &Canvas, at: Pt, v: &ClickView, s: &ClickStyle, k: f32) {
    let r = (11.0 + 24.0 * s.size) * k * v.size;
    if s.filled {
        c.circle(at, r, s.color.alpha(0.42 * v.alpha));
        c.stroke_circle(at, r, 1.5 * k, s.color.alpha(0.5 * v.alpha));
    } else {
        c.circle(at, r, s.color.alpha(0.16 * v.alpha));
        c.stroke_circle(at, r, 3.2 * k, s.color.alpha(v.alpha));
    }
}

#[derive(Clone, Copy)]
pub struct KeyStyle {
    /// 0 to 1.
    pub size: f32,
    pub light: bool,
    /// 0 bottom center, 1 bottom left, 2 bottom right, 3 top center.
    pub pos: u32,
}

impl KeyStyle {
    fn font(&self) -> f32 {
        20.0 + 34.0 * self.size
    }
    /// The size of the box around the label in drawing units.
    pub fn size(&self, c: &Canvas, parts: &[String]) -> (f32, f32) {
        let f = self.font();
        let mut w = 0.0;
        for (i, p) in parts.iter().enumerate() {
            w += c.measure(p, &ts(f, Color::WHITE).w(600), 0.0).0 + if i > 0 { f * 0.38 } else { 0.0 };
        }
        ((w + f * 1.5).max(f * 2.1), f * 2.1)
    }
}

/// Draws the key label inside `area`.
pub fn keys(c: &Canvas, area: Rect, v: &KeysView, s: &KeyStyle, k: f32) {
    let f = s.font() * k;
    let u = 1.0 / k.max(0.001);
    let (w, h) = s.size(c, &v.parts);
    let (w, h) = (w * k, h * k);
    // Small areas shrink the label.
    let fit = ((area.w() * 0.9) / w).min((area.h() * 0.3) / h).min(1.0);
    let m = (26.0 * k).min(area.h() * 0.05);
    let (hw, hh) = (w * fit / 2.0, h * fit / 2.0);
    let x = match s.pos {
        1 => area.l + m + hw,
        2 => area.r - m - hw,
        _ => area.center().x,
    };
    let y = if s.pos == 3 { area.t + m + hh } else { area.b - m - hh };
    let z = fit * v.pop;
    let r = Rect::centered(pt(0.0, 0.0), w, h);
    let (bg, fg) = if s.light { (rgba(0xf6f6f8, 0.94), rgb(0x1c1c1f)) } else { (rgba(0x1b1b1e, 0.8), Color::WHITE) };
    c.with(scale_translate(z, x, y), || {
        let rad = h * 0.3;
        c.shadow(r, rad, 20.0 * k, 5.0 * k, rgba(0, 0.28 * v.alpha));
        c.fill_round(r, rad, bg.alpha(v.alpha));
        c.stroke_round(r.inset(0.5 * k), rad, k, if s.light { rgba(0, 0.08 * v.alpha) } else { rgba(0xffffff, 0.16 * v.alpha) });
        let mut x = r.l + f * 0.75;
        for (i, p) in v.parts.iter().enumerate() {
            if i > 0 {
                x += f * 0.38;
            }
            let count = i > 0 && p.starts_with('×');
            let st = ts(f, fg.alpha(v.alpha * if count { 0.55 } else { 1.0 })).w(600);
            let tw = c.measure(p, &ts(f * u, fg).w(600), 0.0).0 * k;
            c.text(p, rect(x, r.t, tw + f, r.h()), &st);
            x += tw;
        }
    });
}

/// The corner radius of the camera picture.
pub fn camera_radius(shape: &str, r: Rect) -> f32 {
    let s = r.w().min(r.h());
    match shape {
        "circle" => s / 2.0,
        "square" => s * 0.04,
        "rect" => s * 0.09,
        "vertical" => s * 0.12,
        _ => s * 0.2,
    }
}
/// The aspect ratio of the camera picture.
pub fn camera_ratio(shape: &str) -> f32 {
    match shape {
        "rect" => 16.0 / 9.0,
        "vertical" => 3.0 / 4.0,
        _ => 1.0,
    }
}

/// Draws the frame of the camera picture. `draw` fills the given area. `full` is 1 when the
/// picture covers the complete video.
pub fn camera_with(c: &Canvas, r: Rect, (shape, full): (&str, f32), flip: bool, k: f32, draw: impl FnOnce(Rect)) {
    let rad = camera_radius(shape, r) * (1.0 - full);
    c.shadow(r, rad, 26.0 * k, 8.0 * k, rgba(0, 0.34 * (1.0 - full)));
    c.clip_round(r, rad, || {
        if flip {
            let m = windows_numerics::Matrix3x2 { M11: -1.0, M22: 1.0, M31: r.l + r.r, ..Default::default() };
            c.with(m, || draw(r));
        } else {
            draw(r);
        }
    });
    c.hairline_round(r, rad, rgba(0xffffff, 0.18 * (1.0 - full)));
}

pub fn camera(c: &Canvas, img: &Image, r: Rect, shape: (&str, f32), flip: bool, k: f32) {
    camera_with(c, r, shape, flip, k, |r| c.image(img, r.cover(img.w as f32, img.h as f32), 1.0));
}
