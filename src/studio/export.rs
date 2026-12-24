//! Renders the finished video to a file on a separate thread with its own device.

use super::decode::{Frame, Reader};
use super::player::mix;
use super::project::Project;
use super::motion::Motion;
use super::scene::{bitmap, motion, placement, Pics, Scene, Source, Tracks};
use crate::capture::stream::{read_texture, texture};
use crate::gfx::*;
use crate::lang::tr;
use crate::record::audio::to_i16;
use crate::record::encode::{fit, fit_size, Mp4, Spec, AAC_RATE, RATE, SEC};
use crate::record::gif::GifWriter;
use std::cell::Cell;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Direct3D11::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Format {
    pub gif: bool,
    /// The short side of the output. Zero keeps the size of the source.
    pub height: u32,
    pub fps: u32,
    /// 0 to 100.
    pub quality: u32,
}

/// The size of the output for a format.
pub fn output_size(src: &Source, p: &Project, f: &Format) -> (u32, u32) {
    let pl = placement(src, p);
    // A GIF has no limit for the pictures in a second.
    fit_size(pl.w, pl.h, f.height, if f.gif { 1 } else { f.fps })
}

/// Whether the encoder accepts more than 60 pictures in a second for the video.
pub fn fast(src: &Source, p: &Project, height: u32) -> bool {
    let pl = placement(src, p);
    fit(pl.w, pl.h, height, 120).2 > 60
}

/// The progress of a running export.
#[derive(Default)]
pub struct Job {
    done: AtomicU32,
    pub cancel: AtomicBool,
}
impl Job {
    pub fn progress(&self) -> f32 {
        f32::from_bits(self.done.load(Ordering::Relaxed))
    }
}

pub struct Out {
    pub w: u32,
    pub h: u32,
    pub secs: f64,
    pub thumb: Image,
}

/// Keeps the GPU bitmap of the last picture.
#[derive(Default)]
pub struct Last(Option<(f64, ID2D1Bitmap1)>);
impl Last {
    pub fn get(&mut self, c: &Canvas, f: Option<Frame>) -> Option<&ID2D1Bitmap1> {
        if let Some(f) = f {
            if self.0.as_ref().is_none_or(|l| l.0 != f.time) {
                self.0 = bitmap(c, &f).map(|b| (f.time, b));
            }
        }
        self.0.as_ref().map(|l| &l.1)
    }
}

/// Draws the finished pictures of a video on its own device.
struct Stage<'a> {
    src: &'a Source,
    p: &'a Project,
    motion: Motion,
    g: Gfx,
    c: Canvas,
    screen: Reader,
    camera: Option<Reader>,
    tex: ID3D11Texture2D,
    bmp: ID2D1Bitmap1,
    w: u32,
    h: u32,
    last: (Last, Last),
}
impl<'a> Stage<'a> {
    fn new(src: &'a Source, p: &'a Project, f: &Format) -> windows::core::Result<Stage<'a>> {
        let g = Gfx::new()?;
        let c = Canvas::new(&g)?;
        let screen = Reader::open(&g, &src.screen)?;
        let camera = match (&src.camera, p.camera) {
            (Some(c), true) => Reader::open(&g, c).ok(),
            _ => None,
        };
        let (w, h) = output_size(src, p, f);
        let tex = texture(&g, w, h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)?;
        let bmp = c.surface_bitmap(&tex.cast()?, true)?;
        Ok(Stage { src, p, motion: motion(src, p), g, c, screen, camera, tex, bmp, w, h, last: Default::default() })
    }
    /// Draws the picture of the time `t` in the finished video.
    fn draw(&mut self, t: f64) -> windows::core::Result<()> {
        let s = self.p.source(t).1;
        let a = self.screen.at(s)?;
        let b = self.camera.as_mut().and_then(|r| r.at(s).unwrap_or(None));
        let c = &self.c;
        let pics = Pics { screen: self.last.0.get(c, a), camera: self.last.1.get(c, b) };
        let scene = Scene { src: self.src, p: self.p, motion: &self.motion, steps: 16, fine: true };
        c.begin(&self.bmp, 1.0);
        c.clear(Color::BLACK);
        scene.draw(c, rect(0.0, 0.0, self.w as f32, self.h as f32), s, &pics);
        c.end()
    }
    fn read(&self) -> windows::core::Result<Image> {
        read_texture(&self.g, &self.tex, self.w, self.h)
    }
}

fn text(e: windows::core::Error) -> String {
    e.message().to_string()
}
fn frame_count(p: &Project, f: &Format) -> i64 {
    ((p.secs() * f.fps as f64).round() as i64).max(1)
}

fn has_sound(p: &Project, tracks: &Tracks) -> bool {
    tracks.computer.is_some() && p.vol_computer > 0.0 || tracks.mic.is_some() && p.vol_mic > 0.0
}

/// Returns `None` after a cancel.
pub fn run(src: &Source, p: &Project, tracks: &Tracks, f: Format, to: PathBuf, job: &Arc<Job>) -> Result<Option<Out>, String> {
    let mut st = Stage::new(src, p, &f).map_err(text)?;
    let (w, h) = (st.w, st.h);
    let sound = !f.gif && has_sound(p, tracks);
    let total = p.secs();
    let frames = frame_count(p, &f);
    enum Sink {
        Video(Mp4),
        Gif(GifWriter<BufWriter<File>>),
    }
    let mut sink = if f.gif {
        Sink::Gif(GifWriter::create(&to, w, h, f.quality as f32 / 100.0)?)
    } else {
        let s = Spec { w, h, fps: f.fps, channels: if sound { 2 } else { 0 }, tracks: 1, quality: f.quality, live: false };
        Sink::Video(Mp4::create(&st.g, &to, s).map_err(text)?)
    };
    let mut thumb = None;
    let mut heard = 0i64;
    let mut buf = vec![0.0f32; RATE as usize / 50 * 2];
    for n in 0..frames {
        if job.cancel.load(Ordering::Relaxed) {
            drop(sink);
            let _ = std::fs::remove_file(&to);
            return Ok(None);
        }
        let t = n as f64 / f.fps as f64;
        st.draw(t).map_err(text)?;
        if thumb.is_none() {
            thumb = Some(st.read().map_err(text)?);
        }
        match &mut sink {
            Sink::Video(m) => {
                let (ft, fd) = (n * SEC / f.fps as i64, SEC / f.fps as i64);
                m.video(&st.tex, ft, fd).map_err(text)?;
                // The sound follows the picture closely. The writer waits when one of them is far ahead.
                while sound && heard * SEC / (RATE as i64) < ft + fd && heard < (total * RATE as f64) as i64 {
                    mix(p, tracks, heard, &mut buf);
                    let pcm: Vec<i16> = buf.iter().map(|v| to_i16(*v)).collect();
                    m.audio(0, &pcm, heard * SEC / RATE as i64).map_err(text)?;
                    heard += buf.len() as i64 / 2;
                }
            }
            Sink::Gif(g) => g.push(&st.read().map_err(text)?, t)?,
        }
        job.done.store(((n + 1) as f32 / frames as f32).to_bits(), Ordering::Relaxed);
    }
    match sink {
        Sink::Video(m) => m.finish()?,
        Sink::Gif(g) => g.finish(total)?,
    }
    let thumb = thumb.ok_or(tr("The video has no pictures."))?;
    Ok(Some(Out { w, h, secs: total, thumb }))
}

/// A running measurement of a file size.
#[derive(Default)]
pub struct SizeJob {
    /// The size that the finished file will probably have. Zero means that it is not known.
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
}

/// Counts the bytes and keeps nothing.
#[derive(Clone, Default)]
struct Counter(Rc<Cell<u64>>);
impl Write for Counter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.set(self.0.get() + b.len() as u64);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Measures the size of a finished file with the real encoder. A short video is measured
/// completely. In a long video, parts from all positions give the mean size of a picture.
/// `changed` runs after each result, and later results are more exact.
pub fn size(src: &Source, p: &Project, tracks: &Tracks, f: Format, job: &SizeJob, changed: impl Fn()) -> Result<(), String> {
    let mut st = Stage::new(src, p, &f).map_err(text)?;
    let tell = |n: f64| {
        job.bytes.store((n as u64).max(1), Ordering::Relaxed);
        changed();
    };
    if f.gif {
        gif_size(&mut st, p, f, job, tell)
    } else {
        let sound = if has_sound(p, tracks) { p.secs() * AAC_RATE as f64 } else { 0.0 };
        video_size(&mut st, p, f, job, |n| tell(n + sound))
    }
}

/// The time in seconds that a measurement can take.
const PATIENCE: f64 = 9.0;

/// Each part has the length of one second, because the encoder starts again with a complete
/// picture after this time.
fn video_size(st: &mut Stage, p: &Project, f: Format, job: &SizeJob, tell: impl Fn(f64)) -> Result<(), String> {
    let (frames, one) = (frame_count(p, &f), f.fps as i64);
    let all: Vec<i64> = spread((frames as u64).div_ceil(one as u64) as usize).map(|k| k as i64).collect();
    let (mut bytes, mut seen, mut from, mut count) = (0u64, 0i64, 0, 4);
    while from < all.len() {
        let started = Instant::now();
        let mut parts = all[from..(from + count).min(all.len())].to_vec();
        parts.sort();
        let path = crate::util::temp_file("mp4");
        let s = Spec { w: st.w, h: st.h, fps: f.fps, channels: 0, tracks: 1, quality: f.quality, live: false };
        let mut m = Mp4::create(&st.g, &path, s).map_err(text)?;
        let mut n = 0;
        for i in parts.iter().flat_map(|k| k * one..((k + 1) * one).min(frames)) {
            if job.cancel.load(Ordering::Relaxed) {
                drop(m);
                let _ = std::fs::remove_file(&path);
                return Ok(());
            }
            st.draw(i as f64 / f.fps as f64).map_err(text)?;
            m.video(&st.tex, n * SEC / one, SEC / one).map_err(text)?;
            n += 1;
        }
        // The index of the file needs some bytes for each picture.
        bytes += m.sizes()?.iter().map(|b| *b as u64 + 4).sum::<u64>();
        seen += n;
        tell(2000.0 + bytes as f64 * frames as f64 / seen as f64);
        from += parts.len();
        if count > 4 {
            break;
        }
        let speed = started.elapsed().as_secs_f64() / parts.len() as f64;
        count = ((PATIENCE / speed) as usize).max(5);
    }
    Ok(())
}

fn gif_size(st: &mut Stage, p: &Project, f: Format, job: &SizeJob, tell: impl Fn(f64)) -> Result<(), String> {
    /// The pictures of one part. The first pictures are not counted, because the content of
    /// a picture depends on the pictures before it.
    const PART: i64 = 5;
    const BEFORE: i64 = 4;
    let started = Instant::now();
    let quality = f.quality as f32 / 100.0;
    let at = |n: i64| n as f64 / f.fps as f64;
    let frames = frame_count(p, &f);
    let count = Counter::default();
    let mut w = GifWriter::new(count.clone(), st.w, st.h, quality)?;
    st.draw(0.0).map_err(text)?;
    w.push(&st.read().map_err(text)?, 0.0)?;
    w.flush(at(1))?;
    let first = count.0.get();
    let parts = ((frames - 1) as u64).div_ceil(PART as u64) as usize;
    let (mut bytes, mut seen, mut drawn) = (0, 0, 0);
    for (i, k) in spread(parts).enumerate() {
        let a = k as i64 * PART + 1;
        let b = (a + PART).min(frames);
        let from = (a - 1 - BEFORE).max(0);
        st.draw(at(from)).map_err(text)?;
        w.jump(&st.read().map_err(text)?, at(from));
        let mut before = count.0.get();
        for n in from + 1..b {
            if job.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            if n == a {
                w.flush(at(a))?;
                before = count.0.get();
            }
            st.draw(at(n)).map_err(text)?;
            w.push(&st.read().map_err(text)?, at(n))?;
        }
        w.flush(at(b))?;
        bytes += count.0.get() - before;
        seen += b - a;
        drawn += b - from;
        if i >= 7 || i + 1 == parts {
            tell(first as f64 + bytes as f64 * (frames - 1) as f64 / seen as f64);
            let used = started.elapsed().as_secs_f64();
            // A complete run gives the exact size, if there is enough time for it.
            if used / drawn as f64 * frames as f64 * 0.8 < PATIENCE {
                break;
            }
            if used > PATIENCE {
                return Ok(());
            }
        }
    }
    let count = Counter::default();
    let mut w = GifWriter::new(count.clone(), st.w, st.h, quality)?;
    for n in 0..frames {
        if job.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        st.draw(at(n)).map_err(text)?;
        w.push(&st.read().map_err(text)?, at(n))?;
    }
    w.finish(p.secs())?;
    tell(count.0.get() as f64);
    Ok(())
}

/// All numbers below `n` in an order in which each start of the list covers the range evenly.
fn spread(n: usize) -> impl Iterator<Item = usize> {
    let bits = n.next_power_of_two().trailing_zeros();
    (0..1usize << bits).map(move |i| if bits == 0 { 0 } else { i.reverse_bits() >> (usize::BITS - bits) }).filter(move |i| *i < n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_covers_all_numbers() {
        for n in [0, 1, 2, 3, 8, 21] {
            let mut v: Vec<usize> = spread(n).collect();
            if n == 21 {
                assert!(v[..4].iter().any(|i| *i < 7) && v[..4].iter().any(|i| *i > 14));
            }
            v.sort();
            assert_eq!(v, (0..n).collect::<Vec<_>>());
        }
    }
}
