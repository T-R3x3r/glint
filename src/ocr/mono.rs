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
use std::sync::OnceLock;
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
    let mut panels = Panels::new(img);
    let mut rest: Vec<Text> = lines.into_iter().map(|l| Text::new(img, l, &mut panels)).collect();
    // The search for the periods takes the most time.
    let n = rest.len().div_ceil(cores()).max(1);
    std::thread::scope(|s| {
        for part in rest.chunks(n) {
            s.spawn(move || part.iter().for_each(|t| _ = t.ink.best()));
        }
    });
    let mut done = vec![];
    let mut fonts = None;
    let mut known: Vec<Known> = vec![];
    // The widths of a character that agreed with no font.
    let mut failed: Vec<f32> = vec![];
    // Lines that are too short to find a font can have the font of another block.
    let mut short = false;
    for _ in 0..28 {
        let Some(b) = Block::find(&rest, &panels, &known, &failed, short) else {
            if short || known.is_empty() {
                break;
            }
            short = true;
            continue;
        };
        let fonts = fonts.get_or_insert_with(|| installed().unwrap_or_default());
        let read = b.read(img, &rest, fonts, &panels, &mut known, short);
        // The lines that belong to the block are not examined again.
        let (mine, other): (Vec<_>, Vec<_>) = rest.into_iter().enumerate().partition(|(i, _)| b.lines.contains(i));
        rest = other.into_iter().map(|x| x.1).collect();
        match read {
            Some(l) => {
                let inside = |o: &Line| l.rect.contains(o.rect.center());
                done.extend(mine.into_iter().map(|x| x.1.line));
                rest.retain(|o| !inside(&o.line));
                done.retain(|o| !inside(o));
                done.push(l);
            }
            None => {
                failed.push(b.pitch);
                done.extend(mine.into_iter().map(|x| x.1.line));
            }
        }
    }
    done.extend(rest.into_iter().map(|t| t.line));
    done
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(8)
}

/// A line of the engine and what the picture shows at its position.
struct Text {
    line: Line,
    panel: usize,
    /// The row of the base line.
    base: f32,
    ink: Profile,
}

impl Text {
    fn new(img: &Image, line: Line, panels: &mut Panels) -> Text {
        let back = back_color(img, line.rect);
        Text { panel: panels.find(img, line.rect, back), base: base_line(img, line.rect, back), ink: Profile::new(img, &line, back), line }
    }
    fn rect(&self) -> Rect {
        self.line.rect
    }
}

/// Lines with the same grid.
#[derive(Clone)]
struct Block {
    lines: Vec<usize>,
    /// The width of a character in pixels.
    pitch: f32,
    /// The left side of a column.
    x: f32,
    area: Rect,
    /// The panels that contain the lines.
    panels: Vec<usize>,
}

/// A font that a block has.
struct Known {
    pitch: f32,
    font: usize,
    score: f32,
}

/// An area with one background color, for example a page, a box or a marked row.
struct Panel {
    back: [u8; 3],
    area: Rect,
    /// The first and the last column in each row of the picture. Empty rows have a first
    /// column after the last one.
    spans: Vec<(u32, u32)>,
}

/// All panels that have monospaced text.
struct Panels {
    /// The panel of each pixel. 0 is no panel.
    of: Vec<u16>,
    v: Vec<Panel>,
}

impl Panels {
    fn new(img: &Image) -> Panels {
        Panels { of: vec![0; (img.w * img.h) as usize], v: vec![] }
    }

    /// The panel behind the text in `r`.
    fn find(&mut self, img: &Image, r: Rect, back: [u8; 3]) -> usize {
        let (w, h) = (img.w as usize, img.h as usize);
        let (x0, x1) = (r.l.max(0.0) as usize, (r.r.ceil() as usize).min(w));
        let (y0, y1) = (r.t.max(0.0) as usize, (r.b.ceil() as usize).min(h));
        let plain = |i: usize| ink(img, i % w, i / w, back) <= 3.0;
        let mut todo: Vec<usize> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * w + x)).filter(|i| plain(*i)).collect();
        // Another line can have the same panel.
        let mut n = vec![0; self.v.len()];
        todo.iter().filter(|i| self.of[**i] > 0).for_each(|i| n[self.of[*i] as usize - 1] += 1);
        if let Some(p) = (0..n.len()).max_by_key(|p| n[*p]).filter(|p| n[*p] * 2 > todo.len()) {
            return p;
        }
        let id = self.v.len() as u16 + 1;
        let mut spans = vec![(u32::MAX, 0); h];
        todo.retain(|i| self.of[*i] == 0);
        todo.iter().for_each(|i| self.of[*i] = id);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            spans[y] = (spans[y].0.min(x as u32), spans[y].1.max(x as u32));
            let near = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
            for k in near.into_iter().flatten() {
                if self.of[k] == 0 && plain(k) {
                    self.of[k] = id;
                    todo.push(k);
                }
            }
        }
        // A picture or a gradient has no clear limits.
        let clear = (y0..y1).all(|y| spans[y].0 as usize <= x0 + 1 && spans[y].1 as usize + 2 >= x1);
        if !clear {
            spans.fill((0, w as u32 - 1));
        }
        let used = || spans.iter().enumerate().filter(|s| s.1 .0 <= s.1 .1);
        let area = Rect {
            l: used().map(|s| s.1 .0).min().unwrap_or(0) as f32,
            t: used().next().map_or(0, |s| s.0) as f32,
            r: used().map(|s| s.1 .1).max().unwrap_or(0) as f32 + 1.0,
            b: used().next_back().map_or(0, |s| s.0) as f32 + 1.0,
        };
        self.v.push(Panel { back, area, spans });
        self.v.len() - 1
    }
}

/// The row where the ink of a line decreases the most.
pub fn base_line(img: &Image, r: Rect, back: [u8; 3]) -> f32 {
    let (x0, x1) = (r.l.max(0.0) as usize, (r.r.ceil() as usize).min(img.w as usize));
    let sum = |y: i32| if y < 0 || y >= img.h as i32 { 0.0 } else { (x0..x1).map(|x| ink(img, x, y as usize, back)).sum::<f32>() };
    let (t, e) = (r.center().y as i32, r.b as i32 + 2);
    (t..=e.max(t)).max_by(|x, y| (sum(x - 1) - sum(x + 1)).total_cmp(&(sum(y - 1) - sum(y + 1)))).unwrap_or(t) as f32
}

/// The sum of the ink in each pixel column of a line.
struct Profile {
    v: Vec<f32>,
    x: f32,
    sum: f32,
    chars: f32,
    best: OnceLock<(f32, f32)>,
}

impl Profile {
    fn new(img: &Image, l: &Line, back: [u8; 3]) -> Profile {
        let (x0, x1) = (l.rect.l.max(0.0) as usize, (l.rect.r.ceil() as usize).min(img.w as usize));
        let (y0, y1) = (l.rect.t.max(0.0) as usize, (l.rect.b.ceil() as usize).min(img.h as usize));
        let v: Vec<f32> = (x0..x1).map(|x| (y0..y1).map(|y| ink(img, x, y, back)).sum()).collect();
        Profile { sum: v.iter().sum::<f32>().max(1.0), v, x: x0 as f32, chars: l.text.chars().count() as f32, best: OnceLock::new() }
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
        *self.best.get_or_init(|| {
            let mid = self.v.len() as f32 / self.chars.max(1.0);
            strongest(mid * 0.84, mid * 1.2, 160, |p| self.power(p))
        })
    }
}

fn strongest(from: f32, to: f32, steps: usize, f: impl Fn(f32) -> f32) -> (f32, f32) {
    (0..=steps).map(|i| from + (to - from) * i as f32 / steps as f32).map(|p| (p, f(p))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap()
}

pub fn ink(img: &Image, x: usize, y: usize, back: [u8; 3]) -> f32 {
    let o = (y * img.w as usize + x) * 4;
    (0..3).map(|c| img.px[o + c].abs_diff(back[c])).max().unwrap_or(0) as f32
}

/// The most frequent color in the area.
pub fn back_color(img: &Image, r: Rect) -> [u8; 3] {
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
    /// With `short`, the block must have one of the known fonts. A width of a character that
    /// is in `failed` more than one time does not count.
    fn find(lines: &[Text], panels: &Panels, known: &[Known], failed: &[f32], short: bool) -> Option<Block> {
        let count = if short { 3.0..48.0 } else { 6.0..f32::MAX };
        let mut v: Vec<(usize, &Profile)> = lines.iter().map(|t| &t.ink).enumerate().filter(|f| count.contains(&f.1.chars)).collect();
        v.sort_by(|a, b| b.1.chars.total_cmp(&a.1.chars));
        let old = |f: &Profile| known.iter().map(|k| (k.pitch, f.power(k.pitch))).max_by(|a, b| a.1.total_cmp(&b.1));
        // Lines of prose with similar words can all have the same period by accident. The
        // comparison with all fonts takes too long to do it for each of them.
        let near = |a: f32, b: f32| (a / b - 1.0).abs() < 0.004;
        let new = |p: f32| known.iter().any(|k| near(k.pitch, p)) || failed.iter().filter(|f| near(**f, p)).count() < 2;
        // The first line with a clear period leads. In prose the power decreases with the
        // number of characters.
        let lead = |f: &Profile| {
            let clear = |b: (f32, f32), min: f32| (b.1 * f.chars.sqrt() > min && b.0 >= 4.0).then_some(b);
            if short {
                return old(f).and_then(|o| clear(o, 0.36));
            }
            let b = clear(f.best(), 0.9)?;
            // Blocks usually have the same font.
            Some(old(f).filter(|o| o.1 > b.1 * 0.85).unwrap_or(b)).filter(|b| new(b.0))
        };
        let first = v.iter().find_map(|(i, f)| lead(f).map(|b| (*i, b.0)));
        let (lead, p) = first.or_else(|| if short { None } else { Block::common(lines, &v).filter(|b| new(b.1)) })?;
        let at = |f: &Profile, p: f32| strongest(p * 0.994, p * 1.006, 12, |p| f.power(p)).1;
        v.retain(|(i, f)| *i == lead || at(f, p) > (f.best().1 * 0.7).max(0.08));
        let range = if known.iter().any(|k| k.pitch == p) { 0.001 } else { 0.01 };
        let (p, _) = strongest(p * (1.0 - range), p * (1.0 + range), 100, |p| v.iter().map(|x| x.1.power(p) * x.1.chars).sum());
        let phase = |f: &Profile| {
            let (a, b) = f.wave(p);
            b.atan2(a) / TAU
        };
        let first = phase(v.iter().find(|x| x.0 == lead)?.1);
        let near = |f: &Profile| {
            let d = phase(f) - first;
            (d - d.round()).abs() < 0.17
        };
        v.retain(|x| near(x.1));
        // Lines that are not in the grid separate blocks.
        let other = |f: &Profile| f.power(p) * f.chars.sqrt() < 0.6 || !near(f);
        let own: Vec<usize> = v.iter().map(|x| x.0).collect();
        let (used, panels) = Block::together(lines, &own, lead, p, panels, other);
        v.retain(|x| used.contains(&x.0));
        let sum = v.iter().map(|x| x.1.wave(p)).fold((0.0, 0.0), |s, w| (s.0 + w.0, s.1 + w.1));
        let x = (sum.1.atan2(sum.0) / TAU - 0.5) * p;
        let area = v.iter().map(|x| lines[x.0].rect()).reduce(|a, b| a.union(&b))?;
        Some(Block { lines: v.iter().map(|x| x.0).collect(), pitch: p, x, area, panels })
    }

    /// Lines that have no clear period can have the same weak period at the same position.
    /// This gives one of them and the period.
    fn common(lines: &[Text], v: &[(usize, &Profile)]) -> Option<(usize, f32)> {
        let mut panels: Vec<usize> = v.iter().map(|x| lines[x.0].panel).collect();
        panels.sort();
        panels.dedup();
        panels.into_iter().find_map(|p| {
            let own: Vec<_> = v.iter().filter(|x| lines[x.0].panel == p).take(8).collect();
            let chars: f32 = own.iter().map(|x| x.1.chars).sum();
            let mid = own.iter().map(|x| x.1.v.len() as f32).sum::<f32>() / chars;
            let power = |p: f32| {
                let sum = own.iter().map(|x| (x.1.wave(p), x.1.chars)).fold((0.0, 0.0), |s, (w, n)| (s.0 + w.0 * n, s.1 + w.1 * n));
                sum.0.hypot(sum.1) / chars.sqrt()
            };
            let (period, best) = strongest(mid * 0.85, mid * 1.2, 300, power);
            (own.len() > 1 && best > 1.1 && period >= 4.0).then(|| (own[0].0, period))
        })
    }

    /// A page can have many blocks with the same font. This gives the lines in `own` that
    /// make one block with the line `lead`, and their panels.
    fn together(lines: &[Text], own: &[usize], lead: usize, pitch: f32, panels: &Panels, other: impl Fn(&Profile) -> bool) -> (Vec<usize>, Vec<usize>) {
        let mut v = own.to_vec();
        v.sort_by(|a, b| lines[*a].base.total_cmp(&lines[*b].base));
        let home = lines[lead].panel;
        // The smallest distance in the same panel is usually the distance of the rows.
        let gaps = |p: Option<usize>| {
            let rows: Vec<f32> = v.iter().map(|i| &lines[*i]).filter(|t| p.is_none_or(|p| p == t.panel)).map(|t| t.base).collect();
            let near: Vec<f32> = rows.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > pitch * 1.5).collect();
            let mut d = near.iter().copied().reduce(f32::min)?;
            // The rows are at full pixels. The mean gives the exact distance.
            for _ in 0..2 {
                let short: Vec<f32> = near.iter().copied().filter(|g| *g < d * 3.5).collect();
                d = short.iter().sum::<f32>() / short.iter().map(|g| (g / d).round()).sum::<f32>();
            }
            Some(d)
        };
        let Some(d) = gaps(Some(home)).or_else(|| gaps(None)) else {
            return (v.into_iter().filter(|i| lines[*i].panel == home).collect(), vec![home]);
        };
        // With a larger distance, there are rows between the lines.
        let d = if d > pitch * 3.4 { d / (d / pitch / 3.0).ceil() } else { d };
        let fits = |a: f32, b: f32| {
            let n = ((a - b).abs() / d).round();
            ((a - b).abs() - n * d).abs() < (d * 0.12).max(1.5) + 0.4 * n.min(5.0) && n < 12.0
        };
        // The edges of marked rows are between two rows of text. A box also has a margin.
        let tight = |p: usize| {
            let rows = || lines.iter().filter(|t| t.panel == p).map(|t| t.base);
            let (first, last) = (rows().fold(f32::MAX, f32::min), rows().fold(0.0, f32::max));
            let a = panels.v[p].area;
            let n = (a.h() / d).round();
            let full = n > 0.0 && (a.h() - n * d).abs() < (d * 0.1).max(2.5) && (0.6..0.98).contains(&((first - a.t) / d).rem_euclid(1.0));
            full || a.t >= first - d * 0.98 && a.b <= last + d * 0.42
        };
        let joined = |a: usize, b: usize| {
            let (p, q) = (&panels.v[a], &panels.v[b]);
            let (x, y) = (p.area, q.area);
            let gap = x.t.max(y.t) - x.b.min(y.b);
            let same = p.back == q.back && (x.l - y.l).abs() < 4.0 && (x.r - y.r).abs() < 4.0;
            a == b || (tight(a) || tight(b)) && gap < 4.0 || same && gap < d * 1.3
        };
        // Other text between two lines separates them.
        let other = |t: &Text| t.ink.chars >= 12.0 && (other(&t.ink) || !fits(t.base, lines[lead].base));
        let others: Vec<usize> = (0..lines.len()).filter(|i| !own.contains(i) && other(&lines[*i])).collect();
        let mut found = vec![lead];
        let linked = |a: usize, b: usize, found: &[usize]| {
            let (a, b) = (&lines[a], &lines[b]);
            let (t, e, r) = (a.base.min(b.base) + d * 0.5, a.base.max(b.base) - d * 0.5, a.rect().union(&b.rect()));
            let between = |i: &usize| {
                let c = &lines[*i];
                c.base > t && c.base < e && c.rect().l < r.r && c.rect().r > r.l && !found.contains(i)
            };
            fits(a.base, b.base) && joined(a.panel, b.panel) && !others.iter().any(between) && !v.iter().any(between)
        };
        while let Some(i) = v.iter().find(|b| !found.contains(b) && found.iter().any(|a| linked(*a, **b, &found))) {
            found.push(*i);
        }
        // A marked row can have only text that the engine reads badly.
        let area = found.iter().map(|i| lines[*i].rect()).reduce(|a, b| a.union(&b)).unwrap_or_default();
        let inside = |t: &Text| t.rect().center().y > area.t - d && t.rect().center().y < area.b + d && t.rect().l < area.r && t.rect().r > area.l;
        let mut used: Vec<usize> = found.iter().map(|i| lines[*i].panel).collect();
        used.extend(lines.iter().filter(|t| inside(t) && found.iter().any(|i| joined(lines[*i].panel, t.panel))).map(|t| t.panel));
        used.sort();
        used.dedup();
        (found, used)
    }

    /// Cells that have ink, from the longest lines. They are enough to find the font.
    fn test(&self, g: &Grid, lines: &[Text]) -> Vec<(i32, i32)> {
        let mut test = vec![];
        for &i in self.lines.iter().take(8) {
            let r = lines[i].rect();
            let y = g.baseline(r) - BASE;
            test.extend((g.column(r.l)..=g.column(r.r)).map(|c| (c * W as i32, y)).filter(|c| g.cell(c.0, c.1).is_some()));
        }
        let step = test.len().div_ceil(60).max(1);
        test.into_iter().step_by(step).collect()
    }

    /// The font that agrees the best comes first.
    fn fonts<'f>(g: &Grid, fonts: Vec<&'f Font>, test: &[(i32, i32)]) -> Vec<(Fit, &'f Font)> {
        let n = cores().min(fonts.len());
        let jobs = std::sync::Mutex::new(fonts.into_iter());
        let work = || {
            let mut v = vec![];
            loop {
                let Some(f) = jobs.lock().unwrap().next() else { return v };
                v.push((Fit::find(g, f, test), f));
            }
        };
        let mut found = std::thread::scope(|s| {
            let all: Vec<_> = (0..n).map(|_| s.spawn(work)).collect();
            all.into_iter().filter_map(|t| t.join().ok()).flatten().collect::<Vec<_>>()
        });
        found.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
        found
    }

    fn read(&self, img: &Image, lines: &[Text], fonts: &[Font], panels: &Panels, known: &mut Vec<Known>, short: bool) -> Option<Line> {
        let mut own = self.clone();
        let mut g = Grid::new(img, self, panels);
        let mut test = self.test(&g, lines);
        if test.len() < if short { 3 } else { 6 } {
            return None;
        }
        let mut old: Vec<usize> = known.iter().filter(|k| (k.pitch / self.pitch - 1.0).abs() < 0.012).map(|k| k.font).collect();
        old.sort();
        old.dedup();
        let good = known.iter().map(|k| k.score).fold(1.0, f32::min) - 0.02;
        let mut found = Block::fonts(&g, old.iter().map(|i| &fonts[*i]).collect(), &test);
        if !short && found.first().is_none_or(|f| f.0.score < good) {
            found = Block::fonts(&g, fonts.iter().collect(), &test);
        }
        // Short lines do not give an exact width. The positions of the characters show the
        // error, also with a similar font.
        for _ in 0..2 {
            let (fit, font) = *found.first()?;
            let (from, more) = fit.drift(&g, font, &test);
            let columns = || test.iter().map(|t| t.0 / W as i32);
            if fit.score < 0.7 || more.abs() * ((columns().max()? - columns().min()?) as f32) < 0.4 {
                break;
            }
            let next = Block { x: g.x + (from + fit.dx as f32) * g.step, pitch: own.pitch * (1.0 + more / W as f32), ..own.clone() };
            let grid = Grid::new(img, &next, panels);
            let cells = next.test(&grid, lines);
            let near = found.iter().take(10).filter(|f| fit.score - f.0.score < 0.06).map(|f| f.1).collect();
            let better = Block::fonts(&grid, near, &cells);
            if better.first().is_none_or(|f| f.0.score < fit.score - 0.012) {
                break;
            }
            (own, g, test, found) = (next, grid, cells, better);
        }
        let top = found.first()?.0.score;
        // A few characters can agree by accident.
        if top < if test.len() < 16 { 0.88 } else { 0.82 } {
            return None;
        }
        // Similar fonts differ only in the real size, where the font hints change the form.
        let exact = found.iter().take(4).filter(|f| top - f.0.score < 0.03).filter_map(|(fit, font)| fit.settle(&g, font, &test).ok().map(|s| (s.0, s.1, *font)));
        let (_, fit, font) = exact.max_by(|a, b| a.0.total_cmp(&b.0))?;
        // Some fonts are different only in the joined signs.
        let same: Vec<&Font> = found.iter().filter(|f| (fit.score - f.0.score).abs() < 0.012).take(4).map(|f| f.1).collect();
        let sets = Sets::new(font, &same, fit, g.pitch).ok()?;
        let read = own.rows(&g, lines, &sets)?;
        if !short {
            known.push(Known { pitch: own.pitch, font: fonts.iter().position(|f| std::ptr::eq(f, font))?, score: top });
        }
        Some(read)
    }

    fn rows(&self, g: &Grid, lines: &[Text], sets: &Sets) -> Option<Line> {
        let cols = (g.column(self.area.l), g.column(self.area.r));
        let mut rows: Vec<Row> = vec![];
        for &i in &self.lines {
            let r = lines[i].rect();
            let own = (g.column(r.l), g.column(r.r));
            let row = Row::read(g, g.baseline(r) + sets.fit.dy, own, cols, sets, 4);
            if row.good() && !rows.iter().any(|o| (o.base - row.base).abs() < W as i32) {
                rows.push(row);
            }
        }
        rows.sort_by_key(|r| r.base);
        let ends = |rows: &[Row]| Some((rows.iter().filter_map(|r| r.cells.first()).map(|c| c.0).min()?, rows.iter().filter_map(|r| r.cells.last()).map(|c| c.0).max()?));
        let mut cols: (i32, i32) = ends(&rows)?;
        // The engine divides a row at its wide gaps. A short part has no clear period.
        for t in lines.iter().filter(|t| self.panels.contains(&t.panel)) {
            let (own, base) = ((g.column(t.rect().l), g.column(t.rect().r)), g.baseline(t.rect()));
            let more = (cols.0.min(own.0), cols.1.max(own.1));
            if more == cols || cols.0 - more.0 > 40 || more.1 - cols.1 > 40 {
                continue;
            }
            let Some(r) = rows.iter_mut().find(|r| (r.base - base).abs() < W as i32 / 2) else { continue };
            let all = Row::read(g, r.base, more, more, sets, 0);
            if all.good() && all.cells.len() > r.cells.len() {
                *r = all;
                cols = more;
            }
        }
        let fill = |rows: &mut Vec<Row>, cols: (i32, i32)| {
            for r in rows {
                let (a, b) = (r.cells[0].0, r.cells[r.cells.len() - 1].0);
                let filled = |c: i32| g.cell(c * W as i32 + sets.fit.dx, r.base - BASE).is_some();
                if (cols.0..a - 2).chain(b + 3..=cols.1).any(filled) {
                    let all = Row::read(g, r.base, cols, cols, sets, 0);
                    if all.good() {
                        *r = all;
                    }
                }
            }
        };
        // The first pass sees only the columns that the engine found.
        fill(&mut rows, cols);
        let Some(d) = distance(&rows, |y| Row::read(g, y, cols, cols, sets, 2).good()) else { return self.text(g, &rows, 0.0) };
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
        // A new row can be longer than all others, for example a line that divides the text.
        let cols = ends(&rows).map_or(cols, |c| (c.0.min(cols.0), c.1.max(cols.1)));
        fill(&mut rows, cols);
        // For signs that no font has, the text of the engine is better than nothing.
        let (first, last) = (rows[0].base, rows[rows.len() - 1].base);
        for l in lines.iter().map(|t| &t.line) {
            let base = g.baseline(l.rect);
            let near = |r: &Row| ((r.base - base) as f32).abs() < d * 0.5;
            let own = (g.column(l.rect.l + g.pitch / 2.0), g.column(l.rect.r - g.pitch / 2.0));
            let read = |r: &Row| !r.guess && near(r) && r.cells.iter().any(|c| (own.0..=own.1).contains(&c.0));
            let mid = g.column(l.rect.center().x);
            if base < first || base > last || mid < cols.0 || mid > cols.1 || rows.iter().any(read) {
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
        Some(Line { text: s, rect: Rect { l: g.x + px(left * W as i32), t: g.y + px(top), r: g.x + px((right + 1) * W as i32), b: g.y + px(end) }, code: true, cell: false, words: vec![] })
    }
}

/// The distance between two rows, if it is the same for all of them. `is_row` tells if there
/// is a row at a position. The engine does not see all rows.
fn distance(rows: &[Row], is_row: impl Fn(i32) -> bool) -> Option<f32> {
    let gaps: Vec<f32> = rows.windows(2).map(|w| (w[1].base - w[0].base) as f32).collect();
    let mut d = gaps.iter().copied().reduce(f32::min)?;
    for _ in 0..3 {
        let n: f32 = gaps.iter().map(|x| (x / d).round()).sum();
        d = gaps.iter().sum::<f32>() / n;
    }
    let usual = |d: f32| d > W as f32 * 1.7 && d < W as f32 * 3.6;
    let part = (2..5).map(|n| d / n as f32).find(|p| !usual(d) && usual(*p) && is_row((rows[0].base as f32 + p).round() as i32));
    part.or((d < W as f32 * 5.0).then_some(d))
}

/// The picture with a fixed number of samples for each cell.
struct Grid {
    v: Vec<f32>,
    w: usize,
    h: usize,
    /// The position of the first sample in the picture.
    x: f32,
    y: f32,
    step: f32,
    pitch: f32,
    faint: f32,
}

impl Grid {
    fn new(img: &Image, b: &Block, panels: &Panels) -> Grid {
        let step = b.pitch / W as f32;
        // Column 0 starts left of the picture.
        let x = b.x.rem_euclid(b.pitch) - b.pitch;
        // Only the panels of the block have ink. Thus the edge of a box is not a character.
        let mut own: Vec<&Panel> = b.panels.iter().map(|p| &panels.v[*p]).collect();
        own.sort_by(|a, b| (b.area.w() * b.area.h()).total_cmp(&(a.area.w() * a.area.h())));
        let area = own.iter().map(|p| p.area).reduce(|a, b| a.union(&b)).unwrap_or_default();
        let (y0, iw, ih) = (area.t as usize, img.w as usize, area.h() as usize);
        let mut src = vec![0f32; iw * ih];
        for p in own {
            for (row, y) in src.chunks_exact_mut(iw).zip(y0..) {
                let (l, r) = p.spans[y];
                (l..=r).for_each(|x| row[x as usize] = ink(img, x as usize, y, p.back));
            }
        }
        let (w, h) = (((img.w as f32 - x) / step) as usize + W, (ih as f32 / step) as usize);
        let mut v = resample(&src, (iw, ih), (x, 0.0), step, (w, h));
        let mut top: Vec<f32> = v.iter().copied().filter(|v| *v > 20.0).collect();
        top.sort_by(f32::total_cmp);
        let strong = top.get(top.len() * 9 / 10).copied().unwrap_or(255.0);
        no_bars(&mut v, w, strong * 0.5);
        Grid { v, w, h, x, y: area.t, step, pitch: b.pitch, faint: (strong * 0.14).max(12.0) }
    }

    fn column(&self, x: f32) -> i32 {
        ((x - self.x) / self.pitch).floor() as i32
    }

    /// The baseline is where the ink decreases the most.
    fn baseline(&self, r: Rect) -> i32 {
        let (a, b) = (((r.l - self.x) / self.step).max(0.0) as usize, (((r.r - self.x) / self.step) as usize).min(self.w));
        let sum = |y: i32| if y < 0 || y >= self.h as i32 { 0.0 } else { self.v[y as usize * self.w + a..y as usize * self.w + b].iter().sum::<f32>() };
        let row = |y: f32| ((y - self.y) / self.step) as i32;
        let (t, e) = (row(r.center().y), row(r.b) + 3);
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

/// Removes thick vertical lines, for example at the left side of a quotation. A line that
/// is made of characters is thinner.
fn no_bars(v: &mut [f32], w: usize, strong: f32) {
    let h = v.len() / w;
    let (long, thick) = (H * 9 / 4, W * 3 / 8);
    let mut bar = vec![false; v.len()];
    for x in 0..w {
        let mut from = 0;
        for y in 0..=h {
            if y == h || v[y * w + x] < strong {
                if y - from >= long {
                    (from..y).for_each(|y| bar[y * w + x] = true);
                }
                from = y + 1;
            }
        }
    }
    for (row, bar) in v.chunks_exact_mut(w).zip(bar.chunks_exact(w)) {
        let mut x = 0;
        while x < w {
            let n = bar[x..].iter().take_while(|b| **b).count();
            if (thick..W * 3 / 2).contains(&n) {
                row[x.saturating_sub(3)..(x + n + 3).min(w)].fill(0.0);
            }
            x += n + 1;
        }
    }
}

/// The area of `size` samples from the position `at`, with `step` pixels per sample.
pub fn resample(src: &[f32], (iw, ih): (usize, usize), at: (f32, f32), step: f32, (w, h): (usize, usize)) -> Vec<f32> {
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
        let forms = [&sets.main.plain, &sets.main.real[0], &sets.main.real[1]];
        let score = |b: i32| few.iter().filter_map(|c| at(*c, 0, b)).map(|c| forms.iter().map(|f| f.best(&c).1).fold(0.0, f32::max)).sum::<f32>();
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
        // Parts of the rows above and below, or of the next character, are not characters.
        let is = |c: i32| cells.iter().any(|o| o.0 == c && o.2 > SURE);
        let alone = |c: &(i32, char, f32)| c.2 < 0.4 && !(cells.iter().any(|o| o.0 == c.0 - 1) && is(c.0 + 1)) && !(cells.iter().any(|o| o.0 == c.0 + 1) && is(c.0 - 1));
        let left: Vec<_> = cells.iter().copied().filter(|c| !alone(c)).collect();
        if cells.len() - left.len() <= 1 + cells.len() / 8 && !left.is_empty() {
            cells = left;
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
    /// The displacement of the characters at column 0, and how much it increases with each
    /// column, in samples.
    fn drift(&self, g: &Grid, font: &Font, test: &[(i32, i32)]) -> (f32, f32) {
        let set = font.plain.set(self, g.pitch);
        let mut v: Vec<(f32, f32)> = vec![];
        for t in test {
            let s: Vec<f32> = (-3..=3).map(|d| g.cell(t.0 + self.dx + d, t.1 + self.dy).map_or(0.0, |c| set.best(&c).1)).collect();
            let i = (0..7).max_by(|a, b| s[*a].total_cmp(&s[*b])).unwrap();
            if s[i] > 0.85 && i > 0 && i < 6 {
                // The top of a parabola through three values.
                let (a, b) = (s[i - 1] - s[i], s[i + 1] - s[i]);
                v.push(((t.0 / W as i32) as f32, i as f32 - 3.0 + 0.5 * (a - b) / (a + b).min(-1e-4)));
            }
        }
        let n = v.len() as f32;
        if n < 8.0 {
            return (0.0, 0.0);
        }
        let (x, y) = (v.iter().map(|p| p.0).sum::<f32>() / n, v.iter().map(|p| p.1).sum::<f32>() / n);
        let (xx, xy) = v.iter().fold((0.0, 0.0), |s, p| (s.0 + (p.0 - x).powi(2), s.1 + (p.0 - x) * (p.1 - y)));
        let more = xy / xx.max(1.0);
        (y - more * x, more)
    }

    /// Usually a character has exactly the width of the grid. A size near to it can be an
    /// error of the measurement. The characters in their real size give the decision.
    /// The first value tells how well the real size agrees.
    fn settle(self, g: &Grid, font: &Font, test: &[(i32, i32)]) -> Result<(f32, Fit)> {
        let look = Look { font, texts: ascii(), weight: 400, italic: false, margin: 0.0 };
        let best = |f: Fit| {
            let sets = [real_size(&look, &f, g.pitch, 0.0)?, real_size(&look, &f, g.pitch, 0.5)?];
            let score = |dx: i32, dy: i32| {
                let cells = test.iter().filter_map(|t| g.cell(t.0 + f.dx + dx, t.1 + f.dy + dy));
                cells.map(|c| sets.iter().map(|s| s.best(&c).1).fold(0.0, f32::max)).sum::<f32>() / test.len() as f32
            };
            let (mut x, mut y) = (0, 0);
            let mut top = score(0, 0);
            for _ in 0..3 {
                let near = (0..9).filter(|i| *i != 4).map(|i| (x + i % 3 - 1, y + i / 3 - 1)).map(|(x, y)| (score(x, y), x, y));
                match near.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|n| n.0 > top) {
                    Some(n) => (top, x, y) = n,
                    None => break,
                }
            }
            Ok::<_, windows::core::Error>((top, Fit { dx: f.dx + x, dy: f.dy + y, ..f }))
        };
        let mut sizes = vec![1.0];
        if (g.pitch - g.pitch.round()).abs() < 0.03 {
            // Some programs round the width of a character to full pixels.
            let px = g.pitch / font.ratio;
            let near = ((px * 0.9).ceil() as i32..=(px * 1.08) as i32).map(|n| n as f32).filter(|n| (n * font.ratio).round() == g.pitch.round());
            sizes.extend(near.map(|n| n / px));
        }
        let mut found = sizes.iter().map(|size| best(Fit { size: *size, ..self })).collect::<Result<Vec<_>>>()?;
        if sizes.iter().all(|s| (s - self.size).abs() > 0.004) {
            let own = best(self)?;
            found.push((own.0 - 0.012, own.1));
        }
        Ok(found.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap())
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
        let mut around: Vec<Cell> = [(0, -1), (0, 1), (-1, 0), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)].iter().filter_map(|d| near(d.0, d.1)).collect();
        // Thin lines, for example in = or l, can be between two samples.
        for i in 0..around.len().min(4) {
            let mut half = *c;
            half.iter_mut().zip(&around[i]).for_each(|(a, b)| *a += b);
            normalize(&mut half);
            around.push(half);
        }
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
        // The font hints can move a sign by a full pixel.
        if b.1 < 0.85 {
            let forms = [&self.main.plain, &self.main.real[0], &self.main.real[1]];
            let moved = [-2, 2].into_iter().filter_map(|y| near(0, y)).flat_map(|c| forms.map(|f| f.best(&c)));
            b = moved.filter(|o| o.1 > b.1 + 0.05).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(b);
        }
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

/// Whether a font family is installed.
pub fn is_installed(name: &str) -> bool {
    let find = || -> Result<bool> {
        let (mut all, mut i, mut exists) = (None, 0, windows::core::BOOL(0));
        unsafe {
            gfx::gfx().dwrite.cast::<IDWriteFactory>()?.GetSystemFontCollection(&mut all, false)?;
            all.ok_or_else(windows::core::Error::empty)?.FindFamilyName(&HSTRING::from(name), &mut i, &mut exists)?;
        }
        Ok(exists.as_bool())
    };
    find().unwrap_or(false)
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

pub fn layout(font: &str, s: &str, size: f32, weight: i32, italic: bool) -> Result<IDWriteTextLayout> {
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
                    lines.push(Line { text: word.replace(['|', '1', '.', ';'], "l"), rect, code: false, cell: false, words: vec![] });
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
    fn blocks_with_other_text_between_them() {
        crate::util::com_thread();
        let color = |s: &str| Color::parse_hex(s).unwrap();
        // The first row, the background and the text of each part. Prose has no background.
        let parts = [
            (10.0, "", "This page shows two blocks of code in a row"),
            (52.0, "f3f5f7", "git clone https://a.io/tool1.git\ncd tool1"),
            (112.0, "", "Then add these lines to the start of the file"),
            (155.0, "0d1117", "fn sum(l: &[i32]) -> i32 {\n    let t = l[0] | 1;\n    t\n}"),
        ];
        let mut lines = vec![];
        let img = gfx::render_image(520, 260, |c| {
            lines.clear();
            c.fill(crate::gfx::rect(0.0, 0.0, 520.0, 260.0), Color::WHITE);
            for (top, back, text) in parts {
                let code = !back.is_empty();
                if code {
                    c.fill(crate::gfx::rect(12.0, top - 10.0, 490.0, text.lines().count() as f32 * 19.0 + 20.0), color(back));
                }
                let (family, x) = if code { ("Consolas", 25.0) } else { ("Segoe UI", 12.0) };
                let st = crate::gfx::TextStyle { family, top: true, ..ts(14.0, color(if back == "0d1117" { "e6edf3" } else { "1f2328" })) };
                for (i, t) in text.lines().enumerate() {
                    let word = t.trim_start();
                    let (skip, y) = (c.measure(&t[..t.len() - word.len()], &st, 0.0).0, top + i as f32 * 19.0);
                    c.text(t, crate::gfx::rect(x, y, 480.0, 19.0), &st);
                    if word.len() > 3 {
                        let text = if code { word.replace(['1', '|', '0'], "l") } else { word.into() };
                        lines.push(Line { text, rect: crate::gfx::rect(x + skip, y + 2.0, c.measure(word, &st, 0.0).0, 15.0), code: false, cell: false, words: vec![] });
                    }
                }
            }
        });
        let mut read = improve(&img.unwrap(), lines);
        read.sort_by(|a, b| a.rect.t.total_cmp(&b.rect.t));
        assert_eq!(read.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), parts.map(|p| p.2));
    }

    #[test]
    fn prose_does_not_change() {
        crate::util::com_thread();
        let (img, lines) = picture("Segoe UI", 15.0, 24.0, "This is a line of normal text in the interface font.\nIt has a second line with more words\nand a short one");
        let read = improve(&img, lines.clone());
        assert!(read.iter().all(|l| !l.code) && read.len() == lines.len());
    }
}
