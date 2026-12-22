//! Plays a finished video or GIF for the large preview.

use super::decode::Pcm;
use super::export::Last;
use super::player::Player;
use super::project::{Clip, Project};
use super::scene::Tracks;
use crate::gfx::*;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;

type After = (gif::DisposalMethod, [usize; 4], Option<Vec<u8>>);

/// The complete pictures of a GIF file, one after the other.
pub struct Pages {
    d: gif::Decoder<BufReader<File>>,
    pub w: usize,
    pub h: usize,
    px: Vec<u8>,
    /// What happens with the last picture before the next one.
    after: Option<After>,
}
impl Pages {
    pub fn open(p: &Path) -> Result<Pages, String> {
        let mut o = gif::DecodeOptions::new();
        o.set_color_output(gif::ColorOutput::RGBA);
        let file = File::open(p).map_err(|e| e.to_string())?;
        let d = o.read_info(BufReader::new(file)).map_err(|e| e.to_string())?;
        let (w, h) = (d.width() as usize, d.height() as usize);
        Ok(Pages { d, w, h, px: vec![0; w * h * 4], after: None })
    }
    /// The next picture and its time in hundredths of a second.
    pub fn next(&mut self) -> Result<Option<(Image, u32)>, String> {
        let (w, h) = (self.w, self.h);
        match self.after.take() {
            Some((gif::DisposalMethod::Background, [l, t, r, b], _)) => {
                for y in t..b.min(h) {
                    self.px[(y * w + l.min(w)) * 4..(y * w + r.min(w)) * 4].fill(0);
                }
            }
            Some((_, _, Some(before))) => self.px = before,
            _ => {}
        }
        let Some(f) = self.d.read_next_frame().map_err(|e| e.to_string())? else { return Ok(None) };
        let before = (f.dispose == gif::DisposalMethod::Previous).then(|| self.px.clone());
        let (fw, fh, l, t) = (f.width as usize, f.height as usize, f.left as usize, f.top as usize);
        for y in 0..fh.min(h.saturating_sub(t)) {
            for x in 0..fw.min(w.saturating_sub(l)) {
                let s = &f.buffer[(y * fw + x) * 4..][..4];
                if s[3] > 0 {
                    self.px[((y + t) * w + x + l) * 4..][..4].copy_from_slice(&[s[2], s[1], s[0], 255]);
                }
            }
        }
        self.after = Some((f.dispose, [l, t, l + fw, t + fh], before));
        // Viewers use a tenth of a second for very short delays.
        let delay = if f.delay < 2 { 10 } else { f.delay as u32 };
        Ok(Some((Image::new(w as u32, h as u32, self.px.clone()), delay)))
    }
}

/// Repeats a GIF on a thread until the end of this value.
struct Loop {
    now: Arc<Mutex<Option<Image>>>,
    quit: Arc<AtomicBool>,
}
impl Loop {
    fn new(p: PathBuf, notify: impl Fn() + Send + 'static) -> Loop {
        let l = Loop { now: Default::default(), quit: Default::default() };
        let (now, quit) = (l.now.clone(), l.quit.clone());
        std::thread::spawn(move || {
            let run = || -> Result<(), String> {
                loop {
                    let mut pages = Pages::open(&p)?;
                    let (mut end, mut count) = (Instant::now(), 0);
                    while let Some((img, delay)) = pages.next()? {
                        *now.lock().unwrap() = Some(img);
                        notify();
                        count += 1;
                        end += Duration::from_millis(delay as u64 * 10);
                        while let Some(rest) = end.checked_duration_since(Instant::now()) {
                            if quit.load(Ordering::Relaxed) {
                                return Ok(());
                            }
                            std::thread::sleep(rest.min(Duration::from_millis(50)));
                        }
                    }
                    if count < 2 || quit.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                }
            };
            if let Err(e) = run() {
                crate::log!("GIF preview: {e}");
            }
        });
        l
    }
}
impl Drop for Loop {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
    }
}

enum Kind {
    Video(Player, Last),
    Gif(Loop),
}

/// A video with a transport, or a GIF that repeats.
pub struct Film {
    /// The first picture. It is visible until the player is ready.
    first: Image,
    pub secs: f64,
    kind: Kind,
}

impl Film {
    /// `first` and `secs` come from `first_picture`. `notify` runs on another thread after
    /// each new picture.
    pub fn new(p: &Path, first: Image, secs: f64, notify: impl Fn() + Send + 'static) -> Film {
        let kind = if super::is_gif(p) {
            Kind::Gif(Loop::new(p.to_path_buf(), notify))
        } else {
            let project = Project { clips: vec![Clip { a: 0.0, b: secs }], ..Default::default() };
            let player = Player::new(p.to_path_buf(), None, project, notify);
            player.play();
            Kind::Video(player, Last::default())
        };
        Film { first, secs, kind }
    }
    pub fn player(&self) -> Option<&Player> {
        match &self.kind {
            Kind::Video(p, _) => Some(p),
            Kind::Gif(_) => None,
        }
    }
    pub fn draw(&mut self, c: &Canvas, r: Rect) {
        match &mut self.kind {
            Kind::Video(p, last) => match last.get(c, p.frames().0) {
                Some(b) => unsafe { c.dc.DrawBitmap(b, Some(&r.d2d()), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) },
                None => c.image(&self.first, r, 1.0),
            },
            Kind::Gif(l) => c.image(l.now.lock().unwrap().as_ref().unwrap_or(&self.first), r, 1.0),
        }
    }
}

/// The sound of a video file. This can take some seconds for a long video.
pub fn sound(p: &Path) -> Tracks {
    let open = |n: usize| Pcm::decode(p, n).ok().flatten().map(Arc::new);
    Tracks { computer: open(0), mic: open(1) }
}
