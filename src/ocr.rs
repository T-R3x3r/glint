//! Text recognition with the engine of Windows, plus QR codes.

use crate::gfx::{pt, rect, Image, Rect};
use crate::lang::tr;
use crate::{app, clipboard, settings, toast, util};
use windows::core::{Result, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

mod digits;
mod grid;
mod mono;
mod refine;
mod tiles;

use grid::Grid;

/// One line of text with its position in the image.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
    /// Monospaced text with exact columns. It can have more than one row.
    pub code: bool,
    /// A line of a table separates it from the text on its left side.
    pub cell: bool,
    words: Vec<Word>,
}

impl Line {
    /// A text that is alone, for example in the cell of a table.
    fn one(text: String, rect: Rect) -> Line {
        Line { words: vec![Word { text: text.clone(), rect }], text, rect, code: false, cell: false }
    }

    /// Moves the text.
    fn offset(self, x: f32, y: f32) -> Line {
        let words = self.words.into_iter().map(|w| Word { rect: w.rect.offset(x, y), ..w });
        Line { rect: self.rect.offset(x, y), words: words.collect(), ..self }
    }
}

/// Recognizes the text in the image and copies it to the clipboard.
pub fn capture(img: Image, scale: f32, breaks: Option<bool>) {
    let keep = crate::shot::SendBox(app::KeepAlive::new());
    let breaks = breaks.unwrap_or(settings::get().ocr_breaks);
    if img.w as u64 * img.h as u64 > 6_000_000 {
        toast::busy("scan-text", tr("Reading the text…"), tr("A large picture can take some seconds."));
    }
    std::thread::spawn(move || {
        util::com_thread();
        let code = qr(&img);
        let text = if code.is_none() { lines(&img, scale, true).map(|l| join(&l, breaks)) } else { Ok(String::new()) };
        app::post(move || {
            let _keep = keep.take();
            if let Some(c) = code {
                clipboard::copy_text(&c);
                util::play(util::Sound::Done);
                let link = c.starts_with("http://") || c.starts_with("https://");
                if link && settings::get().ocr_links {
                    util::open_url(&c);
                }
                return toast::show("qr-code", tr("QR code copied to clipboard"), &c);
            }
            match text {
                Ok(t) if t.trim().is_empty() => toast::show("scan-text", tr("No text found"), tr("Select an area that contains text.")),
                Ok(t) => {
                    clipboard::copy_text(&t);
                    util::play(util::Sound::Done);
                    toast::show("check", tr("Text copied to clipboard"), &t);
                }
                Err(e) => toast::error(tr("Text recognition is not available"), &e.to_string()),
            }
        });
    });
}

/// The languages that are installed for text recognition: (tag, name).
pub fn languages() -> Vec<(String, String)> {
    let run = || -> Result<Vec<(String, String)>> {
        let mut v = vec![];
        for l in OcrEngine::AvailableRecognizerLanguages()? {
            v.push((l.LanguageTag()?.to_string(), l.DisplayName()?.to_string()));
        }
        Ok(v)
    };
    run().unwrap_or_default()
}

fn engine() -> Result<OcrEngine> {
    let tag = settings::get().ocr_lang.clone();
    if !tag.is_empty() {
        if let Ok(e) = OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(tag))?) {
            return Ok(e);
        }
    }
    OcrEngine::TryCreateFromUserProfileLanguages().or_else(|_| {
        let l = OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?;
        OcrEngine::TryCreateFromLanguage(&l)
    })
}

/// A word as the engine returns it.
#[derive(Clone, Debug)]
struct Word {
    text: String,
    rect: Rect,
}

/// Finds the lines of text. `scale` is the scale of the screen that the image comes from.
/// With `code`, monospaced text is read exactly and each block of it is one line.
pub fn lines(img: &Image, scale: f32, code: bool) -> Result<Vec<Line>> {
    let max = (OcrEngine::MaxImageDimension()? as f32).min(6000.0);
    // The result changes with the size of the picture, and each size has other errors.
    // Thus three sizes vote. For a very large picture that takes too long.
    let size = |k: f32| (k / scale.max(0.5)).clamp(1.0, 4.0);
    let sizes = |i: &Image| [2.0, 3.0, 1.5].map(|k| size(k).min(max / i.w.max(i.h) as f32));
    let area = |i: &Image| i.w as f32 * i.h as f32 * size(2.0).powi(2);
    let side = max / size(2.0) * 0.9;
    let parts = tiles::split(img, side, side.min(20e6 / size(2.0).powi(2) / img.w as f32), 30.0 * scale.max(1.0));
    let tile = |t: &tiles::Tile| -> Result<Vec<Line>> {
        let part = if parts.len() > 1 { &cut(img, t.rect) } else { img };
        let few = area(part) > 14e6 || area(img) > 60e6;
        let core = t.core.offset(-t.rect.l, -t.rect.t);
        let read = read(part, &sizes(part)[..if few { 1 } else { 3 }], Some(core), None)?;
        Ok(read.into_iter().map(|l| l.offset(t.rect.l, t.rect.t)).collect())
    };
    let mut found = vec![];
    // More parts at the same time need too much memory.
    for some in parts.chunks(4) {
        let read = std::thread::scope(|s| {
            let work = |t| {
                util::com_thread();
                tile(t)
            };
            let all: Vec<_> = some.iter().map(|t| s.spawn(move || work(t))).collect();
            all.into_iter().filter_map(|t| t.join().ok()).collect::<Result<Vec<_>>>()
        })?;
        found.extend(read.into_iter().flatten());
    }
    if code {
        found = mono::improve(img, found);
    }
    let mut line_h = median(found.iter().filter(|l| !l.code).map(|l| l.rect.h())).max(8.0);
    // The lines of a table touch or hide the short texts between them.
    let grid = Grid::find(img, line_h);
    let clean = grid.as_ref().map(|g| g.erase(img));
    let img = clean.as_ref().unwrap_or(img);
    let shapes = shapes(img);
    if found.is_empty() {
        // The engine finds nothing in a table that has only digits.
        line_h = letters(&shapes).unwrap_or(line_h);
    }
    let reader = numbers(img, &mut found, &shapes, grid.as_ref(), line_h);
    let mut todo: Vec<(Rect, u32)> = unread(img, &found, line_h, Part::Text).into_iter().map(|r| (r, 0)).collect();
    // Lines with letters help to read short words near them.
    let helps = |n: usize| {
        let long = |l: &&Line| !l.code && l.rect.w() < line_h * 9.0 && l.text.chars().filter(|c| c.is_alphabetic()).count() >= n;
        found.iter().filter(long).map(|l| l.rect).filter(|r| (line_h * 0.6..line_h * 1.5).contains(&r.h())).collect::<Vec<_>>()
    };
    let mut known = helps(4);
    if known.is_empty() {
        known = helps(2);
    }
    let far = |a: &Rect, b: &Rect| (a.center().x - b.center().x).hypot(a.center().y - b.center().y);
    while let Some((r, depth)) = todo.pop() {
        let part = cut(img, r);
        // `unread` adds a margin to the text.
        let text = r.inset2(line_h * 0.6, line_h * 0.4);
        let long = text.w() > line_h * 4.0;
        let lines = grid.as_ref().map(|g| g.cut(r));
        let mut alone = if long { read(&part, &sizes(&part), None, lines.as_ref())? } else { vec![] };
        if alone.is_empty() && !known.is_empty() && text.h() < line_h * 1.6 && text.w() < line_h * 8.0 {
            let text = Rect { l: r.l, r: r.r, ..text };
            known.sort_by(|a, b| far(a, &text).total_cmp(&far(b, &text)));
            let words = between(img, text, &known[..known.len().min(3)], &sizes(&part))?;
            if !words.is_empty() {
                let new = vote(&[vec![words]]).into_iter().filter(|l| !is_icon(img, l, &found, line_h));
                found.extend(new.collect::<Vec<_>>());
                continue;
            }
        }
        if !long {
            alone = read(&part, &sizes(&part), None, lines.as_ref())?;
        }
        // There are lines that the engine reads only in shorter parts.
        if alone.is_empty() && depth < 4 && r.w() > r.h() * 3.0 {
            let x = r.l + gap(&part);
            todo.extend([(Rect { r: x, ..r }, depth + 1), (Rect { l: x, ..r }, depth + 1)]);
        }
        let new = alone.into_iter().map(|l| l.offset(r.l, r.t)).filter(|l| !is_icon(img, l, &found, line_h));
        found.extend(new.collect::<Vec<_>>());
    }
    found.retain(|l| l.code || l.rect.w() > line_h * 2.2 || plain(&l.text));
    cells(img, &mut found, line_h, &sizes(img), reader.as_ref())?;
    percents(&mut found);
    if let Some(g) = grid {
        for i in 0..found.len() {
            let r = found[i].rect;
            let left = found.iter().filter(|l| (l.rect.center().y - r.center().y).abs() < line_h * 0.5 && l.rect.center().x < r.l).map(|l| l.rect.r);
            found[i].cell = left.max_by(f32::total_cmp).is_some_and(|x| g.divides(x - 1.0, r.l + 1.0, r.center().y));
        }
    }
    Ok(found)
}

/// The rectangles of all connected shapes, for example of single letters.
fn shapes(img: &Image) -> Vec<Rect> {
    let (w, h) = (img.w as usize, img.h as usize);
    let edge = |a: usize, b: usize| (0..3).any(|k| img.px[a * 4 + k].abs_diff(img.px[b * 4 + k]) > 48);
    let mut ink: Vec<bool> = (0..w * h).map(|i| i % w > 0 && edge(i, i - 1) || i >= w && edge(i, i - w)).collect();
    let mut found = vec![];
    for i in 0..w * h {
        if !std::mem::take(&mut ink[i]) {
            continue;
        }
        let (mut todo, mut b) = (vec![i], (w, h, 0, 0));
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
            for y in y.saturating_sub(1)..(y + 2).min(h) {
                for x in x.saturating_sub(1)..(x + 2).min(w) {
                    if std::mem::take(&mut ink[y * w + x]) {
                        todo.push(y * w + x);
                    }
                }
            }
        }
        // The last edge of a shape is beside it.
        found.push(Rect { l: b.0 as f32, t: b.1 as f32, r: b.2.max(b.0 + 1) as f32, b: b.3.max(b.1 + 1) as f32 });
    }
    found
}

/// The usual height of the letters and digits.
fn letters(shapes: &[Rect]) -> Option<f32> {
    let one = |r: &&Rect| (6.0..90.0).contains(&r.h()) && r.w() < r.h() * 1.4;
    let v: Vec<f32> = shapes.iter().filter(one).map(|r| r.h()).collect();
    (!v.is_empty()).then(|| median(v.into_iter()))
}

/// Rows of shapes that can be numbers and that are not in one of the lines.
fn loose(shapes: &[Rect], lines: &[Line], grid: Option<&Grid>, h: f32) -> Vec<Rect> {
    let known = |r: &Rect| lines.iter().any(|l| l.rect.inset2(-h * 0.1, -h * 0.15).contains(r.center()));
    // Digits can touch each other.
    let fits = |r: &Rect| r.h() < h * 1.9 && r.w() < if r.h() > h * 0.5 { h * 8.0 } else { h * 1.9 };
    let mut v: Vec<Rect> = shapes.iter().copied().filter(|r| fits(r) && !known(r)).collect();
    v.sort_by(|a, b| a.l.total_cmp(&b.l));
    let mut rows: Vec<Rect> = vec![];
    for r in v {
        // A comma is lower than the digits, and a minus is low.
        let divided = |g: &Rect| grid.is_some_and(|l| l.divides(g.r - 1.0, r.l + 1.0, r.center().y));
        let beside = |g: &Rect| !divided(g) && r.t < g.b + h * 0.1 && r.b > g.t - h * 0.1 && r.t.min(g.t) + h * 1.6 > r.b.max(g.b);
        match rows.iter_mut().rev().find(|g| r.l - g.r < h && beside(g)) {
            Some(g) => *g = g.union(&r),
            None => rows.push(r),
        }
    }
    rows.retain(|r| r.h() > h * 0.5);
    rows
}

/// Reads the numbers with the digits of the installed fonts. This corrects the words of the
/// engine and finds the numbers that it did not see.
fn numbers(img: &Image, found: &mut Vec<Line>, shapes: &[Rect], grid: Option<&Grid>, h: f32) -> Option<digits::Reader> {
    // All signs that the engine can mix up with a digit or with a sign near a number.
    let like = |t: &str| {
        let known = |c: char| c.is_ascii_digit() || " OoQDIl|iSBZgeEGCJfr{$€£%°.,:;'’\"/+-−–—()*•·".contains(c) || c == refine::UNCLEAR;
        let n = t.chars().count();
        n <= 16 && t.chars().all(known) && (n < 6 || t.contains(|c: char| c.is_ascii_digit()))
    };
    let digit = |t: &str| t.contains(|c: char| c.is_ascii_digit());
    let mut places: Vec<Rect> = found.iter().filter(|l| !l.code).flat_map(|l| &l.words).filter(|w| like(&w.text) && digit(&w.text)).map(|w| w.rect).collect();
    let cells = loose(shapes, found, grid, h);
    places.extend(cells.iter().step_by(cells.len().div_ceil(24).max(1)));
    let reader = digits::Reader::new(img, &places)?;
    let divided = |a: f32, b: f32, y: f32| grid.is_some_and(|g| g.divides(a, b, y));
    // Characters with a large gap or a table line between them are in different cells. The engine
    // knows some of the gaps between words.
    let parts = |n: &digits::Number, words: &[Word]| {
        let (high, y) = (n.b - n.t, (n.t + n.b) / 2.0);
        let mut v: Vec<Line> = vec![];
        let space = |i: usize| n.chars[i].l - n.chars[i].sides.0 - n.chars[i - 1].r - n.chars[i - 1].sides.1;
        // A small sign in a monospaced font has the same gap on both sides.
        let middle = |i: usize| {
            let (a, b) = (space(i), n.chars.get(i + 1).map_or(f32::MAX, |_| space(i + 1)));
            ".,:-".contains(n.chars[i].c) && a.min(b) > high * 0.08 && a.max(b) < high * 0.6 && (a - b).abs() < high * 0.3
        };
        let known = |i: usize| {
            let (a, b) = ((n.chars[i - 1].l + n.chars[i - 1].r) / 2.0, (n.chars[i].l + n.chars[i].r) / 2.0);
            words.iter().skip(1).any(|w| w.rect.l > a && w.rect.l < b)
        };
        for (i, c) in n.chars.iter().enumerate() {
            let r = Rect { l: c.l, r: c.r, t: n.t, b: n.b };
            match v.last_mut().filter(|p| c.l - p.rect.r < high * 1.1 && !divided(p.rect.r - 1.0, c.l + 1.0, y)) {
                Some(p) => {
                    if space(i) > high * if known(i) { 0.15 } else { 0.27 } && !middle(i) && !(i > 1 && middle(i - 1)) {
                        p.text.push(' ');
                    }
                    p.text.push(c.c);
                    p.rect = p.rect.union(&r);
                }
                None => v.push(Line::one(c.c.to_string(), r)),
            }
        }
        for l in &mut v {
            // The end of the word before the number.
            if let Some(rest) = l.text.strip_prefix([':', '.', ',', ';']).and_then(|t| t.strip_prefix(' ')) {
                l.text = rest.into();
            }
            // A dash in front of a number is a minus.
            if let Some(rest) = l.text.strip_prefix(['−', '–', '—']).filter(|t| t.starts_with(|c: char| c.is_ascii_digit())) {
                l.text = format!("-{rest}");
            }
            l.text = l.text.replace('−', "-");
        }
        v.retain(|l| l.text.len() > 1 || !l.text.contains([':', '.', ',', ';']));
        v.into_iter().map(|l| Line::one(l.text, l.rect)).collect::<Vec<_>>()
    };
    let mut new = vec![];
    // The engine can divide a number into two lines. The first of them gets the complete number.
    let mut taken: Vec<Rect> = vec![];
    for l in found.iter_mut().filter(|l| !l.code) {
        let mut changed = false;
        let mut i = 0;
        while i < l.words.len() {
            let (first, y) = (l.words[i].rect, l.words[i].rect.center().y);
            // The engine can join the titles of two columns.
            let columns = divided(first.l + 1.0, first.r - 1.0, y);
            if !like(&l.words[i].text) && !columns {
                i += 1;
                continue;
            }
            if taken.iter().any(|t| t.contains(first.center())) {
                l.words.remove(i);
                changed = true;
                continue;
            }
            // The engine can also divide a number, for example "£15" into "EI 5".
            let mut end = i + 1;
            while end < l.words.len() && like(&l.words[end].text) && l.words[end].rect.l - l.words[end - 1].rect.r < h {
                end += 1;
            }
            let read = |end: usize| {
                let words = &l.words[i..end];
                let text: String = words.iter().map(|w| w.text.as_str()).collect();
                // Another line can have a part of the same number.
                let r = taken.iter().filter(|t| t.intersects(&area(words))).fold(area(words), |r, t| r.union(t));
                // The engine can lose the first or the last sign.
                let (from, to) = (if i > 0 { l.words[i - 1].rect.r + 1.0 } else { 0.0 }, l.words.get(end).map_or(img.w as f32, |n| n.rect.l - 1.0));
                // Another line can have the number beside it.
                let row = || taken.iter().filter(|t| (t.t..t.b).contains(&y));
                let from = row().map(|t| t.r + 1.0).filter(|x| *x < r.center().x).fold(from, f32::max);
                let to = row().map(|t| t.l - 1.0).filter(|x| *x > r.center().x).fold(to, f32::min);
                let (from, to) = ((r.l - h * 1.6).max(from).min(r.l), (r.r + h * 2.5).min(to).max(r.r));
                let more = digits::grow(img, r, if divided(from, r.l + 1.0, y) { r.l } else { from }, if divided(r.r - 1.0, to, y) { r.r } else { to });
                let after = i > 0 && digit(&l.words[i - 1].text);
                let good = |r: &Rect| {
                    let mut n = reader.read(img, *r)?;
                    // With unsharp digits, the engine is better if both are possible.
                    if n.chars.len() == text.chars().count() {
                        for (c, own) in n.chars.iter_mut().zip(text.chars()).filter(|(c, own)| own.is_ascii_digit() && c.clear < if c.other == *own { 0.05 } else { 0.035 }) {
                            (c.c, c.other) = (own, c.c);
                        }
                    }
                    let mut v = parts(&n, words);
                    // The order of the rows needs the height of a line.
                    v.iter_mut().for_each(|p| (p.rect.t, p.rect.b) = (p.rect.t.min(r.t), p.rect.b.max(r.b)));
                    let number = n.sure() && !v.is_empty() && (v.iter().all(|p| digit(&p.text)) || after && v.len() == 1);
                    let titles = columns && v.len() > 1 && n.exact();
                    // The reader can lose a small sign that the engine has.
                    let only = |t: &str, f: fn(&char) -> bool| t.chars().filter(f).collect::<String>();
                    let mine: String = v.iter().map(|p| p.text.as_str()).collect();
                    let (a, b) = (only(&text, char::is_ascii_digit), only(&mine, char::is_ascii_digit));
                    let small = |c: &char| matches!(c, '.' | ',');
                    let sign = |t: &str| t.contains(['-', '+', '−', '–', '—']);
                    // The engine can read a sign as digits, but it does not invent digits.
                    let less = a.len() > b.len() && !mine.contains(['%', '°', '€', '£', '$', '/', ')', '(']);
                    let lost = a == b && only(&text, small).len() > only(&mine, small).len() || sign(&text) && !sign(&mine) || less;
                    // The spaces of the engine are better.
                    let spaces = text.contains(", ") || !text.contains(' ');
                    let bare = |t: &str| t.replace(' ', "");
                    let own = spaces && !text.contains(['%', '°', '€', '$', '£']) && matches!(&v[..], [p] if words.len() == 1 && p.text != text && bare(&p.text) == bare(&text));
                    ((number && !lost && !own) || titles).then_some(v)
                };
                [more, r].iter().find_map(good)
            };
            let Some((mut v, end)) = [end, i + 1].iter().find_map(|e| Some((read(*e)?, *e))) else {
                i += 1;
                continue;
            };
            changed = true;
            taken.extend(v.iter().map(|p| p.rect));
            let last = v.pop().unwrap();
            let rest = l.words.split_off(end);
            l.words.truncate(i);
            if v.is_empty() {
                l.words.push(Word { text: last.text, rect: last.rect });
                l.words.extend(rest);
                i += 1;
                continue;
            }
            // The cells beside each other become their own lines.
            new.extend(v);
            new.push(last);
            if !rest.is_empty() {
                new.push(Line { text: text_of(&rest), rect: area(&rest), code: false, cell: false, words: rest });
            }
        }
        if changed && !l.words.is_empty() {
            (l.text, l.rect) = (text_of(&l.words), area(&l.words));
        }
    }
    found.retain(|l| l.code || !l.words.is_empty());
    found.extend(new);
    let part = |w: &Word| taken.iter().any(|t| t.contains(w.rect.center()) && t.w() > w.rect.w() + h * 0.2);
    for l in found.iter_mut().filter(|l| !l.code && l.words.iter().any(part)) {
        l.words.retain(|w| !part(w));
        if !l.words.is_empty() {
            (l.text, l.rect) = (text_of(&l.words), area(&l.words));
        }
    }
    found.retain(|l| l.code || !l.words.is_empty());
    let all: Vec<digits::Number> = loose(shapes, found, grid, h).into_iter().filter_map(|r| reader.read(img, r)).collect();
    let mut rows: Vec<f32> = all.iter().filter(|n| n.sure()).map(|n| (n.t + n.b) / 2.0).collect();
    rows.extend(found.iter().filter(|l| !l.code && digit(&l.text)).map(|l| l.rect.center().y));
    let row = |n: &digits::Number| rows.iter().any(|y| (y - (n.t + n.b) / 2.0).abs() < h * 0.35);
    let seen: Vec<Line> = all.iter().filter(|n| n.sure() || n.is_digit() && row(n)).flat_map(|n| parts(n, &[])).filter(|l| digit(&l.text)).collect();
    // A digit that is alone can be an icon. Another number is beside it, above it or below it.
    let near = |a: &Rect, b: &Rect| {
        let (x, y) = ((a.center().x - b.center().x).abs(), (a.center().y - b.center().y).abs());
        (y < h * 0.35) != (x < h * 0.5 || (a.l - b.l).abs() < h * 0.35 || (a.r - b.r).abs() < h * 0.35)
    };
    let others: Vec<Rect> = found.iter().filter(|l| !l.code && digit(&l.text)).chain(&seen).map(|l| l.rect).collect();
    let line = |l: Line| {
        let (mid, half) = (l.rect.center().y, l.rect.h().max(h) / 2.0);
        Line::one(l.text, Rect { t: mid - half, b: mid + half, ..l.rect })
    };
    found.extend(seen.into_iter().filter(|l| l.text.len() > 1 || others.iter().any(|o| near(o, &l.rect))).map(line));
    Some(reader)
}

/// Reads the picture in more than one size. With `core`, only the words inside this area count.
/// `grid` has the table lines that the picture does not show.
fn read(img: &Image, sizes: &[f32], core: Option<Rect>, grid: Option<&Grid>) -> Result<Vec<Line>> {
    let runs: Vec<_> = sizes.iter().map(|k| start(img, *k)).collect::<Result<_>>()?;
    let mut raw = vec![];
    for run in runs {
        let mut lines = run()?;
        if let Some(c) = core {
            // The words of a line have different heights, but a line is never in two parts.
            lines.retain(|l| (c.t..c.b).contains(&area(l).center().y));
            lines.iter_mut().for_each(|l| l.retain(|w| (c.l..c.r).contains(&w.rect.center().x)));
            lines.retain(|l| !l.is_empty());
        }
        raw.push(lines);
    }
    let h = median(raw.iter().take(1).flatten().flatten().map(|w| w.rect.h()));
    let own = if grid.is_none() && h > 0.0 { Grid::find(img, h.max(8.0)) } else { None };
    if let Some(grid) = grid.or(own.as_ref()) {
        raw.iter_mut().for_each(|r| *r = split(std::mem::take(r), grid));
    }
    fill(img, sizes, &mut raw)?;
    let all: Vec<Vec<_>> = raw.into_iter().map(|r| r.into_iter().map(|l| refine::line(img, l)).collect()).collect();
    Ok(vote(&all))
}

/// Divides the lines of text at the lines of a table. The engine joins cells that are near.
fn split(lines: Vec<Vec<Word>>, grid: &Grid) -> Vec<Vec<Word>> {
    let mut out: Vec<Vec<Word>> = vec![];
    for l in lines {
        let mut last: Option<Rect> = None;
        for w in l {
            let r = w.rect;
            match last.filter(|a| !grid.divides(a.r - 1.0, r.l + 1.0, (a.center().y + r.center().y) / 2.0)) {
                Some(_) => out.last_mut().unwrap().push(w),
                None => out.push(vec![w]),
            }
            last = Some(r);
        }
    }
    out
}

/// Sometimes the engine leaves out a word in the middle of a line, for example "48%". It
/// reads the word between two copies of another word of the line.
fn fill(img: &Image, sizes: &[f32], runs: &mut [Vec<Vec<Word>>]) -> Result<()> {
    if runs.len() < 2 {
        return Ok(());
    }
    let mut new = vec![];
    for (n, l) in runs[0].iter().enumerate() {
        let a = area(l);
        let near = |w: &&Word| (w.rect.center().y - a.center().y).abs() < a.h() * 0.5;
        let words: Vec<Vec<Rect>> = runs.iter().map(|r| r.iter().flatten().filter(near).map(|w| w.rect).collect()).collect();
        let holes = refine::holes(img, a, &words);
        // If most results do not have the line at all, `unread` finds it later.
        if holes.iter().map(|h| h.w()).sum::<f32>() > a.w() * 0.4 {
            continue;
        }
        // The longest words of the line help to read the short ones.
        let letters = |w: &Word| w.text.chars().filter(|c| c.is_alphabetic()).count();
        let mut known: Vec<&Word> = l.iter().filter(|w| letters(w) > 1).collect();
        known.sort_by_key(|w| std::cmp::Reverse(letters(w)));
        known.truncate(3);
        for hole in holes {
            let of = |r: Rect| Rect { t: a.t, b: a.b, ..r };
            // The reading of the complete line is better than a reading of single words.
            let inside = |w: &&Word| near(w) && w.rect.center().x > hole.l && w.rect.center().x < hole.r;
            let read = runs.iter().map(|r| r.iter().flatten().filter(inside).cloned().collect::<Vec<Word>>());
            let read: Vec<Vec<Word>> = read.filter(|v| !v.is_empty()).collect();
            let mut words = read.first().cloned().unwrap_or_default();
            if read.len() > 1 {
                continue;
            }
            if words.is_empty() {
                words = between(img, of(hole), &known.iter().map(|w| of(w.rect)).collect::<Vec<_>>(), sizes)?;
            }
            if !words.is_empty() {
                new.push((n, hole, words));
            }
        }
    }
    for (n, hole, words) in new {
        for (i, run) in runs.iter_mut().enumerate() {
            if run.iter().flatten().any(|w| w.rect.intersects(&hole)) {
                continue;
            }
            if i == 0 {
                run[n].extend(words.clone());
                run[n].sort_by(|a, b| a.rect.l.total_cmp(&b.rect.l));
            } else {
                run.push(words.clone());
            }
        }
    }
    Ok(())
}

/// The middle of the gap between two words that is near the center of a line.
fn gap(line: &Image) -> f32 {
    let (w, h) = (line.w as usize, line.h as usize);
    let empty = |x: usize| (0..h).all(|y| (0..3).all(|c| line.px[(y * w + x) * 4 + c].abs_diff(line.px[(y * w + x - 1) * 4 + c]) < 40));
    let mut best = (0.0, w as f32 / 2.0);
    let mut from = None;
    for x in w / 4..w * 3 / 4 {
        if empty(x.max(1)) {
            from.get_or_insert(x);
        } else if let Some(f) = from.take() {
            let mid = (f + x) as f32 / 2.0;
            let far = (mid / w as f32 - 0.5).abs() * h as f32 * 0.2;
            if (x - f) as f32 - far > best.0 {
                best = ((x - f) as f32 - far, mid);
            }
        }
    }
    best.1.round()
}

/// Reads a part of the picture between two copies of a known word. The engine does not see
/// many short words that are alone. More than one known word and size give the best result.
fn between(img: &Image, part: Rect, known: &[Rect], sizes: &[f32]) -> Result<Vec<Word>> {
    let mut found: Vec<(String, usize, Vec<Word>)> = vec![];
    let all = rect(0.0, 0.0, img.w as f32, img.h as f32);
    for word in known {
        let h = part.h().max(word.h());
        let gap = (h * 0.3).ceil();
        let rows = (h * 1.4).ceil().min(all.b);
        let area = |r: Rect| {
            let t = (r.center().y - rows / 2.0).round().clamp(0.0, all.b - rows);
            Rect { l: (r.l - 2.0).max(0.0).floor(), t, r: (r.r + 2.0).min(all.r).floor(), b: t + rows }
        };
        let (p, w) = (area(part), area(*word));
        let row = beside(img, &[w, p, w], gap as usize);
        let from = w.w() + gap;
        for k in sizes {
            let words = start(&row, *k)?()?.into_iter().flatten().map(|w| Word { rect: w.rect.offset(p.l - from, p.t), ..w });
            let words = words.map(|w| if w.rect.l < p.l - gap && w.rect.r > p.r + gap { middle(w, part) } else { w });
            let mut words: Vec<Word> = words.filter(|w| (p.l..p.r).contains(&w.rect.center().x)).collect();
            // The edge of another letter can become a point at the end or at the start.
            let sign = |w: &Word| !w.text.contains(char::is_alphanumeric);
            while words.len() > 1 && words.last().is_some_and(sign) {
                words.pop();
            }
            while words.len() > 1 && words.first().is_some_and(sign) {
                words.remove(0);
            }
            if words.first().is_none_or(sign) {
                continue;
            }
            let words = refine::line(img, words);
            let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            match found.iter_mut().find(|f| f.0 == text) {
                Some(f) => f.1 += 1,
                None => found.push((text, 1, words)),
            }
        }
        if found.iter().any(|f| f.1 > 1) {
            break;
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    Ok(found.into_iter().next().map(|f| f.2).unwrap_or_default())
}

/// The engine can join a short text with the copies of the word beside it, for example
/// "Tu2Tu". The part between the copies is the text.
fn middle(w: Word, at: Rect) -> Word {
    let c: Vec<char> = w.text.chars().collect();
    let n = (1..=c.len().saturating_sub(1) / 2).rev().find(|n| c[..*n] == c[c.len() - n..]);
    n.map_or(w, |n| Word { text: c[n..c.len() - n].iter().collect(), rect: at })
}

/// Puts parts of the picture with the same height beside each other.
fn beside(img: &Image, parts: &[Rect], gap: usize) -> Image {
    let (w, h) = (parts.iter().map(|r| r.w() as usize + gap).sum::<usize>(), parts[0].h() as usize);
    let edge = (parts[0].t as usize * img.w as usize + parts[0].l as usize) * 4;
    let mut px: Vec<u8> = img.px[edge..edge + 4].iter().copied().cycle().take(w * h * 4).collect();
    let mut x = 0;
    for r in parts {
        let c = cut(img, *r);
        let row = c.w as usize * 4;
        for y in 0..h {
            px[(y * w + x) * 4..][..row].copy_from_slice(&c.px[y * row..][..row]);
        }
        x += c.w as usize + gap;
    }
    Image::new(w as u32, h as u32, px)
}

fn cut(img: &Image, r: Rect) -> Image {
    let (x, y, w, h) = (r.l as usize, r.t as usize, r.w() as usize, r.h() as usize);
    let px = (y..y + h).flat_map(|y| &img.px[(y * img.w as usize + x) * 4..][..w * 4]).copied().collect();
    Image::new(w as u32, h as u32, px)
}

/// Decides if the unclear parts of numbers are percent signs. This is so if the picture has
/// other percent signs but no other number with three decimals.
fn percents(found: &mut [Line]) {
    let words = || found.iter().filter(|l| !l.code).flat_map(|l| l.text.split_whitespace());
    let decimals = |w: &str| w.split_once('.').is_some_and(|(a, b)| b.len() == 3 && [a, b].iter().all(|p| p.bytes().all(|c| c.is_ascii_digit())));
    let sign = words().any(|w| w.ends_with('%')) && !words().any(decimals);
    for l in found.iter_mut().filter(|l| l.text.contains(refine::UNCLEAR)) {
        l.text = l.text.replace(refine::UNCLEAR, if sign { "%" } else { "96" });
    }
}

/// Whether a short text looks like a word, a number, or the mark of a list item such as "a)".
/// The engine reads icons as texts such as "Q))" or "-ä-".
fn plain(text: &str) -> bool {
    let word = text.contains(char::is_alphanumeric);
    // An arrow or a menu button looks like one of the other signs. Beside a number, they are text.
    let known = |c: char| c.is_alphanumeric() || ".,:;!?%€$£¥+-–—−/'’\"°#&* ".contains(c) || word && "<>≤≥=±~≈×_|\\§²³".contains(c);
    let sides = text.len() > 2 && text.starts_with('-') && text.ends_with('-');
    let brackets = text.starts_with(['(', '[']) && text.ends_with([')', ']']);
    // A round icon with waves beside it looks like "Q)" or "O)".
    let mark = text.strip_suffix([')', ']']).is_some_and(|m| m.len() < 4 && !m.contains(['Q', 'O']) && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
    !sides && (brackets || mark && word || text.chars().all(known))
}

/// The signs that go below the base line.
const LOW: [char; 11] = ['g', 'j', 'p', 'q', 'y', 'Q', ',', ';', '/', '(', '['];

/// The base line of a text. A short text does not have sufficient letters to find it, but the
/// lower edge of its letters is the same.
fn base(img: &Image, l: &Line) -> f32 {
    // One letter can also be an icon.
    let short = match l.text.chars().count() {
        1 => l.text.contains(|c: char| c.is_ascii_digit()),
        n => n < 4 && !l.text.contains(LOW) && l.text.contains(char::is_alphanumeric),
    };
    let ink = if short { refine::sharp(img, l.rect) } else { None };
    ink.map_or_else(|| refine::base(img, l.rect), |i| i.b)
}

/// Icons are larger than letters. Thus they go below the base line of the text beside them.
fn is_icon(img: &Image, new: &Line, found: &[Line], h: f32) -> bool {
    if new.rect.w() > h * 2.2 {
        return false;
    }
    if !plain(&new.text) || new.text.contains(LOW) {
        return !plain(&new.text);
    }
    let Some(ink) = refine::sharp(img, new.rect.inset2(-h * 0.35, -h * 0.35)) else { return false };
    let row = found.iter().filter(|l| !l.code && (l.rect.center().y - new.rect.center().y).abs() < h * 0.5);
    match row.min_by(|a, b| (a.rect.l - new.rect.r).abs().total_cmp(&(b.rect.l - new.rect.r).abs())) {
        Some(l) => ink.b > base(img, l) + (h * 0.12).max(1.5),
        None => (h * 0.88..h * 1.7).contains(&ink.h()),
    }
}

/// The engine does not see many letters, digits, and dashes that are alone in a cell of a table.
/// Without them, the next cells of the row move to the wrong column.
fn cells(img: &Image, found: &mut Vec<Line>, h: f32, sizes: &[f32], reader: Option<&digits::Reader>) -> Result<()> {
    let near = |a: f32, b: f32| (a - b).abs() < h * 0.35;
    let column = |a: &Rect, b: &Rect| !near(a.center().y, b.center().y) && (near(a.l, b.l) || near(a.r, b.r) || near(a.center().x, b.center().x));
    let mut cells: Vec<Rect> = vec![];
    for r in unread(img, found, h, Part::Cell) {
        // The lines between the rows of a table are not a part of the text.
        let Some(r) = refine::sharp(img, r.inset2(0.0, h * 0.4)) else { continue };
        if r.w() <= h * 1.2 && !cells.iter().any(|c| c.intersects(&r)) {
            cells.push(r);
        }
    }
    let letters = |l: &Line| l.text.chars().filter(|c| c.is_alphabetic()).count();
    let digits = |l: &Line| l.text.contains(|c: char| c.is_ascii_digit());
    // A zero or a one that is alone looks like a letter. The other cells of its column decide.
    let numbers = |found: &mut Vec<Line>| {
        let alone = |l: &Line| !l.code && matches!(l.text.as_str(), "O" | "o" | "I" | "l");
        for i in (0..found.len()).filter(|i| alone(&found[*i])).collect::<Vec<_>>() {
            let others = || found.iter().filter(|l| !l.code && !alone(l) && column(&l.rect, &found[i].rect));
            let (n, short) = (others().filter(|l| digits(l) && letters(l) == 0).count(), others().filter(|l| l.text.chars().count() < 3 && letters(l) > 0).count());
            // The title of a column can be one letter.
            if n > 0 && short == 0 || n > 1 && short == 1 {
                found[i].text = if matches!(found[i].text.as_str(), "O" | "o") { "0" } else { "1" }.into();
            }
        }
    };
    numbers(found);
    let table: &[Line] = found;
    let one = |r: &Rect| -> Result<Option<Line>> {
        let mut known: Vec<&Line> = table.iter().filter(|l| !l.code && column(&l.rect, r)).collect();
        // The base line of one character is not certain. Longer texts come first.
        let row = table.iter().filter(|l| !l.code && near(l.rect.center().y, r.center().y));
        let far = |l: &Line| (l.text.chars().count() < 4, (l.rect.center().x - r.center().x).abs());
        let row = row.min_by(|a, b| far(a).partial_cmp(&far(b)).unwrap_or(std::cmp::Ordering::Equal));
        let others = cells.iter().filter(|c| column(c, r) && near(c.h(), r.h())).count();
        // Beside another number, a digit needs no column.
        let column = known.len() + others >= 2;
        let beside = table.iter().any(|l| digits(l) && letters(l) == 0 && near(l.rect.center().y, r.center().y));
        if !column && !beside {
            return Ok(None);
        }
        let text = if r.h() < h * 0.2 && r.w() > h * 0.3 {
            if known.len() < 2 {
                return Ok(None);
            }
            if r.w() > h * 0.7 { "\u{2014}" } else { "-" }.to_string()
        } else {
            // Without a text in the row, only the digits of a column with numbers are certain.
            let sure = known.len() > 1 && known.iter().filter(|l| digits(l) && letters(l) == 0).count() > 1;
            let (top, base) = match row {
                Some(row) => {
                    let Some(ink) = refine::sharp(img, row.rect) else { return Ok(None) };
                    (ink.t, base(img, row))
                }
                None if sure => {
                    let same = || cells.iter().filter(|c| near(c.center().y, r.center().y));
                    (median(same().map(|c| c.t)), median(same().map(|c| c.b)))
                }
                None => return Ok(None),
            };
            // Icons are higher or lower than the letters of their row.
            if (r.b - base).abs() > (h * 0.08).max(1.2) || r.t < top - (h * 0.06).max(1.2) {
                return Ok(None);
            }
            let number = known.iter().any(|l| digits(l)) && !known.iter().any(|l| l.text.chars().count() < 3 && letters(l) > 0);
            // Texts with some letters help the engine more than other numbers.
            known.sort_by_key(|l| std::cmp::Reverse(letters(l).min(4)));
            known.retain(|l| l.text.chars().count() > 1);
            if known.iter().filter(|l| letters(l) > 1).count() < 3 {
                let far = |l: &Line| (l.rect.center().y - r.center().y).abs();
                let mut more: Vec<&Line> = table.iter().filter(|l| !l.code && letters(l) > 3 && l.rect.w() < h * 9.0).collect();
                more.sort_by(|a, b| far(a).total_cmp(&far(b)));
                more.truncate(3);
                known.splice(known.len().min(2)..known.len().min(2), more);
            }
            let rects: Vec<Rect> = known.iter().take(3).map(|l| l.rect).collect();
            // In a column of numbers, a digit can look like a letter.
            let possible = |n: &digits::Number| n.exact() && n.chars.len() == 1 && !(number && n.chars[0].c.is_alphabetic());
            let exact = reader.and_then(|d| d.read(img, *r)).filter(possible);
            let text: String = match exact {
                Some(n) => n.text(),
                None => between(img, *r, &rects, sizes)?.iter().map(|w| w.text.as_str()).collect(),
            };
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return Ok(None) };
            match c {
                'O' | 'o' if number => "0".into(),
                c if refine::SAME.contains(c) && r.h() > (base - top) * 0.86 => c.to_uppercase().to_string(),
                // An icon has the height of a capital letter, but these letters are lower.
                'a' | 'e' | 'm' | 'n' | 'r' | 'u' if r.h() > (base - top) * 0.86 => return Ok(None),
                c if c.is_ascii_digit() || column && row.is_some() && c.is_ascii_alphanumeric() => text,
                _ => return Ok(None),
            }
        };
        // The order of the rows needs a rectangle with the height of a line.
        let (mid, half) = (r.center().y, r.h().max(h) / 2.0);
        Ok(Some(Line::one(text, Rect { t: mid - half, b: mid + half, ..*r })))
    };
    // More than this are not a table, and the user waits for the result.
    let todo: Vec<&Rect> = cells.iter().take(600).collect();
    let new = std::thread::scope(|s| {
        let work = |part: &[&Rect]| {
            util::com_thread();
            part.iter().filter_map(|r| one(r).transpose()).collect::<Result<Vec<_>>>()
        };
        let all: Vec<_> = todo.chunks(todo.len().div_ceil(6).max(1)).map(|p| s.spawn(move || work(p))).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect::<Result<Vec<_>>>()
    })?;
    // Some letters have the same form in both cases. Only their height is different.
    for i in 0..found.len() {
        let r = found[i].rect;
        if found[i].code || found[i].text.chars().count() != 1 || !refine::SAME.contains(&found[i].text) {
            continue;
        }
        let row = found.iter().filter(|l| letters(l) > 1 && near(l.rect.center().y, r.center().y));
        let Some(row) = row.min_by(|a, b| (a.rect.l - r.l).abs().total_cmp(&(b.rect.l - r.l).abs())) else { continue };
        if let (Some(a), Some(b)) = (refine::sharp(img, r), refine::sharp(img, row.rect)) {
            if a.h() > (base(img, row) - b.t) * 0.86 {
                found[i].text = found[i].text.to_uppercase();
            }
        }
    }
    found.extend(new.into_iter().flatten());
    numbers(found);
    Ok(())
}

/// The parts of the picture that `unread` looks for.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// Lines of text.
    Text,
    /// One character.
    Cell,
}

/// Sometimes the engine does not see a line at all. This finds areas that have the form of
/// a line and that no result covers. The engine usually reads them if they are alone.
/// `h` is the height of a line.
fn unread(img: &Image, lines: &[Line], h: f32, part: Part) -> Vec<Rect> {
    let c = (h * 0.35).max(2.0);
    let (w, rows) = ((img.w as f32 / c).ceil() as usize, (img.h as f32 / c).ceil() as usize);
    // Cells with sharp edges can have text.
    let mut cells = vec![false; w * rows];
    for y in 0..img.h as usize {
        for x in 2..img.w as usize {
            let o = (y * img.w as usize + x) * 4;
            if (0..3).any(|k| img.px[o + k].abs_diff(img.px[o + k - 8]) > 48) {
                cells[(y as f32 / c) as usize * w + (x as f32 / c) as usize] = true;
            }
        }
    }
    for l in lines {
        let r = l.rect.inset2(-h * 0.5, -h * 0.3);
        for y in (r.t / c).max(0.0) as usize..((r.b / c).ceil().max(0.0) as usize).min(rows) {
            for x in (r.l / c).max(0.0) as usize..((r.r / c).ceil().max(0.0) as usize).min(w) {
                cells[y * w + x] = false;
            }
        }
    }
    // Neighbors make one area. Words have a gap between them.
    let mut found = vec![];
    for i in 0..w * rows {
        if !cells[i] {
            continue;
        }
        cells[i] = false;
        let (mut todo, mut b, mut n) = (vec![i], (w, rows, 0, 0), 0);
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
            n += 1;
            for y in y.saturating_sub(1)..(y + 2).min(rows) {
                for x in x.saturating_sub(3)..(x + 4).min(w) {
                    if std::mem::take(&mut cells[y * w + x]) {
                        todo.push(y * w + x);
                    }
                }
            }
        }
        let r = Rect { l: b.0 as f32 * c, t: b.1 as f32 * c, r: (b.2 + 1) as f32 * c, b: (b.3 + 1) as f32 * c };
        // The squares are larger than the ink in them.
        let fits = match part {
            Part::Cell => r.w() <= h * 1.2 + c * 2.0 && r.h() < h * 1.8,
            Part::Text => n > 5 && r.h() > h * 0.5 && r.h() < h * 5.0 && r.w() > h * 1.2,
        };
        if fits {
            found.push(r.inset2(-h * 0.6, -h * 0.4).intersect(&rect(0.0, 0.0, img.w as f32, img.h as f32)));
        }
    }
    found.sort_by(|a, b| b.w().total_cmp(&a.w()));
    if part == Part::Text {
        found.truncate(24);
    }
    found.iter().map(|r| Rect { l: r.l.floor(), t: r.t.floor(), r: r.r.floor(), b: r.b.floor() }).collect()
}

/// Starts the recognition of the picture in another size. The result gives the lines.
fn start(img: &Image, k: f32) -> Result<impl FnOnce() -> Result<Vec<Vec<Word>>>> {
    // A border prevents errors with text that touches the edge.
    let pad = 24usize;
    let (w, h) = (((img.w as f32 * k) as usize).max(1), ((img.h as f32 * k) as usize).max(1));
    let small = scale_cpu(img, w, h);
    let (tw, th) = (w + 2 * pad, h + 2 * pad);
    let edge = crate::annotate::background::edge_color(img);
    let fill = [(edge.b * 255.0) as u8, (edge.g * 255.0) as u8, (edge.r * 255.0) as u8, 255];
    let mut px: Vec<u8> = fill.iter().copied().cycle().take(tw * th * 4).collect();
    for y in 0..h {
        let d = ((y + pad) * tw + pad) * 4;
        px[d..d + w * 4].copy_from_slice(&small[y * w * 4..(y + 1) * w * 4]);
    }
    let dw = DataWriter::new()?;
    dw.WriteBytes(&px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&dw.DetachBuffer()?, BitmapPixelFormat::Bgra8, tw as i32, th as i32)?;
    // An engine can do only one operation at a time.
    let run = engine()?.RecognizeAsync(&bmp)?;
    Ok(move || {
        let mut out = vec![];
        let result = run.join()?;
        // The engine turns the picture until the text is horizontal. Its positions belong to
        // the turned picture.
        let turn = result.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0).to_radians() as f32;
        let mid = pt(tw as f32 / 2.0, th as f32 / 2.0);
        for l in result.Lines()? {
            let mut words = vec![];
            for w in l.Words()? {
                let q = w.BoundingRect()?;
                let (x, y) = (q.X + q.Width / 2.0 - mid.x, q.Y + q.Height / 2.0 - mid.y);
                let (x, y) = (mid.x + x * turn.cos() - y * turn.sin(), mid.y + x * turn.sin() + y * turn.cos());
                let rect = Rect::centered(pt((x - pad as f32) / k, (y - pad as f32) / k), q.Width / k, q.Height / k);
                words.push(Word { text: w.Text()?.to_string(), rect });
            }
            if !words.is_empty() {
                out.push(words);
            }
        }
        Ok(out)
    })
}

fn area(l: &[Word]) -> Rect {
    l[1..].iter().fold(l[0].rect, |a, w| a.union(&w.rect))
}

/// Joins the results for more than one size. The majority decides for each word.
fn vote(runs: &[Vec<Vec<Word>>]) -> Vec<Line> {
    // Sometimes the engine does not see a line in one of the sizes.
    let mut base: Vec<(usize, &Vec<Word>, Rect)> = vec![];
    for (i, r) in runs.iter().enumerate() {
        for l in r {
            let a = area(l);
            let found = |b: &Rect| {
                let (h, w) = (a.b.min(b.b) - a.t.max(b.t), a.r.min(b.r) - a.l.max(b.l));
                h > a.h().min(b.h()) * 0.4 && w > 0.0
            };
            let letters = l.iter().flat_map(|w| w.text.chars()).filter(|c| c.is_alphanumeric()).count();
            if i == 0 || letters > 2 && !base.iter().any(|b| b.0 < i && found(&b.2)) {
                base.push((i, l, a));
            }
        }
    }
    let line = |(own, l, a): &(usize, &Vec<Word>, Rect)| {
        let mid = |w: &Word| (w.rect.center().y - a.center().y).abs() < a.h() * 0.5 && w.rect.center().x > a.l && w.rect.center().x < a.r;
        let mut all: Vec<(usize, &Word)> = l.iter().map(|w| (*own, w)).collect();
        for (i, r) in runs.iter().enumerate().filter(|r| r.0 != *own) {
            all.extend(r.iter().flatten().filter(|w| mid(w)).map(|w| (i, w)));
        }
        all.sort_by(|a, b| a.1.rect.l.total_cmp(&b.1.rect.l));
        // Words at the same position make a group. The runs can divide it differently.
        let mut groups: Vec<(f32, Vec<(usize, &Word)>)> = vec![];
        for w in all {
            match groups.last_mut().filter(|g| w.1.rect.l < g.0 - a.h() * 0.12) {
                Some(g) => {
                    g.0 = g.0.max(w.1.rect.r);
                    g.1.push(w);
                }
                None => groups.push((w.1.rect.r, vec![w])),
            }
        }
        let texts = groups.iter().map(|(_, g)| {
            let text = |i: usize| g.iter().filter(|w| w.0 == i).map(|w| w.1.text.as_str()).collect::<Vec<_>>().join(" ");
            let mut order = vec![text(*own)];
            order.extend((0..runs.len()).filter(|i| i != own).map(text));
            let votes = |t: &String| order.iter().filter(|o| *o == t).count();
            // One clear percent sign is better than all results that are not clear.
            let sure = |t: &String| order.iter().find(|o| t.contains(refine::UNCLEAR) && **o == t.replace(refine::UNCLEAR, "%"));
            if let Some(t) = order.iter().find_map(sure) {
                return Some(t.clone());
            }
            let most = order.iter().map(votes).max().unwrap_or(0);
            order.iter().find(|t| votes(t) == most).cloned().filter(|t| !t.is_empty())
        });
        let words: Vec<Word> = groups.iter().zip(texts).filter_map(|(g, t)| Some(Word { text: t?, rect: g.1.iter().map(|w| w.1.rect).reduce(|a, b| a.union(&b))? })).collect();
        Line { text: text_of(&words), rect: *a, code: false, cell: false, words }
    };
    base.iter().map(line).filter(|l| !l.text.is_empty()).collect()
}

/// The text of a line without the typical errors.
fn text_of(words: &[Word]) -> String {
    fix_words(&fix_numbers(&words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")))
}

/// Bilinear scaling on the CPU, for threads that have no drawing context.
fn scale_cpu(img: &Image, w: usize, h: usize) -> Vec<u8> {
    if (w, h) == (img.w as usize, img.h as usize) {
        return img.px.clone();
    }
    let (iw, ih) = (img.w as usize, img.h as usize);
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * ih as f32 / h as f32 - 0.5).max(0.0);
        let (y0, ty) = (fy as usize, fy.fract());
        let y1 = (y0 + 1).min(ih - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * iw as f32 / w as f32 - 0.5).max(0.0);
            let (x0, tx) = (fx as usize, fx.fract());
            let x1 = (x0 + 1).min(iw - 1);
            for c in 0..3 {
                let p = |x: usize, y: usize| img.px[(y * iw + x) * 4 + c] as f32;
                let a = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let b = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out[(y * w + x) * 4 + c] = (a * (1.0 - ty) + b * ty).round() as u8;
            }
        }
    }
    out
}

/// Replaces the letters O and l in numbers. The engine confuses them, for example "58.oo".
fn fix_numbers(text: &str) -> String {
    let number = |w: &str| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let known = w.chars().all(|c| !c.is_alphabetic() || matches!(c, 'o' | 'O' | 'l'));
        known && digits >= 2 && letters <= 2 && w.contains(['.', ',', ':'])
    };
    let fix = |w: &str| if number(w) { w.replace(['o', 'O'], "0").replace('l', "1") } else { w.to_string() };
    text.split(' ').map(fix).collect::<Vec<_>>().join(" ")
}

/// Corrects typical errors of the engine with a capital I and with prices.
fn fix_words(text: &str) -> String {
    let mut out: Vec<String> = vec![];
    for w in text.split(' ') {
        // "1 ,200" is one number.
        let part = w.strip_prefix(',').is_some_and(|d| d.len() >= 3 && d.as_bytes()[..3].iter().all(u8::is_ascii_digit));
        if let Some(n) = out.last_mut().filter(|n| part && n.ends_with(|c: char| c.is_ascii_digit())) {
            n.push_str(w);
            continue;
        }
        let number = |p: &String| p.ends_with(|c: char| c.is_ascii_digit());
        let unit = w.trim_end_matches(['.', ',', ';', ':', ')']);
        if out.last().is_some_and(number) && matches!(unit, "oc" | "oC" | "OC" | "0C" | "0c") {
            out.push(format!("°C{}", &w[unit.len()..]));
            continue;
        }
        let start = w.find(|c: char| c.is_alphanumeric() || "$€£".contains(c)).unwrap_or(0);
        let (sign, word) = w.split_at(start);
        out.push(format!("{sign}{}", fix_word(word, out.last().is_some_and(|p| p.ends_with(|c: char| c.is_ascii_digit())))));
    }
    out.join(" ")
}

fn fix_word(w: &str, after_number: bool) -> String {
    // An address can start with "https]/".
    for scheme in ["https", "http"] {
        let Some(rest) = w.strip_prefix(scheme).filter(|r| !r.starts_with("://")) else { continue };
        let address = rest.trim_start_matches(|c: char| c.is_ascii_punctuation());
        let sign = &rest[..rest.len() - address.len()];
        if (1..=3).contains(&sign.len()) && sign.contains('/') && address.contains('.') {
            return format!("{scheme}://{address}");
        }
    }
    let c: Vec<char> = w.chars().collect();
    let letters = c.iter().take_while(|c| c.is_alphabetic()).count();
    // In "I'll" each stroke can become an l or a 1.
    if matches!(c[..], ['1' | 'l' | 'I', '\'' | '’', ..]) {
        let rest: String = c[2..].iter().collect();
        let end = rest.trim_start_matches(['1', 'l', 'I']);
        if rest.len() - end.len() == 2 && !end.starts_with(char::is_alphanumeric) {
            return format!("I{}ll{end}", c[1]);
        }
        if ["m", "d", "ve", "re"].contains(&rest.trim_end_matches(|c: char| !c.is_alphanumeric())) && c[0] != 'I' {
            return format!("I{}{rest}", c[1]);
        }
    }
    // Words do not start with an l before another consonant, but with an I: It, In, Item.
    let consonant = |c: char| "bcdfgkmnpqrstvxz".contains(c);
    let units = ["lb", "lbs", "ls", "ln", "lt", "ltd", "lvl", "lg", "lm", "lx", "lhs"];
    let known = units.contains(&&w[..c.iter().take(letters).map(|c| c.len_utf8()).sum()]);
    let short = letters == 2 && matches!(c[1], 't' | 'n' | 'f' | 's') && letters == c.len();
    if c.len() > 1 && c[0] == 'l' && consonant(c[1]) && !after_number && (short || letters > 2 && !known) {
        return format!("I{}", &w[1..]);
    }
    for (wrong, right) in [("itls", "it's"), ("ltls", "It's"), ("yould", "you'd"), ("youlre", "you're"), ("donlt", "don't"), ("canlt", "can't")] {
        if w.trim_end_matches([',', '.', '?', '!', ':', ';']) == wrong {
            return w.replace(wrong, right);
        }
    }
    // The gap after an f is small.
    if let Some(i) = ["Ifyou", "ifyou", "Ofyou", "ofyou", "Offyou", "offyou"].iter().find(|p| w.starts_with(**p)).map(|p| p.len() - 3) {
        return format!("{} {}", &w[..i], &w[i..]);
    }
    // An apostrophe can become a point in the middle.
    if let Some(i) = c.iter().position(|c| *c == '•').filter(|i| *i > 0 && c[i - 1].is_alphabetic() && c.get(i + 1).is_some_and(|c| c.is_alphabetic())) {
        return c.iter().enumerate().map(|(k, c)| if k == i { '\'' } else { *c }).collect();
    }
    if w == "l" && !after_number {
        return "I".into();
    }
    // "S9.99" and "$9-99" are prices.
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let price = w.trim_start_matches(['$', '€', '£', 'S']);
    if price.len() < w.len() {
        if let Some(i) = price.find(['.', '-']).filter(|i| digits(&price[..*i])) {
            let cents = &price[i + 1..];
            if cents.len() >= 2 && digits(&cents[..cents.char_indices().nth(2).map_or(cents.len(), |c| c.0)]) && !cents[2..].starts_with(|c: char| c.is_ascii_digit()) {
                return format!("{}{}.{cents}", w[..w.len() - price.len()].replace('S', "$"), &price[..i]);
            }
        }
    }
    w.into()
}

type Row = Vec<Line>;

/// Puts the lines into the order in which a person reads them. The engine returns the
/// columns of a table one after the other, but a table must be read row by row.
fn reading_order(mut lines: Vec<Line>, out: &mut Vec<Row>) {
    if lines.is_empty() {
        return;
    }
    // The rows of code belong together. Other text is above, below or beside it.
    if let Some(i) = lines.iter().position(|l| l.code) {
        let code = lines.remove(i);
        let (c, mid) = (code.rect, code.rect.center().x);
        let (above, more): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| l.rect.center().y < c.t);
        let (below, beside): (Vec<_>, Vec<_>) = more.into_iter().partition(|l| l.rect.center().y > c.b);
        let (left, right) = beside.into_iter().partition(|l| l.rect.center().x < mid);
        reading_order(above, out);
        reading_order(left, out);
        out.push(vec![code]);
        reading_order(right, out);
        return reading_order(below, out);
    }
    let h = median(lines.iter().map(|l| l.rect.h()));
    if let Some(x) = column_gap(&lines, h) {
        let (left, right) = lines.into_iter().partition(|l| l.rect.center().x < x);
        reading_order(left, out);
        return reading_order(right, out);
    }
    // A large vertical gap can separate a title from columns below it.
    lines.sort_by(|a, b| a.rect.t.total_cmp(&b.rect.t));
    let mut end = lines[0].rect.b;
    let mut best = (h * 0.9, 0);
    for (i, l) in lines.iter().enumerate().skip(1) {
        if l.rect.t - end > best.0 {
            best = (l.rect.t - end, i);
        }
        end = end.max(l.rect.b);
    }
    if best.1 > 0 {
        let below = lines.split_off(best.1);
        reading_order(lines, out);
        return reading_order(below, out);
    }
    lines.sort_by(|a, b| a.rect.center().y.total_cmp(&b.rect.center().y));
    let first = out.len();
    for l in lines {
        let same = |r: &Row| (r[0].rect.center().y - l.rect.center().y).abs() < r[0].rect.h().min(l.rect.h()) * 0.55;
        match out[first..].last_mut().filter(|r| same(r)) {
            Some(r) => r.push(l),
            None => out.push(vec![l]),
        }
    }
    out[first..].iter_mut().for_each(|r| r.sort_by(|a, b| a.rect.l.total_cmp(&b.rect.l)));
}

fn median(v: impl Iterator<Item = f32>) -> f32 {
    let mut v: Vec<f32> = v.collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Finds an empty vertical strip between two columns of text. The cells of a table also
/// have such strips, but their rows are short and at the same height.
fn column_gap(lines: &[Line], h: f32) -> Option<f32> {
    let mut v: Vec<(f32, f32)> = lines.iter().map(|l| (l.rect.l, l.rect.r)).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = v[0].1;
    let mut gaps = vec![];
    for (l, r) in v {
        if l - end > h * 0.8 {
            gaps.push((l + end) / 2.0);
        }
        end = end.max(r);
    }
    gaps.into_iter().find(|x| {
        let (a, b): (Vec<&Line>, Vec<&Line>) = lines.iter().partition(|l| l.rect.center().x < *x);
        // Text columns have some rows. A title above the first row of a table is not a column.
        let rows = |s: &[&Line]| {
            let mut y: Vec<f32> = s.iter().map(|l| l.rect.center().y).collect();
            y.sort_by(f32::total_cmp);
            1 + y.windows(2).filter(|y| y[1] - y[0] > h * 0.4).count()
        };
        if rows(&a) < 3 || rows(&b) < 3 {
            return false;
        }
        let long = |s: &[&Line]| median(s.iter().map(|l| l.rect.w())) > h * 11.0;
        let (few, many) = if a.len() < b.len() { (&a, &b) } else { (&b, &a) };
        let level = |l: &&&Line| many.iter().any(|m| (m.rect.center().y - l.rect.center().y).abs() < h * 0.3);
        let shared = few.iter().filter(level).count() as f32 / few.len() as f32;
        // The messages of a chat are left and right, but never beside each other.
        let beside = |l: &&&Line| many.iter().any(|m| m.rect.b.min(l.rect.b) - m.rect.t.max(l.rect.t) > h * 0.2);
        let chat = (few.iter().filter(beside).count() as f32) < few.len() as f32 * 0.3;
        !chat && ((long(&a) && long(&b)) || shared < 0.6)
    })
}

/// Joins lines to a text. A tab separates the cells of a table, thus spreadsheets can use
/// it. Without line breaks, only a larger gap starts a new paragraph.
pub fn join(lines: &[Line], breaks: bool) -> String {
    let mut rows = vec![];
    reading_order(lines.to_vec(), &mut rows);
    let mut s = String::new();
    let mut last: Option<(Rect, bool)> = None;
    for r in &rows {
        let mut text = String::new();
        let mut area = r[0].rect;
        for (i, l) in r.iter().enumerate() {
            if i > 0 {
                text.push(if l.cell || l.rect.l - area.r > l.rect.h() * 1.2 { '\t' } else { ' ' });
            }
            area = area.union(&l.rect);
            text.push_str(&if l.code { l.text.replace('\n', "\r\n") } else { l.text.trim().to_string() });
        }
        let cells = r[0].code || text.contains('\t');
        if let Some((p, table)) = last {
            let gap = area.t - p.b;
            if breaks || cells || table {
                s.push_str("\r\n");
            } else if gap > p.h().max(area.h()) * 0.9 || gap < -p.h() {
                s.push_str("\r\n\r\n");
            } else if s.ends_with('-') {
                s.pop();
            } else {
                s.push(' ');
            }
        }
        last = Some((area, cells));
        s.push_str(&text);
    }
    s
}

fn qr(img: &Image) -> Option<String> {
    if img.w < 21 || img.h < 21 {
        return None;
    }
    let k = (img.w.max(img.h) as f32 / 1600.0).max(1.0);
    let (w, h) = ((img.w as f32 / k) as usize, (img.h as f32 / k) as usize);
    let mut p = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let (sx, sy) = ((x as f32 * k) as usize, (y as f32 * k) as usize);
        let o = (sy * img.w as usize + sx) * 4;
        ((img.px[o] as u32 * 29 + img.px[o + 1] as u32 * 150 + img.px[o + 2] as u32 * 77) >> 8) as u8
    });
    p.detect_grids().into_iter().find_map(|g| g.decode().ok()).map(|x| x.1).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32) -> Line {
        Line::one(text.into(), rect(x, y, text.len() as f32 * 8.0, 16.0))
    }

    #[test]
    fn a_table_is_read_row_by_row() {
        // The engine gives one column after the other.
        let v = [line("Order", 0.0, 0.0), line("#1", 0.0, 30.0), line("#2", 0.0, 60.0), line("Total", 200.0, 1.0), line("5.00", 200.0, 31.0), line("7.50", 200.0, 60.0)];
        assert_eq!(join(&v, true), "Order\tTotal\r\n#1\t5.00\r\n#2\t7.50");
        assert_eq!(join(&v, false), join(&v, true));
    }

    #[test]
    fn icons_are_not_words() {
        for t in ["Copy", "48%", "€9.99", "n/a", "-3%", "7", "(2)", "[x]", "\u{2014}", "Größe", "1)", "a)", "12)", "A)", "<5", ">12", "±1", "x²"] {
            assert!(plain(t), "{t}");
        }
        for t in ["Q))", "-ä-", "[b", "-8-", "@", "Q)", "O)", ")", "<", ">"] {
            assert!(!plain(t), "{t}");
        }
    }

    #[test]
    fn the_other_numbers_decide_about_a_percent_sign() {
        let text = |other: &str| {
            let unclear = format!("48.6{}", refine::UNCLEAR);
            let mut v = [line(&unclear, 0.0, 0.0), line(other, 0.0, 30.0)];
            percents(&mut v);
            v[0].text.clone()
        };
        assert_eq!(text("12%"), "48.6%");
        assert_eq!(text("12.345 and 5%"), "48.696");
        assert_eq!(text("12"), "48.696");
    }

    #[test]
    fn a_long_title_is_not_a_column() {
        let v = [
            line("Region", 0.0, 0.0),
            line("Share of all orders", 70.0, 0.0),
            line("Berlin", 0.0, 34.0),
            line("48.6%", 130.0, 34.0),
            line("25%", 250.0, 34.0),
            line("98%", 350.0, 34.0),
            line("44%", 450.0, 34.0),
            line("Munich", 0.0, 70.0),
            line("12%", 130.0, 70.0),
            line("9%", 250.0, 70.0),
        ];
        assert_eq!(join(&v, true), "Region\tShare of all orders\r\nBerlin\t48.6%\t25%\t98%\t44%\r\nMunich\t12%\t9%");
    }

    #[test]
    fn columns_of_prose_stay_together() {
        let text = "a longer line of normal text here";
        let v: Vec<Line> = (0..8).map(|i| line(&format!("{text} {i}"), (i / 4) as f32 * 400.0, (i % 4) as f32 * 20.0)).collect();
        let t = join(&v, true);
        let order: Vec<char> = t.lines().filter_map(|l| l.chars().last()).collect();
        assert_eq!(order, ['0', '1', '2', '3', '4', '5', '6', '7']);
    }

    #[test]
    fn a_chat_is_not_two_columns() {
        let v: Vec<Line> = (0..12).map(|i| line(&format!("message {i:02}"), if i / 3 % 2 == 0 { 0.0 } else { 300.0 }, i as f32 * 20.0 + (i / 3) as f32 * 10.0)).collect();
        let t = join(&v, true);
        assert!(t.lines().enumerate().all(|(i, l)| l.ends_with(&format!("{i:02}"))), "{t}");
    }

    #[test]
    fn paragraphs_without_line_breaks() {
        let v = [line("One para-", 0.0, 0.0), line("graph", 0.0, 20.0), line("ends.", 0.0, 40.0), line("Next one", 0.0, 90.0)];
        assert_eq!(join(&v, false), "One paragraph ends.\r\n\r\nNext one");
    }

    #[test]
    fn words_with_a_capital_i() {
        let t = fix_words("lt costs 1 ,200 or $9-99/month. l'll add 5 l of ltem 1 (1'm sure, l think) but not ls lbs it•s 3-10");
        assert_eq!(fix_words("a score of 10/0 at 20 oc, 5 of 10/01"), "a score of 10/0 at 20 °C, 5 of 10/01");
        assert_eq!(fix_words("see https]/a.com/x /home/anna and docs #general, http/2"), "see https://a.com/x /home/anna and docs #general, http/2");
        assert_eq!(t, "It costs 1,200 or $9.99/month. I'll add 5 l of Item 1 (I'm sure, I think) but not Is lbs it's 3-10");
    }

    #[test]
    fn the_majority_decides() {
        let run = |words: &[(&str, f32, f32)]| vec![words.iter().map(|w| Word { text: w.0.into(), rect: rect(w.1, 0.0, w.2, 16.0) }).collect::<Vec<_>>()];
        let a = run(&[("Ifyou", 0.0, 40.0), ("go-", 50.0, 20.0)]);
        let b = run(&[("If", 0.0, 12.0), ("you", 16.0, 24.0), ("go.", 50.0, 20.0)]);
        let v = vote(&[a, b.clone(), b]);
        assert_eq!(v.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["If you go."]);
    }

    #[test]
    fn numbers_have_no_letters() {
        assert_eq!(fix_numbers("€58.oo and 1l:3O but not Book 2o or v1.5l0a"), "€58.00 and 11:30 but not Book 2o or v1.5l0a");
    }
}
