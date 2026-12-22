//! A CPU image: premultiplied BGRA, 8 bits per channel, tightly packed rows.

use super::geom::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub struct ImageData {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
    pub id: u64,
    alpha: std::sync::OnceLock<bool>,
    /// The scale factor of the source monitor as bits of a float. Zero means unknown.
    scale: AtomicU32,
}

#[derive(Clone)]
pub struct Image(pub Arc<ImageData>);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl std::ops::Deref for Image {
    type Target = ImageData;
    fn deref(&self) -> &ImageData {
        &self.0
    }
}

impl Image {
    pub fn new(w: u32, h: u32, px: Vec<u8>) -> Image {
        debug_assert_eq!(px.len(), (w * h * 4) as usize);
        Image(Arc::new(ImageData { w, h, px, id: NEXT_ID.fetch_add(1, Ordering::Relaxed), alpha: Default::default(), scale: AtomicU32::new(0) }))
    }
    /// Sets the scale factor of the source monitor. Image files store it as their resolution.
    pub fn with_scale(self, k: f32) -> Image {
        self.0.scale.store(k.to_bits(), Ordering::Relaxed);
        self
    }
    /// The scale factor of the source monitor, or zero when it is not known.
    pub fn scale(&self) -> f32 {
        f32::from_bits(self.0.scale.load(Ordering::Relaxed))
    }
    /// The resolution for image files in dots per inch. 96 is the standard of Windows.
    pub fn dpi(&self) -> Option<f32> {
        Some(self.scale() * 96.0).filter(|d| *d > 97.0 && *d < 1000.0)
    }
    pub fn solid(w: u32, h: u32, c: Color) -> Image {
        let q = |v: f32| (v * c.a * 255.0).round() as u8;
        let p = [q(c.b), q(c.g), q(c.r), (c.a * 255.0).round() as u8];
        Image::new(w, h, p.iter().copied().cycle().take((w * h * 4) as usize).collect())
    }
    pub fn rect(&self) -> Rect {
        rect(0.0, 0.0, self.w as f32, self.h as f32)
    }
    pub fn stride(&self) -> usize {
        self.w as usize * 4
    }
    pub fn row(&self, y: u32) -> &[u8] {
        let s = self.stride();
        &self.px[y as usize * s..(y as usize + 1) * s]
    }
    /// The straight color of one pixel. Coordinates outside the image are clamped.
    pub fn pixel(&self, x: i32, y: i32) -> Color {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        let p = &self.px[y * self.stride() + x * 4..][..4];
        let a = p[3] as f32 / 255.0;
        if a <= 0.0 {
            return Color::CLEAR;
        }
        let f = |v: u8| (v as f32 / 255.0 / a).min(1.0);
        Color { r: f(p[2]), g: f(p[1]), b: f(p[0]), a }
    }
    /// Copies the part of the image inside `r`. The result is at least 1x1.
    pub fn crop(&self, r: Rect) -> Image {
        let l = (r.l.round().max(0.0) as u32).min(self.w.saturating_sub(1));
        let t = (r.t.round().max(0.0) as u32).min(self.h.saturating_sub(1));
        let rr = (r.r.round().max(0.0) as u32).clamp(l + 1, self.w);
        let b = (r.b.round().max(0.0) as u32).clamp(t + 1, self.h);
        if (l, t, rr, b) == (0, 0, self.w, self.h) {
            return self.clone();
        }
        let mut px = Vec::with_capacity(((rr - l) * (b - t) * 4) as usize);
        for y in t..b {
            px.extend_from_slice(&self.row(y)[l as usize * 4..rr as usize * 4]);
        }
        Image::new(rr - l, b - t, px)
    }
    pub fn has_alpha(&self) -> bool {
        self.px.as_chunks::<4>().0.iter().any(|p| p[3] != 255)
    }
    /// Straight-alpha RGBA bytes, for file encoders.
    /// Same as `has_alpha`, but the result is stored for the next call.
    pub fn maybe_alpha(&self) -> bool {
        *self.alpha.get_or_init(|| self.has_alpha())
    }
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.px.len()];
        for (d, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.px.as_chunks::<4>().0) {
            match s[3] {
                255 => d.copy_from_slice(&[s[2], s[1], s[0], 255]),
                0 => {}
                a => {
                    let u = |v: u8| ((v as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                    d.copy_from_slice(&[u(s[2]), u(s[1]), u(s[0]), a]);
                }
            }
        }
        out
    }
    /// Clockwise rotation in steps of 90 degrees.
    pub fn rotate(&self, quarter_turns: u32) -> Image {
        let (w, h) = (self.w as usize, self.h as usize);
        let q = quarter_turns % 4;
        if q == 0 {
            return self.clone();
        }
        let (nw, nh) = if q == 2 { (w, h) } else { (h, w) };
        let mut out = vec![0u8; self.px.len()];
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = match q {
                    1 => (h - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, w - 1 - x),
                };
                let s = (y * w + x) * 4;
                let d = (ny * nw + nx) * 4;
                out[d..d + 4].copy_from_slice(&self.px[s..s + 4]);
            }
        }
        Image::new(nw as u32, nh as u32, out).with_scale(self.scale())
    }
    pub fn flip(&self, horizontal: bool) -> Image {
        let s = self.stride();
        let mut out = Vec::with_capacity(self.px.len());
        if horizontal {
            for row in self.px.chunks_exact(s) {
                for p in row.as_chunks::<4>().0.iter().rev() {
                    out.extend_from_slice(p);
                }
            }
        } else {
            for row in self.px.chunks_exact(s).rev() {
                out.extend_from_slice(row);
            }
        }
        Image::new(self.w, self.h, out).with_scale(self.scale())
    }
    /// High quality resize on the GPU.
    pub fn resize(&self, w: u32, h: u32) -> Image {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.w, self.h) {
            return self.clone();
        }
        super::render_image(w, h, |c| c.image(self, rect(0.0, 0.0, w as f32, h as f32), 1.0))
            .unwrap_or_else(|_| self.clone())
    }
    /// Scales down so that the result fits inside `max_w` x `max_h`. Does not scale up.
    pub fn fit_within(&self, max_w: u32, max_h: u32) -> Image {
        let k = (max_w as f32 / self.w as f32).min(max_h as f32 / self.h as f32).min(1.0);
        self.resize((self.w as f32 * k).round() as u32, (self.h as f32 * k).round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_images_scale_without_lines() {
        // The size of one GPU bitmap is limited, so this image has more than one part.
        let (w, h) = (39000, 60);
        let mut px = vec![0; (w * h * 4) as usize];
        for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = i % w as usize;
            let wave = |n: f32| (128.0 + 100.0 * (x as f32 / n).sin()) as u8;
            p.copy_from_slice(&[wave(15.0), wave(40.0), (i / w as usize * 4) as u8, 255]);
        }
        let img = Image::new(w, h, px);
        let all = img.resize(26000, 40);
        assert!(all.px.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        for from in (0..38400).step_by(600) {
            let part = img.crop(rect(from as f32, 0.0, 600.0, h as f32)).resize(400, 40);
            for y in 0..40usize {
                for x in 20..380usize {
                    let a = &part.px[(y * 400 + x) * 4..][..4];
                    let b = &all.px[(y * 26000 + from / 3 * 2 + x) * 4..][..4];
                    assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 4), "{from} {x} {y}: {a:?} {b:?}");
                }
            }
        }
    }
}
