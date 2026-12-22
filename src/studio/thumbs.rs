//! Small pictures of the video for the timeline. A thread decodes them on its own device.

use super::decode::Reader;
use super::scene::bitmap;
use crate::gfx::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;

/// The height of the pictures in pixels.
const SIDE: f32 = 120.0;
const LIMIT: usize = 800;

#[derive(Default)]
struct State {
    /// The keys are times in milliseconds.
    done: BTreeMap<i64, Image>,
    want: Vec<i64>,
    quit: bool,
}

pub struct Thumbs {
    st: Arc<(Mutex<State>, Condvar)>,
}

impl Thumbs {
    /// `notify` runs on the decoder thread after each new picture.
    pub fn new(path: PathBuf, notify: impl Fn() + Send + 'static) -> Thumbs {
        let st: Arc<(Mutex<State>, Condvar)> = Arc::default();
        let s = st.clone();
        std::thread::spawn(move || {
            crate::util::com_thread();
            if let Err(e) = work(&s, path, notify) {
                crate::log!("timeline pictures: {e}");
            }
        });
        Thumbs { st }
    }

    /// Forgets the open requests. The next calls of `get` make new ones.
    pub fn begin(&self) {
        self.st.0.lock().unwrap().want.clear();
    }

    /// The picture for a time. `span` is the time between two pictures in the timeline. Until the
    /// correct picture is ready, the result is the nearest one.
    pub fn get(&self, t: f64, span: f64) -> Option<Image> {
        // Steps with a power of two let different scales share their pictures.
        let step = (span / 1.5).max(0.03).log2().floor().exp2();
        let key = ((t / step).round() * step * 1000.0) as i64;
        let mut s = self.st.0.lock().unwrap();
        if let Some(i) = s.done.get(&key) {
            return Some(i.clone());
        }
        if !s.want.contains(&key) {
            s.want.push(key);
            self.st.1.notify_all();
        }
        let a = s.done.range(..key).next_back();
        let b = s.done.range(key..).next();
        let near = match (a, b) {
            (Some(a), Some(b)) => Some(if key - a.0 < b.0 - key { a } else { b }),
            (a, b) => a.or(b),
        };
        near.map(|n| n.1.clone())
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.st.0.lock().unwrap().quit = true;
        self.st.1.notify_all();
    }
}

fn work(st: &(Mutex<State>, Condvar), path: PathBuf, notify: impl Fn()) -> windows::core::Result<()> {
    let g = Gfx::new()?;
    let c = Canvas::new(&g)?;
    let mut r = Reader::open(&g, &path)?;
    let h = SIDE.min(r.h as f32).max(2.0);
    let w = (h * r.w as f32 / r.h as f32).clamp(2.0, 480.0).round();
    let mut last = Image::solid(2, 2, rgb(0x2c2c30));
    loop {
        let key = {
            let mut s = st.0.lock().unwrap();
            loop {
                if s.quit {
                    return Ok(());
                }
                if !s.want.is_empty() {
                    break s.want.remove(0);
                }
                s = st.1.wait(s).unwrap();
            }
        };
        if let Ok(Some(f)) = r.at(key as f64 / 1000.0) {
            let img = c.render_image(w as u32, h as u32, |c| {
                if let Some(b) = bitmap(c, &f) {
                    let d = rect(0.0, 0.0, w, h).d2d();
                    unsafe { c.dc.DrawBitmap(&b, Some(&d), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
                }
            });
            last = img.unwrap_or(last);
        }
        {
            let mut s = st.0.lock().unwrap();
            if s.done.len() > LIMIT {
                s.done.clear();
            }
            s.done.insert(key, last.clone());
        }
        notify();
    }
}
