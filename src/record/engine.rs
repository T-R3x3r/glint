//! The recording thread. It reads the screen at a fixed rate, draws the effects and sends
//! the pictures and the sound to the encoder.

use super::audio::{self, now, Input, Mixer, Source, Wav};
use super::camera::Camera;
use super::encode::{Mp4, Spec, RATE, SEC};
use super::events::{click_view, keys_view, Click, Events, Key, Shape};
use super::gif::GifWriter;
use super::input::{self, Hooks, Raw, Watch};
use super::paint::{self, ClickStyle, KeyStyle};
use super::Kind;
use crate::capture::stream::{read_texture, texture, Stream};
use crate::capture;
use crate::gfx::*;
use crate::lang::tr;
use crate::ui::window;
use crate::{files, testing, util};
use std::path::PathBuf;
use std::sync::atomic::*;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::HCURSOR;

pub const WAIT: u8 = 0;
pub const RUN: u8 = 1;
pub const PAUSE: u8 = 2;
pub const STOP: u8 = 3;
pub const DISCARD: u8 = 4;

pub struct Config {
    /// The recorded area in screen pixels.
    pub area: Rect,
    /// The scale factor of the monitor.
    pub scale: f32,
    pub out: (u32, u32),
    pub fps: u32,
    pub kind: Kind,
    pub file: PathBuf,
    /// The folder for the event list and the tracks of the studio.
    pub studio: PathBuf,
    pub cursor: bool,
    pub clicks: Option<(ClickStyle, bool)>,
    pub keys: Option<(KeyStyle, bool)>,
    pub mono: bool,
    /// The video contains the computer sound.
    pub computer: bool,
    /// The microphone and the computer sound get separate audio tracks.
    pub split: bool,
    pub mic: String,
    pub camera: String,
    pub cam_shape: String,
    pub cam_flip: bool,
    pub gif_quality: f32,
    /// Shortcuts of this app, which do not appear in the keystroke display.
    pub own_keys: Vec<String>,
}

/// The connection between the recording thread and the windows.
#[derive(Default)]
pub struct Shared {
    pub cmd: AtomicU8,
    pub ready: AtomicBool,
    /// The recorded time in units of 100 ns.
    pub elapsed: AtomicI64,
    /// The camera picture on the screen, in pixels.
    pub cam_rect: Mutex<Option<Rect>>,
    pub cam_frame: Mutex<Option<Image>>,
    /// The shape that the user selected for the camera picture.
    pub cam_shape: Mutex<String>,
    /// How far the camera picture covers the area, 0 to 1. The value is an `f32`.
    pub cam_full: AtomicU32,
    pub mic_level: AtomicU32,
    /// The recording thread wrote everything and ended.
    pub ended: AtomicBool,
    pub mic_muted: AtomicBool,
    pub keys: Mutex<Vec<Key>>,
    pub clicks: Mutex<Vec<Click>>,
}

impl Shared {
    fn cmd(&self) -> u8 {
        self.cmd.load(Ordering::Acquire)
    }
    pub fn secs(&self) -> f64 {
        self.elapsed.load(Ordering::Relaxed) as f64 / SEC as f64
    }
}

pub struct Done {
    pub secs: f64,
    pub w: u32,
    pub h: u32,
    pub thumb: Image,
}

/// Where the screen content comes from.
pub(crate) enum Eye {
    Live(Vec<Screen>),
    /// Copies the screen with GDI. Used when the capture service is not available.
    Copy(Option<Image>, bool),
    Still(Image),
}
pub(crate) struct Screen {
    stream: Stream,
    rect: Rect,
    last: Option<(i64, ID2D1Bitmap1)>,
}

impl Eye {
    pub fn open(g: &Gfx, area: Rect, fps: u32, cursor: bool) -> Eye {
        if let Some(f) = testing::fake() {
            return Eye::Still(f.img.clone());
        }
        let list = || -> windows::core::Result<Vec<Screen>> {
            let mut v = vec![];
            for m in window::monitors().iter().filter(|m| m.rect.intersects(&area)) {
                // Without a limit the service delivers at most 60 pictures each second.
                let every = if fps > 60 { Some(SEC / fps as i64) } else { None };
                v.push(Screen { stream: Stream::of_monitor(g, m.handle, cursor, every)?, rect: m.rect, last: None });
            }
            for s in &v {
                s.stream.wait_first(1500);
            }
            Ok(v)
        };
        match list() {
            Ok(v) if !v.is_empty() => Eye::Live(v),
            r => {
                crate::log!("screen capture service: {:?}", r.err());
                Eye::Copy(None, cursor)
            }
        }
    }
    /// Reads the newest pictures. Returns true when something changed.
    pub fn update(&mut self, c: &Canvas, area: Rect) -> bool {
        match self {
            Eye::Live(v) => {
                let mut changed = false;
                for s in v {
                    let Some(f) = s.stream.next() else { continue };
                    if s.last.as_ref().is_some_and(|l| l.0 == f.time) {
                        continue;
                    }
                    let b = f.texture.cast::<IDXGISurface>().and_then(|t| c.surface_bitmap(&t, false));
                    if let Ok(b) = b {
                        s.last = Some((f.time, b));
                        changed = true;
                    }
                }
                changed
            }
            Eye::Copy(i, cursor) => {
                *i = capture::screen(area, *cursor).ok();
                true
            }
            Eye::Still(_) => false,
        }
    }
    /// Draws the area so that it fills `w` x `h`.
    pub fn draw(&self, c: &Canvas, area: Rect, w: f32, h: f32) {
        let k = w / area.w();
        let mode = if (k - 1.0).abs() < 1e-3 {
            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        };
        match self {
            Eye::Live(v) => {
                for s in v {
                    let Some((_, b)) = &s.last else { continue };
                    let r = s.rect.offset(-area.l, -area.t).scale(k);
                    unsafe { c.dc.DrawBitmap(b, Some(&r.d2d()), 1.0, mode, None, None) };
                }
            }
            Eye::Copy(Some(i), _) => c.image_mode(i, rect(0.0, 0.0, w, h), 1.0, Some(mode)),
            Eye::Copy(None, _) => {}
            Eye::Still(i) => c.image_mode(i, i.rect().offset(-area.l, -area.t).scale(k), 1.0, Some(mode)),
        }
    }
}

/// A GPU picture that the canvas draws into and the encoder reads.
struct Plate {
    tex: ID3D11Texture2D,
    bmp: ID2D1Bitmap1,
    w: u32,
    h: u32,
}
impl Plate {
    fn new(g: &Gfx, c: &Canvas, w: u32, h: u32) -> windows::core::Result<Plate> {
        let tex = texture(g, w, h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)?;
        let bmp = c.surface_bitmap(&tex.cast()?, true)?;
        Ok(Plate { tex, bmp, w, h })
    }
    fn draw(&self, c: &Canvas, f: impl FnOnce(f32, f32)) -> windows::core::Result<()> {
        c.begin(&self.bmp, 1.0);
        c.clear(Color::BLACK);
        f(self.w as f32, self.h as f32);
        c.end()
    }
}

enum Sink {
    Video(Mp4),
    Gif(mpsc::SyncSender<(Option<Image>, f64)>, std::thread::JoinHandle<Result<(), String>>),
}

/// Keeps the computer awake during the recording.
struct Awake;
impl Awake {
    fn new() -> Awake {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
        Awake
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

/// Collects the pointer pictures of a recording.
struct Shapes {
    list: Vec<(isize, i16, Option<(Image, Pt)>)>,
    studio: Option<PathBuf>,
}
impl Shapes {
    fn get(&mut self, h: isize, ev: &mut Events) -> i16 {
        if h == 0 {
            return -1;
        }
        if let Some(s) = self.list.iter().find(|s| s.0 == h) {
            return s.1;
        }
        let img = capture::cursor_image(HCURSOR(h as _));
        let n = match &img {
            Some((i, hot)) => {
                let file = format!("cursor{}.png", ev.shapes.len());
                if let Some(d) = &self.studio {
                    let _ = files::save(i, &d.join(&file));
                }
                let kind = input::pointer_kind(h).to_string();
                ev.shapes.push(Shape { file, kind, hot: (hot.x, hot.y), size: (i.w as f32, i.h as f32) });
                ev.shapes.len() as i16 - 1
            }
            None => -1,
        };
        self.list.push((h, n, img));
        n
    }
    fn image(&self, n: i16) -> Option<&(Image, Pt)> {
        self.list.iter().find(|s| s.1 == n && n >= 0).and_then(|s| s.2.as_ref())
    }
}

/// The events of a running recording. An error or a panic also stores them.
struct EventLog {
    ev: Events,
    /// The folder for the events after an error.
    dir: Option<PathBuf>,
    saver: Option<std::thread::JoinHandle<std::io::Result<()>>>,
}
impl std::ops::Deref for EventLog {
    type Target = Events;
    fn deref(&self) -> &Events {
        &self.ev
    }
}
impl std::ops::DerefMut for EventLog {
    fn deref_mut(&mut self) -> &mut Events {
        &mut self.ev
    }
}
impl Drop for EventLog {
    fn drop(&mut self) {
        if let Some(j) = self.saver.take() {
            let _ = j.join();
        }
        if let Some(d) = &self.dir {
            let _ = self.ev.save(d);
        }
    }
}

/// Ends the labels of the keys that are down.
fn release_keys(ev: &mut Events, t: f32) {
    ev.keys.iter_mut().rev().take(24).filter(|k| k.end < 0.0).for_each(|k| k.end = t.max(k.t));
}

pub fn record(cfg: &Config, sh: &Arc<Shared>) -> Result<Option<Done>, String> {
    let e = |e: windows::core::Error| e.message().to_string();
    util::com_thread();
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let _awake = Awake::new();
    let studio = cfg.kind == Kind::Studio;
    let camera = (!cfg.camera.is_empty()).then(|| Camera::open(&cfg.camera));
    let mut sources = vec![];
    if cfg.kind != Kind::Gif {
        // The studio keeps the computer sound in any case, so that it can be added later.
        if cfg.computer || studio {
            sources.push(("computer", Source::open(Input::Computer)));
        }
        if !cfg.mic.is_empty() {
            sources.push(("mic", Source::open(Input::Mic(cfg.mic.clone()))));
        }
    }
    let names: Vec<&str> = sources.iter().map(|s| s.0).collect();
    let mic = sources.iter().find(|s| s.0 == "mic").map(|s| s.1.muted.clone());
    let mut mixer = Mixer::new(sources.into_iter().map(|s| s.1).collect());

    let g = Gfx::new().map_err(e)?;
    let c = Canvas::new(&g).map_err(e)?;
    crate::testing::mark("recorder: graphics ready");
    // The studio draws the pointer later. Thus its raw picture must not contain one.
    let mut eye = Eye::open(&g, cfg.area, cfg.fps, cfg.cursor && !studio);
    let main = Plate::new(&g, &c, cfg.out.0, cfg.out.1).map_err(e)?;
    crate::testing::mark("recorder: screen open");
    // The tracks of the video. Each one is a mix of the sources with these numbers.
    let heard: Vec<usize> = (0..names.len()).filter(|i| names[*i] != "computer" || cfg.computer).collect();
    let tracks: Vec<Vec<usize>> = match heard.len() {
        0 => vec![],
        // Most players use only the first track. Thus the voice comes first.
        2 if cfg.split => vec![vec![1], vec![0]],
        _ => vec![heard],
    };
    let channels = if tracks.is_empty() { 0 } else if cfg.mono { 1 } else { 2 };
    let spec = Spec { w: main.w, h: main.h, fps: cfg.fps, channels, tracks: tracks.len() as u32, quality: 72, live: true };
    if cfg.kind != Kind::Gif {
        let _ = std::fs::create_dir_all(&cfg.studio);
    }

    let mut raw = None;
    let mut cam_file = None;
    let mut wavs: Vec<Wav> = vec![];
    if studio {
        let (w, h) = super::encode::fit_size(cfg.area.w(), cfg.area.h(), 0, cfg.fps);
        let p = Plate::new(&g, &c, w, h).map_err(e)?;
        let s = Spec { w, h, channels: 0, quality: 82, ..spec };
        raw = Some((Mp4::create(&g, &cfg.studio.join("screen.mp4"), s).map_err(e)?, p));
        for n in &names {
            wavs.push(Wav::create(&cfg.studio.join(format!("{n}.wav"))).map_err(|e| e.to_string())?);
        }
    }
    let mut sink = match cfg.kind {
        Kind::Gif => {
            let (tx, rx) = mpsc::sync_channel::<(Option<Image>, f64)>(6);
            let mut w = GifWriter::create(&cfg.file, main.w, main.h, cfg.gif_quality)?;
            let sh = sh.clone();
            let j = std::thread::spawn(move || {
                let mut end = None;
                for (img, t) in rx {
                    match img {
                        Some(i) => w.push(&i, t)?,
                        None => end = Some(t),
                    }
                }
                // A recording that stops with an error sends no end. The last picture then
                // stays until the time of the error.
                w.finish(end.unwrap_or_else(|| sh.elapsed.load(Ordering::Relaxed) as f64 / SEC as f64))
            });
            Sink::Gif(tx, j)
        }
        _ => Sink::Video(Mp4::create(&g, &cfg.file, spec).map_err(e)?),
    };
    if let Some(cam) = &camera {
        cam.wait(4000);
        *sh.cam_frame.lock().unwrap() = cam.frame();
        if studio {
            if let Some(f) = cam.frame() {
                let (w, h) = super::encode::fit_size(f.w as f32, f.h as f32, 0, 30);
                let p = Plate::new(&g, &c, w, h).map_err(e)?;
                let s = Spec { w, h, fps: 30, channels: 0, tracks: 1, quality: 80, live: true };
                cam_file = Some((Mp4::create(&g, &cfg.studio.join("camera.mp4"), s).map_err(e)?, p, -1i64));
            }
        }
    }
    let _hooks = Hooks::install(match cfg.keys {
        Some(_) => Watch::Everything,
        None if studio => Watch::Times,
        None => Watch::Nothing,
    });
    sh.ready.store(true, Ordering::Release);
    crate::testing::mark("recorder: file and encoder ready");
    while sh.cmd() == WAIT {
        std::thread::sleep(Duration::from_millis(2));
        if let Some(cam) = &camera {
            *sh.cam_frame.lock().unwrap() = cam.frame();
        }
    }
    input::drain();

    let scale = main.w as f32 / cfg.area.w();
    // Output pixels for each drawing unit.
    let unit = scale * cfg.scale;
    let mut ev = EventLog {
        ev: Events {
            w: cfg.area.w(),
            h: cfg.area.h(),
            scale: cfg.scale,
            computer_off: studio && !cfg.computer,
            keys_off: studio && cfg.keys.is_none(),
            ..Default::default()
        },
        dir: studio.then(|| cfg.studio.clone()),
        saver: None,
    };
    let mut saved = now();
    let mut shapes = Shapes { list: vec![], studio: studio.then(|| cfg.studio.clone()) };
    let mut thumb = None;
    let (mut start, mut base) = (now(), 0i64);
    let mut last = -1i64;
    let mut dirty = true;
    let mut last_cam: Option<(Image, Option<Rect>)> = None;
    let mut last_ptr = (pt(-1e6, 0.0), -2i16);
    let mut effects = false;
    const LAG: i64 = SEC * 12 / 100;
    mixer.start_at(start);
    let write_audio = |mixer: &mut Mixer, sink: &mut Sink, wavs: &mut Vec<Wav>, until: i64| {
        mixer.pump(until, |parts, t| {
            for (w, p) in wavs.iter_mut().zip(parts) {
                let _ = w.write(p);
            }
            if let Sink::Video(m) = sink {
                for (n, tr) in tracks.iter().enumerate() {
                    let list: Vec<&[f32]> = tr.iter().map(|i| &parts[*i][..]).collect();
                    m.audio(n, &audio::mix(&list, cfg.mono), t)?;
                }
            }
            Ok(())
        })
    };

    loop {
        let t = now();
        let cmd = sh.cmd();
        if cmd == PAUSE {
            std::thread::sleep(Duration::from_millis(LAG as u64 / 10_000));
            write_audio(&mut mixer, &mut sink, &mut wavs, t).map_err(e)?;
            base += t - start;
            while sh.cmd() == PAUSE {
                std::thread::sleep(Duration::from_millis(5));
                if let Some(cam) = &camera {
                    *sh.cam_frame.lock().unwrap() = cam.frame();
                }
            }
            for c in &mut ev.clicks {
                if c.up < 0.0 {
                    c.up = base as f32 / SEC as f32;
                }
            }
            release_keys(&mut ev, base as f32 / SEC as f32);
            input::drain();
            start = now();
            // Blocks of audio have a fixed length. The rest of the last one is made up here.
            mixer.start_at(start - (base - mixer.done * SEC / RATE as i64));
            dirty = true;
            continue;
        }
        if cmd == STOP || cmd == DISCARD {
            base += t - start;
            break;
        }
        if input::broken() {
            return Err("A test stopped the recording.".into());
        }
        let time = base + t - start;
        let secs = time as f32 / SEC as f32;
        sh.elapsed.store(time, Ordering::Relaxed);
        if let Some(m) = &mic {
            m.store(sh.mic_muted.load(Ordering::Relaxed), Ordering::Relaxed);
            let l = mixer.sources.last().map_or(0.0, |s| s.level());
            sh.mic_level.store(l.to_bits(), Ordering::Relaxed);
        }

        // --- Input ---
        for r in input::drain() {
            let at = |t: i64| ((base + t - start).max(0)) as f32 / SEC as f32;
            match r {
                Raw::Down { t, at: p, button } => {
                    if cfg.area.contains(p) {
                        let k = Click { t: at(t), up: -1.0, x: p.x - cfg.area.l, y: p.y - cfg.area.t, button };
                        ev.clicks.push(k);
                    }
                }
                Raw::Up { t, button } => {
                    if let Some(c) = ev.clicks.iter_mut().rev().find(|c| c.button == button && c.up < 0.0) {
                        c.up = at(t);
                    }
                }
                Raw::Key { t, keys, shortcut } => {
                    if !cfg.own_keys.contains(&keys.join("+")) {
                        let end = if shortcut { -1.0 } else { 0.0 };
                        ev.keys.push(Key { t: at(t), keys, shortcut, mods: false, end });
                    }
                }
                Raw::Mods { t, keys } => {
                    if ev.keys.last().is_some_and(|k| k.mods && k.end < 0.0) {
                        ev.keys.pop();
                    }
                    if !keys.is_empty() {
                        ev.keys.push(Key { t: at(t), keys, shortcut: true, mods: true, end: -1.0 });
                    }
                }
            }
            if cfg.keys.is_some() {
                *sh.keys.lock().unwrap() = ev.keys[ev.keys.len().saturating_sub(24)..].to_vec();
            }
            *sh.clicks.lock().unwrap() = ev.clicks[ev.clicks.len().saturating_sub(4)..].to_vec();
        }
        if ev.keys.iter().rev().take(24).any(|k| k.end < 0.0) && !input::key_held() {
            release_keys(&mut ev, secs);
            if cfg.keys.is_some() {
                *sh.keys.lock().unwrap() = ev.keys[ev.keys.len().saturating_sub(24)..].to_vec();
            }
        }
        let (p, h) = input::pointer();
        let shape = shapes.get(h, &mut ev);
        let p = pt(p.x - cfg.area.l, p.y - cfg.area.t);
        if (p, shape) != last_ptr {
            ev.path.push((secs, p.x, p.y, shape));
            last_ptr = (p, shape);
            dirty |= studio && cfg.cursor;
        }

        // --- Camera ---
        if let Some(cam) = &camera {
            let f = cam.frame();
            let r = *sh.cam_rect.lock().unwrap();
            let full = f32::from_bits(sh.cam_full.load(Ordering::Relaxed));
            if ev.cam_full.last().map_or(0.0, |k| k.1) != full {
                ev.cam_full.push((secs, full));
            }
            let new = f.as_ref().is_some_and(|f| last_cam.as_ref().is_none_or(|l| l.0.id != f.id || l.1 != r));
            if let (true, Some(f)) = (new, f) {
                *sh.cam_frame.lock().unwrap() = Some(f.clone());
                last_cam = Some((f, r));
                dirty = true;
            }
            if let (Some((m, plate, n)), Some((f, _))) = (&mut cam_file, &last_cam) {
                let i = time * 30 / SEC;
                if i > *n {
                    *n = i;
                    plate.draw(&c, |w, h| c.image(f, rect(0.0, 0.0, w, h), 1.0)).map_err(e)?;
                    m.video(&plate.tex, i * SEC / 30, SEC / 30).map_err(e)?;
                }
            }
        }

        // --- Picture ---
        let n = time * cfg.fps as i64 / SEC;
        if n > last {
            let fresh = eye.update(&c, cfg.area);
            let (ft, fd) = (n * SEC / cfg.fps as i64, SEC / cfg.fps as i64);
            if let Some((m, plate)) = &mut raw {
                if fresh || last < 0 {
                    plate.draw(&c, |w, h| eye.draw(&c, cfg.area, w, h)).map_err(e)?;
                }
                m.video(&plate.tex, ft, fd).map_err(e)?;
            }
            let clicks: Vec<_> = match &cfg.clicks {
                Some((_, anim)) => ev.clicks.iter().rev().take(6).filter_map(|c| Some((*c, click_view(c, secs, *anim)?))).collect(),
                None => vec![],
            };
            let keys = cfg.keys.as_ref().and_then(|(s, all)| Some((s, keys_view(&ev.keys, secs, *all)?)));
            let active = !clicks.is_empty() || keys.is_some();
            let mut draw = fresh || dirty || active || effects || last < 0;
            effects = active;
            if let Sink::Gif(..) = sink {
                draw |= last < 0;
            }
            if draw {
                main.draw(&c, |w, h| {
                    eye.draw(&c, cfg.area, w, h);
                    for (k, v) in &clicks {
                        let s = &cfg.clicks.as_ref().unwrap().0;
                        paint::click(&c, pt(k.x * scale, k.y * scale), v, s, unit);
                    }
                    if studio && cfg.cursor {
                        if let Some((i, hot)) = shapes.image(shape) {
                            let r = rect((p.x - hot.x) * scale, (p.y - hot.y) * scale, i.w as f32 * scale, i.h as f32 * scale);
                            c.image(i, r, 1.0);
                        }
                    }
                    if let Some((f, Some(r))) = &last_cam {
                        let r = r.offset(-cfg.area.l, -cfg.area.t).scale(scale);
                        let shape = sh.cam_shape.lock().unwrap().clone();
                        let full = f32::from_bits(sh.cam_full.load(Ordering::Relaxed));
                        paint::camera(&c, f, r, (&shape, full), cfg.cam_flip, unit);
                    }
                    if let Some((s, v)) = &keys {
                        paint::keys(&c, rect(0.0, 0.0, w, h), v, s, unit);
                    }
                })
                .map_err(e)?;
                dirty = false;
            }
            if thumb.is_none() {
                thumb = Some(read_texture(&g, &main.tex, main.w, main.h).map_err(e)?);
            }
            match &mut sink {
                Sink::Video(m) => {
                    m.video(&main.tex, ft, fd).map_err(e)?;
                }
                Sink::Gif(tx, _) => {
                    if draw {
                        let i = read_texture(&g, &main.tex, main.w, main.h).map_err(e)?;
                        // A full queue skips this picture. The next one then comes also without a change.
                        dirty = tx.try_send((Some(i), ft as f64 / SEC as f64)).is_err();
                    }
                }
            }
            last = n;
            if g.lost() {
                return Err(tr("The graphics device was reset.").into());
            }
        }
        write_audio(&mut mixer, &mut sink, &mut wavs, t - LAG).map_err(e)?;

        // An interrupted recording can be restored with the last saved events.
        if studio && t - saved > 3 * SEC {
            saved = t;
            let (now, dir) = (ev.ev.clone(), cfg.studio.clone());
            ev.saver = Some(std::thread::spawn(move || now.save(&dir)));
        }

        let next = start + ((last + 1) * SEC / cfg.fps as i64 + 1) - base;
        let wait = next - now();
        if wait > 0 {
            std::thread::sleep(Duration::from_nanos(wait as u64 * 100));
        }
    }

    // A second press of the shortcut can come before the first picture. There is nothing to store.
    if sh.cmd() == DISCARD || thumb.is_none() && base < SEC {
        ev.dir = None;
        if let Sink::Gif(tx, j) = sink {
            drop(tx);
            let _ = j.join();
        }
        return Ok(None);
    }
    let total = base.max(SEC / cfg.fps as i64);
    release_keys(&mut ev, total as f32 / SEC as f32);
    if !mixer.sources.is_empty() {
        std::thread::sleep(Duration::from_millis(LAG as u64 / 10_000));
        let end = now() - LAG;
        write_audio(&mut mixer, &mut sink, &mut wavs, end).map_err(e)?;
    }
    drop(mixer);
    for w in wavs {
        w.finish().map_err(|e| e.to_string())?;
    }
    if let Some((mut m, _)) = raw {
        m.until(total);
        m.finish()?;
    }
    if let Some((mut m, _, n)) = cam_file {
        if n >= 0 {
            m.until(total);
            m.finish()?;
        }
    }
    match sink {
        Sink::Video(mut m) => {
            m.until(total);
            m.finish()?
        }
        Sink::Gif(tx, j) => {
            if dirty && last >= 0 {
                let i = read_texture(&g, &main.tex, main.w, main.h).map_err(e)?;
                let _ = tx.send((Some(i), last as f64 / cfg.fps as f64));
            }
            let _ = tx.send((None, total as f64 / SEC as f64));
            drop(tx);
            j.join().map_err(|_| tr("The GIF could not be written.").to_string())??;
        }
    }
    if cfg.kind != Kind::Gif {
        if !studio {
            // Without the studio, typed text stays out of the files.
            ev.keys.clear();
        }
        ev.dir = None;
        if let Some(j) = ev.saver.take() {
            let _ = j.join();
        }
        ev.save(&cfg.studio).map_err(|e| e.to_string())?;
    }
    let thumb = thumb.ok_or(tr("No picture was recorded."))?;
    Ok(Some(Done { secs: total as f64 / SEC as f64, w: main.w, h: main.h, thumb }))
}
