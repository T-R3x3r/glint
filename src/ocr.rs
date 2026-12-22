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
    // The engine reads small text better in a larger picture.
    let want = if scale < 1.5 { 2.0 } else { 1.0 };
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
            out.push(Line { text: l.Text()?.to_string(), rect });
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

/// Joins lines to a text. Without line breaks, only a larger gap starts a new paragraph.
pub fn join(lines: &[Line], breaks: bool) -> String {
    let mut s = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            let p = &lines[i - 1];
            let same_row = (l.rect.center().y - p.rect.center().y).abs() < p.rect.h() * 0.4 && l.rect.l > p.rect.r;
            let gap = l.rect.t - p.rect.b;
            let new_block = gap > p.rect.h().max(l.rect.h()) * 0.9 || gap < -p.rect.h();
            if same_row {
                s.push(' ');
            } else if new_block {
                s.push_str(if breaks { "\r\n" } else { "\r\n\r\n" });
            } else if breaks {
                s.push_str("\r\n");
            } else if s.ends_with('-') {
                s.pop();
            } else {
                s.push(' ');
            }
        }
        s.push_str(l.text.trim());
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
