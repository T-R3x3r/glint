//! Reads numbers by comparison with the characters of the installed fonts.
//!
//! The engine of Windows needs words. It does not see many digits that are alone, and it
//! confuses signs with digits, for example "90°" with "900". Numbers have few characters,
//! and the usual fonts are installed. Thus each character can be compared with them.

use super::mono::{layout, resample};
use super::refine::Ink;
use crate::gfx::{self, Color, Image, Pt, Rect};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::Result;
use windows::Win32::Graphics::DirectWrite::*;

/// The size of a cell in samples. A digit has the height `HIGH` and starts in the row `TOP`.
const W: usize = 32;
const H: usize = 30;
const N: usize = W * H;
const TOP: usize = 5;
const HIGH: usize = 20;
/// The size of the drawing of a font, in pixels.
const SIZE: f32 = 64.0;

type Cell = [f32; N];

/// The fonts of text and user interfaces with digits of the same height.
const FONTS: [&str; 26] = [
    "Segoe UI", "Segoe UI Variable Text", "Segoe UI Variable Display", "Calibri", "Aptos", "Aptos Narrow", "Arial", "Helvetica Neue", "Verdana", "Tahoma", "Trebuchet MS", "Times New Roman", "Cambria",
    "Roboto", "Inter", "Open Sans", "Noto Sans", "Lato", "Source Sans Pro", "SF Pro Text", "Consolas", "Cascadia Mono", "Courier New", "Microsoft Sans Serif", "Century Gothic", "Bahnschrift",
];
const DIGITS: &str = "0123456789";
const SIGNS: &str = "$€£%°.,:-−–—+/()#*";
/// The letters are here because a letter must not become a digit.
const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// One character that was read.
#[derive(Clone, Debug)]
pub struct Char {
    pub c: char,
    /// Its left and its right side in the picture.
    pub l: f32,
    pub r: f32,
    /// The empty space that belongs to it on both sides.
    pub sides: (f32, f32),
    pub score: f32,
    /// The next character that is possible, and the difference to it.
    pub other: char,
    pub clear: f32,
}

/// Characters that were read, and the upper and the lower edge of the digits.
#[derive(Clone, Debug)]
pub struct Number {
    pub chars: Vec<Char>,
    pub t: f32,
    pub b: f32,
}

impl Number {
    /// Whether all characters are digits or signs, and there is no doubt.
    pub fn sure(&self) -> bool {
        let known = self.chars.iter().filter(|c| c.c.is_ascii_digit() || "$€£%+-−".contains(c.c)).count();
        // Beside digits, a letter with the same form is not possible.
        let clear = |c: &Char| c.clear > 0.015 || c.other.is_alphabetic() && known > 1;
        !self.chars.is_empty() && self.mean() > 0.88 && self.chars.iter().all(|c| c.score > 0.8 && clear(c) && !c.c.is_alphabetic())
    }

    /// Whether this is one digit that can also be a letter with the same form, for example a
    /// five and an S. The numbers near it decide.
    pub fn is_digit(&self) -> bool {
        matches!(&self.chars[..], [c] if c.c.is_ascii_digit() && c.score > 0.9 && c.other.is_alphabetic())
    }

    /// Whether there is no doubt about the characters. They can also be letters.
    pub fn exact(&self) -> bool {
        !self.chars.is_empty() && self.chars.iter().all(|c| c.score > 0.86 && c.clear > 0.025)
    }

    pub fn mean(&self) -> f32 {
        self.chars.iter().map(|c| c.score).sum::<f32>() / self.chars.len().max(1) as f32
    }

    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.c).collect()
    }
}

pub struct Reader {
    faces: Vec<Sets>,
}

/// A font as samples, for each height of a digit in half pixels.
struct Sets {
    face: &'static Face,
    v: Mutex<HashMap<u32, Arc<Vec<Form>>>>,
}

/// The characters of an installed font in one weight.
struct Face {
    glyphs: Vec<Glyph>,
    /// The first and the last row of a digit.
    t: f32,
    b: f32,
}

/// The ink of a character in a high resolution.
struct Glyph {
    c: char,
    px: Vec<u8>,
    w: usize,
    h: usize,
    /// The first row with ink.
    y: usize,
    /// The empty space on its left and its right side.
    sides: (f32, f32),
}

/// A character as samples, and the width of its ink.
struct Form {
    c: char,
    v: Cell,
    w: f32,
    /// The empty space on both sides, in samples.
    sides: (f32, f32),
}

impl Reader {
    /// Finds the fonts of the numbers at the positions `samples`.
    pub fn new(img: &Image, samples: &[Rect]) -> Option<Reader> {
        let step = samples.len().div_ceil(48).max(1);
        let marks: Vec<Marks> = samples.iter().step_by(step).filter_map(|r| Marks::new(img, *r)).collect();
        if marks.is_empty() {
            return None;
        }
        let faces: Vec<Sets> = faces().iter().map(|face| Sets { face, v: Mutex::default() }).collect();
        let score = |f: &Sets| marks.iter().map(|m| m.read(f, true).map_or(0.0, |n| n.mean())).collect::<Vec<f32>>();
        let size = faces.len().div_ceil(6).max(1);
        let scores: Vec<Vec<f32>> = std::thread::scope(|s| {
            let all: Vec<_> = faces.chunks(size).map(|p| s.spawn(move || p.iter().map(score).collect::<Vec<_>>())).collect();
            all.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
        });
        // Each font must read some numbers better than the fonts before it.
        let mut best = vec![0.0f32; marks.len()];
        let mut own: Vec<usize> = vec![];
        for _ in 0..5 {
            let gain = |i: usize| scores[i].iter().zip(&best).map(|(a, b)| (a - b).max(0.0)).sum::<f32>();
            let (i, more) = (0..scores.len()).map(|i| (i, gain(i))).max_by(|a, b| a.1.total_cmp(&b.1))?;
            if more < 0.02 * marks.len().min(4) as f32 {
                break;
            }
            best.iter_mut().zip(&scores[i]).for_each(|(b, s)| *b = b.max(*s));
            own.push(i);
        }
        let faces: Vec<Sets> = faces.into_iter().enumerate().filter(|f| own.contains(&f.0)).map(|f| f.1).collect();
        (!faces.is_empty()).then_some(Reader { faces })
    }

    /// Reads the characters in a part of the picture.
    pub fn read(&self, img: &Image, r: Rect) -> Option<Number> {
        let m = Marks::new(img, r)?;
        self.faces.iter().filter_map(|f| m.read(f, false)).max_by(|a, b| a.mean().total_cmp(&b.mean()))
    }
}

/// Makes the area of a word larger, because the engine can lose the characters at its ends.
/// Only complete characters between `from` and `to` that are near to the word are added. A number
/// that is only partly between them is not added.
pub fn grow(img: &Image, r: Rect, from: f32, to: f32) -> Rect {
    let Some(ink) = Ink::new(img, Rect { l: from, r: to, ..r }) else { return r };
    let filled = |x: i32| x >= 0 && x < ink.w as i32 && ink.column(x as usize, 0, ink.h) > 0.3;
    let x = ink.x as f32;
    let space = (r.h() * 0.7) as i32;
    let side = |start: f32, end: f32, step: i32| {
        let (first, end) = ((start - x) as i32, (end - x) as i32);
        let mut at = first;
        while filled(at) {
            at += step;
        }
        // The next word can have a part of the same character.
        if (end - at) * step < 0 {
            return first;
        }
        let (mut last, mut safe) = (at, at);
        loop {
            let Some(from) = (1..=space).map(|k| last + k * step).find(|x| filled(*x)) else { return last };
            if (from - last) * step > space / 3 {
                safe = last;
            }
            let mut at = from;
            while filled(at) {
                at += step;
            }
            if (end - at) * step < 0 {
                return safe;
            }
            last = at;
        }
    };
    Rect { l: (x + side(r.l, from, -1) as f32 + 1.0).min(r.l), r: (x + side(r.r - 1.0, to, 1) as f32).max(r.r), ..r }
}

/// The ink of a part of the picture, and the positions where characters can start and end.
struct Marks {
    ink: Ink,
    /// The end of a character and the start of the next one.
    cuts: Vec<(usize, usize)>,
    /// All parts between two cuts that can be a character.
    parts: Vec<Part>,
    t: f32,
    b: f32,
}

/// The columns from `a` to `b` between the cuts `from` and `to`.
struct Part {
    from: usize,
    to: usize,
    a: usize,
    b: usize,
    cell: Cell,
    /// The left side of the ink in fractions of a pixel, and the width of the ink in samples.
    l: f32,
    w: f32,
    /// The cells with a small displacement.
    near: OnceLock<[Cell; 4]>,
}

impl Marks {
    fn new(img: &Image, r: Rect) -> Option<Marks> {
        let ink = Ink::new(img, r)?;
        let (from, to) = ((r.l.floor() as usize).saturating_sub(ink.x + 1), ((r.r.ceil() as usize + 1).saturating_sub(ink.x)).min(ink.w));
        let filled = |x: usize| ink.column(x, 0, ink.h) > 0.3;
        let first = (from..to).find(|x| filled(*x))?;
        let last = (from..to).rev().find(|x| filled(*x))? + 1;
        let mut runs: Vec<(usize, usize)> = vec![];
        for x in (first..last).filter(|x| filled(*x)) {
            match runs.last_mut().filter(|r| r.1 == x) {
                Some(r) => r.1 = x + 1,
                None => runs.push((x, x + 1)),
            }
        }
        // Characters can touch each other. There the ink is thin.
        let sum = |x: usize| (0..ink.h).map(|y| ink.v[y * ink.w + x]).sum::<f32>();
        let thin = |r: (usize, usize), high: f32| {
            let wide = (r.1 - r.0) as f32 > high * 0.8;
            (r.0 + 2..r.1.saturating_sub(2)).filter(move |_| wide).filter(move |x| sum(*x) <= sum(x - 1) && sum(*x) < sum(x + 1) && sum(*x) < high * 0.75)
        };
        // Most characters have the height of a digit. A bracket or a dollar sign is higher, and a
        // plus sign is lower.
        let edges = |r: &(usize, usize)| ink.extent(r.0..r.1, 0..ink.h);
        let most = runs.iter().filter_map(edges).map(|e| e.1 - e.0).fold(0.0, f32::max);
        let mut pieces: Vec<(usize, usize)> = vec![];
        for r in &runs {
            let mut from = r.0;
            for x in thin(*r, most).chain([r.1]) {
                if (x - from) as f32 > most * 0.35 || from == r.0 && x == r.1 {
                    pieces.push((from, x));
                    from = x;
                }
            }
        }
        let edges: Vec<(f32, f32)> = pieces.iter().filter_map(edges).collect();
        let mut tall: Vec<(f32, f32)> = edges.into_iter().filter(|e| e.1 - e.0 > most * 0.68).collect();
        tall.sort_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
        let (t, b) = *tall.get(tall.len().checked_sub(1)? / 2)?;
        let high = b - t;
        if high < 5.0 || runs.len() > 80 {
            return None;
        }
        let mut cuts = vec![(first, first)];
        for (i, r) in runs.iter().enumerate() {
            cuts.extend(thin(*r, high).map(|x| (x, x + 1)));
            cuts.push((r.1, runs.get(i + 1).map_or(r.1, |n| n.0)));
        }
        let mut m = Marks { ink, cuts, parts: vec![], t, b };
        for to in 1..m.cuts.len() {
            for from in (to.saturating_sub(5)..to).rev() {
                let (a, b) = (m.cuts[from].1, m.cuts[to].0);
                if b > a && (b - a) as f32 <= high * 1.4 {
                    let (cell, l, w) = m.cell(a, b, (0.0, 0.0));
                    m.parts.push(Part { from, to, a, b, cell, l, w, near: OnceLock::new() });
                }
            }
        }
        Some(m)
    }

    /// The samples of the columns from `a` to `b`, the left side of the ink and its width in
    /// samples. The shift is in samples.
    fn cell(&self, a: usize, b: usize, shift: (f32, f32)) -> (Cell, f32, f32) {
        let part = |x: usize| self.ink.column(x, 0, self.ink.h).min(1.0);
        let (l, r) = if b - a > 2 { (a as f32 + 1.0 - part(a), b as f32 - 1.0 + part(b - 1)) } else { (a as f32, b as f32) };
        let k = HIGH as f32 / (self.b - self.t);
        let (w, h) = (b - a, self.ink.h);
        let src: Vec<f32> = (0..h).flat_map(|y| (a..b).map(move |x| y * self.ink.w + x)).map(|i| self.ink.v[i]).collect();
        let at = ((l + r) / 2.0 - a as f32 - (W as f32 / 2.0 + shift.0) / k, self.t - (TOP as f32 + shift.1) / k);
        let mut c: Cell = resample(&src, (w, h), at, 1.0 / k, (W, H)).try_into().unwrap();
        normalize(&mut c);
        (c, l, (r - l) * k)
    }

    /// The best sequence of characters. With `fast`, only digits and signs are possible.
    fn read(&self, face: &Sets, fast: bool) -> Option<Number> {
        let high = self.b - self.t;
        let set = face.get(high);
        let k = HIGH as f32 / high;
        let one = |p: &Part| -> Option<Char> {
            let fits = |f: &&Form| (f.w - p.w).abs() < k * 1.1 + 1.0 && !(fast && f.c.is_alphabetic());
            // The width of the ink is exact to a part of a pixel.
            let wrong = |f: &Form| ((f.w - p.w).abs() / k - 0.35).max(0.0) * 0.06;
            let mut v: Vec<(&Form, f32)> = set.iter().filter(fits).map(|f| (f, dot(&f.v, &p.cell) - wrong(f))).collect();
            // A number has more digits than letters.
            let order = |a: &(&Form, f32), b: &(&Form, f32)| {
                let value = |x: &(&Form, f32)| x.1 - if x.0.c.is_alphabetic() { 0.015 } else { 0.0 };
                value(b).total_cmp(&value(a))
            };
            v.sort_by(order);
            v.truncate(6);
            // The edges of the ink are not exact.
            if !fast && v.first().is_some_and(|b| b.1 > 0.5) {
                let near = p.near.get_or_init(|| [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)].map(|d| self.cell(p.a, p.b, d).0));
                v.iter_mut().for_each(|(f, s)| *s = near.iter().map(|c| dot(&f.v, c) - wrong(f)).fold(*s, f32::max));
                v.sort_by(order);
            }
            let (f, score) = *v.first()?;
            let (other, clear) = v.iter().find(|o| !same(o.0.c, f.c)).map_or((' ', 1.0), |o| (o.0.c, score - o.1));
            let l = self.ink.x as f32 + p.l;
            Some(Char { c: f.c, l, r: l + p.w / k, sides: (f.sides.0 / k, f.sides.1 / k), score, other, clear })
        };
        let n = self.cuts.len();
        // The best result up to each position: its value and its last character.
        let mut best: Vec<Option<(f32, usize, Option<Char>)>> = vec![None; n];
        best[0] = Some((0.0, 0, None));
        for p in &self.parts {
            let Some(value) = best[p.from].as_ref().map(|x| x.0) else { continue };
            let Some(c) = one(p) else { continue };
            let value = value + (c.score - 0.6) * (p.b - p.a) as f32;
            if best[p.to].as_ref().is_none_or(|x| value > x.0) {
                best[p.to] = Some((value, p.from, Some(c)));
            }
        }
        let mut chars = vec![];
        let mut i = n - 1;
        while i > 0 {
            let (_, j, c) = best[i].take()?;
            chars.push(c?);
            i = j;
        }
        chars.reverse();
        // A zero is a narrow O. In a number after a digit or after some signs, there is no O.
        if chars.iter().all(|c: &Char| !c.c.is_alphabetic() || c.c == 'O') {
            for i in 1..chars.len() {
                if chars[i].c == 'O' && (chars[i - 1].c.is_ascii_digit() || "+$€£.,".contains(chars[i - 1].c)) {
                    chars[i].c = '0';
                }
            }
        }
        let y = self.ink.y as f32;
        Some(Number { chars, t: y + self.t, b: y + self.b })
    }
}

/// Characters that have the same form.
fn same(a: char, b: char) -> bool {
    let group = |c: char| match c {
        'I' | 'l' | '|' => 'l',
        '-' | '−' | '–' | '—' => '-',
        c if super::refine::SAME.contains(c.to_ascii_lowercase()) => c.to_ascii_lowercase(),
        c => c,
    };
    group(a) == group(b)
}

/// The fonts of the list that are installed. The drawing takes some time.
fn faces() -> &'static [Face] {
    static FACES: OnceLock<Vec<Face>> = OnceLock::new();
    FACES.get_or_init(|| {
        let known = FONTS.iter().filter(|f| super::mono::is_installed(f));
        known.flat_map(|f| [400, 600, 700].map(|w| Face::new(f, w))).filter_map(|f| f.ok()?).collect()
    })
}

impl Sets {
    /// The characters as unsharp as in a picture where a digit has this height.
    fn get(&self, high: f32) -> Arc<Vec<Form>> {
        let class = (high * 2.0).round().min(80.0) as u32;
        let make = || self.face.glyphs.iter().map(|g| g.form(self.face, class as f32 / 2.0)).collect();
        self.v.lock().unwrap().entry(class).or_insert_with(|| Arc::new(make())).clone()
    }
}

impl Face {
    fn new(font: &str, weight: i32) -> Result<Option<Face>> {
        let (cw, ch) = ((SIZE * 1.5) as usize, (SIZE * 1.6) as usize);
        let chars: Vec<char> = DIGITS.chars().chain(SIGNS.chars()).chain(LETTERS.chars()).collect();
        let cols = 16;
        let layouts = chars.iter().map(|c| layout(font, &c.to_string(), SIZE, weight, false)).collect::<Result<Vec<_>>>()?;
        let mut wide = vec![0.0; chars.len()];
        for (w, l) in wide.iter_mut().zip(&layouts) {
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { l.GetMetrics(&mut m)? };
            *w = m.widthIncludingTrailingWhitespace;
        }
        let img = gfx::render_image((cw * cols) as u32, (ch * chars.len().div_ceil(cols)) as u32, |c| {
            for (i, l) in layouts.iter().enumerate() {
                let mut m = [DWRITE_LINE_METRICS::default()];
                let _ = unsafe { l.GetLineMetrics(Some(&mut m), &mut 0) };
                c.draw_layout(l, Pt { x: (i % cols * cw) as f32 + SIZE * 0.2, y: (i / cols * ch) as f32 + SIZE * 1.15 - m[0].baseline }, Color::WHITE);
            }
        })?;
        let glyph = |(i, c): (usize, &char)| {
            let px = |x: usize, y: usize| img.px[((i / cols * ch + y) * cw * cols + i % cols * cw + x) * 4 + 3];
            let row = |y: &usize| (0..cw).any(|x| px(x, *y) > 127);
            let col = |x: &usize| (0..ch).any(|y| px(*x, y) > 127);
            let (t, b, l, r) = ((0..ch).find(row)?, (0..ch).rev().find(row)? + 1, (0..cw).find(col)?, (0..cw).rev().find(col)? + 1);
            let start = SIZE * 0.2;
            let sides = (l as f32 - start, start + wide[i] - r as f32);
            Some(Glyph { c: *c, sides, px: (t..b).flat_map(|y| (l..r).map(move |x| (x, y))).map(|(x, y)| px(x, y)).collect(), w: r - l, h: b - t, y: t })
        };
        let glyphs: Vec<Glyph> = chars.iter().enumerate().filter_map(glyph).collect();
        // The one has no round parts. Thus its edges are the lines of the text.
        let Some(one) = glyphs.iter().find(|g| g.c == '1') else { return Ok(None) };
        let (t, b) = (one.y as f32, (one.y + one.h) as f32);
        Ok(Some(Face { glyphs, t, b }))
    }
}

impl Glyph {
    fn form(&self, face: &Face, high: f32) -> Form {
        // One sample, and one pixel of the picture, in pixels of the drawing.
        let k = (face.b - face.t) / HIGH as f32;
        let wide = ((face.b - face.t) / high * 1.25).max(k);
        let mut sums = vec![0u32; (self.w + 1) * (self.h + 1)];
        for y in 0..self.h {
            let mut line = 0u32;
            for x in 0..self.w {
                line += self.px[y * self.w + x] as u32;
                sums[(y + 1) * (self.w + 1) + x + 1] = sums[y * (self.w + 1) + x + 1] + line;
            }
        }
        let axis = |n: usize, from: f32, max: usize| -> Vec<(usize, usize)> {
            let edge = |v: f32| v.round().clamp(0.0, max as f32) as usize;
            (0..n).map(|i| from + (i as f32 + 0.5) * k).map(|v| (edge(v - wide / 2.0), edge(v + wide / 2.0))).collect()
        };
        let cols = axis(W, self.w as f32 / 2.0 - W as f32 / 2.0 * k, self.w);
        let rows = axis(H, face.t - self.y as f32 - TOP as f32 * k, self.h);
        let sum = |x: usize, y: usize| sums[y * (self.w + 1) + x];
        let mut v = [0f32; N];
        for (i, v) in v.iter_mut().enumerate() {
            let ((l, r), (t, b)) = (cols[i % W], rows[i / W]);
            *v = (sum(r, b) + sum(l, t) - sum(l, b) - sum(r, t)) as f32;
        }
        normalize(&mut v);
        Form { c: self.c, v, w: self.w as f32 / k, sides: (self.sides.0 / k, self.sides.1 / k) }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{rect, ts};

    #[test]
    fn numbers_and_their_signs() {
        let rows = ["$1,249.50", "19%", "90°", "+0", "-35", "£15", "7", "€4,80"];
        let at = |i: usize| rect(20.0, 10.0 + i as f32 * 30.0, 100.0, 20.0);
        for size in [13.0, 16.0, 21.0] {
            let img = gfx::render_image(160, 260, |c| {
                c.clear(Color::WHITE);
                rows.iter().enumerate().for_each(|(i, t)| c.text(t, at(i), &ts(size, Color { a: 1.0, ..Default::default() })));
            });
            let img = img.unwrap();
            let places: Vec<Rect> = (0..rows.len()).map(at).collect();
            let reader = Reader::new(&img, &places).unwrap();
            for (r, t) in places.iter().zip(rows) {
                let n = reader.read(&img, *r).unwrap();
                assert_eq!((n.text().replace('−', "-"), n.sure()), (t.to_string(), true), "{size}");
            }
        }
    }

    #[test]
    fn a_word_gets_only_complete_numbers() {
        let img = gfx::render_image(200, 40, |c| {
            c.clear(Color::WHITE);
            // Two numbers with a gap, as black blocks.
            [20.0, 30.0, 60.0, 70.0].iter().for_each(|x| c.fill(rect(*x, 10.0, 6.0, 14.0), Color { a: 1.0, ..Default::default() }));
        });
        let img = img.unwrap();
        let word = rect(20.0, 8.0, 6.0, 18.0);
        assert_eq!(grow(&img, word, 0.0, 44.0).r.round(), 36.0);
        assert_eq!(grow(&img, word, 0.0, 33.0).r.round(), 26.0);
    }
}
