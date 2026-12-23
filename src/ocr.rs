//! Text recognition with the engine of Windows, plus QR codes.

use crate::gfx::{rect, Image, Rect};
use crate::{app, clipboard, settings, toast, util};
use windows::core::{Result, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

mod mono;
mod refine;
mod tiles;

/// One line of text with its position in the image.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
    /// Monospaced text with exact columns. It can have more than one row.
    pub code: bool,
}

/// Recognizes the text in the image and copies it to the clipboard.
pub fn capture(img: Image, scale: f32, breaks: Option<bool>) {
    let keep = crate::shot::SendBox(app::KeepAlive::new());
    let breaks = breaks.unwrap_or(settings::get().ocr_breaks);
    if img.w as u64 * img.h as u64 > 6_000_000 {
        toast::busy("scan-text", "Reading the text…", "A large picture can take some seconds.");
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
                return toast::show("qr-code", "QR code copied to clipboard", &c);
            }
            match text {
                Ok(t) if t.trim().is_empty() => toast::show("scan-text", "No text found", "Select an area that contains text."),
                Ok(t) => {
                    clipboard::copy_text(&t);
                    util::play(util::Sound::Done);
                    toast::show("check", "Text copied to clipboard", &t);
                }
                Err(e) => toast::error("Text recognition is not available", &e.to_string()),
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
#[derive(Clone)]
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
        let read = read(part, &sizes(part)[..if few { 1 } else { 3 }], Some(core))?;
        Ok(read.into_iter().map(|l| Line { rect: l.rect.offset(t.rect.l, t.rect.t), ..l }).collect())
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
    let mut todo: Vec<(Rect, u32)> = unread(img, &found).into_iter().map(|r| (r, 0)).collect();
    while let Some((r, depth)) = todo.pop() {
        let part = cut(img, r);
        let read = read(&part, &sizes(&part), None)?;
        // There are lines that the engine reads only in shorter parts.
        if read.is_empty() && depth < 4 && r.w() > r.h() * 3.0 {
            let x = r.l + gap(&part);
            todo.extend([(Rect { r: x, ..r }, depth + 1), (Rect { l: x, ..r }, depth + 1)]);
        }
        found.extend(read.into_iter().map(|l| Line { rect: l.rect.offset(r.l, r.t), ..l }));
    }
    Ok(found)
}

/// Reads the picture in more than one size. With `core`, only the words inside this area count.
fn read(img: &Image, sizes: &[f32], core: Option<Rect>) -> Result<Vec<Line>> {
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
    fill(img, sizes, &mut raw)?;
    let all: Vec<Vec<_>> = raw.into_iter().map(|r| r.into_iter().map(|l| refine::line(img, l)).collect()).collect();
    Ok(vote(&all))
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
        for hole in holes {
            let letters = |w: &&Word| w.text.chars().filter(|c| c.is_alphabetic()).count();
            let Some(other) = l.iter().max_by_key(letters).filter(|w| letters(w) > 1) else { continue };
            let gap = (a.h() * 0.3).ceil();
            let part = |r: Rect| {
                let r = Rect { l: r.l - 2.0, r: r.r + 2.0, t: a.t - a.h() * 0.2, b: a.b + a.h() * 0.2 };
                let r = r.intersect(&rect(0.0, 0.0, img.w as f32, img.h as f32));
                Rect { l: r.l.floor(), t: r.t.floor(), r: r.r.floor(), b: r.b.floor() }
            };
            let (h, o) = (part(hole), part(other.rect));
            let row = beside(img, &[o, h, o], gap as usize);
            let from = o.w() + gap;
            for (i, k) in sizes.iter().enumerate() {
                let found = start(&row, *k)?()?.into_iter().flatten().map(|w| Word { rect: w.rect.offset(h.l - from, h.t), ..w });
                new.push((i, n, hole, found.filter(|w| (h.l..h.r).contains(&w.rect.center().x)).collect::<Vec<_>>()));
            }
        }
    }
    for (i, n, hole, words) in new {
        let known = runs[i].iter().flatten().any(|w| w.rect.intersects(&hole));
        if known || words.is_empty() {
            continue;
        }
        if i == 0 {
            runs[0][n].extend(words);
            runs[0][n].sort_by(|a, b| a.rect.l.total_cmp(&b.rect.l));
        } else {
            runs[i].push(words);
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

/// Sometimes the engine does not see a line at all. This finds areas that have the form of
/// a line and that no result covers. The engine usually reads them if they are alone.
fn unread(img: &Image, lines: &[Line]) -> Vec<Rect> {
    if lines.is_empty() {
        return vec![];
    }
    let h = median(lines.iter().filter(|l| !l.code).map(|l| l.rect.h())).max(8.0);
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
        if n > 5 && r.h() > h * 0.5 && r.h() < h * 5.0 && r.w() > h * 1.2 {
            found.push(r.inset2(-h * 0.6, -h * 0.4).intersect(&rect(0.0, 0.0, img.w as f32, img.h as f32)));
        }
    }
    found.sort_by(|a, b| b.w().total_cmp(&a.w()));
    found.truncate(6);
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
        for l in run.join()?.Lines()? {
            let mut words = vec![];
            for w in l.Words()? {
                let q = w.BoundingRect()?;
                let rect = rect((q.X - pad as f32) / k, (q.Y - pad as f32) / k, q.Width / k, q.Height / k);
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
        let texts = groups.iter().filter_map(|(_, g)| {
            let text = |i: usize| g.iter().filter(|w| w.0 == i).map(|w| w.1.text.as_str()).collect::<Vec<_>>().join(" ");
            let mut order = vec![text(*own)];
            order.extend((0..runs.len()).filter(|i| i != own).map(text));
            let votes = |t: &String| order.iter().filter(|o| *o == t).count();
            let most = order.iter().map(votes).max().unwrap_or(0);
            order.iter().find(|t| votes(t) == most).cloned().filter(|t| !t.is_empty())
        });
        let text = texts.collect::<Vec<_>>().join(" ");
        Line { text: fix_words(&fix_numbers(&text)), rect: *a, code: false }
    };
    base.iter().map(line).filter(|l| !l.text.is_empty()).collect()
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
        // An address has no spaces: "https://example.com/?id=1 &ref=2".
        let link = |p: &String| p.contains("://") && (w.len() > 1 && w.starts_with(['&', '=', '?', '#', '/']) || p.contains('?') && p.ends_with(['=', '&']));
        let n = out.len();
        if n > 1 && w.starts_with('&') && w.contains('=') && out[n - 2].contains("://") && out[n - 2].contains('?') && out[n - 1].len() < 4 {
            let part = out.pop().unwrap_or_default();
            out[n - 2].push_str(&part);
        }
        if let Some(p) = out.last_mut().filter(|p| link(p)) {
            p.push_str(w);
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
    // The percent sign can become "0/0".
    if let Some((n, end)) = w.split_once("0/0") {
        if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b',') && !end.starts_with(char::is_alphanumeric) {
            return format!("{n}%{end}");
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
        if a.len() < 3 || b.len() < 3 {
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
                text.push(if l.rect.l - area.r > l.rect.h() * 1.2 { '\t' } else { ' ' });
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
        Line { text: text.into(), rect: rect(x, y, text.len() as f32 * 8.0, 16.0), code: false }
    }

    #[test]
    fn a_table_is_read_row_by_row() {
        // The engine gives one column after the other.
        let v = [line("Order", 0.0, 0.0), line("#1", 0.0, 30.0), line("#2", 0.0, 60.0), line("Total", 200.0, 1.0), line("5.00", 200.0, 31.0), line("7.50", 200.0, 60.0)];
        assert_eq!(join(&v, true), "Order\tTotal\r\n#1\t5.00\r\n#2\t7.50");
        assert_eq!(join(&v, false), join(&v, true));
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
        assert_eq!(fix_words("70/0 of 1000/0, 2.50/0 at 20 oc, 5 of 10/01"), "7% of 100%, 2.5% at 20 °C, 5 of 10/01");
        assert_eq!(fix_words("see https://a.com/?id =8Zq 1 &ref= mail & more"), "see https://a.com/?id=8Zq1&ref=mail & more");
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
