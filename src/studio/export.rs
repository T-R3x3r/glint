//! Renders the finished video to a file on a separate thread with its own device.

use super::decode::{Frame, Reader};
use super::player::mix;
use super::project::Project;
use super::scene::{bitmap, motion, placement, Pics, Scene, Source, Tracks};
use crate::capture::stream::{read_texture, texture};
use crate::gfx::*;
use crate::record::audio::to_i16;
use crate::record::encode::{fit_size, Mp4, Spec, RATE, SEC};
use crate::record::gif::GifWriter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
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

/// Returns `None` after a cancel.
pub fn run(src: &Source, p: &Project, tracks: &Tracks, f: Format, to: PathBuf, job: &Arc<Job>) -> Result<Option<Out>, String> {
    let e = |e: windows::core::Error| e.message().to_string();
    let g = Gfx::new().map_err(e)?;
    let c = Canvas::new(&g).map_err(e)?;
    let mut screen = Reader::open(&g, &src.screen).map_err(e)?;
    let mut camera = match (&src.camera, p.camera) {
        (Some(c), true) => Reader::open(&g, c).ok(),
        _ => None,
    };
    let mo = motion(src, p);
    let (w, h) = output_size(src, p, &f);
    let tex = texture(&g, w, h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).map_err(e)?;
    let bmp = c.surface_bitmap(&tex.cast().map_err(e)?, true).map_err(e)?;
    let sound = !f.gif && (tracks.computer.is_some() && p.vol_computer > 0.0 || tracks.mic.is_some() && p.vol_mic > 0.0);
    let total = p.secs();
    let frames = ((total * f.fps as f64).round() as i64).max(1);
    enum Sink {
        Video(Mp4),
        Gif(GifWriter),
    }
    let mut sink = if f.gif {
        Sink::Gif(GifWriter::create(&to, w, h, f.quality as f32 / 100.0)?)
    } else {
        let s = Spec { w, h, fps: f.fps, channels: if sound { 2 } else { 0 }, tracks: 1, quality: f.quality, live: false };
        Sink::Video(Mp4::create(&g, &to, s).map_err(e)?)
    };
    let scene = Scene { src, p, motion: &mo, steps: 16, fine: true };
    let (mut s1, mut s2) = (Last::default(), Last::default());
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
        let s = p.source(t).1;
        let a = screen.at(s).map_err(e)?;
        let b = match &mut camera {
            Some(r) => r.at(s).unwrap_or(None),
            None => None,
        };
        let pics = Pics { screen: s1.get(&c, a), camera: s2.get(&c, b) };
        c.begin(&bmp, 1.0);
        c.clear(Color::BLACK);
        scene.draw(&c, rect(0.0, 0.0, w as f32, h as f32), s, &pics);
        c.end().map_err(e)?;
        if thumb.is_none() {
            thumb = Some(read_texture(&g, &tex, w, h).map_err(e)?);
        }
        match &mut sink {
            Sink::Video(m) => {
                let (ft, fd) = (n * SEC / f.fps as i64, SEC / f.fps as i64);
                m.video(&tex, ft, fd).map_err(e)?;
                // The sound follows the picture closely. The writer waits when one of them is far ahead.
                while sound && heard * SEC / (RATE as i64) < ft + fd && heard < (total * RATE as f64) as i64 {
                    mix(p, tracks, heard, &mut buf);
                    let pcm: Vec<i16> = buf.iter().map(|v| to_i16(*v)).collect();
                    m.audio(0, &pcm, heard * SEC / RATE as i64).map_err(e)?;
                    heard += buf.len() as i64 / 2;
                }
            }
            Sink::Gif(w2) => w2.push(&read_texture(&g, &tex, w, h).map_err(e)?, t)?,
        }
        job.done.store(((n + 1) as f32 / frames as f32).to_bits(), Ordering::Relaxed);
    }
    match sink {
        Sink::Video(m) => m.finish()?,
        Sink::Gif(w) => w.finish(total)?,
    }
    let thumb = thumb.ok_or("The video has no pictures.")?;
    Ok(Some(Out { w, h, secs: total, thumb }))
}
