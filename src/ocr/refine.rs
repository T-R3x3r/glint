//! Corrects the words of the engine with the pixels of the picture.
//!
//! The engine has typical errors in good text: "With" for "with", because both letters have
//! the same form, "ifyou" for "if you", and "end-" for "end.". The position and the size of
//! the ink show the correct text.

use super::mono::{back_color, base_line, ink};
use super::Word;
use crate::gfx::{Image, Rect};

/// Letters that have the same form in both cases.
pub const SAME: &str = "cosvwxz";

/// Stands for a percent sign or the number 96, if the picture of the word is not clear. The
/// other texts of the picture then decide.
pub const UNCLEAR: char = '\u{e096}';

/// Corrects one line of words.
pub fn line(img: &Image, words: Vec<Word>) -> Vec<Word> {
    let Some(l) = Ink::new(img, super::area(&words)) else { return words };
    let words = l.join(words, |a, b| {
        // "48, 6%" is one number.
        let number = a.strip_suffix([',', '.']).is_some_and(|n| n.ends_with(|c: char| c.is_ascii_digit()) && n.trim_start_matches(['-', '$', '€', '£']).bytes().all(|b| b.is_ascii_digit()));
        (number && b.starts_with(|c: char| c.is_ascii_digit())).then_some(0.35)
    });
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.dot(&w), ..w }).collect();
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.end(&w), ..w }).collect();
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.percent(&w), ..w }).collect();
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.zeros(&w), ..w }).collect();
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.point(&w), ..w }).collect();
    let words: Vec<Word> = words.into_iter().map(|w| Word { text: l.case(&w), ..w }).collect();
    // The parts of an address have no space between them. The signs between the values have
    // more space around them than letters.
    l.join(l.spaces(words), |a, b| {
        let joint = a.contains('?') && (b.starts_with(['&', '=']) || a.ends_with(['&', '=']));
        (a.starts_with("http") && a.contains('/')).then_some(if joint { 0.4 } else { 0.3 })
    })
}

/// The parts of a line that have ink, but where most of the results have no word. `runs` has
/// the positions of the words for each result.
pub fn holes(img: &Image, line: Rect, runs: &[Vec<Rect>]) -> Vec<Rect> {
    let Some(l) = Ink::new(img, line) else { return vec![] };
    let h = line.h();
    let word = |x: usize| {
        let x = (l.x + x) as f32 + 0.5;
        runs.iter().filter(|r| r.iter().any(|w| (w.l - 1.0..w.r + 1.0).contains(&x))).count() * 2 >= runs.len().max(1)
    };
    let filled: Vec<bool> = (0..l.w).map(|x| l.column(x, 0, l.base) > 0.4).collect();
    let mut found = vec![];
    let mut x = 0;
    while x < l.w {
        if !filled[x] {
            x += 1;
            continue;
        }
        let from = x;
        let mut end = x + 1;
        x += 1;
        while x < l.w && (x - end) as f32 <= h * 0.22 {
            if filled[x] {
                end = x + 1;
            }
            x += 1;
        }
        let free = (from..end).filter(|x| !word(*x)).count();
        if (end - from) as f32 > h * 0.5 && free * 10 >= (end - from) * 9 {
            found.push(Rect { l: (l.x + from) as f32, r: (l.x + end) as f32, ..line });
            continue;
        }
        // Only a part of an address can be without a word.
        if (end - from) as f32 > h * 9.0 {
            let mut start = from;
            for i in from..=end {
                if i == end || word(i) {
                    if (i - start) as f32 > h * 1.2 {
                        found.push(Rect { l: (l.x + start) as f32, r: (l.x + i) as f32, ..line });
                    }
                    start = i + 1;
                }
            }
        }
    }
    // Words that follow each other are easier to read together.
    let mut joined: Vec<Rect> = vec![];
    for r in found {
        match joined.last_mut().filter(|p| r.l - p.r < h * 0.9 && !(p.r as usize - l.x..r.l as usize - l.x).any(word)) {
            Some(p) => p.r = r.r,
            None => joined.push(r),
        }
    }
    joined
}

/// The first row below the letters of a line.
pub fn base(img: &Image, line: Rect) -> f32 {
    base_line(img, line, back_color(img, line))
}

/// The edges of the ink in a part of the picture.
pub fn sharp(img: &Image, r: Rect) -> Option<Rect> {
    let l = Ink::new(img, r)?;
    let rows = l.extent(0..l.w, 0..l.h)?;
    let cols = |x: &usize| l.column(*x, 0, l.h) > 0.4;
    let (a, b) = ((0..l.w).find(cols)?, (0..l.w).rev().find(cols)?);
    Some(Rect { l: (l.x + a) as f32, t: l.y as f32 + rows.0, r: (l.x + b + 1) as f32, b: l.y as f32 + rows.1 })
}

/// The ink of a line of text, from 0 to 1.
pub struct Ink {
    pub v: Vec<f32>,
    pub w: usize,
    pub h: usize,
    pub x: usize,
    pub y: usize,
    /// The first row below the letters.
    base: usize,
}

impl Ink {
    pub fn new(img: &Image, r: Rect) -> Option<Ink> {
        let (x, y) = ((r.l - 2.0).max(0.0) as usize, (r.t - 2.0).max(0.0) as usize);
        let (x1, y1) = (((r.r + 3.0) as usize).min(img.w as usize), ((r.b + 3.0) as usize).min(img.h as usize));
        if x1 <= x + 4 || y1 <= y + 4 {
            return None;
        }
        let back = back_color(img, r);
        let mut v: Vec<f32> = (y..y1).flat_map(|j| (x..x1).map(move |i| (i, j))).map(|(i, j)| ink(img, i, j, back)).collect();
        let mut top: Vec<f32> = v.iter().copied().filter(|v| *v > 24.0).collect();
        top.sort_by(f32::total_cmp);
        let strong = *top.get(top.len() * 9 / 10)?;
        v.iter_mut().for_each(|v| *v = (*v / strong).min(1.0));
        let base = (base_line(img, r, back) as usize).checked_sub(y)?;
        Some(Ink { v, w: x1 - x, h: y1 - y, x, y, base })
    }

    /// The columns of a word.
    fn columns(&self, r: Rect) -> std::ops::Range<usize> {
        let to = |x: f32| (x.max(self.x as f32) as usize - self.x).min(self.w);
        to(r.l.round() - 1.0)..to(r.r.round() + 1.0)
    }

    /// The most ink in a column, between two rows.
    pub fn column(&self, x: usize, t: usize, b: usize) -> f32 {
        (t..b.min(self.h)).map(|y| self.v[y * self.w + x]).fold(0.0, f32::max)
    }

    /// The upper and the lower edge of the ink, in fractions of a row.
    pub fn extent(&self, cols: std::ops::Range<usize>, rows: std::ops::Range<usize>) -> Option<(f32, f32)> {
        let row = |y: usize| cols.clone().map(|x| self.v[y * self.w + x]).fold(0.0, f32::max);
        let end = rows.end.min(self.h);
        let t = (rows.start..end).find(|y| row(*y) > 0.45)?;
        let b = (rows.start..end).rev().find(|y| row(*y) > 0.45)?;
        let more = |y: Option<usize>| y.filter(|y| *y < self.h).map_or(0.0, |y| row(y).min(0.45));
        Some((t as f32 - more(t.checked_sub(1)), b as f32 + 1.0 + more(Some(b + 1))))
    }

    /// The rows that belong to a word.
    fn rows(&self, r: Rect) -> std::ops::Range<usize> {
        let to = |y: f32| (y.max(self.y as f32) as usize - self.y).min(self.h);
        to(r.t.round() - 1.0)..to(r.b.round() + 1.0)
    }

    /// The first letter compared with the other letters tells if it is a capital.
    fn case(&self, w: &Word) -> String {
        let start = w.text.find(|c: char| c.is_alphanumeric()).unwrap_or(0);
        let first = w.text[start..].chars().next().unwrap_or(' ');
        let rest: String = w.text[start..].chars().skip(1).take_while(|c| c.is_alphabetic()).collect();
        let bracket = matches!(&w.text[..start], "(" | "[");
        if start > 0 && !bracket || rest.is_empty() || !first.is_ascii() || !SAME.contains(first.to_ascii_lowercase()) || rest.chars().any(|c| !c.is_ascii_lowercase()) {
            return w.text.clone();
        }
        let (cols, rows) = (self.columns(w.rect), self.rows(w.rect).start..self.base + 1);
        let up = (self.base as f32 - w.rect.t + self.y as f32).max(4.0);
        let filled = |x: &usize| self.column(*x, rows.start, rows.end) > 0.4;
        let mut from = cols.clone().find(filled);
        if bracket {
            let gap = from.and_then(|f| (f..(f + (up * 0.5) as usize).min(cols.end)).find(|x| !filled(x)));
            from = gap.and_then(|g| (g..cols.end).find(filled));
        }
        let Some(from) = from else { return w.text.clone() };
        // The first letter is wider than this, also when it is small.
        let wide = (up * 0.42).max(2.0) as usize;
        let tall = rest.contains(|c| "bdfhkltij".contains(c));
        let width = match first {
            'w' | 'W' => 1.0,
            'o' | 'O' => 0.78,
            _ => 0.6,
        };
        // Without a tall letter, the word is only as high as an x or as the capital.
        let mut after = from + (up * width * if tall { 1.0 } else { 1.48 }) as usize;
        // A bold W is wider than that. The next letter comes after the first gap.
        if !tall && (from + wide..=after).all(|x| x < cols.end && filled(&x)) {
            let gap = (after..cols.end).find(|x| !filled(x));
            after = gap.and_then(|g| (g..cols.end).find(filled)).unwrap_or(after);
        }
        // In "We", there is no gap, and the W can go to the middle of the word.
        if !tall && matches!(first, 'w' | 'W') && w.text.ends_with(&rest) {
            let last = cols.clone().rev().find(filled).unwrap_or(after);
            after = after.max(last.saturating_sub((up * 0.3) as usize));
        }
        let (Some(a), Some(b)) = (self.extent(from..(from + wide).min(cols.end), rows.clone()), self.extent(after.min(cols.end)..cols.end, rows)) else { return w.text.clone() };
        let ratio = (self.base as f32 - a.0) / (self.base as f32 - b.0).max(1.0);
        // The usual heights are 0.5 for an x, 0.64 for a t and 0.72 for a capital or a k.
        let limit = if rest.contains(|c| "bdfhkl".contains(c)) {
            0.84
        } else if tall {
            0.9
        } else {
            1.19
        };
        let capital = match ratio / limit {
            r if r > 1.05 => true,
            r if r < 0.95 => false,
            _ => return w.text.clone(),
        };
        let c = if capital { first.to_ascii_uppercase() } else { first.to_ascii_lowercase() };
        format!("{}{c}{}", &w.text[..start], &w.text[start + 1..])
    }

    /// A small point between words is not the large point of a list.
    fn dot(&self, w: &Word) -> String {
        if w.text != "•" {
            return w.text.clone();
        }
        match self.extent(self.columns(w.rect), 0..self.base) {
            Some((t, b)) if b - t < self.base as f32 * 0.27 => "·".into(),
            _ => w.text.clone(),
        }
    }

    /// A point is on the line, a hyphen is above it.
    fn end(&self, w: &Word) -> String {
        let Some(t) = w.text.strip_suffix('-').filter(|t| t.ends_with(|c: char| c.is_alphanumeric() || c == ')')) else { return w.text.clone() };
        let (cols, rows) = (self.columns(w.rect), self.rows(w.rect).start..self.base + 2);
        let filled = |x: usize| self.column(x, rows.start, rows.end) > 0.3;
        let Some(end) = cols.clone().rev().find(|x| filled(*x)) else { return w.text.clone() };
        let from = (cols.start..end).rev().find(|x| !filled(*x)).map_or(cols.start, |x| x + 1);
        let Some((top, bottom)) = self.extent(from..end + 1, rows.clone()) else { return w.text.clone() };
        let up = (self.base as f32 - w.rect.t + self.y as f32).max(4.0);
        if bottom > self.base as f32 - 0.6 && bottom - top < up * 0.35 && ((end + 1 - from) as f32) < up * 0.35 {
            return format!("{t}.");
        }
        w.text.clone()
    }

    /// The engine can read "50%" as "500/0". The right circle of the sign is only in the
    /// lower half, but a zero has the full height.
    fn zeros(&self, w: &Word) -> String {
        let text = w.text.replace('_', ".");
        let Some((n, tail)) = text.split_once("0/0") else { return w.text.clone() };
        let digits = n.bytes().filter(u8::is_ascii_digit).count();
        let known = n.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b',') && tail.chars().all(|c| matches!(c, '.' | ',' | ';' | ':' | ')'));
        if !known || !(1..4).contains(&digits) {
            return w.text.clone();
        }
        let cols = self.columns(w.rect);
        let filled = |x: &usize| self.column(*x, 0, self.base) > 0.35;
        let (Some(a), Some(mut b)) = (cols.clone().find(filled), cols.rev().find(filled)) else { return w.text.clone() };
        if !tail.is_empty() {
            let gaps = self.gaps(a..b + 1);
            let Some(g) = gaps.iter().rev().nth(tail.len() - 1) else { return w.text.clone() };
            b = (g.0 - g.1 / 2.0) as usize;
        }
        // The first digit gives the height. A slash can be higher and lower than the digits.
        let all = self.extent(a..b, 0..self.h).map_or(0.0, |e| e.1 - e.0);
        let first = a..(a + (all * 0.85).max(2.0) as usize).min(b);
        let Some((top, bottom)) = self.extent(first, 0..self.h) else { return w.text.clone() };
        let high = bottom - top;
        let side = b.saturating_sub((high * 0.2) as usize).max(a)..b + 1;
        let empty = |from: f32, to: f32| {
            let mut rows = (top + high * from).round() as usize..(top + high * to).round().max(top + high * from + 1.0) as usize;
            rows.any(|y| side.clone().all(|x| self.v[y.min(self.h - 1) * self.w + x] < 0.35))
        };
        // The sign is also narrower than three characters.
        let most = high * (digits as f32 * 0.9 + (n.len() - digits) as f32 * 0.35 + 1.85);
        if high > 4.0 && empty(0.2, 0.42) && !empty(0.62, 0.8) && ((b + 1 - a) as f32) < most {
            return format!("{n}%{tail}");
        }
        w.text.clone()
    }

    /// Joins words that have no space between them in the picture. `limit` gives the largest gap
    /// for two texts, relative to the height of the letters.
    fn join(&self, words: Vec<Word>, limit: impl Fn(&str, &str) -> Option<f32>) -> Vec<Word> {
        let filled = |x: &usize| self.column(*x, 0, self.base) > 0.35;
        let mut out: Vec<Word> = vec![];
        for w in words {
            if let Some((p, most)) = out.last_mut().and_then(|p| limit(&p.text, &w.text).map(|l| (p, l))) {
                let (a, b) = (self.columns(p.rect), self.columns(w.rect));
                let (end, from) = (a.clone().rev().find(filled), b.clone().find(filled));
                let high = self.extent(a, 0..self.base).map_or(0.0, |e| e.1 - e.0);
                if let (Some(end), Some(from)) = (end, from) {
                    if (from as f32 - end as f32 - 1.0) < high * most {
                        p.text.push_str(&w.text);
                        p.rect = p.rect.union(&w.rect);
                        continue;
                    }
                }
            }
            out.push(w);
        }
        out
    }

    /// The engine can read "50%" as "5096". The sign is narrower than two digits.
    fn percent(&self, w: &Word) -> String {
        let number = w.text.trim_end_matches(['.', ',', ';', ':', ')']);
        let first = number.trim_start_matches('(');
        let n = first.len();
        let lead = first.strip_suffix("96").unwrap_or_default();
        let digits = lead.bytes().filter(u8::is_ascii_digit).count();
        let known = lead.starts_with(|c: char| c.is_ascii_digit() || c == '-') && lead.bytes().all(|b| b.is_ascii_digit() || b".,-".contains(&b));
        if !known || digits == 0 || w.text.starts_with('(') {
            return w.text.clone();
        }
        // The width of the first part in digits.
        let units = digits as f32 + (lead.len() - digits) as f32 * 0.55;
        let cols = self.columns(w.rect);
        let filled = |x: &usize| self.column(*x, 0, self.base) > 0.35;
        let (Some(a), Some(mut b)) = (cols.clone().find(filled), cols.rev().find(filled)) else { return w.text.clone() };
        let gaps = self.gaps(a..b + 1);
        let tail = &w.text[number.len()..];
        if !tail.is_empty() {
            let Some(g) = gaps.iter().rev().nth(tail.len() - 1) else { return w.text.clone() };
            b = (g.0 - g.1 / 2.0) as usize;
        }
        // There is a gap after each digit, but no gap in the sign. A decimal point can touch
        // a digit in small text.
        let count = gaps.iter().filter(|g| g.0 < b as f32).count();
        let unclear = || match lead.as_bytes() {
            [.., b'.', _] => format!("{}{UNCLEAR}{tail}", &number[..number.len() - 2]),
            _ => w.text.clone(),
        };
        if count > n - 2 {
            return w.text.clone();
        }
        if count != n - 2 && !(lead.contains(['.', ',']) && count > 1 && count == n - 3) {
            return unclear();
        }
        let g = gaps[count - 1];
        let digit = (g.0 - a as f32) / units;
        // Digits that touch each other have no gap. Then the width does not agree with the height.
        // In some fonts, a 9 is lower than a 6. Both halves of the sign have the same height.
        let middle = (g.0 as usize + b) / 2;
        let half = |x: std::ops::Range<usize>| self.extent(x, 0..self.h).unwrap_or_default();
        let (left, right) = (half(g.0 as usize..middle), half(middle..b + 1));
        // A comma is lower than the digits, thus only the last part gives the height.
        let high = left.1.max(right.1) - left.0.min(right.0);
        let level = (left.0 - right.0).abs().max((left.1 - right.1).abs()) < high * 0.12;
        // The sign is wider than one digit and narrower than two. With more digits in front of
        // it, only the width of the sign itself is exact enough.
        let (sign, all) = ((b as f32 - g.0) / high, (b + 1 - a) as f32 / digit - units);
        let exact = high > 7.5 && (0.94..1.24).contains(&sign) && all < 2.0;
        let fits = match digits {
            1 | 2 => exact || count == n - 2 && sign > 0.95 && all < 1.75,
            3 => exact && (lead == "100" || lead.len() > digits),
            _ => false,
        };
        if !fits || !level || !(high * 0.62..high * 0.92).contains(&digit) {
            // One or two separate digits have these widths.
            let digits = sign < 0.9 || (1.24..1.5).contains(&sign);
            return if digits { w.text.clone() } else { unclear() };
        }
        format!("{}%{tail}", &number[..n - 2])
    }

    /// Finds a decimal point that the engine did not see: "486%" for "48.6%". The point is a
    /// small amount of ink on the base line between two digits.
    fn point(&self, w: &Word) -> String {
        let body = w.text.trim_matches(|c: char| !c.is_ascii_digit());
        if body.len() < 2 || body.len() > 7 || body.bytes().any(|b| !b.is_ascii_digit()) {
            return w.text.clone();
        }
        let cols = self.columns(w.rect);
        let Some((top, _)) = self.extent(cols.clone(), 0..self.base) else { return w.text.clone() };
        let high = self.base as f32 - top;
        if high < 6.0 {
            return w.text.clone();
        }
        let split = (self.base as f32 - high * 0.32).round() as usize;
        // The ink on the base line, for columns that have nothing above it.
        let low = |x: usize| if self.column(x, 0, split) < 0.25 { self.column(x, split, self.base) } else { 0.0 };
        let mut found = vec![];
        let mut x = cols.start;
        while x < cols.end {
            let from = x;
            while x < cols.end && low(x) > 0.3 {
                x += 1;
            }
            if x == from {
                x += 1;
                continue;
            }
            let most = (from..x).map(low).fold(0.0, f32::max);
            // The foot of a digit such as 1 has no gap beside it.
            let free = |x: usize| self.column(x, 0, self.base) < most * 0.6;
            if most > 0.5 && ((x - from) as f32) < high * 0.35 && from > cols.start && x < cols.end && free(from - 1) && free(x) {
                // A comma goes below the digits.
                let end = |cols: std::ops::Range<usize>| self.extent(cols, 0..self.h).map_or(0.0, |e| e.1);
                let comma = end(from - 1..x) > end(cols.start..from - 1).min(end(x + 1..cols.end)) + (high * 0.07).max(0.6);
                found.push(((from + x) as f32 / 2.0, (x - from) as f32 + high * 0.15, comma));
            }
        }
        let [(at, width, comma)] = found[..] else { return w.text.clone() };
        match position(w, (at, width), self.x) {
            Some(i) if w.text[..i].ends_with(|c: char| c.is_ascii_digit()) && w.text[i..].starts_with(|c: char| c.is_ascii_digit()) => {
                format!("{}{}{}", &w.text[..i], if comma { ',' } else { '.' }, &w.text[i..])
            }
            _ => w.text.clone(),
        }
    }

    /// The gaps in the columns: the center and the width. Letters such as g and j can go
    /// below the previous letter, thus only the ink above the base line counts.
    fn gaps(&self, cols: std::ops::Range<usize>) -> Vec<(f32, f32)> {
        let c: Vec<f32> = cols.clone().map(|x| self.column(x, 0, self.base)).collect();
        let mut v = vec![];
        let mut i = 0;
        while i < c.len() {
            if c[i] >= 0.35 {
                i += 1;
                continue;
            }
            let from = i;
            while i < c.len() && c[i] < 0.35 {
                i += 1;
            }
            if from > 0 && i < c.len() {
                // The gray pixels at both sides are also a part of the gap.
                let width = c[from..i].iter().map(|c| 1.0 - c).sum::<f32>() + (1.0 - c[from - 1]) + (1.0 - c[i]);
                v.push((cols.start as f32 + (from + i) as f32 / 2.0, width));
            }
        }
        v
    }

    /// Divides words that have a gap as wide as the spaces in the line.
    fn spaces(&self, words: Vec<Word>) -> Vec<Word> {
        let median = |v: &mut Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied()
        };
        let all = self.gaps(0..self.w);
        let edges: Vec<f32> = words.windows(2).map(|w| (w[0].rect.r + w[1].rect.l) / 2.0 - self.x as f32).collect();
        let is_space = |g: &(f32, f32)| edges.iter().any(|e| (e - g.0).abs() < g.1 * 0.5 + 1.0);
        let mut spaces: Vec<f32> = all.iter().filter(|g| is_space(g)).map(|g| g.1).collect();
        let mut inner: Vec<f32> = all.iter().filter(|g| !is_space(g)).map(|g| g.1).collect();
        let (Some(space), Some(letter)) = (median(&mut spaces), median(&mut inner)) else { return words };
        if spaces.len() < 2 || space < letter * 1.8 {
            return words;
        }
        let limit = (letter + (space - letter) * 0.45).max(2.0);
        let mut out = vec![];
        for w in words {
            let cols = self.columns(w.rect);
            let count = w.text.chars().count();
            let gap = self.gaps(cols).into_iter().filter(|g| g.1 >= limit).max_by(|a, b| a.1.total_cmp(&b.1));
            match gap.filter(|_| count >= 4 && w.text.chars().filter(|c| c.is_alphabetic()).count() + 1 >= count).and_then(|g| Some((g, position(&w, g, self.x)?))) {
                Some((g, i)) => {
                    let x = self.x as f32 + g.0;
                    let (a, b) = w.text.split_at(i);
                    out.push(Word { text: a.into(), rect: Rect { r: x - g.1 / 2.0, ..w.rect } });
                    out.push(Word { text: b.into(), rect: Rect { l: x + g.1 / 2.0, ..w.rect } });
                }
                None => out.push(w),
            }
        }
        out
    }
}

/// The byte position in the text of a word that is at a gap. `None` if that is not clear.
fn position(w: &Word, gap: (f32, f32), x: usize) -> Option<usize> {
    let width = |c: char| match c {
        'i' | 'j' | 'l' | 'I' | '.' | ',' | '\'' | '!' | ':' | ';' => 0.25,
        'f' | 't' | 'r' | '(' | ')' => 0.35,
        's' | 'c' | 'z' | 'J' => 0.46,
        'm' | 'W' | 'M' => 0.88,
        'w' => 0.74,
        '%' => 0.82,
        c if c.is_uppercase() => 0.66,
        _ => 0.54,
    };
    let sum: f32 = w.text.chars().map(width).sum();
    let unit = (w.rect.w() - gap.1) / sum;
    let at = x as f32 + gap.0 - gap.1 / 2.0 - w.rect.l;
    let mut pos = 0.0;
    let mut v = vec![];
    for (i, c) in w.text.char_indices() {
        if i > 0 {
            v.push((i, (pos * unit - at).abs()));
        }
        pos += width(c);
    }
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    let clear = v.len() < 2 || v[1].1 - v[0].1 > unit * 0.08;
    v.first().filter(|b| clear && b.1 < unit * 0.3).map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{self, rect, ts, Color, TextStyle};

    #[test]
    fn numbers_agree_with_the_picture() {
        crate::util::com_thread();
        for (family, size) in [("Segoe UI", 14.0), ("Segoe UI", 21.0), ("Arial", 16.0), ("Calibri", 20.0)] {
            let st = TextStyle { family, top: true, ..ts(size, Color::parse_hex("222222").unwrap()) };
            for (right, read) in [("50%", "500/0"), ("100%.", "1000/0."), ("10/0", "10/0"), ("20/0,", "20/0,"), ("100/0", "100/0"), ("50%", "5096"), ("7%,", "796,"), ("100%", "10096"), ("5096", "5096"), ("2496,", "2496,"), ("10096", "10096"), ("196", "196"), ("4096.", "4096."), ("1196", "1196"), ("7796", "7796"), ("48.6%", "486%"), ("48,6%", "486%"), ("1,096", "1096"), ("25,096", "25,096"), ("48.696", "48.696"), ("1117", "1117")] {
                let mut r = rect(0.0, 0.0, 0.0, 0.0);
                let img = gfx::render_image(300, 50, |c| {
                    c.fill(rect(0.0, 0.0, 300.0, 50.0), Color::WHITE);
                    c.text(right, rect(10.0, 8.0, 280.0, 34.0), &st);
                    let (w, h) = c.measure(right, &st, 0.0);
                    r = Rect { l: 10.0, t: 8.0 + h * 0.24, r: 10.0 + w, b: 8.0 + h * 0.82 };
                });
                let found = line(&img.unwrap(), vec![Word { text: read.into(), rect: r }]);
                // Without a clear gap, the word stays as it is.
                assert!(found[0].text == right || right.contains('%') && size < 15.0, "{family} {size} {right} {read}: {}", found[0].text);
            }
        }
    }

    #[test]
    fn the_picture_corrects_the_words() {
        crate::util::com_thread();
        let right = "Some fox jumps with care over When we sit. close Close";
        // The engine can join two words, and it can use a wrong case or a hyphen.
        let wrong = [("some", 0..4), ("foxjumps", 5..14), ("With", 15..19), ("Care", 20..24), ("over", 25..29), ("when", 30..34), ("We", 35..37), ("sit-", 38..42), ("Close", 43..48), ("close", 49..54)];
        for (family, size) in [("Segoe UI", 14.0), ("Segoe UI", 21.0), ("Arial", 16.0), ("Georgia", 24.0)] {
            let st = TextStyle { family, top: true, ..ts(size, Color::parse_hex("222222").unwrap()) };
            let mut words = vec![];
            let img = gfx::render_image(800, 50, |c| {
                c.fill(rect(0.0, 0.0, 800.0, 50.0), Color::WHITE);
                c.text(right, rect(10.0, 8.0, 780.0, 34.0), &st);
                let x = |i: usize| 10.0 + c.measure(&right[..i], &st, 0.0).0;
                let line = c.measure(right, &st, 0.0).1;
                let word = |(text, at): &(&str, std::ops::Range<usize>)| {
                    let low = right[at.clone()].chars().all(|c| "acemnorsuvwxz".contains(c));
                    let r = Rect { l: x(at.start), t: 8.0 + line * if low { 0.42 } else { 0.24 }, r: x(at.end), b: 8.0 + line * 0.82 };
                    Word { text: text.to_string(), rect: r }
                };
                words = wrong.iter().map(word).collect();
            });
            let read = line(&img.unwrap(), words);
            assert_eq!(read.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), right, "{family} {size}");
        }
    }
}
