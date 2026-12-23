//! Playback of the preview: one thread decodes pictures and one thread plays the sound.

use super::decode::{Frame, Reader};
use super::project::{Clip, Project};
use super::scene::Tracks;
use crate::gfx::*;
use crate::record::audio::{soft_clip, stereo_float};
use crate::record::encode::RATE;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// Mixes the sound of the finished video. `from` is a sample number of the timeline.
pub fn mix(p: &Project, tr: &Tracks, from: i64, out: &mut [f32]) {
    out.fill(0.0);
    let rate = RATE as f64;
    let n = (out.len() / 2) as i64;
    let mut start = 0i64;
    let at = |t: f64| (t * rate).round() as i64;
    for (k, c) in p.clips.iter().enumerate() {
        let (a, len) = (at(c.a), at(c.b) - at(c.a));
        // The sound continues without a change where nothing was removed.
        let joined = |n: Option<&Clip>, edge: f64, f: fn(&Clip) -> f64| n.is_some_and(|n| at(f(n)) == at(edge));
        let before = c.a <= 0.0 || joined(k.checked_sub(1).and_then(|k| p.clips.get(k)), c.a, |n| n.b);
        let after = joined(p.clips.get(k + 1), c.b, |n| n.a);
        let (x, y) = (from.max(start), (from + n).min(start + len));
        if x < y {
            let part = &mut out[((x - from) * 2) as usize..((y - from) * 2) as usize];
            for (t, v) in [(&tr.computer, p.vol_computer), (&tr.mic, p.vol_mic)] {
                if let (Some(t), true) = (t, v > 0.0) {
                    t.add(a + x - start, part, v);
                }
            }
            // A short fade prevents a click sound at each cut.
            const F: i64 = RATE as i64 / 250;
            for (i, s) in part.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let i = x - start + i as i64;
                let e = if before { F } else { i }.min(if after { F } else { len - 1 - i });
                if e < F {
                    let k = e as f32 / F as f32;
                    s[0] *= k;
                    s[1] *= k;
                }
            }
        }
        start += len;
    }
}

struct State {
    project: Project,
    tracks: Tracks,
    /// The time of the playback start, or `None` while it is paused.
    since: Option<Instant>,
    /// The timeline position at that moment, or the current one.
    pos: f64,
    /// Changes with every jump.
    serial: u64,
    quit: bool,
}

impl State {
    fn now(&self) -> f64 {
        let t = self.pos + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64());
        t.min(self.project.secs())
    }
}

#[derive(Default)]
struct Shown {
    screen: Option<Frame>,
    camera: Option<Frame>,
}

pub struct Player {
    st: Arc<(Mutex<State>, Condvar)>,
    shown: Arc<Mutex<Shown>>,
    pub failed: Arc<AtomicBool>,
}

impl Player {
    /// `notify` runs on the decoder thread after each new picture.
    pub fn new(screen: PathBuf, camera: Option<PathBuf>, project: Project, notify: impl Fn() + Send + 'static) -> Player {
        let st = State { project, tracks: Tracks::default(), since: None, pos: 0.0, serial: 1, quit: false };
        let st = Arc::new((Mutex::new(st), Condvar::new()));
        let shown = Arc::new(Mutex::new(Shown::default()));
        let failed = Arc::new(AtomicBool::new(false));
        let (s, sh, f) = (st.clone(), shown.clone(), failed.clone());
        std::thread::spawn(move || {
            crate::util::com_thread();
            if let Err(e) = decode(&s, &sh, screen, camera, notify) {
                crate::log!("video preview: {e}");
                f.store(true, Ordering::Relaxed);
            }
        });
        if !crate::testing::headless() {
            let s = st.clone();
            std::thread::spawn(move || {
                crate::util::com_thread();
                play_sound(&s);
            });
        }
        Player { st, shown, failed }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let r = f(&mut self.st.0.lock().unwrap());
        self.st.1.notify_all();
        r
    }
    pub fn playing(&self) -> bool {
        self.st.0.lock().unwrap().since.is_some()
    }
    pub fn pos(&self) -> f64 {
        self.st.0.lock().unwrap().now()
    }
    pub fn play(&self) {
        self.with(|s| {
            if s.pos >= s.project.secs() - 0.03 {
                s.pos = 0.0;
            }
            s.since = Some(Instant::now());
            s.serial += 1;
        });
    }
    pub fn pause(&self) {
        self.with(|s| {
            s.pos = s.now();
            s.since = None;
            s.serial += 1;
        });
    }
    pub fn seek(&self, t: f64) {
        self.with(|s| {
            s.pos = t.clamp(0.0, s.project.secs());
            if s.since.is_some() {
                s.since = Some(Instant::now());
            }
            s.serial += 1;
        });
    }
    pub fn set_project(&self, p: &Project) {
        self.with(|s| {
            let cut = s.project.clips != p.clips;
            s.project = p.clone();
            if cut {
                s.pos = s.pos.min(p.secs());
                s.serial += 1;
            }
        });
    }
    pub fn set_tracks(&self, t: Tracks) {
        self.with(|s| s.tracks = t);
    }
    /// The newest pictures of the screen and of the camera.
    pub fn frames(&self) -> (Option<Frame>, Option<Frame>) {
        let s = self.shown.lock().unwrap();
        (s.screen.clone(), s.camera.clone())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.with(|s| s.quit = true);
    }
}

fn decode(
    st: &(Mutex<State>, Condvar),
    shown: &Mutex<Shown>,
    screen: PathBuf,
    camera: Option<PathBuf>,
    notify: impl Fn(),
) -> Result<()> {
    let g = gfx();
    let mut r = Reader::open(g, &screen)?;
    let mut cam = camera.and_then(|c| Reader::open(g, &c).ok());
    let mut last = -1.0f64;
    loop {
        let s = {
            let mut s = st.0.lock().unwrap();
            loop {
                if s.quit {
                    return Ok(());
                }
                let src = s.project.source(s.now()).1;
                if s.since.is_some() || (src - last).abs() > 1e-6 {
                    if s.since.is_some() && s.now() >= s.project.secs() {
                        // The end was reached.
                        s.pos = s.project.secs();
                        s.since = None;
                        s.serial += 1;
                    }
                    break src;
                }
                s = st.1.wait(s).unwrap();
            }
        };
        last = s;
        let f = match r.at(s) {
            Ok(f) => f,
            Err(e) => {
                // The last picture stays visible. The next position gets a new attempt.
                crate::log!("decode at {s:.2}: {e}");
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        let k = match &mut cam {
            Some(c) => c.at(s).unwrap_or(None),
            None => None,
        };
        let new = {
            let mut sh = shown.lock().unwrap();
            let same = |a: &Option<Frame>, b: &Option<Frame>| a.as_ref().map(|f| f.time) == b.as_ref().map(|f| f.time);
            let new = !same(&sh.screen, &f) || !same(&sh.camera, &k);
            sh.screen = f;
            sh.camera = k;
            new
        };
        if new {
            notify();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn play_sound(st: &(Mutex<State>, Condvar)) {
    loop {
        {
            let mut s = st.0.lock().unwrap();
            while s.since.is_none() && !s.quit {
                s = st.1.wait(s).unwrap();
            }
            if s.quit {
                return;
            }
            if s.tracks.computer.is_none() && s.tracks.mic.is_none() {
                drop(s);
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        }
        if let Err(e) = session(st) {
            crate::log!("sound output: {e}");
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Plays until the next pause, jump or change of the device.
fn session(st: &(Mutex<State>, Condvar)) -> Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = stereo_float();
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 800_000, 0, &fmt as *const _ as _, None)?;
        let size = client.GetBufferSize()?;
        let out: IAudioRenderClient = client.GetService()?;
        let mut serial = 0;
        let mut at = 0i64;
        let mut started = false;
        let mut buf = vec![];
        loop {
            let (project, tracks) = {
                let s = st.0.lock().unwrap();
                if s.quit || s.since.is_none() {
                    break;
                }
                if s.serial != serial {
                    serial = s.serial;
                    // The device plays the buffer first. The sound must be ahead of the picture.
                    at = ((s.now() + 0.02) * RATE as f64) as i64;
                }
                (s.project.clone(), s.tracks.clone())
            };
            let free = size - client.GetCurrentPadding()?;
            if free > 0 {
                buf.resize(free as usize * 2, 0.0);
                mix(&project, &tracks, at, &mut buf);
                at += free as i64;
                let p = out.GetBuffer(free)? as *mut f32;
                for (i, v) in buf.iter().enumerate() {
                    *p.add(i) = soft_clip(*v);
                }
                out.ReleaseBuffer(free, 0)?;
            }
            if !started {
                started = true;
                client.Start()?;
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        let _ = client.Stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::audio::Wav;
    use crate::studio::decode::Pcm;

    #[test]
    fn cuts_apply_to_the_sound() {
        let f = std::env::temp_dir().join(format!("glint-test-{}.wav", crate::util::random()));
        let mut w = Wav::create(&f).unwrap();
        // One second with a value of 0.1, then one with 0.2, then one with 0.4.
        for v in [0.1f32, 0.2, 0.4] {
            w.write(&vec![v; RATE as usize * 2]).unwrap();
        }
        w.finish().unwrap();
        let tr = Tracks { mic: Some(Arc::new(Pcm::open(&f).unwrap())), computer: None };
        let p = Project { clips: vec![Clip { a: 0.0, b: 1.0 }, Clip { a: 2.0, b: 3.0 }], vol_mic: 0.5, ..Default::default() };
        let mut out = vec![0.0; RATE as usize * 6];
        mix(&p, &tr, 0, &mut out);
        let at = |t: f64| out[(t * RATE as f64) as usize * 2];
        assert!((at(0.5) - 0.05).abs() < 1e-3);
        assert!((at(1.5) - 0.2).abs() < 1e-3);
        assert_eq!(at(2.5), 0.0);
        assert!(at(1.0) < 0.01);
        // A cut that removes nothing does not change the sound.
        let p = Project { clips: vec![Clip { a: 0.0, b: 0.5 }, Clip { a: 0.5, b: 1.0 }], ..Default::default() };
        mix(&p, &tr, 0, &mut out);
        assert!((0..60).all(|i| (out[(RATE as usize / 2 - 30 + i) * 2] - 0.1).abs() < 1e-3));
        drop(tr);
        let _ = std::fs::remove_file(f);
    }
}
