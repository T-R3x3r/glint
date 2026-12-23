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

/// The largest mean difference of the row values for a movement.
const LARGEST: f32 = 4.0;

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
    let columns = moving_columns(a, b, t, e);
    // A scroll bar beside a fixed header changes the rows of the header. Without the scroll bar,
    // more rows are fixed.
    let xs = selected(&columns, a.w);
    let fixed = |y: &usize| xs.iter().all(|x| compare(a.rows(*y, y + 1), b.rows(*y, y + 1), *x).1);
    let head = (t..e).find(|y| !fixed(y)).unwrap_or(e);
    let foot = h - (head..e).rev().find(|y| !fixed(y)).map_or(head, |y| y + 1);
    let (t, e) = (head, h - foot);
    let size = e.saturating_sub(t);
    if size < 24.max(h / 12) {
        return Found::Same;
    }
    let Some(rows) = Rows::new(a, b, t, e, &columns) else { return Found::Same };
    // Short movements and a constant speed are more probable.
    let rare = |by: i64| 0.25 * by.unsigned_abs() as f32 / h as f32 + 0.15 * (by - guess).unsigned_abs() as f32 / h as f32;
    let max = (size - size / 9) as i64;
    let mut list = rows.lowest(-max, max);
    list.sort_by(|a, b| (a.0 + rare(a.1)).total_cmp(&(b.0 + rare(b.1))));
    // Some of the most probable movements and the ones with the smallest difference.
    let mut rest = list.split_off(list.len().min(8));
    rest.sort_by(|a, b| a.0.total_cmp(&b.0));
    list.extend(rest.into_iter().take(12));

    // The order of the movements comes from the exact pixels. Numbers in a list of similar items
    // are only a small part of a row, thus the mean values do not show them.
    let test = |list: Vec<(f32, i64)>, part: usize| {
        let m = list.into_iter().filter_map(|(cost, by)| Match::new(a, b, by, cost, (t, e), &xs, part));
        let mut v: Vec<(f32, Match)> = m.map(|m| (m.wrong + 0.05 * rare(m.by) + 0.01 * m.cost, m)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    };
    // Some of the rows are sufficient to find the best ones.
    let mut found = vec![];
    for (_, m) in test(list, 5).into_iter().take(6) {
        found.extend(test(vec![(m.cost, m.by)], 1));
        if found.last().is_some_and(|m| m.1.wrong == 0.0) {
            break;
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    if found.first().is_some_and(|m| m.1.by == 0) {
        return Found::Same;
    }
    // Animations and marks below the pointer make a difference in some places. In content that
    // repeats, a wrong movement has a difference in most of the items.
    let period = std::cell::OnceCell::new();
    let fits = |m: &Match| {
        let common = size - m.by.unsigned_abs() as usize;
        if m.by == 0 || m.wrong < 0.005 && common > size / 2 {
            return m.by != 0;
        }
        // The complete width can show the items when only their numbers changed.
        let all = vec![true; columns.len()];
        let look = |c: &[bool]| Rows::new(a, a, t, e, c).and_then(|r| r.period(a, t, c));
        let both = || match (look(&columns), look(&all)) {
            // Numbers can also repeat after some items.
            (Some(p), Some(q)) if p.max(q) % p.min(q) < 3 => Some(p.min(q)),
            (p, q) => p.max(q),
        };
        match *period.get_or_init(both) {
            Some(k) if m.wrong < 0.005 => common * 3 > k * 4,
            Some(k) => m.places * k * 5 < common * 2,
            None => true,
        }
    };
    match found.iter().find(|m| fits(&m.1)) {
        Some((_, m)) => Found::Shift(Shift { by: m.by, head, foot, cost: m.cost }),
        None => Found::None,
    }
}

/// The values of the rows between a fixed start and a fixed end of two pictures. Blocks that do
/// not move have no values.
struct Rows {
    a: Vec<Row>,
    b: Vec<Row>,
    /// Rows with content. Empty rows fit to all others, thus they count less.
    info: Vec<bool>,
    /// The number of values for each row.
    count: f32,
}

impl Rows {
    /// Returns `None` if no part moves.
    fn new(a: &Pic, b: &Pic, t: usize, e: usize, columns: &[bool]) -> Option<Rows> {
        let mut on = [false; BLOCKS];
        for (i, _) in columns.iter().enumerate().filter(|c| *c.1) {
            on[((1 + i * column_step(a.w)) * BLOCKS / a.w).min(BLOCKS - 1)] = true;
        }
        let n = on.iter().filter(|b| **b).count();
        let part = |p: &Pic| p.sig[t..e].iter().map(|s| std::array::from_fn(|i| if on[i % BLOCKS] { s[i] } else { 0 })).collect::<Vec<Row>>();
        let (a, b) = (part(a), part(b));
        let content = |y: usize| a[y][BLOCKS..].iter().any(|v| *v > 1) || y > 0 && diff(&a[y], &a[y - 1]) as usize > n / 4;
        let info = (0..a.len()).map(content).collect();
        (n > 0).then_some(Rows { a, b, info, count: n as f32 * 2.0 })
    }

    /// The mean difference for a movement. `None` means that the common part is too small.
    fn cost(&self, by: i64, step: usize) -> Option<f32> {
        let size = self.a.len();
        let (from, to) = ((-by).max(0) as usize, (size as i64).min(size as i64 - by).max(0) as usize);
        if to < from + 16.max(size / 9) {
            return None;
        }
        let (mut sum, mut n, mut hits) = (0.0f32, 0.0f32, 0);
        for y in (from..to).step_by(step) {
            let o = (y as i64 + by) as usize;
            let k = if self.info[o] { 1.0 } else { 0.06 };
            sum += diff(&self.a[o], &self.b[y]) as f32 * k;
            n += k;
            hits += self.info[o] as usize;
        }
        (hits * step >= 3).then(|| sum / n / self.count)
    }

    /// The movements with a smaller difference than the ones next to them.
    fn lowest(&self, min: i64, max: i64) -> Vec<(f32, i64)> {
        let step = (self.a.len() / 160).max(1);
        let all: Vec<f32> = (min..=max).map(|by| self.cost(by, step).unwrap_or(f32::MAX)).collect();
        let low = |i: usize| all[i] < LARGEST * 1.5 && (i == 0 || all[i - 1] >= all[i]) && (i + 1 == all.len() || all[i + 1] >= all[i]);
        let exact = |i: usize| Some((self.cost(min + i as i64, 1).filter(|c| *c < LARGEST)?, min + i as i64));
        (0..all.len()).filter(|i| low(*i)).filter_map(exact).collect()
    }

    /// The height of the items in a list of similar items. `a` is the picture for both sides.
    fn period(&self, a: &Pic, t: usize, columns: &[bool]) -> Option<usize> {
        let size = self.a.len();
        let mut list = self.lowest(12, (size - size / 9) as i64);
        let xs = selected(columns, a.w);
        list.retain(|m| Match::new(a, a, m.1, m.0, (t, t + size), &xs, 3).is_some());
        // Lines inside an item can also be similar, but the difference is larger. A comparison of
        // less than the half of the rows is not exact.
        let half = list.iter().filter(|m| m.1 as usize * 2 <= size).count();
        list.truncate(if half > 0 { half } else { list.len() });
        let best = list.iter().map(|m| m.0).fold(f32::MAX, f32::min);
        list.iter().find(|m| m.0 <= best * 2.0 + 0.05).map(|m| m.1 as usize)
    }
}

/// A movement that is possible.
struct Match {
    by: i64,
    cost: f32,
    /// The part of the rows with other content than expected, 0 to 1.
    wrong: f32,
    /// The number of separate places with such rows.
    places: usize,
}

impl Match {
    /// Compares the pixels at `xs` in one of `part` rows. `None` means that the movement is not
    /// possible.
    fn new(a: &Pic, b: &Pic, by: i64, cost: f32, (t, e): (usize, usize), xs: &[usize], part: usize) -> Option<Match> {
        let from = (t as i64).max(t as i64 - by) as usize;
        let to = (e as i64).min(e as i64 - by) as usize;
        // Edges with equal and other pixels, and rows with content and wrong rows.
        let (mut n, mut bad, mut rows, mut wrong) = (0u32, 0u32, 0u32, 0u32);
        let (mut places, mut last) = (0, None);
        for y in (from..to).step_by(((e - t) / 800).max(1) * part) {
            let o = (y as i64 + by) as usize;
            let (p, q) = (a.rows(o, o + 1), b.rows(y, y + 1));
            let (mut some, mut other) = (0, 0);
            for x in xs {
                let (edge, same) = compare(p, q, *x);
                n += edge as u32;
                bad += (edge && !same) as u32;
                some += (edge || !same) as u32;
                other += !same as u32;
            }
            rows += (some > 0) as u32;
            if other > 0 {
                wrong += 1;
                places += last.is_none_or(|l| y > l + 8) as usize;
                last = Some(y);
            }
        }
        let near = (to - from) * 2 > e - t;
        let enough = |least: u32| n >= least / part as u32;
        let possible = if wrong == 0 { near || enough(24) } else { enough(60) && bad * 3 < n };
        possible.then(|| Match { by, cost, wrong: wrong as f32 / rows.max(1) as f32, places })
    }
}

/// The distance between two compared columns.
fn column_step(w: usize) -> usize {
    (w / 450).max(1)
}

/// The positions of the columns that move.
fn selected(columns: &[bool], w: usize) -> Vec<usize> {
    columns.iter().enumerate().filter(|m| *m.1).map(|m| 1 + m.0 * column_step(w)).collect()
}

/// Tells for each compared column if its content changed in more than two places. A fixed side
/// bar does not change, and a scroll bar changes only at its two ends. They say nothing about
/// the movement.
fn moving_columns(a: &Pic, b: &Pic, t: usize, e: usize) -> Vec<bool> {
    let xs: Vec<usize> = (1..a.w - 1).step_by(column_step(a.w)).collect();
    let mut places = vec![(0u32, false); xs.len()];
    for y in (t..e).step_by(((e - t) / 800).max(1)) {
        let (p, q) = (a.rows(y, y + 1), b.rows(y, y + 1));
        for (c, x) in places.iter_mut().zip(&xs) {
            let changed = !compare(p, q, *x).1;
            c.0 += (changed && !c.1) as u32;
            c.1 = changed;
        }
    }
    places.iter().map(|c| c.0 > 2).collect()
}

/// Compares the pixels at `x` in two rows. The first value tells if the content has an edge there,
/// the second one if the pixels are equal.
fn compare(p: &[u8], q: &[u8], x: usize) -> (bool, bool) {
    let at = |v: &[u8], x: usize| v[x * 4 + 1];
    let edge = |v: &[u8]| at(v, x - 1).abs_diff(at(v, x)).max(at(v, x).abs_diff(at(v, x + 1))) > 10;
    (edge(p) || edge(q), at(p, x).abs_diff(at(q, x)) <= 28)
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
        // The rows of the first and of the last picture that become free are a part of the result.
        self.less.0 = if s.head < self.head { self.less.0 + 1 } else { 0 };
        if self.less.0 >= 2 {
            for y in (s.head..self.head).rev() {
                self.up.extend_from_slice(&self.top.1[y * stride..][..stride]);
            }
            self.start -= (self.head - s.head) as i64;
            self.head = s.head;
        }
        self.less.1 = if s.foot < self.foot { self.less.1 + 1 } else { 0 };
        if self.less.1 >= 2 {
            self.down.extend_from_slice(&self.bottom.1[(b.h - self.foot) * stride..(b.h - s.foot) * stride]);
            self.end += (self.foot - s.foot) as i64;
            self.foot = s.foot;
        }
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

    /// A list with equal items. Only the numbers of the items are different.
    fn items(w: usize, n: usize, row: usize) -> Vec<u8> {
        const DIGITS: [u16; 10] = [0x7b6f, 0x2492, 0x73e7, 0x73cf, 0x5bc9, 0x79cf, 0x79ef, 0x7249, 0x7bef, 0x7bcf];
        let mut px = vec![250u8; w * n * row * 4];
        let mut dot = |x: usize, y: usize| px[(y * w + x) * 4..][..3].copy_from_slice(&[30; 3]);
        for i in 0..n {
            let top = i * row;
            (0..w).for_each(|x| dot(x, top));
            // The equal text is the same small pattern in each item.
            for y in 0..22 {
                for x in 0..w / 2 {
                    if (x * 7 + y * 3 + x * y) % 5 == 0 && y % 12 < 9 {
                        dot(90 + x, top + 12 + y);
                    }
                }
            }
            for (k, d) in [i / 100, i / 10 % 10, i % 10].into_iter().enumerate() {
                for bit in 0..15 {
                    if DIGITS[d] >> (14 - bit) & 1 == 1 {
                        for q in 0..4 {
                            dot(30 + k * 9 + bit % 3 * 2 + q % 2, top + 14 + bit / 3 * 2 + q / 2);
                        }
                    }
                }
            }
        }
        px
    }

    /// Draws a scroll bar at the right side of a view.
    fn bar(mut v: Vec<u8>, w: usize, h: usize, at: usize) -> Vec<u8> {
        for y in 0..h {
            for x in w - 16..w {
                let c = if x > w - 14 && x < w - 3 && (at..at + 60).contains(&y) { 120 } else { 235 };
                v[(y * w + x) * 4..][..3].copy_from_slice(&[c; 3]);
            }
        }
        v
    }

    #[test]
    fn a_list_of_similar_items_is_exact() {
        let (w, h) = (900, 700);
        for row in [36, 62] {
            let p = items(w, 9000 / row, row);
            for jump in [40, 62, 250, 270, 310, 372, 500] {
                let shot = |y: usize| bar(view(&p, w, y, h, 0, 0), w, h, y / 14);
                let mut s = Stitch::new(w as u32, h as u32, shot(20));
                let mut y = 20;
                for _ in 0..5 {
                    y += jump;
                    assert_eq!(s.push(shot(y)), Step::Moved, "row {row}, jump {jump}");
                }
                let i = s.finish();
                assert_eq!(i.h as usize, y - 20 + h, "row {row}, jump {jump}");
                let part = |v: &[u8]| v.chunks(w * 4).flat_map(|r| r[..(w - 16) * 4].to_vec()).collect::<Vec<u8>>();
                assert!(part(&i.px) == part(&p[20 * w * 4..(y + h) * w * 4]), "row {row}, jump {jump}");
            }
            // Without a common part, the result is not a guess.
            for jump in [690, 744, 2480] {
                let mut s = Stitch::new(w as u32, h as u32, view(&p, w, 20, h, 0, 0));
                assert_eq!(s.push(view(&p, w, 100, h, 0, 0)), Step::Moved);
                assert_eq!(s.push(view(&p, w, 100 + jump, h, 0, 0)), Step::Lost, "row {row}, jump {jump}");
                assert_eq!(s.push(view(&p, w, 160, h, 0, 0)), Step::Moved, "row {row}, jump {jump}");
                assert_eq!(s.size(), (900, 840));
            }
        }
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
