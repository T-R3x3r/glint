//! Exact recognition of monospaced text, for example code or a terminal.
//!
//! The engine of Windows is made for prose. In code it mixes up signs such as `|i|` and
//! `1`, and it loses the indentation. Monospaced text has a fixed grid, and the font is
//! usually installed. Thus each cell of the grid can be compared with the characters of
//! the installed fonts. If they do not agree, the text of the engine stays.

use super::Line;
use crate::gfx::{self, Color, Image, Pt, Rect};
use std::cell::OnceCell;
use std::f32::consts::TAU;
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::DirectWrite::*;

/// The size of a cell in samples, and the row of the baseline in it.
const W: usize = 16;
const H: usize = 34;
const BASE: i32 = 25;
const N: usize = W * H;
/// The width of a cell in the drawing of a font, in pixels per sample.
const FINE: usize = 3;
/// A cell must agree with a character at least by this value.
const SURE: f32 = 0.72;

type Cell = [f32; N];

/// Reads the monospaced parts again. A block of code becomes one line with line breaks.
pub fn improve(img: &Image, lines: Vec<Line>) -> Vec<Line> {
    let mut rest = lines;
    let mut done = vec![];
    let mut fonts = None;
    for _ in 0..6 {
        let Some(b) = Block::find(img, &rest) else { break };
        let fonts = fonts.get_or_insert_with(|| installed().unwrap_or_default());
        let read = b.read(img, &rest, fonts);
        // The lines that belong to the block are not examined again.
        let (mine, other): (Vec<_>, Vec<_>) = rest.into_iter().enumerate().partition(|(i, _)| b.lines.contains(i));
        rest = other.into_iter().map(|x| x.1).collect();
        match read {
            Some(l) => {
                let inside = |o: &Line| l.rect.contains(o.rect.center());
                done.extend(mine.into_iter().map(|x| x.1));
                rest.retain(|o| !inside(o));
                done.retain(|o| !inside(o));
                done.push(l);
            }
            None => done.extend(mine.into_iter().map(|x| x.1)),
        }
    }
    done.extend(rest);
    done
}

/// Lines with the same grid.
struct Block {
    lines: Vec<usize>,
    /// The width of a character in pixels.
    pitch: f32,
    /// The left side of a column.
    x: f32,
    area: Rect,
    back: [u8; 3],
}

/// The sum of the ink in each pixel column of a line.
struct Profile {
    v: Vec<f32>,
    x: f32,
    sum: f32,
    chars: f32,
}

impl Profile {
    fn new(img: &Image, l: &Line, back: [u8; 3]) -> Profile {
        let (x0, x1) = (l.rect.l.max(0.0) as usize, (l.rect.r.ceil() as usize).min(img.w as usize));
        let (y0, y1) = (l.rect.t.max(0.0) as usize, (l.rect.b.ceil() as usize).min(img.h as usize));
        let v: Vec<f32> = (x0..x1).map(|x| (y0..y1).map(|y| ink(img, x, y, back)).sum()).collect();
        Profile { sum: v.iter().sum::<f32>().max(1.0), v, x: x0 as f32, chars: l.text.chars().count() as f32 }
    }
    /// The strength and the phase of the period `p`.
    fn wave(&self, p: f32) -> (f32, f32) {
        let mean = self.sum / self.v.len().max(1) as f32;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in self.v.iter().enumerate() {
            let (s, c) = ((self.x + i as f32 + 0.5) / p * TAU).sin_cos();
            re += (v - mean) * c;
            im += (v - mean) * s;
        }
        (re / self.sum, im / self.sum)
    }
    fn power(&self, p: f32) -> f32 {
        let (a, b) = self.wave(p);
        a.hypot(b)
    }
    /// The strongest period near the average width of a character.
    fn best(&self) -> (f32, f32) {
        let mid = self.v.len() as f32 / self.chars.max(1.0);
        strongest(mid * 0.84, mid * 1.2, 160, |p| self.power(p))
    }
}

fn strongest(from: f32, to: f32, steps: usize, f: impl Fn(f32) -> f32) -> (f32, f32) {
    (0..=steps).map(|i| from + (to - from) * i as f32 / steps as f32).map(|p| (p, f(p))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap()
}

fn ink(img: &Image, x: usize, y: usize, back: [u8; 3]) -> f32 {
    let o = (y * img.w as usize + x) * 4;
    (0..3).map(|c| img.px[o + c].abs_diff(back[c])).max().unwrap_or(0) as f32
}

/// The most frequent color in the area.
fn back_color(img: &Image, r: Rect) -> [u8; 3] {
    let mut n = std::collections::HashMap::new();
    for y in (r.t.max(0.0) as usize)..(r.b as usize).min(img.h as usize) {
        for x in (r.l.max(0.0) as usize)..(r.r as usize).min(img.w as usize) {
            let o = (y * img.w as usize + x) * 4;
            *n.entry([img.px[o], img.px[o + 1], img.px[o + 2]]).or_insert(0u32) += 1;
        }
    }
    n.into_iter().max_by_key(|x| x.1).map_or([255; 3], |x| x.0)
}

impl Block {
    fn find(img: &Image, lines: &[Line]) -> Option<Block> {
        let longest = |v: &mut Vec<(usize, Profile)>| v.sort_by(|a, b| b.1.chars.total_cmp(&a.1.chars));
        let mut v: Vec<(usize, Profile)> =
            lines.iter().enumerate().filter(|(_, l)| !l.code && l.text.chars().count() >= 6).map(|(i, l)| (i, Profile::new(img, l, back_color(img, l.rect)))).collect();
        longest(&mut v);
        // The first line with a clear period leads. In prose the power decreases with the
        // number of characters.
        let (lead, p) = v.iter().find_map(|(i, f)| Some(f.best()).filter(|b| b.1 * f.chars.sqrt() > 0.9 && b.0 >= 4.0).map(|b| (*i, b.0)))?;
        let at = |f: &Profile, p: f32| strongest(p * 0.994, p * 1.006, 12, |p| f.power(p)).1;
        v.retain(|(i, f)| *i == lead || at(f, p) > (f.best().1 * 0.7).max(0.08));
        let (p, _) = strongest(p * 0.99, p * 1.01, 100, |p| v.iter().map(|x| x.1.power(p) * x.1.chars).sum());
        let phase = |f: &Profile| {
            let (a, b) = f.wave(p);
            b.atan2(a) / TAU
        };
        let first = phase(&v.iter().find(|x| x.0 == lead)?.1);
        let near = |f: &Profile| {
            let d = phase(f) - first;
            (d - d.round()).abs() < 0.17
        };
        v.retain(|x| near(&x.1));
        let sum = v.iter().map(|x| x.1.wave(p)).fold((0.0, 0.0), |s, w| (s.0 + w.0, s.1 + w.1));
        let x = (sum.1.atan2(sum.0) / TAU - 0.5) * p;
        let area = v.iter().map(|x| lines[x.0].rect).reduce(|a, b| a.union(&b))?;
        Some(Block { lines: v.iter().map(|x| x.0).collect(), pitch: p, x, area, back: back_color(img, area) })
    }

    fn read(&self, img: &Image, lines: &[Line], fonts: &[Font]) -> Option<Line> {
        let g = Grid::new(img, self);
        // Cells from the longest lines are enough to find the font.
        let mut test = vec![];
        for &i in self.lines.iter().take(8) {
            let r = lines[i].rect;
            let base = g.baseline(r);
            for c in g.column(r.l)..=g.column(r.r) {
                if g.cell(c * W as i32, base - BASE).is_some() {
                    test.push((c * W as i32, base - BASE));
                }
            }
        }
        if test.len() < 6 {
            return None;
        }
        let step = test.len().div_ceil(60);
        let test: Vec<_> = test.into_iter().step_by(step).collect();
        let jobs = std::sync::Mutex::new(fonts.iter());
        let mut found = std::thread::scope(|s| {
            let work = || {
                let mut v: Vec<(Fit, &Font)> = vec![];
                loop {
                    let Some(f) = jobs.lock().unwrap().next() else { return v };
                    v.push((Fit::find(&g, f, &test), f));
                }
            };
            let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
            let all: Vec<_> = (0..n).map(|_| s.spawn(work)).collect();
            all.into_iter().filter_map(|t| t.join().ok()).flatten().collect::<Vec<_>>()
        });
        found.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        let (fit, font) = *found.first()?;
        // Some fonts are different only in the joined signs.
        let same: Vec<&Font> = found.iter().take(4).filter(|f| fit.score - f.0.score < 0.012).map(|f| f.1).collect();
        // A few characters can agree by accident.
        if fit.score < if test.len() < 16 { 0.88 } else { 0.82 } {
            return None;
        }
        let fit = fit.settle(&g, font, &test).unwrap_or(fit);
        let sets = Sets::new(font, &same, fit, g.pitch).ok()?;
        self.rows(&g, lines, &sets)
    }

    fn rows(&self, g: &Grid, lines: &[Line], sets: &Sets) -> Option<Line> {
        let cols = (g.column(self.area.l), g.column(self.area.r));
        let mut rows: Vec<Row> = vec![];
        for &i in &self.lines {
            let r = lines[i].rect;
            let own = (g.column(r.l), g.column(r.r));
            let row = Row::read(g, g.baseline(r) + sets.fit.dy, own, cols, sets, 4);
            if row.good() && !rows.iter().any(|o| (o.base - row.base).abs() < W as i32) {
                rows.push(row);
            }
        }
        rows.sort_by_key(|r| r.base);
        let ends = |f: fn(&Row) -> Option<&(i32, char, f32)>| rows.iter().filter_map(f).map(|c| c.0);
        let cols = (ends(|r| r.cells.first()).min()?, ends(|r| r.cells.last()).max()?);
        let Some(d) = distance(&rows) else { return self.text(g, &rows, 0.0) };
        // The rows have equal distances. Long rows give the exact position. The rows that are
        // short, or that the engine did not see, follow from it.
        let start = rows[0].base as f32;
        let number = |b: i32| ((b as f32 - start) / d).round();
        let sum = |f: &dyn Fn(&Row) -> f32| rows.iter().map(|r| f(r) * (r.cells.len() as f32).powi(2)).sum::<f32>();
        let (n, x, y) = (sum(&|_| 1.0), sum(&|r| number(r.base)), sum(&|r| r.base as f32));
        let (xx, xy) = (sum(&|r| number(r.base).powi(2)), sum(&|r| number(r.base) * r.base as f32));
        let det = n * xx - x * x;
        let (d, start) = if det > n * 0.5 { ((n * xy - x * y) / det, (y * xx - x * xy) / det) } else { (d, start) };
        let count = ((rows[rows.len() - 1].base as f32 - start) / d).round() as i32;
        for i in -3..=count + 3 {
            let b = start + i as f32 * d;
            let known = rows.iter().position(|r| (r.base as f32 - b).abs() < d * 0.4);
            if b < 0.0 || b > (g.h + 8) as f32 || known.is_some_and(|k| rows[k].cells.len() > 5) {
                continue;
            }
            let row = Row::read(g, b.round() as i32, cols, cols, sets, if known.is_some() { 1 } else { 2 });
            if row.good() {
                known.into_iter().for_each(|k| drop(rows.remove(k)));
                rows.push(row);
            }
        }
        rows.sort_by_key(|r| r.base);
        // For signs that no font has, the text of the engine is better than nothing.
        let (first, last) = (rows[0].base, rows[rows.len() - 1].base);
        for l in lines.iter().filter(|l| self.area.contains(l.rect.center())) {
            let base = g.baseline(l.rect);
            let near = |r: &Row| ((r.base - base) as f32).abs() < d * 0.5;
            if base < first || base > last || rows.iter().any(|r| !r.guess && near(r)) {
                continue;
            }
            let from = ((l.rect.l - g.x) / g.pitch).round() as i32;
            let cells = l.text.chars().enumerate().filter(|c| c.1 != ' ').map(|(i, c)| (from + i as i32, c, 0.0));
            match rows.iter_mut().find(|r| near(r)) {
                Some(r) => r.cells.extend(cells),
                None => rows.push(Row { base: (start + ((base as f32 - start) / d).round() * d).round() as i32, cells: cells.collect(), guess: true }),
            }
        }
        rows.iter_mut().for_each(|r| r.cells.sort_by_key(|c| c.0));
        rows.sort_by_key(|r| r.base);
        self.text(g, &rows, d)
    }

    fn text(&self, g: &Grid, rows: &[Row], distance: f32) -> Option<Line> {
        let left = rows.iter().filter_map(|r| r.cells.first().map(|c| c.0)).min()?;
        let right = rows.iter().filter_map(|r| r.cells.last().map(|c| c.0)).max()?;
        let mut s = String::new();
        let mut last: Option<i32> = None;
        for r in rows {
            if let Some(l) = last {
                let n = if distance > 0.0 { ((r.base - l) as f32 / distance).round() as usize } else { 1 };
                s.push_str(&"\n".repeat(n.clamp(1, 12)));
            }
            last = Some(r.base);
            let mut at = left;
            for &(c, ch, _) in &r.cells {
                s.extend(std::iter::repeat_n(' ', (c - at).max(0) as usize));
                s.push(ch);
                at = c + 1;
            }
        }
        let px = |v: i32| v as f32 * g.step;
        let (top, end) = (rows.first()?.base - 22, rows.last()?.base + 8);
        Some(Line { text: s, rect: Rect { l: g.x + px(left * W as i32), t: px(top), r: g.x + px((right + 1) * W as i32), b: px(end) }, code: true })
    }
}

/// The distance between two rows, if it is the same for all of them.
fn distance(rows: &[Row]) -> Option<f32> {
    let gaps: Vec<f32> = rows.windows(2).map(|w| (w[1].base - w[0].base) as f32).collect();
    let mut d = gaps.iter().copied().reduce(f32::min)?;
    for _ in 0..3 {
        let n: f32 = gaps.iter().map(|x| (x / d).round()).sum();
        d = gaps.iter().sum::<f32>() / n;
    }
    (d < W as f32 * 5.0).then_some(d)
}

/// The picture with a fixed number of samples for each cell.
struct Grid {
    v: Vec<f32>,
    w: usize,
    h: usize,
    x: f32,
    step: f32,
    pitch: f32,
    faint: f32,
}

impl Grid {
    fn new(img: &Image, b: &Block) -> Grid {
        let step = b.pitch / W as f32;
        // Column 0 starts left of the picture.
        let x = b.x.rem_euclid(b.pitch) - b.pitch;
        let (w, h) = (((img.w as f32 - x) / step) as usize + W, (img.h as f32 / step) as usize);
        let (iw, ih) = (img.w as usize, img.h as usize);
        let src: Vec<f32> = (0..iw * ih).map(|i| ink(img, i % iw, i / iw, b.back)).collect();
        let v = resample(&src, (iw, ih), (x, 0.0), step, (w, h));
        let mut top: Vec<f32> = v.iter().copied().filter(|v| *v > 20.0).collect();
        top.sort_by(f32::total_cmp);
        let strong = top.get(top.len() * 9 / 10).copied().unwrap_or(255.0);
        Grid { v, w, h, x, step, pitch: b.pitch, faint: (strong * 0.14).max(12.0) }
    }

    fn column(&self, x: f32) -> i32 {
        ((x - self.x) / self.pitch).floor() as i32
    }

    /// The baseline is where the ink decreases the most.
    fn baseline(&self, r: Rect) -> i32 {
        let (a, b) = (((r.l - self.x) / self.step).max(0.0) as usize, (((r.r - self.x) / self.step) as usize).min(self.w));
        let sum = |y: i32| if y < 0 || y >= self.h as i32 { 0.0 } else { self.v[y as usize * self.w + a..y as usize * self.w + b].iter().sum::<f32>() };
        let (t, e) = ((r.center().y / self.step) as i32, (r.b / self.step) as i32 + 3);
        (t..=e.max(t)).max_by(|x, y| (sum(x - 1) - sum(x + 1)).total_cmp(&(sum(y - 1) - sum(y + 1)))).unwrap_or(t)
    }

    /// The samples of a cell with a mean of 0 and a length of 1. `None` for an empty cell.
    fn cell(&self, x: i32, y: i32) -> Option<Cell> {
        let mut c = [0f32; N];
        for j in 0..H as i32 {
            let q = y + j;
            if q < 0 || q >= self.h as i32 {
                continue;
            }
            for i in 0..W as i32 {
                let p = x + i;
                if p >= 0 && p < self.w as i32 {
                    c[(j * W as i32 + i) as usize] = self.v[q as usize * self.w + p as usize];
                }
            }
        }
        // A selection or a mark changes the background of the cell.
        let mut n = [(0u32, 0f32); 33];
        for v in &c {
            let b = &mut n[(v / 8.0) as usize];
            *b = (b.0 + 1, b.1 + v);
        }
        let common = (0..32).max_by_key(|i| n[*i].0 + n[i + 1].0).map_or(0.0, |i| (n[i].1 + n[i + 1].1) / (n[i].0 + n[i + 1].0).max(1) as f32);
        c.iter_mut().for_each(|v| *v = (*v - common).abs());
        let core = c.iter().enumerate().filter(|(i, _)| (3..W - 3).contains(&(i % W))).map(|x| *x.1).fold(0.0, f32::max);
        (core > self.faint).then(|| {
            normalize(&mut c);
            c
        })
    }
}

/// The area of `size` samples from the position `at`, with `step` pixels per sample.
fn resample(src: &[f32], (iw, ih): (usize, usize), at: (f32, f32), step: f32, (w, h): (usize, usize)) -> Vec<f32> {
    let n = step.ceil().max(1.0) as usize;
    // Each axis is scaled on its own.
    let axis = |i: usize, from: f32, len: usize| -> Vec<(usize, f32)> {
        let mut v = vec![];
        for k in 0..n {
            let p = from + (i as f32 + (k as f32 + 0.5) / n as f32) * step - 0.5;
            let (a, t) = (p.floor(), p - p.floor());
            for (q, t) in [(a, 1.0 - t), (a + 1.0, t)] {
                if q >= 0.0 && (q as usize) < len && t > 0.0 {
                    v.push((q as usize, t / n as f32));
                }
            }
        }
        v
    };
    let ax: Vec<_> = (0..w).map(|i| axis(i, at.0, iw)).collect();
    let ay: Vec<_> = (0..h).map(|j| axis(j, at.1, ih)).collect();
    let used = |y: usize| ay.iter().any(|a| a.iter().any(|q| q.0 == y));
    let (first, last) = ((0..ih).find(|y| used(*y)).unwrap_or(0), (0..ih).rev().find(|y| used(*y)).map_or(0, |y| y + 1));
    let mut mid = vec![0f32; w * ih];
    for y in first..last {
        for (i, a) in ax.iter().enumerate() {
            mid[y * w + i] = a.iter().map(|(q, t)| src[y * iw + q] * t).sum();
        }
    }
    let mut v = vec![0f32; w * h];
    for (row, a) in v.chunks_exact_mut(w).zip(&ay) {
        for (q, t) in a {
            row.iter_mut().zip(&mid[q * w..(q + 1) * w]).for_each(|(o, s)| *o += s * t);
        }
    }
    v
}

fn normalize(c: &mut Cell) {
    let mean = c.iter().sum::<f32>() / N as f32;
    c.iter_mut().for_each(|v| *v -= mean);
    let len = c.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    c.iter_mut().for_each(|v| *v /= len);
}

fn dot(a: &Cell, b: &Cell) -> f32 {
    let mut s = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            s[i] += x[i] * y[i];
        }
    }
    s.iter().sum()
}

/// A row of characters: the column, the character and how well it agrees.
struct Row {
    base: i32,
    cells: Vec<(i32, char, f32)>,
    /// The characters come from the engine.
    guess: bool,
}

impl Row {
    /// Reads the cells in `own`, and more cells at both ends up to a gap. `cols` is the
    /// area of the block, `slack` is the uncertainty of the baseline.
    fn read(g: &Grid, base: i32, own: (i32, i32), cols: (i32, i32), sets: &Sets, slack: i32) -> Row {
        let at = |c: i32, dx: i32, base: i32| g.cell(c * W as i32 + sets.fit.dx + dx, base - BASE);
        let few = (own.0..=own.1).filter(|c| at(*c, 0, base).is_some()).take(14).collect::<Vec<_>>();
        let score = |b: i32| few.iter().filter_map(|c| at(*c, 0, b)).map(|c| sets.main.plain.best(&c).1).sum::<f32>();
        let base = (base - slack..=base + slack).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap_or(base);
        let filled = |c: i32| at(c, 0, base).is_some();
        let (mut a, mut b) = (own.0.min(cols.0), own.1.max(cols.1));
        while a > 0 && (1..=2).any(|i| filled(a - i)) {
            a -= 1;
        }
        while b < (g.w / W) as i32 && (1..=2).any(|i| filled(b + i)) {
            b += 1;
        }
        let mut cells = vec![];
        let mut c = a;
        while c <= b {
            if !filled(c) {
                c += 1;
                continue;
            }
            let start = c;
            while c <= b && filled(c) {
                c += 1;
            }
            // Line numbers can have a different position than the code.
            let word = |dx: i32| (start..c).filter_map(|c| at(c, dx, base).map(|s| (c, sets.read(&s, |x, y| at(c, dx + x, base + y))))).collect::<Vec<_>>();
            let mean = |v: &Vec<(i32, (char, f32))>| v.iter().map(|x| x.1 .1).sum::<f32>() / v.len().max(1) as f32;
            let mut best = [0, -1, 1].map(word).into_iter().max_by(|a, b| mean(a).total_cmp(&mean(b))).unwrap();
            if mean(&best) < 0.85 {
                for dx in (-(W as i32) / 2..=W as i32 / 2).filter(|d| d.abs() > 1) {
                    let v = word(dx);
                    if mean(&v) > mean(&best) + 0.03 {
                        best = v;
                    }
                }
            }
            cells.extend(best.into_iter().map(|(c, (ch, s))| (c, ch, s)));
        }
        Row { base, cells, guess: false }
    }

    fn good(&self) -> bool {
        let n = self.cells.len() as f32;
        let sure = self.cells.iter().filter(|c| c.2 > SURE).count() as f32;
        n > 0.0 && sure / n >= 0.85 && self.cells.iter().map(|c| c.2).sum::<f32>() / n > 0.8
    }
}

/// The size and the position of a font in the grid.
#[derive(Clone, Copy, Debug)]
struct Fit {
    size: f32,
    blur: f32,
    dx: i32,
    dy: i32,
    score: f32,
}

impl Fit {
    fn find(g: &Grid, font: &Font, test: &[(i32, i32)]) -> Fit {
        let score = |f: Fit, set: &Set| {
            let v: Vec<f32> = test.iter().filter_map(|t| g.cell(t.0 + f.dx, t.1 + f.dy)).map(|c| set.best(&c).1).collect();
            Fit { score: v.iter().sum::<f32>() / test.len() as f32, ..f }
        };
        let better = |a: Fit, b: Fit| if b.score > a.score { b } else { a };
        let mut best = Fit { size: 1.0, blur: 1.4, dx: 0, dy: 0, score: 0.0 };
        let mut set = font.plain.set(&best, g.pitch);
        for dy in [-2, 0, 2] {
            for dx in [-2, 0, 2] {
                best = better(best, score(Fit { dx, dy, ..best }, &set));
            }
        }
        for step in [0.04, 0.02, 0.01] {
            let from = best.size;
            let sizes = [from - step * 2.0, from - step, from + step, from + step * 2.0].map(|size| (size, best.blur));
            let blurs = [best.blur - step * 10.0, best.blur + step * 10.0].map(|blur| (from, blur));
            for (size, blur) in sizes.into_iter().chain(blurs) {
                let try_it = Fit { size, blur, ..best };
                let s = font.plain.set(&try_it, g.pitch);
                let b = better(best, score(try_it, &s));
                if b.score > best.score {
                    (best, set) = (b, s);
                }
            }
            for (x, y) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                best = better(best, score(Fit { dx: best.dx + x, dy: best.dy + y, ..best }, &set));
            }
        }
        best
    }
}

impl Fit {
    /// Usually a character has exactly the width of the grid. A size near to it can be an
    /// error of the measurement. The characters in their real size give the decision.
    fn settle(self, g: &Grid, font: &Font, test: &[(i32, i32)]) -> Result<Fit> {
        if self.size == 1.0 || (self.size - 1.0).abs() > 0.055 {
            return Ok(self);
        }
        let look = Look { font, texts: ascii(), weight: 400, italic: false, margin: 0.0 };
        let best = |f: Fit| {
            let sets = [real_size(&look, &f, g.pitch, 0.0)?, real_size(&look, &f, g.pitch, 0.5)?];
            let score = |dx: i32, dy: i32| {
                let cells = test.iter().filter_map(|t| g.cell(t.0 + f.dx + dx, t.1 + f.dy + dy));
                cells.map(|c| sets.iter().map(|s| s.best(&c).1).fold(0.0, f32::max)).sum::<f32>()
            };
            let all = (0..9).map(|i| (i % 3 - 1, i / 3 - 1)).map(|(x, y)| (score(x, y), Fit { dx: f.dx + x, dy: f.dy + y, ..f }));
            Ok::<_, windows::core::Error>(all.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap())
        };
        let (own, full) = (best(self)?, best(Fit { size: 1.0, ..self })?);
        Ok(if full.0 >= own.0 { full.1 } else { own.1 })
    }
}

/// The characters of a font as samples.
struct Set {
    v: Vec<(char, Cell)>,
}

impl Set {
    fn best(&self, c: &Cell) -> (char, f32) {
        self.v.iter().map(|(ch, t)| (*ch, dot(c, t))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((' ', 0.0))
    }
}

/// Characters in one style. `real` has the same characters, drawn in the size of the
/// picture at two positions in a pixel. There the font hints change the form.
struct Style {
    plain: Set,
    real: [Set; 2],
}

/// The normal characters, and more characters and styles for cells that do not agree.
struct Sets<'a> {
    main: Style,
    more: Vec<(Look<'a>, OnceCell<Option<Style>>)>,
    fit: Fit,
    pitch: f32,
}

struct Look<'a> {
    font: &'a Font,
    texts: Vec<String>,
    weight: i32,
    italic: bool,
    /// How much better than a normal character it must be.
    margin: f32,
}

impl Look<'_> {
    fn draw(&self, fit: &Fit, pitch: f32) -> Result<Style> {
        let real = |phase| real_size(self, fit, pitch, phase);
        let plain = Drawing::new(&self.font.name, self.font.ratio, &self.texts, self.weight, self.italic)?.set(fit, pitch);
        Ok(Style { plain, real: [real(0.0)?, real(0.5)?] })
    }
}

impl<'a> Sets<'a> {
    fn new(font: &'a Font, same: &[&'a Font], fit: Fit, pitch: f32) -> Result<Sets<'a>> {
        let ascii = ascii();
        let other = "äöüÄÖÜßéèêëáàâåãæçñíìîïóòôõøœúùûýÿÉÈÊÁÀÂÅÃÆÇÑÍÎÓÔÕØÚÛ€£¥§°²³µ±×÷·•…–—“”„‘’«»¿¡←→↑↓✓✗│─┌┐└┘├┤┬┴┼╭╮╰╯●○■□▶";
        // Some code fonts join these signs.
        let joined = "-> => <- <= >= == != === !== :: ::: && || // /// :// /* */ /** ... .. ++ +++ -- --- := ::= </ /> </> |> <| |] [| ** *** ## ### #### #[ #{ #( #! #_ <!-- --> \
                      ->> <<- =>> <=> <-> ~> ~~ ~~> <~ =~ !~ ~= ^= |= ||= += -= *= /= %= &= ;; ;;; ?? ?. ?: !! <> << >> <<< >>> <<= >>= <$> <*> <+> ||| &&& {- -} {| |} [] {} () www 0x";
        let look = |font, texts, weight, italic, margin| (Look { font, texts, weight, italic, margin }, OnceCell::new());
        let mut more: Vec<_> = same.iter().map(|f| look(*f, joined.split_whitespace().map(String::from).collect(), 400, false, 0.015)).collect();
        more.extend([(700, false), (400, true), (700, true)].map(|(w, i)| look(font, ascii.clone(), w, i, 0.015)));
        more.push(look(font, other.chars().map(String::from).collect(), 400, false, 0.04));
        let main = look(font, ascii, 400, false, 0.0).0.draw(&fit, pitch)?;
        Ok(Sets { main, more, fit, pitch })
    }
    /// The character of a cell. `near` gives the same cell with a small displacement.
    fn read(&self, c: &Cell, near: impl Fn(i32, i32) -> Option<Cell>) -> (char, f32) {
        let around: Vec<Cell> = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)].iter().filter_map(|d| near(d.0, d.1)).collect();
        // Similar characters such as l, I and 1 are different only in an exact position.
        let exact = |style: &Style| {
            let mut v: Vec<(usize, f32)> = style.plain.v.iter().enumerate().map(|(i, t)| (i, dot(c, &t.1))).collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            let full = |i: usize, s: f32| {
                let forms = [&style.plain, &style.real[0], &style.real[1]];
                forms.iter().flat_map(|f| around.iter().chain([c]).map(|a| dot(a, &f.v[i].1))).fold(s, f32::max)
            };
            v.iter().take(6).map(|(i, s)| (style.plain.v[*i].0, full(*i, *s))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((' ', 0.0))
        };
        let mut b = exact(&self.main);
        for (look, style) in &self.more {
            if b.1 > 0.93 {
                break;
            }
            let Some(style) = style.get_or_init(|| look.draw(&self.fit, self.pitch).ok()) else { continue };
            let o = exact(style);
            if o.1 > b.1 + look.margin {
                b = o;
            }
        }
        b
    }
}

/// Draws the characters in the size of the picture.
fn real_size(look: &Look, fit: &Fit, pitch: f32, phase: f32) -> Result<Set> {
    let size = pitch / look.font.ratio * fit.size;
    let step = pitch / W as f32;
    let edge = (pitch * 0.6).ceil();
    let row = (H as f32 * step + 2.0 * edge).ceil();
    let width = 2048.0;
    let (mut x, mut y) = (edge, 0.0);
    let mut put = vec![];
    for t in &look.texts {
        let w = (t.chars().count() as f32 * pitch).ceil() + 2.0 * edge;
        if x + w > width {
            (x, y) = (edge, y + row);
        }
        put.push((layout(&look.font.name, t, size, look.weight, look.italic)?, t, x + phase, y + edge + (BASE as f32 * step).round()));
        x += w;
    }
    let (w, h) = (width as usize, (y + row) as usize);
    let img = gfx::render_image(w as u32, h as u32, |c| {
        for (l, _, x, base) in &put {
            let mut m = [DWRITE_LINE_METRICS::default()];
            let _ = unsafe { l.GetLineMetrics(Some(&mut m), &mut 0) };
            c.draw_layout(l, Pt { x: *x, y: *base - m[0].baseline }, Color::WHITE);
        }
    })?;
    let mut v = vec![];
    for (_, t, x, base) in &put {
        for (i, ch) in t.chars().enumerate() {
            // Only the pixels near the character are necessary.
            let (l, t) = (x + i as f32 * pitch * fit.size, base - BASE as f32 * step);
            let (x0, y0) = ((l - 2.0).max(0.0) as usize, (t - 2.0).max(0.0) as usize);
            let (pw, ph) = ((pitch as usize + 6).min(w - x0), (row as usize).min(h - y0));
            let part: Vec<f32> = (0..pw * ph).map(|k| img.px[((y0 + k / pw) * w + x0 + k % pw) * 4 + 3] as f32).collect();
            let mut c: Cell = resample(&part, (pw, ph), (l - x0 as f32, t - y0 as f32), step, (W, H)).try_into().unwrap();
            normalize(&mut c);
            v.push((ch, c));
        }
    }
    Ok(Set { v })
}

/// An installed monospaced font.
struct Font {
    name: String,
    /// The width of a character for the font size 1.
    ratio: f32,
    plain: Drawing,
}

fn ascii() -> Vec<String> {
    (33..127u8).map(|c| (c as char).to_string()).collect()
}

fn installed() -> Result<Vec<Font>> {
    let mut names = vec![];
    unsafe {
        let mut all = None;
        gfx::gfx().dwrite.cast::<IDWriteFactory>()?.GetSystemFontCollection(&mut all, false)?;
        let all = all.ok_or_else(windows::core::Error::empty)?;
        for i in 0..all.GetFontFamilyCount() {
            let family = all.GetFontFamily(i)?;
            let font = family.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?;
            let latin = font.HasCharacter('a' as u32).is_ok_and(|b| b.as_bool());
            if !latin || font.IsSymbolFont().as_bool() || !font.cast::<IDWriteFont1>().is_ok_and(|f| f.IsMonospacedFont().as_bool()) {
                continue;
            }
            let n = family.GetFamilyNames()?;
            let mut s = vec![0u16; n.GetStringLength(0)? as usize + 1];
            n.GetString(0, &mut s)?;
            names.push(String::from_utf16_lossy(&s[..s.len() - 1]));
        }
    }
    let ascii = ascii();
    let make = |name: String| {
        let l = layout(&name, "0000000000", 100.0, 400, false)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { l.GetMetrics(&mut m)? };
        let ratio = m.width / 1000.0;
        Ok::<_, windows::core::Error>(Font { plain: Drawing::new(&name, ratio, &ascii, 400, false)?, name, ratio })
    };
    Ok(names.into_iter().take(40).filter_map(|n| make(n).ok()).collect())
}

fn layout(font: &str, s: &str, size: f32, weight: i32, italic: bool) -> Result<IDWriteTextLayout> {
    let style = if italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
    let g = gfx::gfx();
    unsafe {
        let f = g.dwrite.CreateTextFormat(&HSTRING::from(font), None, DWRITE_FONT_WEIGHT(weight), style, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from("en-us"))?;
        let l = g.dwrite.CreateTextLayout(&s.encode_utf16().collect::<Vec<_>>(), &f, 1e5, 1e4)?;
        l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(l)
    }
}

/// Characters of a font in a fine resolution, as a table of sums. Thus the mean of any
/// area is quick to get.
struct Drawing {
    /// Each character with the position of its cell.
    at: Vec<(char, usize, usize)>,
    sums: Vec<u32>,
    w: usize,
    h: usize,
}

impl Drawing {
    const PITCH: usize = W * FINE;
    /// Each cell has an empty border.
    const EDGE: usize = 24;
    const ROW: usize = H * FINE + 2 * Self::EDGE;

    fn new(font: &str, ratio: f32, texts: &[String], weight: i32, italic: bool) -> Result<Drawing> {
        let (mut at, mut put) = (vec![], vec![]);
        let (mut x, mut y, w) = (Self::EDGE, Self::EDGE, 3072);
        for t in texts {
            let n = t.chars().count();
            if x + n * Self::PITCH + Self::EDGE > w {
                (x, y) = (Self::EDGE, y + Self::ROW);
            }
            put.push((t, x, y));
            at.extend(t.chars().enumerate().map(|(i, c)| (c, x + i * Self::PITCH, y)));
            x += n * Self::PITCH + 2 * Self::EDGE;
        }
        let h = y + Self::ROW;
        let size = Self::PITCH as f32 / ratio;
        let layouts = put.iter().map(|(t, ..)| layout(font, t, size, weight, italic)).collect::<Result<Vec<_>>>()?;
        let img = gfx::render_image(w as u32, h as u32, |c| {
            for (l, (_, x, y)) in layouts.iter().zip(&put) {
                let mut m = [DWRITE_LINE_METRICS::default()];
                let _ = unsafe { l.GetLineMetrics(Some(&mut m), &mut 0) };
                c.draw_layout(l, Pt { x: *x as f32, y: *y as f32 + BASE as f32 * FINE as f32 - m[0].baseline }, Color::WHITE);
            }
        })?;
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut line = 0;
            for x in 0..w {
                line += img.px[(y * w + x) * 4 + 3] as u32;
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1].wrapping_add(line);
            }
        }
        Ok(Drawing { at, sums, w, h })
    }

    /// The characters with a size factor, as unsharp as a picture with this pitch.
    fn set(&self, fit: &Fit, pitch: f32) -> Set {
        let (fine, size) = (FINE as f32, fit.size);
        let blur = (W as f32 / pitch * fit.blur).max(1.0) * fine / size;
        let sum = |x: usize, y: usize| self.sums[y * (self.w + 1) + x];
        let v = self.at.iter().map(|&(ch, x, y)| {
            let mut c = [0f32; N];
            for (i, v) in c.iter_mut().enumerate() {
                let cx = x as f32 + ((i % W) as f32 + 0.5) * fine / size;
                let cy = y as f32 + BASE as f32 * fine + ((i / W) as f32 + 0.5 - BASE as f32) * fine / size;
                let edge = |v: f32, max: usize| v.round().clamp(0.0, max as f32) as usize;
                let (l, r) = (edge(cx - blur / 2.0, self.w), edge(cx + blur / 2.0, self.w));
                let (t, b) = (edge(cy - blur / 2.0, self.h), edge(cy + blur / 2.0, self.h));
                *v = sum(r, b).wrapping_sub(sum(l, b)).wrapping_sub(sum(r, t)).wrapping_add(sum(l, t)) as f32;
            }
            normalize(&mut c);
            (ch, c)
        });
        Set { v: v.collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::ts;

    /// Draws the text and gives lines that have the usual errors of the engine.
    fn picture(font: &'static str, size: f32, step: f32, text: &str) -> (Image, Vec<Line>) {
        let mut lines = vec![];
        let img = gfx::render_image(640, 200, |c| {
            lines.clear();
            c.fill(crate::gfx::rect(0.0, 0.0, 640.0, 200.0), Color::parse_hex("1e1e1e").unwrap());
            for (i, t) in text.lines().enumerate() {
                let st = crate::gfx::TextStyle { family: font, top: true, ..ts(size, Color::parse_hex("d4d4d4").unwrap()) };
                let y = 10.0 + i as f32 * step;
                c.text(t, crate::gfx::rect(20.0, y, 620.0, step), &st);
                let word = t.trim_start();
                let skip = c.measure(&t[..t.len() - word.len()], &st, 0.0).0;
                if word.len() > 3 {
                    let rect = crate::gfx::rect(20.0 + skip, y + 2.0, c.measure(word, &st, 0.0).0, size);
                    lines.push(Line { text: word.replace(['|', '1', '.', ';'], "l"), rect, code: false });
                }
            }
        });
        (img.unwrap(), lines)
    }

    #[test]
    fn code_is_exact() {
        crate::util::com_thread();
        let text = "fn sum(v: &[Item]) -> f64 {\n    let s = v.iter().map(|i| i.x * 1.0);\n\n    if s > 100.0 { return 0.9; }\n    Il10O(\"~/.a_b\", '#@%');\n}";
        for (font, size, step) in [("Consolas", 14.0, 19.0), ("Consolas", 21.0, 28.0), ("Courier New", 16.0, 20.0)] {
            let (img, lines) = picture(font, size, step, text);
            let read = improve(&img, lines);
            assert_eq!(read.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), [text], "{font} {size}");
            assert!(read[0].code);
        }
    }

    #[test]
    fn prose_does_not_change() {
        crate::util::com_thread();
        let (img, lines) = picture("Segoe UI", 15.0, 24.0, "This is a line of normal text in the interface font.\nIt has a second line with more words\nand a short one");
        let read = improve(&img, lines.clone());
        assert!(read.iter().all(|l| !l.code) && read.len() == lines.len());
    }
}
