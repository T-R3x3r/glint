//! Renders the finished video to a file on a separate thread with its own device.

use super::decode::{Frame, Reader};
use super::player::mix;
use super::project::Project;
use super::motion::Motion;
use super::scene::{bitmap, motion, placement, Pics, Scene, Source, Tracks};
use crate::capture::stream::{read_texture, texture};
use crate::gfx::*;
use crate::record::audio::to_i16;
use crate::record::encode::{fit_size, Mp4, Spec, RATE, SEC};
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
    fit_size(pl.w, pl.h, f.height)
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

/// Returns `None` after a cancel.
pub fn run(src: &Source, p: &Project, tracks: &Tracks, f: Format, to: PathBuf, job: &Arc<Job>) -> Result<Option<Out>, String> {
    let mut st = Stage::new(src, p, &f).map_err(text)?;
    let (w, h) = (st.w, st.h);
    let sound = !f.gif && (tracks.computer.is_some() && p.vol_computer > 0.0 || tracks.mic.is_some() && p.vol_mic > 0.0);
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
    let thumb = thumb.ok_or("The video has no pictures.")?;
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

/// The most pictures that one part of the measurement contains.
const PART: i64 = 4;

/// Measures the size of a GIF. A short video is measured completely. In a long video, short
/// parts from all positions give the mean size of a picture. `changed` runs after each result.
pub fn gif_size(src: &Source, p: &Project, f: Format, job: &SizeJob, changed: impl Fn()) -> Result<(), String> {
    let started = Instant::now();
    let mut st = Stage::new(src, p, &f).map_err(text)?;
    let count = Counter::default();
    let mut w = GifWriter::new(count.clone(), st.w, st.h, f.quality as f32 / 100.0)?;
    let at = |n: i64| n as f64 / f.fps as f64;
    let frames = frame_count(p, &f);
    st.draw(0.0).map_err(text)?;
    w.push(&st.read().map_err(text)?, 0.0)?;
    w.flush(at(1))?;
    let first = count.0.get();
    let parts = ((frames - 1) as u64).div_ceil(PART as u64) as usize;
    let (mut bytes, mut seen) = (0, 0);
    for (i, k) in spread(parts).enumerate() {
        let a = k as i64 * PART;
        let b = (a + PART).min(frames - 1);
        st.draw(at(a)).map_err(text)?;
        w.jump(&st.read().map_err(text)?, at(a));
        let before = count.0.get();
        for n in a + 1..=b {
            if job.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            st.draw(at(n)).map_err(text)?;
            w.push(&st.read().map_err(text)?, at(n))?;
        }
        w.flush(at(b + 1))?;
        bytes += count.0.get() - before;
        seen += b - a;
        if i >= 7 || i + 1 == parts {
            job.bytes.store(first + (bytes as f64 * (frames - 1) as f64 / seen as f64) as u64, Ordering::Relaxed);
            changed();
        }
        if started.elapsed().as_secs_f32() > 6.0 && i >= 7 {
            break;
        }
    }
    if parts == 0 {
        job.bytes.store(first, Ordering::Relaxed);
        changed();
    }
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
