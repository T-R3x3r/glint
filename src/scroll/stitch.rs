//! Joins the pictures of a scrolling area to one long picture.
//!
//! The code finds the movement between two pictures from compact values for each row. Parts
//! that do not move, such as a fixed header, appear one time in the result. For horizontal
//! movement the same code works on transposed pictures.

use crate::gfx::Image;

/// The number of blocks for each row. Each block has a brightness and a contrast value.
const BLOCKS: usize = 24;
const SIG: usize = BLOCKS * 2;
/// The largest number of bytes for the result.
const LIMIT: usize = 900 << 20;

type Row = [u8; SIG];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Axis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Same,
    Moved,
    /// The picture has no common part with the last one.
    Lost,
    /// The result has the maximum size.
    Full,
}

struct Pic {
    w: usize,
    h: usize,
    px: Vec<u8>,
    sig: Vec<Row>,
}

impl Pic {
    fn new(w: usize, h: usize, px: Vec<u8>) -> Pic {
        let sig = (0..h).map(|y| signature(&px[y * w * 4..][..w * 4])).collect();
        Pic { w, h, px, sig }
    }
    fn rows(&self, a: usize, b: usize) -> &[u8] {
        &self.px[a * self.w * 4..b * self.w * 4]
    }
}

fn signature(row: &[u8]) -> Row {
    let n = row.len() / 4;
    let luma = |i: usize| (row[i * 4] as i32 + row[i * 4 + 1] as i32 * 2 + row[i * 4 + 2] as i32) / 4;
    let mut out = [0; SIG];
    for b in 0..BLOCKS {
        let (from, to) = (b * n / BLOCKS, ((b + 1) * n / BLOCKS).max(b * n / BLOCKS + 1).min(n));
        let (mut sum, mut edge, mut last) = (0, 0, luma(from.min(n - 1)));
        for i in from..to {
            let v = luma(i);
            sum += v;
            edge += (v - last).abs();
            last = v;
        }
        let k = (to - from).max(1) as i32;
        out[b] = (sum / k) as u8;
        out[b + BLOCKS] = (edge * 2 / k).min(255) as u8;
    }
    out
}

/// The difference of two rows. A block with other content counts only up to a limit, because
/// a scroll bar or an animation changes some blocks.
fn diff(a: &Row, b: &Row) -> u32 {
    a.iter().zip(b).map(|(a, b)| (a.abs_diff(*b) as u32).min(24)).sum()
}
fn equal(a: &Row, b: &Row) -> bool {
    diff(a, b) <= SIG as u32 / 3
}

/// Returns the image with swapped rows and columns.
fn transpose(w: usize, h: usize, px: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; px.len()];
    // Blocks keep the memory access local.
    for by in (0..h).step_by(32) {
        for bx in (0..w).step_by(32) {
            for y in by..(by + 32).min(h) {
                for x in bx..(bx + 32).min(w) {
                    let (s, d) = ((y * w + x) * 4, (x * h + y) * 4);
                    out[d..d + 4].copy_from_slice(&px[s..s + 4]);
                }
            }
        }
    }
    out
}

/// A found movement with the number of fixed rows at the start and at the end.
#[derive(Clone, Copy, Debug)]
struct Shift {
    by: i64,
    head: usize,
    foot: usize,
    cost: f32,
}

enum Found {
    Same,
    Shift(Shift),
    None,
}

/// Finds the movement of the content from `a` to `b`. `guess` is the last movement.
fn find(a: &Pic, b: &Pic, guess: i64) -> Found {
    let h = a.h;
    let head = (0..h).take_while(|y| equal(&a.sig[*y], &b.sig[*y])).count();
    if head == h {
        return Found::Same;
    }
    let foot = (0..h).take_while(|y| equal(&a.sig[h - 1 - y], &b.sig[h - 1 - y])).count();
    let (t, e) = (head, h - foot);
    let size = e - t;
    // A small changed part is an animation or a blinking text cursor.
    if size < 24.max(h / 12) {
        return Found::Same;
    }
    // Empty rows fit to all others. Only rows with content decide.
    let info: Vec<bool> = (0..h)
        .map(|y| {
            let s = &a.sig[y];
            let edge = s[BLOCKS..].iter().any(|v| *v > 1);
            edge || y > 0 && diff(s, &a.sig[y - 1]) > SIG as u32 / 8
        })
        .collect();
    let cost = |by: i64, step: usize| -> Option<f32> {
        let from = (t as i64).max(t as i64 - by).max(0) as usize;
        let to = (e as i64).min(e as i64 - by) as usize;
        if to < from + 16.max(size / 9) {
            return None;
        }
        let (mut sum, mut n, mut hits) = (0.0f32, 0.0f32, 0);
        for y in (from..to).step_by(step) {
            let o = (y as i64 + by) as usize;
            let k = if info[o] { 1.0 } else { 0.06 };
            sum += diff(&a.sig[o], &b.sig[y]) as f32 * k;
            n += k;
            hits += info[o] as usize;
        }
        (hits * step >= 3).then(|| sum / n / SIG as f32)
    };
    let max = (size - size / 9) as i64;
    let step = (size / 160).max(1);
    // A small preference for short movements and for a constant speed.
    let rate = |by: i64, c: f32| c + 0.25 * by.unsigned_abs() as f32 / h as f32 + 0.15 * (by - guess).unsigned_abs() as f32 / h as f32;
    let mut list: Vec<(f32, i64)> = (-max..=max).filter_map(|by| cost(by, step).map(|c| (rate(by, c), by))).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    list.truncate(12);
    let best = list.iter().filter_map(|l| cost(l.1, 1).map(|c| (rate(l.1, c), c, l.1))).min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((_, c, 0)) if c < 2.4 => Found::Same,
        Some((_, c, by)) if by != 0 && c < 2.4 && pixels_match(a, b, by, t, e) => Found::Shift(Shift { by, head, foot, cost: c }),
        _ => Found::None,
    }
}

/// Compares single pixels, because different texts can have similar row values.
fn pixels_match(a: &Pic, b: &Pic, by: i64, t: usize, e: usize) -> bool {
    let from = (t as i64).max(t as i64 - by) as usize;
    let to = (e as i64).min(e as i64 - by) as usize;
    let (mut n, mut bad) = (0u32, 0u32);
    let (sy, sx) = (((to - from) / 80).max(1), (a.w / 400).max(1));
    for y in (from..to).step_by(sy) {
        let o = (y as i64 + by) as usize;
        let (p, q) = (a.rows(o, o + 1), b.rows(y, y + 1));
        for x in (1..a.w).step_by(sx) {
            let (p0, p1, q0, q1) = (p[x * 4 - 3], p[x * 4 + 1], q[x * 4 - 3], q[x * 4 + 1]);
            // Only edges say something about the content.
            if p0.abs_diff(p1).max(q0.abs_diff(q1)) > 10 {
                n += 1;
                bad += (p1.abs_diff(q1) > 28) as u32;
            }
        }
    }
    n < 24 || bad * 3 < n
}

pub struct Stitch {
    axis: Option<Axis>,
    last: Pic,
    /// The position of the last picture. The first picture is at zero.
    pos: i64,
    speed: i64,
    head: usize,
    foot: usize,
    /// The number of movements in sequence with a smaller fixed part than expected.
    less: (u32, u32),
    /// The rows from `start` to `end`. Rows above zero are in `up` in reversed order.
    start: i64,
    end: i64,
    base: i64,
    up: Vec<u8>,
    down: Vec<u8>,
    /// The pictures with the first and the last row of the result.
    top: (i64, Vec<u8>),
    bottom: (i64, Vec<u8>),
}

impl Stitch {
    pub fn new(w: u32, h: u32, px: Vec<u8>) -> Stitch {
        Stitch {
            axis: None,
            last: Pic::new(w as usize, h as usize, px),
            pos: 0,
            speed: 0,
            head: 0,
            foot: 0,
            less: (0, 0),
            start: 0,
            end: 0,
            base: 0,
            up: vec![],
            down: vec![],
            top: (0, vec![]),
            bottom: (0, vec![]),
        }
    }

    pub fn axis(&self) -> Option<Axis> {
        self.axis
    }

    /// Adds the next picture. It has the same size and orientation as the first one.
    pub fn push(&mut self, px: Vec<u8>) -> Step {
        let (w, h) = match self.axis {
            Some(Axis::Horizontal) => (self.last.h, self.last.w),
            _ => (self.last.w, self.last.h),
        };
        match self.axis {
            Some(Axis::Vertical) => self.add(Pic::new(w, h, px)),
            Some(Axis::Horizontal) => self.add(Pic::new(h, w, transpose(w, h, &px))),
            None => {
                if px == self.last.px {
                    return Step::Same;
                }
                let b = Pic::new(w, h, px);
                let v = find(&self.last, &b, 0);
                if let Found::Same = v {
                    return Step::Same;
                }
                let a2 = Pic::new(h, w, transpose(w, h, &self.last.px));
                let b2 = Pic::new(h, w, transpose(w, h, &b.px));
                let x = find(&a2, &b2, 0);
                match (v, x) {
                    (Found::Shift(v), Found::Shift(x)) if x.cost < v.cost => self.begin(Axis::Horizontal, a2, b2, x),
                    (Found::Shift(v), _) => {
                        let a = std::mem::replace(&mut self.last, Pic { w, h, px: vec![], sig: vec![] });
                        self.begin(Axis::Vertical, a, b, v)
                    }
                    (_, Found::Shift(x)) => self.begin(Axis::Horizontal, a2, b2, x),
                    _ => Step::Lost,
                }
            }
        }
    }

    fn begin(&mut self, axis: Axis, a: Pic, b: Pic, s: Shift) -> Step {
        self.axis = Some(axis);
        (self.head, self.foot) = (s.head, s.foot);
        (self.start, self.end) = (s.head as i64, (a.h - s.foot) as i64);
        self.base = self.start;
        self.down = a.rows(s.head, a.h - s.foot).to_vec();
        self.top = (0, a.px.clone());
        self.bottom = (0, a.px.clone());
        self.last = a;
        self.extend(b, s)
    }

    fn add(&mut self, b: Pic) -> Step {
        match find(&self.last, &b, self.speed) {
            Found::Same => {
                self.speed = 0;
                Step::Same
            }
            Found::None => Step::Lost,
            Found::Shift(s) => self.extend(b, s),
        }
    }

    fn extend(&mut self, b: Pic, s: Shift) -> Step {
        let stride = b.w * 4;
        if self.up.len() + self.down.len() + b.px.len() > LIMIT {
            return Step::Full;
        }
        // Empty rows at the edge look like a fixed part. They become free when content arrives.
        let shrink = |cur: &mut usize, new: usize, n: &mut u32| {
            *n = if new < *cur { *n + 1 } else { 0 };
            if *n >= 2 {
                *cur = new;
            }
        };
        shrink(&mut self.head, s.head, &mut self.less.0);
        shrink(&mut self.foot, s.foot, &mut self.less.1);
        self.pos += s.by;
        self.speed = s.by;
        let (first, last) = (self.pos + self.head as i64, self.pos + (b.h - self.foot) as i64);
        if last > self.end && self.end >= first {
            self.down.extend_from_slice(b.rows((self.end - self.pos) as usize, (last - self.pos) as usize));
            self.end = last;
            self.bottom = (self.pos, b.px.clone());
        }
        if first < self.start && self.start <= last {
            for y in (first..self.start).rev() {
                let o = (y - self.pos) as usize * stride;
                self.up.extend_from_slice(&b.px[o..o + stride]);
            }
            self.start = first;
            self.top = (self.pos, b.px.clone());
        }
        self.last = b;
        Step::Moved
    }

    /// The row `y` of the result. The first row has the number zero.
    fn row(&self, y: usize) -> &[u8] {
        let n = self.last.w * 4;
        if self.axis.is_none() {
            return &self.last.px[y * n..][..n];
        }
        let at = self.top.0 + y as i64;
        if at < self.start {
            &self.top.1[y * n..][..n]
        } else if at < self.base {
            &self.up[(self.base - 1 - at) as usize * n..][..n]
        } else if at < self.end {
            &self.down[(at - self.base) as usize * n..][..n]
        } else {
            &self.bottom.1[(at - self.bottom.0) as usize * n..][..n]
        }
    }
    fn rows(&self) -> usize {
        if self.axis.is_none() {
            return self.last.h;
        }
        (self.bottom.0 + self.last.h as i64 - self.top.0) as usize
    }

    /// The size of the result.
    #[cfg(test)]
    pub fn size(&self) -> (u32, u32) {
        let (a, b) = (self.last.w as u32, self.rows() as u32);
        if self.axis == Some(Axis::Horizontal) {
            (b, a)
        } else {
            (a, b)
        }
    }

    /// A small picture of the current result. `side` is the size across the movement and `max`
    /// the largest size along it.
    pub fn preview(&self, side: usize, max: usize) -> Image {
        let (w, n) = (self.last.w, self.rows());
        let k = (w as f32 / side as f32).max(n as f32 / max as f32).max(0.05);
        let (pw, ph) = (((w as f32 / k) as usize).max(1), ((n as f32 / k) as usize).max(1));
        let mut out = vec![255u8; pw * ph * 4];
        const S: usize = 3;
        for y in 0..ph {
            let rows: [&[u8]; S] = std::array::from_fn(|i| self.row((((y as f32 + (i as f32 + 0.5) / S as f32) * k) as usize).min(n - 1)));
            for x in 0..pw {
                let mut sum = [0u32; 3];
                for row in &rows {
                    for i in 0..S {
                        let o = (((x as f32 + (i as f32 + 0.5) / S as f32) * k) as usize).min(w - 1) * 4;
                        for c in 0..3 {
                            sum[c] += row[o + c] as u32;
                        }
                    }
                }
                for c in 0..3 {
                    out[(y * pw + x) * 4 + c] = (sum[c] / (S * S) as u32) as u8;
                }
            }
        }
        if self.axis == Some(Axis::Horizontal) {
            Image::new(ph as u32, pw as u32, transpose(pw, ph, &out))
        } else {
            Image::new(pw as u32, ph as u32, out)
        }
    }

    pub fn finish(self) -> Image {
        let (w, n) = (self.last.w, self.rows());
        let mut out = Vec::with_capacity(w * n * 4);
        for y in 0..n {
            out.extend_from_slice(self.row(y));
        }
        if self.axis == Some(Axis::Horizontal) {
            Image::new(n as u32, w as u32, transpose(w, n, &out))
        } else {
            Image::new(w as u32, n as u32, out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page with text-like marks, blank parts and repeated boxes.
    fn page(w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![250u8; w * h * 4];
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        let mut y = 10;
        while y + 40 < h {
            if rnd() % 9 == 0 {
                y += 60;
                continue;
            }
            let len = 40 + rnd() as usize % (w - 60);
            for x in 20..len {
                if rnd() % 3 == 0 {
                    for k in 0..9 {
                        let o = ((y + k) * w + x) * 4;
                        px[o..o + 3].copy_from_slice(&[(rnd() % 90) as u8; 3]);
                    }
                }
            }
            y += 22;
        }
        px
    }

    /// The view of the page at `y` with a fixed header and footer.
    fn view(p: &[u8], w: usize, y: usize, h: usize, head: usize, foot: usize) -> Vec<u8> {
        let mut v = p[y * w * 4..(y + h) * w * 4].to_vec();
        let mut bar = |a: usize, b: usize, c: u8| {
            for y in a..b {
                for x in 0..w {
                    let k = if (x / 7 + y / 5) % 3 == 0 { c } else { c / 2 };
                    v[(y * w + x) * 4..][..3].copy_from_slice(&[k; 3]);
                }
            }
        };
        bar(0, head, 200);
        bar(h - foot, h, 120);
        v
    }

    #[test]
    fn joins_a_page() {
        let (w, h) = (300, 200);
        let p = page(w, 1500);
        let mut s = Stitch::new(w as u32, h as u32, view(&p, w, 100, h, 0, 0));
        assert_eq!(s.push(view(&p, w, 100, h, 0, 0)), Step::Same);
        for y in [103, 130, 210, 300, 260, 330, 441, 500, 500, 620, 700] {
            assert_ne!(s.push(view(&p, w, y, h, 0, 0)), Step::Lost, "at {y}");
        }
        // Upward movement to rows above the first picture.
        for y in [600, 480, 350, 230, 120, 60, 20] {
            assert_ne!(s.push(view(&p, w, y, h, 0, 0)), Step::Lost, "at {y}");
        }
        let i = s.finish();
        assert_eq!((i.w, i.h), (300, 880));
        assert!(i.px[..] == p[20 * w * 4..900 * w * 4]);
    }

    #[test]
    fn fixed_parts_appear_one_time() {
        let (w, h) = (300, 240);
        let p = page(w, 1500);
        let mut s = Stitch::new(w as u32, h as u32, view(&p, w, 0, h, 30, 20));
        let mut y = 0;
        while y < 900 {
            y += 37;
            assert_ne!(s.push(view(&p, w, y, h, 30, 20)), Step::Lost, "at {y}");
        }
        let i = s.finish();
        assert_eq!(i.h as usize, y + h);
        let body = 30 * w * 4..(y + h - 20) * w * 4;
        assert!(i.px[body.clone()] == p[body]);
    }

    #[test]
    fn horizontal_movement() {
        let (w, h) = (180, 260);
        let p = page(260, 1200);
        // The transposed page moves to the left.
        let cut = |x: usize| transpose(260, w, &p[x * 260 * 4..(x + w) * 260 * 4]);
        let mut s = Stitch::new(w as u32, h as u32, cut(0));
        for x in [4, 30, 80, 150, 240, 300] {
            assert_ne!(s.push(cut(x)), Step::Lost, "at {x}");
        }
        assert_eq!(s.axis(), Some(Axis::Horizontal));
        let i = s.finish();
        assert_eq!((i.w, i.h), (480, 260));
        assert!(i.px[..] == transpose(260, 480, &p[..480 * 260 * 4])[..]);
    }

    #[test]
    fn a_large_jump_is_lost_and_then_found() {
        let (w, h) = (300, 200);
        let p = page(w, 1500);
        let mut s = Stitch::new(w as u32, h as u32, view(&p, w, 0, h, 0, 0));
        assert_eq!(s.push(view(&p, w, 90, h, 0, 0)), Step::Moved);
        assert_eq!(s.push(view(&p, w, 900, h, 0, 0)), Step::Lost);
        assert_eq!(s.push(view(&p, w, 150, h, 0, 0)), Step::Moved);
        assert_eq!(s.size(), (300, 350));
    }
}
