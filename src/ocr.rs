//! Text recognition with the engine of Windows, plus QR codes.

use crate::gfx::Image;
use crate::{app, clipboard, settings, toast, util};
use windows::core::{Result, HSTRING};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

/// One line of text with its position in the image.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub rect: crate::gfx::Rect,
}

/// Recognizes the text in the image and copies it to the clipboard.
pub fn capture(img: Image, scale: f32, breaks: Option<bool>) {
    let keep = crate::shot::SendBox(app::KeepAlive::new());
    let breaks = breaks.unwrap_or(settings::get().ocr_breaks);
    std::thread::spawn(move || {
        util::com_thread();
        let code = qr(&img);
        let text = if code.is_none() { lines(&img, scale).map(|l| join(&l, breaks)) } else { Ok(String::new()) };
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

pub fn lines(img: &Image, scale: f32) -> Result<Vec<Line>> {
    let e = engine()?;
    let max = OcrEngine::MaxImageDimension()? as f32;
    // The engine is most exact when the text has about three times its size at 100 %.
    let want = (3.0 / scale.max(0.5)).clamp(1.0, 3.0);
    let side = img.w.max(img.h) as f32;
    let k = f32::min(want, max / side).min(6000.0 / side).max(0.05);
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
    let r = e.RecognizeAsync(&bmp)?.join()?;
    let mut out = vec![];
    for l in r.Lines()? {
        let mut b: Option<crate::gfx::Rect> = None;
        for w in l.Words()? {
            let q = w.BoundingRect()?;
            let q = crate::gfx::rect((q.X - pad as f32) / k, (q.Y - pad as f32) / k, q.Width / k, q.Height / k);
            b = Some(b.map_or(q, |b| b.union(&q)));
        }
        if let Some(rect) = b {
            out.push(Line { text: fix_numbers(&l.Text()?.to_string()), rect });
        }
    }
    Ok(out)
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

type Row = Vec<Line>;

/// Puts the lines into the order in which a person reads them. The engine returns the
/// columns of a table one after the other, but a table must be read row by row.
fn reading_order(mut lines: Vec<Line>, out: &mut Vec<Row>) {
    if lines.is_empty() {
        return;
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
        (long(&a) && long(&b)) || shared < 0.6
    })
}

/// Joins lines to a text. A tab separates the cells of a table, thus spreadsheets can use
/// it. Without line breaks, only a larger gap starts a new paragraph.
pub fn join(lines: &[Line], breaks: bool) -> String {
    let mut rows = vec![];
    reading_order(lines.to_vec(), &mut rows);
    let mut s = String::new();
    let mut last: Option<(crate::gfx::Rect, bool)> = None;
    for r in &rows {
        let mut text = String::new();
        let mut area = r[0].rect;
        for (i, l) in r.iter().enumerate() {
            if i > 0 {
                text.push(if l.rect.l - area.r > l.rect.h() * 1.2 { '\t' } else { ' ' });
            }
            area = area.union(&l.rect);
            text.push_str(l.text.trim());
        }
        let cells = text.contains('\t');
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
    use crate::gfx::rect;

    fn line(text: &str, x: f32, y: f32) -> Line {
        Line { text: text.into(), rect: rect(x, y, text.len() as f32 * 8.0, 16.0) }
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
    fn paragraphs_without_line_breaks() {
        let v = [line("One para-", 0.0, 0.0), line("graph", 0.0, 20.0), line("ends.", 0.0, 40.0), line("Next one", 0.0, 90.0)];
        assert_eq!(join(&v, false), "One paragraph ends.\r\n\r\nNext one");
    }

    #[test]
    fn numbers_have_no_letters() {
        assert_eq!(fix_numbers("€58.oo and 1l:3O but not Book 2o or v1.5l0a"), "€58.00 and 11:30 but not Book 2o or v1.5l0a");
    }
}
