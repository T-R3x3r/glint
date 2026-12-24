//! Backgrounds behind a screenshot or a recording: fills, spacing, corners and shadow.

use crate::gfx::*;
use crate::lang::en;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::Path;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
pub enum Fill {
    #[default]
    None,
    Gradient(u32),
    Color(Color),
    Image(String),
    /// The wallpaper of the desktop.
    Desktop,
    /// An enlarged and blurred copy of the content.
    Blurred,
    BlurredDesktop,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Background {
    pub fill: Fill,
    /// Space around the content, 0 to 1.
    pub padding: f32,
    /// A border in the edge color of the content, 0 to 1.
    pub inset: f32,
    pub balance: bool,
    pub shadow: f32,
    pub corners: f32,
    /// Column and row in a 3x3 grid. (1, 1) is the center.
    pub align: (u32, u32),
    /// Width and height of the output aspect ratio. `None` follows the content.
    pub ratio: Option<(f32, f32)>,
    /// Only for videos: the content fills the ratio, and the parts that do not fit are cut off.
    pub crop: bool,
}

impl Default for Background {
    fn default() -> Self {
        Background { fill: Fill::None, padding: 0.4, inset: 0.0, balance: false, shadow: 0.5, corners: 0.3, align: (1, 1), ratio: None, crop: false }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Preset {
    pub name: String,
    pub bg: Background,
}

/// The size of the output and the position of the content inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub w: f32,
    pub h: f32,
    /// The content including the inset border.
    pub card: Rect,
    pub content: Rect,
    /// Corner radii: top left, top right, bottom right, bottom left.
    pub radii: [f32; 4],
    pub shadow: f32,
}

/// The padding and the corner radius at 100 %, relative to `Background::unit`.
const PAD: f32 = 0.36;
const CORNER: f32 = 0.12;

impl Background {
    /// The exact size of the picture in pixels. Small numbers are only a ratio.
    pub fn exact(&self) -> Option<(f32, f32)> {
        self.ratio.filter(|r| self.active() && r.0 >= 100.0 && r.1 >= 100.0 && r.0 <= 16000.0 && r.1 <= 16000.0)
    }
    pub fn active(&self) -> bool {
        self.fill != Fill::None
    }

    /// The visible part of a video with this size. Without a background, there is nothing that
    /// can fill the rest of a ratio, thus the video always covers it.
    pub fn visible(&self, w: f32, h: f32) -> (f32, f32) {
        let Some((rw, rh)) = self.ratio.filter(|_| self.crop || !self.active()) else { return (w, h) };
        let k = (rw / rh.max(0.01)).clamp(0.1, 10.0);
        if w / h > k { ((h * k).round().max(2.0), h) } else { (w, (w / k).round().max(2.0)) }
    }

    /// The length that padding, shadow and corners relate to.
    fn unit(w: f32, h: f32) -> f32 {
        w.min(h).max(w.max(h) * 0.35)
    }

    /// A background with lengths in pixels for a picture of the given size.
    pub fn in_pixels(fill: Fill, w: f32, h: f32, pad: f32, shadow: f32, corners: f32) -> Background {
        let u = Self::unit(w, h).max(1.0);
        Background { fill, padding: pad / (u * PAD), shadow: shadow / u, corners: corners / (u * CORNER), ..Default::default() }
    }

    pub fn place(&self, w: f32, h: f32) -> Placement {
        self.place_at(w, h, self.align)
    }

    /// The same as `place`, but with a different alignment.
    pub fn place_at(&self, w: f32, h: f32, align: (u32, u32)) -> Placement {
        if !self.active() {
            let r = rect(0.0, 0.0, w, h);
            return Placement { w, h, card: r, content: r, radii: [0.0; 4], shadow: 0.0 };
        }
        let short = Self::unit(w, h);
        let inset = (self.inset * short * 0.2).round();
        let (cw, ch) = (w + inset * 2.0, h + inset * 2.0);
        let pad = (self.padding * short * PAD).round();
        let (mut tw, mut th) = (cw + pad * 2.0, ch + pad * 2.0);
        if let Some((rw, rh)) = self.ratio {
            let k = (rw / rh.max(0.01)).clamp(0.1, 10.0);
            if tw / th < k {
                tw = (th * k).round();
            } else {
                th = (tw / k).round();
            }
        }
        let pos = |a: u32, total: f32, size: f32| match a {
            0 => 0.0,
            2 => total - size,
            _ => ((total - size) / 2.0).round(),
        };
        let card = rect(pos(align.0, tw, cw), pos(align.1, th, ch), cw, ch);
        let rad = (self.corners * short * CORNER).round();
        // Corners that touch the edge of the output stay square.
        let (l, t, r, b) = (card.l <= 0.0, card.t <= 0.0, card.r >= tw, card.b >= th);
        let q = |x: bool, y: bool| if x || y { 0.0 } else { rad };
        Placement {
            w: tw,
            h: th,
            card,
            content: card.inset(inset),
            radii: [q(l, t), q(r, t), q(r, b), q(l, b)],
            shadow: self.shadow * short,
        }
    }

    /// Draws the fill into `r`. `content` is the source for the blurred fill.
    pub fn draw_fill(&self, c: &Canvas, r: Rect, content: Option<&Image>) {
        draw_fill(c, &self.fill, r, content);
    }

    /// Draws the shadow, the inset border and then the content with rounded corners.
    pub fn draw_card(&self, c: &Canvas, p: &Placement, edge: Color, content: impl FnOnce()) {
        let max_r = p.radii.iter().copied().fold(0.0, f32::max);
        if p.shadow > 0.0 {
            let s = p.shadow;
            c.shadow(p.card, max_r, s * 0.16, s * 0.05, rgba(0, 0.42));
            c.shadow(p.card, max_r, s * 0.03, s * 0.008, rgba(0, 0.25));
        }
        p.clip(c, || {
            if p.content != p.card {
                c.fill(p.card, edge);
            }
            content();
        });
    }
}

impl Placement {
    /// Draws inside the card with its round corners.
    pub fn clip(&self, c: &Canvas, body: impl FnOnce()) {
        let max_r = self.radii.iter().copied().fold(0.0, f32::max);
        if max_r <= 0.0 {
            c.clip(self.card, body);
        } else if self.radii.iter().all(|x| *x == max_r) {
            c.clip_round(self.card, max_r, body);
        } else {
            match round_path(c, self.card, self.radii) {
                Some(g) => c.layer(Some(&g), 1.0, body),
                None => c.clip(self.card, body),
            }
        }
    }
}

fn round_path(c: &Canvas, r: Rect, q: [f32; 4]) -> Option<ID2D1Geometry> {
    let arc = |s: &ID2D1GeometrySink, to: Pt, rad: f32| unsafe {
        s.AddArc(&D2D1_ARC_SEGMENT {
            point: to.v(),
            size: D2D_SIZE_F { width: rad, height: rad },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        })
    };
    let g = c.path(true, |s| unsafe {
        s.BeginFigure(pt(r.l + q[0], r.t).v(), D2D1_FIGURE_BEGIN_FILLED);
        s.AddLine(pt(r.r - q[1], r.t).v());
        arc(s, pt(r.r, r.t + q[1]), q[1]);
        s.AddLine(pt(r.r, r.b - q[2]).v());
        arc(s, pt(r.r - q[2], r.b), q[2]);
        s.AddLine(pt(r.l + q[3], r.b).v());
        arc(s, pt(r.l, r.b - q[3]), q[3]);
        s.AddLine(pt(r.l, r.t + q[0]).v());
        arc(s, pt(r.l + q[0], r.t), q[0]);
        s.EndFigure(D2D1_FIGURE_END_CLOSED);
    })?;
    g.cast().ok()
}

pub fn draw_fill(c: &Canvas, f: &Fill, r: Rect, content: Option<&Image>) {
    match f {
        Fill::None => {}
        Fill::Gradient(i) => draw_gradient(c, *i, r),
        Fill::Color(k) => c.fill(r, *k),
        Fill::Image(p) => match picture(p) {
            Some(i) => c.image_cover(&i, r, 0.0, 1.0),
            None => draw_gradient(c, 0, r),
        },
        Fill::Desktop => match desktop() {
            Some(i) => c.image_cover(&i, r, 0.0, 1.0),
            None => c.fill(r, crate::capture::desktop_color()),
        },
        Fill::Blurred => match content {
            Some(i) => draw_blurred(c, i, r),
            None => draw_gradient(c, 0, r),
        },
        Fill::BlurredDesktop => match desktop() {
            Some(i) => draw_blurred(c, &i, r),
            None => c.fill(r, crate::capture::desktop_color()),
        },
    }
}

fn draw_blurred(c: &Canvas, img: &Image, r: Rect) {
    let small = blurred_source(img);
    let cover = r.cover(small.w as f32, small.h as f32);
    let cover = Rect::centered(cover.center(), cover.w() * 1.12, cover.h() * 1.12);
    c.clip(r, || {
        c.image(&small, cover, 1.0);
        c.fill(r, rgba(0, 0.08));
    });
}

thread_local! {
    static PICTURES: RefCell<Vec<(String, Option<Image>)>> = const { RefCell::new(vec![]) };
    static BLURS: RefCell<Vec<(u64, Image)>> = const { RefCell::new(vec![]) };
}

/// Loads a picture file. The last few pictures stay in memory.
pub fn picture(path: &str) -> Option<Image> {
    PICTURES.with(|p| {
        let mut p = p.borrow_mut();
        if let Some(i) = p.iter().position(|x| x.0 == path) {
            return p[i].1.clone();
        }
        let img = crate::files::load(Path::new(path)).ok();
        if p.len() > 7 {
            p.remove(0);
        }
        p.push((path.to_string(), img.clone()));
        img
    })
}

pub fn desktop() -> Option<Image> {
    let s = crate::settings::get().wallpaper.clone();
    if s.starts_with('#') {
        return Color::parse_hex(&s).map(|c| Image::solid(16, 16, c));
    }
    if s != "desktop" && !s.is_empty() {
        return picture(&s);
    }
    let p = crate::capture::wallpaper_path(crate::ui::window::cursor_pos())?;
    picture(&p.to_string_lossy())
}

fn blurred_source(img: &Image) -> Image {
    BLURS.with(|b| {
        let mut b = b.borrow_mut();
        if let Some(x) = b.iter().find(|x| x.0 == img.id) {
            return x.1.clone();
        }
        let out = soft_blur(img, 96);
        if b.len() > 3 {
            b.remove(0);
        }
        b.push((img.id, out.clone()));
        out
    })
}

/// A small, strongly blurred copy of the image. The long side has `side` pixels.
pub fn soft_blur(img: &Image, side: u32) -> Image {
    let k = side as f32 / img.w.max(img.h) as f32;
    let (w, h) = (((img.w as f32 * k) as u32).max(4) as usize, ((img.h as f32 * k) as u32).max(4) as usize);
    let mut buf = vec![[0f32; 3]; w * h];
    // Each cell is the average of a sparse sample grid.
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f32; 3];
            for j in 0..4 {
                for i in 0..4 {
                    let sx = ((x as f32 + (i as f32 + 0.5) / 4.0) / w as f32 * img.w as f32) as usize;
                    let sy = ((y as f32 + (j as f32 + 0.5) / 4.0) / h as f32 * img.h as f32) as usize;
                    let o = (sy.min(img.h as usize - 1) * img.w as usize + sx.min(img.w as usize - 1)) * 4;
                    for k in 0..3 {
                        s[k] += img.px[o + k] as f32;
                    }
                }
            }
            buf[y * w + x] = s.map(|v| v / 16.0);
        }
    }
    let rad = (side as usize / 14).max(1);
    for _ in 0..3 {
        buf = box_blur(&buf, w, h, rad, true);
        buf = box_blur(&buf, w, h, rad, false);
    }
    let mut px = Vec::with_capacity(w * h * 4);
    for p in buf {
        px.extend_from_slice(&[p[0].round() as u8, p[1].round() as u8, p[2].round() as u8, 255]);
    }
    Image::new(w as u32, h as u32, px)
}

fn box_blur(src: &[[f32; 3]], w: usize, h: usize, r: usize, horizontal: bool) -> Vec<[f32; 3]> {
    let mut out = vec![[0f32; 3]; src.len()];
    let (n, m) = if horizontal { (w, h) } else { (h, w) };
    let at = |i: usize, j: usize| if horizontal { j * w + i } else { i * w + j };
    for j in 0..m {
        for i in 0..n {
            let mut s = [0f32; 3];
            for k in 0..=2 * r {
                let q = (i + k).saturating_sub(r).min(n - 1);
                for c in 0..3 {
                    s[c] += src[at(q, j)][c];
                }
            }
            out[at(i, j)] = s.map(|v| v / (2 * r + 1) as f32);
        }
    }
    out
}

/// A color cloud: center (0 to 1), radius as a part of the diagonal, color.
type Blob = (f32, f32, f32, u32);

struct Mesh {
    from: u32,
    to: u32,
    /// Direction of the base gradient in degrees.
    angle: f32,
    blobs: &'static [Blob],
}

const GRADIENTS: &[Mesh] = &[
    Mesh { from: 0xff8a5c, to: 0x7a3cf0, angle: 60.0, blobs: &[(0.1, 0.15, 0.55, 0xffc27a), (0.95, 0.25, 0.5, 0xf0469a), (0.65, 1.0, 0.6, 0x4a35d8)] },
    Mesh { from: 0x3a7bff, to: 0x7ce0ff, angle: 45.0, blobs: &[(0.0, 0.0, 0.6, 0x1b3fd6), (0.9, 0.1, 0.45, 0x8a6bff), (0.8, 1.0, 0.55, 0xb7f5ff)] },
    Mesh { from: 0xff5f8f, to: 0xffb36b, angle: 40.0, blobs: &[(0.05, 0.9, 0.5, 0xff3d6e), (0.9, 0.05, 0.55, 0xffd88a), (0.45, 0.4, 0.35, 0xff8d9c)] },
    Mesh { from: 0x0fb5a6, to: 0x1e5bd8, angle: 70.0, blobs: &[(0.0, 0.1, 0.55, 0x8ff0c2), (1.0, 0.9, 0.55, 0x2a2fa8), (0.75, 0.1, 0.4, 0x22c7d8)] },
    Mesh { from: 0xc9b6ff, to: 0xffd1e8, angle: 30.0, blobs: &[(0.0, 1.0, 0.6, 0x9fc4ff), (1.0, 0.0, 0.5, 0xffe3c9), (0.4, 0.2, 0.4, 0xd9a8ff)] },
    Mesh { from: 0x161a3a, to: 0x3b1d6e, angle: 50.0, blobs: &[(0.15, 0.95, 0.5, 0x2b5cff), (0.95, 0.15, 0.5, 0xb23cff), (0.5, 0.5, 0.3, 0x1d2466)] },
    Mesh { from: 0xffd66b, to: 0xff8a3d, angle: 65.0, blobs: &[(0.1, 0.1, 0.45, 0xfff0a8), (0.95, 0.95, 0.55, 0xf4543c), (0.9, 0.1, 0.35, 0xffb84d)] },
    Mesh { from: 0x86e57a, to: 0x17a589, angle: 55.0, blobs: &[(0.0, 0.0, 0.5, 0xe2ff8a), (1.0, 1.0, 0.55, 0x0c6f8c), (0.3, 1.0, 0.4, 0x39c98d)] },
    Mesh { from: 0x5b2ff0, to: 0xc83cf2, angle: 35.0, blobs: &[(0.0, 1.0, 0.55, 0x2a1ad0), (1.0, 0.0, 0.5, 0xff6fd0), (0.6, 0.6, 0.35, 0x8d45ff)] },
    Mesh { from: 0xf6f0e8, to: 0xe4d8cc, angle: 45.0, blobs: &[(0.0, 0.0, 0.5, 0xffffff), (1.0, 0.8, 0.55, 0xf3c9b4), (0.2, 1.0, 0.45, 0xd5d9ea)] },
    Mesh { from: 0xe23b5a, to: 0x5a1a6b, angle: 75.0, blobs: &[(0.1, 0.0, 0.5, 0xff8a5a), (1.0, 1.0, 0.55, 0x271049), (0.9, 0.2, 0.4, 0xc92a83)] },
    Mesh { from: 0x7fc8ff, to: 0xe9f5ff, angle: 90.0, blobs: &[(0.0, 0.1, 0.5, 0x4b9dff), (1.0, 0.2, 0.45, 0xa3b9ff), (0.5, 1.0, 0.5, 0xffffff)] },
    Mesh { from: 0x0d3b3f, to: 0x10685a, angle: 45.0, blobs: &[(0.0, 1.0, 0.5, 0x04202b), (1.0, 0.0, 0.5, 0x5fd6a0), (0.6, 0.6, 0.35, 0x148a78)] },
    Mesh { from: 0xffa6c9, to: 0xa7b8ff, angle: 45.0, blobs: &[(0.0, 0.0, 0.5, 0xffd6b8), (1.0, 1.0, 0.55, 0x7da0ff), (0.85, 0.1, 0.4, 0xff93d6)] },
    Mesh { from: 0x2b2d33, to: 0x111216, angle: 60.0, blobs: &[(0.1, 0.0, 0.55, 0x565b68), (1.0, 1.0, 0.5, 0x07080a), (0.9, 0.1, 0.35, 0x3a3e4a)] },
    Mesh { from: 0x00c2ff, to: 0x5b3cff, angle: 25.0, blobs: &[(0.0, 0.2, 0.5, 0x3effd0), (1.0, 0.9, 0.55, 0xd13cff), (0.5, 0.0, 0.35, 0x2f8dff)] },
    Mesh { from: 0xff7a45, to: 0xd42f6e, angle: 50.0, blobs: &[(0.95, 0.0, 0.5, 0xffc34d), (0.0, 1.0, 0.55, 0x7b1fa2), (0.5, 0.5, 0.3, 0xff5a5a)] },
    Mesh { from: 0xb8e8d2, to: 0xc4d9ff, angle: 40.0, blobs: &[(0.0, 0.0, 0.5, 0xf5ffd9), (1.0, 1.0, 0.5, 0xb9b8ff), (0.2, 1.0, 0.45, 0x8fe3d7)] },
    Mesh { from: 0x10204f, to: 0x2563c9, angle: 80.0, blobs: &[(0.0, 0.0, 0.5, 0x070d2a), (1.0, 1.0, 0.55, 0x58c4ff), (0.2, 0.95, 0.4, 0x3a48d6)] },
    Mesh { from: 0xf5b7ff, to: 0xff7ea8, angle: 60.0, blobs: &[(0.0, 0.05, 0.5, 0x9a7bff), (1.0, 0.0, 0.45, 0xffd9f3), (0.9, 1.0, 0.55, 0xff9a5c)] },
];

pub const GRADIENT_COUNT: u32 = GRADIENTS.len() as u32;

pub fn draw_gradient(c: &Canvas, index: u32, r: Rect) {
    let m = &GRADIENTS[index as usize % GRADIENTS.len()];
    let (s, k) = m.angle.to_radians().sin_cos();
    let half = pt(k * r.w() / 2.0, s * r.h() / 2.0);
    let ctr = r.center();
    unsafe {
        if let Some(b) = c.gradient(ctr - half, ctr + half, &[(0.0, rgb(m.from)), (1.0, rgb(m.to))]) {
            c.dc.FillRectangle(&r.d2d(), &b);
        }
        let diag = pt(r.w(), r.h()).len();
        for (x, y, rad, col) in m.blobs {
            let k = rgb(*col);
            // A cosine falloff avoids a visible ring at the end of the radial gradient.
            let stops: Vec<D2D1_GRADIENT_STOP> = (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    let a = 0.5 + 0.5 * (t * std::f32::consts::PI).cos();
                    D2D1_GRADIENT_STOP { position: t, color: k.alpha(a * 0.95).d2d() }
                })
                .collect();
            let rt: &ID2D1RenderTarget = &c.dc;
            let Ok(coll) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { continue };
            let at = pt(r.l + r.w() * x, r.t + r.h() * y);
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: at.v(),
                gradientOriginOffset: Default::default(),
                radiusX: diag * rad,
                radiusY: diag * rad,
            };
            if let Ok(b) = rt.CreateRadialGradientBrush(&props, None, &coll) {
                c.dc.FillRectangle(&r.d2d(), &b);
            }
        }
    }
}

/// Two rows of eight colors. The second row has light tones.
pub const PLAIN_COLORS: [u32; 16] = [
    0x121214, 0xffffff, 0xe5383b, 0xff7d24, 0xf5a524, 0x178a4c, 0x1583e9, 0x8a35f0, //
    0x3a3a3d, 0xe8e8ec, 0xf9b8b4, 0xffbf66, 0xffdf85, 0x9be8ae, 0xa3d0ff, 0xd5a8ff,
];

pub const RATIOS: [(&str, Option<(f32, f32)>); 10] = [
    (en("Auto"), None),
    ("1:1", Some((1.0, 1.0))),
    ("5:4", Some((5.0, 4.0))),
    ("4:3", Some((4.0, 3.0))),
    ("3:2", Some((3.0, 2.0))),
    ("16:9", Some((16.0, 9.0))),
    ("2:1", Some((2.0, 1.0))),
    ("4:5", Some((4.0, 5.0))),
    ("3:4", Some((3.0, 4.0))),
    ("9:16", Some((9.0, 16.0))),
];

/// The color that most pixels on the image border have.
pub fn edge_color(img: &Image) -> Color {
    let (w, h) = (img.w as i32, img.h as i32);
    let mut count = std::collections::HashMap::<[u8; 4], u32>::new();
    let mut add = |x: i32, y: i32| {
        let o = (y as usize * img.w as usize + x as usize) * 4;
        let p = &img.px[o..o + 4];
        *count.entry([p[0] & 0xfc, p[1] & 0xfc, p[2] & 0xfc, p[3]]).or_default() += 1;
    };
    let sx = (w / 200).max(1);
    let sy = (h / 200).max(1);
    for x in (0..w).step_by(sx as usize) {
        add(x, 0);
        add(x, h - 1);
    }
    for y in (0..h).step_by(sy as usize) {
        add(0, y);
        add(w - 1, y);
    }
    let best = count.into_iter().max_by_key(|x| x.1).map(|x| x.0).unwrap_or([255; 4]);
    if best[3] < 128 {
        return Color::WHITE;
    }
    let up = |v: u8| if v >= 0xfc { 255 } else { v as u32 };
    rgb(up(best[2]) << 16 | up(best[1]) << 8 | up(best[0]))
}

/// The part of the image that has equal space on all sides of its content. Returns
/// `None` when the border of the image is not plain.
pub fn balanced(img: &Image, area: Rect) -> Option<Rect> {
    let a = area.round().intersect(&img.rect());
    let (l, t, r, b) = (a.l as usize, a.t as usize, a.r as usize, a.b as usize);
    if r - l < 16 || b - t < 16 {
        return None;
    }
    let edge = edge_color(&img.crop(a));
    let e = [(edge.b * 255.0) as i32, (edge.g * 255.0) as i32, (edge.r * 255.0) as i32];
    let w = img.w as usize;
    let plain = |x: usize, y: usize| {
        let p = &img.px[(y * w + x) * 4..][..3];
        (0..3).all(|i| (p[i] as i32 - e[i]).abs() < 14)
    };
    let row = |y: usize| (l..r).step_by(2).all(|x| plain(x, y));
    let col = |x: usize| (t..b).step_by(2).all(|y| plain(x, y));
    let mt = (t..b).take_while(|y| row(*y)).count();
    if mt == b - t {
        return None;
    }
    let mb = (t..b).rev().take_while(|y| row(*y)).count();
    let ml = (l..r).take_while(|x| col(*x)).count();
    let mr = (l..r).rev().take_while(|x| col(*x)).count();
    let m = mt.min(mb).min(ml).min(mr) as f32;
    if m == 0.0 && (mt + mb + ml + mr) == 0 {
        return None;
    }
    Some(Rect {
        l: a.l + ml as f32 - m,
        t: a.t + mt as f32 - m,
        r: a.r - mr as f32 + m,
        b: a.b - mb as f32 + m,
    })
}
