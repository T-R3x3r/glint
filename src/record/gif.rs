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
/// A pixel with the same color for this time in seconds is at rest.
const REST: f64 = 0.15;

/// The largest difference of a color channel of the pixel at the byte `i`.
fn differ(a: &[u8], b: &[u8], i: usize) -> i32 {
    (i..i + 3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0) as i32
}

/// The pixels that change and the rectangle around them.
struct Part {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    /// The width of the complete picture.
    w: usize,
    mask: Vec<bool>,
}

impl Part {
    fn new(w: usize, h: usize) -> Part {
        Part { x0: w, y0: h, x1: 0, y1: 0, w, mask: vec![false; w * h] }
    }
    fn add(&mut self, x: usize, y: usize) {
        self.mask[y * self.w + x] = true;
        (self.x0, self.x1) = (self.x0.min(x), self.x1.max(x + 1));
        (self.y0, self.y1) = (self.y0.min(y), self.y1.max(y + 1));
    }
}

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
    /// Color differences up to this value do not count as a change during a movement.
    tolerance: i32,
    /// Color differences up to this value never count.
    fine: i32,
    /// The newest color of each pixel and the time when it appeared.
    seen: Vec<u8>,
    since: Vec<f32>,
    /// The time of the last picture.
    last: f64,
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
        let tolerance = ((1.0 - q) * 24.0) as i32 + 1;
        let n = w as usize * h as usize;
        Ok(GifWriter {
            enc,
            w: w as usize,
            h: h as usize,
            shown: vec![0; n * 4],
            seen: vec![0; n * 4],
            since: vec![0.0; n],
            last: 0.0,
            first: true,
            pending: None,
            written: 0,
            tolerance,
            fine: tolerance / 4,
            colors: (64.0 + 191.0 * q) as usize,
        })
    }

    /// Adds the picture that is visible from the time `t` in seconds.
    pub fn push(&mut self, img: &Image, t: f64) -> Result<(), String> {
        self.settle(t)?;
        let (w, h, tol, fine) = (self.w, self.h, self.tolerance, self.fine);
        debug_assert_eq!((img.w as usize, img.h as usize), (w, h));
        let px = &img.px;
        let first = std::mem::take(&mut self.first);
        let mut part = Part::new(w, h);
        for y in 0..h {
            let row = y * w * 4..(y + 1) * w * 4;
            if !first && px[row.clone()] == self.shown[row.clone()] {
                self.seen[row.clone()].copy_from_slice(&px[row]);
                continue;
            }
            for x in 0..w {
                let n = y * w + x;
                let i = n * 4;
                if first || differ(px, &self.seen, i) > fine {
                    self.seen[i..i + 4].copy_from_slice(&px[i..i + 4]);
                    self.since[n] = t as f32;
                }
                let d = differ(px, &self.shown, i);
                if first || d > tol || d > fine && t as f32 - self.since[n] >= REST as f32 {
                    part.add(x, y);
                }
            }
        }
        self.last = t;
        self.put(px, part, t)
    }

    /// Small differences are not visible in a moving picture, but they stay as a shadow when
    /// the movement ends. This removes them after a short time without a new picture.
    fn settle(&mut self, t: f64) -> Result<(), String> {
        if self.first || t < self.last + REST + 0.03 {
            return Ok(());
        }
        let mut part = Part::new(self.w, self.h);
        for n in (0..self.w * self.h).filter(|n| differ(&self.seen, &self.shown, n * 4) > self.fine) {
            part.add(n % self.w, n / self.w);
        }
        self.last += REST;
        let seen = std::mem::take(&mut self.seen);
        let done = self.put(&seen, part, self.last);
        self.seen = seen;
        done
    }

    /// Stores a part of the picture.
    fn put(&mut self, px: &[u8], part: Part, t: f64) -> Result<(), String> {
        let Part { x0, y0, x1, y1, w, mask } = part;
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

    /// Continues as if a viewer showed this picture at the time `t`. The file does not get it.
    pub fn jump(&mut self, img: &Image, t: f64) {
        self.since.fill(t as f32);
        self.last = t;
        self.shown.copy_from_slice(&img.px);
        self.seen.copy_from_slice(&img.px);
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
        self.settle(end)?;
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
    let (pal, fixed) = palette(src, max);
    let idx = dither(src, w, &pal, fixed);
    (pal, idx)
}

#[derive(Clone, Copy, Default)]
struct Bin {
    n: f64,
    s: [f64; 3],
    /// The most frequent color, and how much more frequent it is than all others together.
    top: Rgb,
    lead: f64,
}

/// The number of bins of the histogram, with 64 steps for each channel.
const BINS: usize = 1 << 18;

fn bin(c: Rgb) -> usize {
    (c[0] as usize >> 2) << 12 | (c[1] as usize >> 2) << 6 | c[2] as usize >> 2
}

/// Median cut on a histogram with 64 steps for each channel. Boxes with the largest error
/// are divided first. Some k-means steps improve the result.
/// The colors of large plain areas come first and are exact. The second value is their number.
fn palette(src: &[Option<Rgb>], max: usize) -> (Vec<Rgb>, usize) {
    let mut bins: Vec<Bin> = vec![];
    // The place of each bin in the list, starting with 1.
    let mut at = vec![0u32; BINS];
    let step = (src.len() / 400_000).max(1);
    for c in src.iter().step_by(step).flatten() {
        let k = &mut at[bin(*c)];
        if *k == 0 {
            bins.push(Bin::default());
            *k = bins.len() as u32;
        }
        let b = &mut bins[*k as usize - 1];
        b.n += 1.0;
        (0..3).for_each(|i| b.s[i] += c[i] as f64);
        if b.lead == 0.0 {
            b.top = *c;
        }
        b.lead += if b.top == *c { 1.0 } else { -1.0 };
    }
    let all: f64 = bins.iter().map(|b| b.n).sum();
    let plain = |b: &Bin| b.lead > b.n * 0.3 && b.n > all * 0.003;
    // The bins of the plain areas come first, the largest one at the start.
    bins.sort_by(|a, b| plain(b).cmp(&plain(a)).then(b.n.total_cmp(&a.n)));
    let count = bins.iter().take(max / 4).take_while(|b| plain(b)).count();
    let fixed: Vec<Rgb> = bins.drain(..count).map(|b| b.top).collect();
    if bins.is_empty() {
        return (fixed.clone(), fixed.len());
    }
    let max = max - fixed.len();
    let mut pts: Vec<([f64; 3], f64)> = bins.iter().map(|b| (b.s.map(|v| v / b.n), b.n)).collect();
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
            let near = Near::new(&pal);
            for (c, n) in &pts {
                let i = near.find(c.map(|v| v as f32));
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
    let rest = pal.iter().map(|c| c.map(|v| v.round().clamp(0.0, 255.0) as u8));
    (fixed.iter().copied().chain(rest).collect(), fixed.len())
}

/// Finds the color of a palette that is the most similar to another color.
struct Near {
    /// The colors with their index, sorted by the green value.
    v: Vec<([f32; 3], usize)>,
}

impl Near {
    fn new(pal: &[[f64; 3]]) -> Near {
        let mut v: Vec<_> = pal.iter().enumerate().map(|(i, c)| (c.map(|v| v as f32), i)).collect();
        v.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
        Near { v }
    }
    fn find(&self, c: [f32; 3]) -> usize {
        let green = |p: &[f32; 3]| 1.4 * (p[1] - c[1]).powi(2);
        let mut best = (f32::MAX, 0);
        // Colors with a larger green difference than the best color cannot be better.
        let mut test = |(p, i): &([f32; 3], usize)| {
            let g = green(p);
            let d = g + (p[0] - c[0]).powi(2) + 0.8 * (p[2] - c[2]).powi(2);
            if d < best.0 {
                best = (d, *i);
            }
            g < best.0
        };
        let mid = self.v.partition_point(|p| p.0[1] < c[1]);
        let (mut a, mut b) = (mid, mid);
        let (mut down, mut up) = (true, true);
        while down || up {
            down = down && a > 0 && test(&self.v[a - 1]);
            a = a.saturating_sub(1);
            up = up && b < self.v.len() && test(&self.v[b]);
            b += 1;
        }
        best.1
    }
}

/// Floyd-Steinberg error diffusion with a reduced strength. Pixels with one of the first
/// `fixed` colors stay exact.
fn dither(src: &[Option<Rgb>], w: usize, pal: &[Rgb], fixed: usize) -> Vec<u8> {
    let mut exact = vec![CLEAR; BINS];
    (0..fixed).for_each(|i| exact[bin(pal[i])] = i as u8 + 1);
    let palf: Vec<[i32; 3]> = pal.iter().map(|c| c.map(|v| v as i32)).collect();
    let near = Near::new(&pal.iter().map(|c| c.map(|v| v as f64)).collect::<Vec<_>>());
    let mut cache = vec![0u8; BINS];
    let mut find = |c: [i32; 3]| -> u8 {
        let k = bin(c.map(|v| v as u8));
        if cache[k] == 0 {
            cache[k] = near.find(c.map(|v| (v & !3) as f32 + 1.5)) as u8 + 1;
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
            let n = exact[bin(c)];
            if n != CLEAR && pal[n as usize - 1] == c {
                out[y * w + x] = n;
                continue;
            }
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
    fn the_nearest_color_is_correct() {
        let pal: Vec<[f64; 3]> = (0..200u32).map(|i| [i * 37 % 256, i * 91 % 256, i * 53 % 256].map(|v| v as f64)).collect();
        let near = Near::new(&pal);
        let d = |a: &[f64; 3], c: [f64; 3]| (a[0] - c[0]).powi(2) + 1.4 * (a[1] - c[1]).powi(2) + 0.8 * (a[2] - c[2]).powi(2);
        for i in 0..500u32 {
            let c = [i * 17 % 256, i * 71 % 256, i * 29 % 256].map(|v| v as f64);
            let best = pal.iter().map(|p| d(p, c)).fold(f64::MAX, f64::min);
            assert!((d(&pal[near.find(c.map(|v| v as f32))], c) - best).abs() < 0.01);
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

    /// All pictures of a GIF file as a viewer shows them, with their times in hundredths.
    fn play(data: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut d = gif::DecodeOptions::new();
        d.set_color_output(gif::ColorOutput::RGBA);
        let mut r = d.read_info(data).unwrap();
        let w = r.width() as usize;
        let (mut px, mut out) = (vec![0u8; w * r.height() as usize * 4], vec![]);
        while let Some(f) = r.read_next_frame().unwrap() {
            for (n, c) in f.buffer.chunks(4).enumerate().filter(|c| c.1[3] > 0) {
                let at = ((f.top as usize + n / f.width as usize) * w + f.left as usize + n % f.width as usize) * 4;
                px[at..at + 4].copy_from_slice(c);
            }
            out.push((f.delay, px.clone()));
        }
        out
    }

    #[test]
    fn a_movement_leaves_no_shadow() {
        // The picture fades in small steps. Then it stays, or only its first pixel changes.
        let level = |v: u32| Image::solid(8, 8, crate::gfx::rgb(v << 16 | v << 8 | v));
        for moves in [false, true] {
            let mut data = vec![];
            let mut g = GifWriter::new(&mut data, 8, 8, 0.8).unwrap();
            for i in 0..4 {
                g.push(&level(100 + i), i as f64 * 0.05).unwrap();
            }
            for i in 0..10 * moves as u8 {
                let mut px = level(103).px.clone();
                px[..3].fill(i * 20);
                g.push(&Image::new(8, 8, px), 0.2 + i as f64 * 0.05).unwrap();
            }
            g.finish(1.0).unwrap();
            let v = play(&data);
            assert_eq!(v.iter().map(|f| f.0).sum::<u16>(), 100);
            let end = v.last().unwrap().1[40];
            assert!(v[0].1[40] == 100 && end.abs_diff(103) <= 1, "{moves} {end}");
        }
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
