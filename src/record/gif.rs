//! Writes animated GIF files with one palette for each picture.
//!
//! Only the changed part of a picture is stored. Unchanged pixels inside that part are
//! transparent, which keeps screen recordings small and steady.

use crate::gfx::Image;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

/// The palette index of unchanged pixels.
const CLEAR: u8 = 0;

pub struct GifWriter<W: Write> {
    enc: gif::Encoder<W>,
    w: usize,
    h: usize,
    /// The colors that a viewer shows after the last picture.
    shown: Vec<u8>,
    first: bool,
    /// The last picture waits until the time of the next one is known.
    pending: Option<gif::Frame<'static>>,
    /// The end of the written pictures in hundredths of a second.
    written: u64,
    /// Color differences up to this value do not count as a change.
    tolerance: i32,
    colors: usize,
}

impl GifWriter<BufWriter<File>> {
    /// `quality` is between 0 and 1.
    pub fn create(p: &Path, w: u32, h: u32, quality: f32) -> Result<Self, String> {
        Self::new(BufWriter::new(File::create(p).map_err(|e| e.to_string())?), w, h, quality)
    }
}

impl<W: Write> GifWriter<W> {
    pub fn new(f: W, w: u32, h: u32, quality: f32) -> Result<Self, String> {
        let mut enc = gif::Encoder::new(f, w as u16, h as u16, &[]).map_err(|e| e.to_string())?;
        enc.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        let q = quality.clamp(0.0, 1.0);
        Ok(GifWriter {
            enc,
            w: w as usize,
            h: h as usize,
            shown: vec![0; w as usize * h as usize * 4],
            first: true,
            pending: None,
            written: 0,
            tolerance: ((1.0 - q) * 24.0) as i32 + 1,
            colors: (64.0 + 191.0 * q) as usize,
        })
    }

    /// Adds the picture that is visible from the time `t` in seconds.
    pub fn push(&mut self, img: &Image, t: f64) -> Result<(), String> {
        let (w, h, tol) = (self.w, self.h, self.tolerance);
        debug_assert_eq!((img.w as usize, img.h as usize), (w, h));
        let px = &img.px;
        let first = std::mem::take(&mut self.first);
        let changed = |i: usize| {
            first || (0..3).any(|c| (px[i + c] as i32 - self.shown[i + c] as i32).abs() > tol)
        };
        let mut mask = vec![false; w * h];
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for y in 0..h {
            let row = y * w * 4;
            if !first && px[row..row + w * 4] == self.shown[row..row + w * 4] {
                continue;
            }
            for x in 0..w {
                if changed(row + x * 4) {
                    mask[y * w + x] = true;
                    x0 = x0.min(x);
                    x1 = x1.max(x + 1);
                    y0 = y0.min(y);
                    y1 = y1.max(y + 1);
                }
            }
        }
        if x1 == 0 {
            return Ok(());
        }
        self.flush(t)?;
        let (fw, fh) = (x1 - x0, y1 - y0);
        let mut src = Vec::with_capacity(fw * fh);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                src.push(mask[i].then(|| [px[i * 4 + 2], px[i * 4 + 1], px[i * 4]]));
                if mask[i] {
                    self.shown[i * 4..i * 4 + 4].copy_from_slice(&px[i * 4..i * 4 + 4]);
                }
            }
        }
        let (pal, idx) = quantize(&src, fw, self.colors.min(255));
        let mut palette = vec![0u8; 3];
        pal.iter().for_each(|c| palette.extend_from_slice(c));
        self.pending = Some(gif::Frame {
            delay: 0,
            dispose: gif::DisposalMethod::Keep,
            transparent: Some(CLEAR),
            needs_user_input: false,
            top: y0 as u16,
            left: x0 as u16,
            width: fw as u16,
            height: fh as u16,
            interlaced: false,
            palette: Some(palette),
            buffer: Cow::Owned(idx),
        });
        Ok(())
    }

    /// Continues as if a viewer showed this picture. The file does not get it.
    pub fn jump(&mut self, img: &Image) {
        self.shown.copy_from_slice(&img.px);
    }

    /// Writes the waiting picture, which ends at the time `t`.
    pub fn flush(&mut self, t: f64) -> Result<(), String> {
        let Some(mut f) = self.pending.take() else { return Ok(()) };
        // Viewers show delays below 2 as a much slower value.
        let end = ((t * 100.0).round() as u64).max(self.written + 2);
        f.delay = (end - self.written).min(u16::MAX as u64) as u16;
        self.written = end;
        self.enc.write_frame(&f).map_err(|e| e.to_string())
    }

    pub fn finish(mut self, end: f64) -> Result<(), String> {
        self.flush(end)
    }
}

type Rgb = [u8; 3];

/// Reduces the colors. The index 0 of the result means "unchanged"; color `i` of the
/// palette has the index `i + 1`.
fn quantize(src: &[Option<Rgb>], w: usize, max: usize) -> (Vec<Rgb>, Vec<u8>) {
    let mut exact: HashMap<Rgb, u8> = HashMap::new();
    for c in src.iter().flatten() {
        let n = exact.len();
        if !exact.contains_key(c) {
            if n >= max {
                exact.clear();
                break;
            }
            exact.insert(*c, n as u8 + 1);
        }
    }
    if !exact.is_empty() {
        let mut pal = vec![[0; 3]; exact.len()];
        exact.iter().for_each(|(c, i)| pal[*i as usize - 1] = *c);
        return (pal, src.iter().map(|c| c.map_or(CLEAR, |c| exact[&c])).collect());
    }
    let pal = palette(src, max);
    (pal.clone(), dither(src, w, &pal))
}

#[derive(Clone, Copy, Default)]
struct Bin {
    n: f64,
    s: [f64; 3],
}

/// Median cut on a histogram with 32 steps for each channel. Boxes with the largest error
/// are divided first. Some k-means steps improve the result.
fn palette(src: &[Option<Rgb>], max: usize) -> Vec<Rgb> {
    let mut bins: HashMap<u16, Bin> = HashMap::new();
    let step = (src.len() / 400_000).max(1);
    for c in src.iter().step_by(step).flatten() {
        let k = (c[0] as u16 >> 3) << 10 | (c[1] as u16 >> 3) << 5 | c[2] as u16 >> 3;
        let b = bins.entry(k).or_default();
        b.n += 1.0;
        (0..3).for_each(|i| b.s[i] += c[i] as f64);
    }
    let mut pts: Vec<([f64; 3], f64)> = bins.values().map(|b| (b.s.map(|v| v / b.n), b.n)).collect();
    // The order of a hash map changes between runs. Sorting makes the output stable.
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let weight = |n: f64| n.powf(0.7);
    struct Box {
        a: usize,
        b: usize,
        err: f64,
        axis: usize,
    }
    let measure = |p: &[([f64; 3], f64)], a: usize| {
        let n: f64 = p.iter().map(|x| weight(x.1)).sum();
        let mut best = (0.0, 0);
        let mut err = 0.0;
        for (i, f) in [1.0, 1.4, 0.8].iter().enumerate() {
            let m = p.iter().map(|x| x.0[i] * weight(x.1)).sum::<f64>() / n;
            let v = p.iter().map(|x| (x.0[i] - m).powi(2) * weight(x.1)).sum::<f64>() * f;
            err += v;
            if v > best.0 {
                best = (v, i);
            }
        }
        Box { a, b: a + p.len(), err, axis: best.1 }
    };
    let mut boxes = vec![measure(&pts, 0)];
    while boxes.len() < max {
        let Some(i) = (0..boxes.len()).filter(|i| boxes[*i].b - boxes[*i].a > 1).max_by(|x, y| boxes[*x].err.total_cmp(&boxes[*y].err))
        else {
            break;
        };
        if boxes[i].err <= 0.0 {
            break;
        }
        let Box { a, b, axis, .. } = boxes.swap_remove(i);
        let p = &mut pts[a..b];
        p.sort_by(|x, y| x.0[axis].total_cmp(&y.0[axis]));
        let n: f64 = p.iter().map(|x| weight(x.1)).sum();
        let m = p.iter().map(|x| x.0[axis] * weight(x.1)).sum::<f64>() / n;
        let cut = p.partition_point(|x| x.0[axis] <= m).clamp(1, p.len() - 1);
        let (l, r) = (measure(&pts[a..a + cut], a), measure(&pts[a + cut..b], a + cut));
        boxes.push(l);
        boxes.push(r);
    }
    let mut pal: Vec<[f64; 3]> = boxes
        .iter()
        .map(|b| {
            let p = &pts[b.a..b.b];
            let n: f64 = p.iter().map(|x| x.1).sum();
            [0, 1, 2].map(|i| p.iter().map(|x| x.0[i] * x.1).sum::<f64>() / n)
        })
        .collect();
    if pts.len() < 9000 {
        for _ in 0..2 {
            let mut sum = vec![([0.0; 3], 0.0); pal.len()];
            for (c, n) in &pts {
                let i = nearest(&pal, c);
                (0..3).for_each(|k| sum[i].0[k] += c[k] * n);
                sum[i].1 += n;
            }
            for (p, (s, n)) in pal.iter_mut().zip(&sum) {
                if *n > 0.0 {
                    *p = s.map(|v| v / n);
                }
            }
        }
    }
    pal.iter().map(|c| c.map(|v| v.round().clamp(0.0, 255.0) as u8)).collect()
}

fn nearest(pal: &[[f64; 3]], c: &[f64; 3]) -> usize {
    let d = |p: &[f64; 3]| (p[0] - c[0]).powi(2) + 1.4 * (p[1] - c[1]).powi(2) + 0.8 * (p[2] - c[2]).powi(2);
    (0..pal.len()).min_by(|a, b| d(&pal[*a]).total_cmp(&d(&pal[*b]))).unwrap_or(0)
}

/// Floyd-Steinberg error diffusion with a reduced strength.
fn dither(src: &[Option<Rgb>], w: usize, pal: &[Rgb]) -> Vec<u8> {
    let palf: Vec<[i32; 3]> = pal.iter().map(|c| c.map(|v| v as i32)).collect();
    let mut cache = vec![0u8; 1 << 15];
    let mut find = |c: [i32; 3]| -> u8 {
        let k = ((c[0] >> 3) << 10 | (c[1] >> 3) << 5 | c[2] >> 3) as usize;
        if cache[k] == 0 {
            let m = [c[0] & !7 | 4, c[1] & !7 | 4, c[2] & !7 | 4];
            let d = |p: &[i32; 3]| {
                10 * (p[0] - m[0]).pow(2) + 14 * (p[1] - m[1]).pow(2) + 8 * (p[2] - m[2]).pow(2)
            };
            cache[k] = (0..palf.len()).min_by_key(|i| d(&palf[*i])).unwrap_or(0) as u8 + 1;
        }
        cache[k]
    };
    let mut out = vec![CLEAR; src.len()];
    let mut cur = vec![[0i32; 3]; w + 2];
    let mut next = vec![[0i32; 3]; w + 2];
    for (y, row) in src.chunks_exact(w).enumerate() {
        for i in 0..w {
            // Alternating directions prevent visible patterns.
            let x = if y % 2 == 0 { i } else { w - 1 - i };
            let d: isize = if y % 2 == 0 { 1 } else { -1 };
            let Some(c) = row[x] else { continue };
            let e = cur[x + 1];
            let v = [0, 1, 2].map(|k| (c[k] as i32 + e[k] / 16).clamp(0, 255));
            let n = find(v);
            out[y * w + x] = n;
            let p = palf[n as usize - 1];
            for k in 0..3 {
                let err = (v[k] - p[k]) * 3 / 4;
                cur[(x as isize + 1 + d) as usize][k] += err * 7;
                next[(x as isize + 1 - d) as usize][k] += err * 3;
                next[x + 1][k] += err * 5;
                next[(x as isize + 1 + d) as usize][k] += err;
            }
        }
        std::mem::swap(&mut cur, &mut next);
        next.fill([0; 3]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_colors_stay_exact() {
        let src: Vec<_> = (0..64).map(|i| (i % 3 != 0).then_some([(i % 5) as u8 * 40, 10, 200])).collect();
        let (pal, idx) = quantize(&src, 8, 255);
        for (s, i) in src.iter().zip(&idx) {
            match s {
                Some(c) => assert_eq!(pal[*i as usize - 1], *c),
                None => assert_eq!(*i, CLEAR),
            }
        }
    }

    #[test]
    fn gradients_keep_their_mean() {
        let src: Vec<_> = (0..256 * 64).map(|i| Some([(i % 256) as u8, (i / 256 * 4) as u8, 255 - (i % 256) as u8])).collect();
        let (pal, idx) = quantize(&src, 256, 64);
        assert!(pal.len() <= 64);
        let err: i64 = src.iter().zip(&idx).map(|(s, i)| (s.unwrap()[0] as i64) - pal[*i as usize - 1][0] as i64).sum();
        assert!((err as f64 / src.len() as f64).abs() < 2.0);
    }

    #[test]
    fn unchanged_pictures_extend_the_delay() {
        let p = std::env::temp_dir().join(format!("glint-test-{}.gif", crate::util::random()));
        let a = Image::solid(16, 8, crate::gfx::rgb(0x336699));
        let b = Image::solid(16, 8, crate::gfx::rgb(0xff0000));
        let mut g = GifWriter::create(&p, 16, 8, 0.8).unwrap();
        g.push(&a, 0.0).unwrap();
        g.push(&a, 0.1).unwrap();
        g.push(&b, 0.5).unwrap();
        g.finish(1.0).unwrap();
        let mut d = gif::DecodeOptions::new();
        d.set_color_output(gif::ColorOutput::RGBA);
        let mut r = d.read_info(File::open(&p).unwrap()).unwrap();
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!((f.delay, &f.buffer[..3]), (50, &[0x33u8, 0x66, 0x99][..]));
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!((f.delay, &f.buffer[..3]), (50, &[0xffu8, 0, 0][..]));
        assert!(r.read_next_frame().unwrap().is_none());
        let _ = std::fs::remove_file(p);
    }
}
