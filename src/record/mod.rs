//! Screen recording: the session on the UI thread that controls the recording thread.

pub mod audio;
pub mod bar;
pub mod camera;
pub mod encode;
pub mod engine;
pub mod events;
pub mod gif;
pub mod input;
pub mod paint;

use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::ui::window;
use crate::{app, countdown, dnd, ipc, settings, shot, testing, toast, util};
use engine::{Config, Done, Shared, DISCARD, PAUSE, RUN, STOP, WAIT};
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Video,
    Gif,
    Studio,
}
impl Kind {
    pub fn parse(s: &str) -> Kind {
        match s {
            "gif" => Kind::Gif,
            "studio" => Kind::Studio,
            _ => Kind::Video,
        }
    }
}

struct Session {
    id: u64,
    kind: Kind,
    area: Rect,
    entry: Entry,
    shared: Arc<Shared>,
    windows: Option<bar::Windows>,
    /// Starts a new recording of the same area after this one was discarded.
    again: bool,
    ending: bool,
    _keep: app::KeepAlive,
}

thread_local!(static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) });

fn with<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.with(|s| s.borrow_mut().as_mut().map(f))
}

pub fn active() -> bool {
    SESSION.with(|s| s.borrow().is_some())
}

/// The area with a size that the encoder accepts without scaling.
fn normalize(r: Rect) -> Rect {
    let all = window::virtual_screen();
    let r = r.intersect(&all).round();
    let side = |a: f32, len: f32, end: f32| {
        let n = ((len / 2.0).floor() * 2.0).max(64.0);
        let b = (a + n).min(end);
        (b - n, b)
    };
    let ((l, r2), (t, b)) = (side(r.l, r.w(), all.r), side(r.t, r.h(), all.b));
    Rect { l, t, r: r2, b }
}

pub fn start(area: Rect, kind: Kind) {
    if active() {
        return;
    }
    let s = settings::get();
    let area = normalize(area);
    settings::update(|s| s.last_rec_area = Some(area));
    let m = window::monitor_at(area.center());

    let mut e = history::create(if kind == Kind::Gif { Media::Gif } else { Media::Video });
    e.file = format!("{}.{}", shot::next_name("Recording", ""), if kind == Kind::Gif { "gif" } else { "mp4" });
    e.scale = m.scale;
    e.studio = kind == Kind::Studio;

    let mut size = area;
    if s.rec_1x && kind != Kind::Gif {
        size = size.scale(1.0 / m.scale);
    }
    let out = if kind == Kind::Gif {
        let w = if s.gif_width == 0 { size.w() } else { size.w().min(s.gif_width as f32) };
        ((w.round() as u32).max(16), ((size.h() * w / size.w()).round() as u32).max(16))
    } else {
        encode::fit_size(size.w(), size.h(), s.rec_max_h)
    };
    let cfg = Config {
        area,
        scale: m.scale,
        out,
        fps: if kind == Kind::Gif { s.gif_fps.clamp(5, 50) } else { s.rec_fps.clamp(10, 120) },
        kind,
        file: e.path(),
        studio: e.studio_dir(),
        cursor: s.rec_cursor,
        clicks: s.rec_clicks.then_some((
            paint::ClickStyle { color: s.click_color, size: s.click_size, filled: s.click_filled },
            s.click_animate,
        )),
        keys: s.rec_keys.then_some((paint::KeyStyle { size: s.keys_size, light: s.keys_light, pos: s.keys_pos }, s.keys_all)),
        mono: s.rec_mono,
        computer: s.rec_sys_audio,
        mic: s.rec_mic.clone(),
        camera: s.rec_camera.clone(),
        cam_shape: s.cam_shape.clone(),
        cam_flip: s.cam_flip,
        gif_quality: s.gif_quality,
        own_keys: s.shortcuts.values().cloned().collect(),
    };
    let shared = Arc::new(Shared::default());
    *shared.cam_shape.lock().unwrap() = cfg.cam_shape.clone();
    let windows = bar::Windows::open(&cfg, &shared, &m);
    let id = util::random();
    let sess = Session {
        id,
        kind,
        area,
        entry: e,
        shared: shared.clone(),
        windows: Some(windows),
        again: false,
        ending: false,
        _keep: app::KeepAlive::new(),
    };
    SESSION.with(|s| *s.borrow_mut() = Some(sess));
    ipc::to_agent("recording?on=1&paused=0");
    if s.rec_dnd && !testing::headless() {
        quiet(true);
    }

    let mic = s.rec_mic.clone();
    std::thread::spawn(move || {
        if audio::microphone_muted(&mic) {
            app::post(|| toast::show("mic-off", "Your microphone is muted", "Turn it on in the sound settings of Windows."));
        }
    });
    let sh = shared.clone();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::record(&cfg, &sh)));
        let r = r.unwrap_or_else(|_| Err("The recording stopped because of an internal error.".into()));
        app::post(move || finished(id, r));
    });
    if s.rec_countdown {
        countdown::run(area, 3, move |go| {
            if with(|s| s.id == id) == Some(true) {
                if go {
                    begin();
                } else {
                    discard();
                }
            }
        });
    } else {
        util::play(util::Sound::Start);
        begin();
    }
}

/// Changes the "Do Not Disturb" mode on a thread, because the system can answer slowly.
fn quiet(on: bool) {
    std::thread::spawn(move || {
        util::com_thread();
        if on {
            dnd::on();
        } else {
            dnd::off();
        }
    });
}

fn begin() {
    with(|s| {
        // A stop that arrived earlier stays valid.
        let _ = s.shared.cmd.compare_exchange(WAIT, RUN, Ordering::AcqRel, Ordering::Relaxed);
    });
}

fn end(cmd: u8) {
    let w = with(|s| {
        if s.ending {
            return None;
        }
        s.ending = true;
        s.shared.cmd.store(cmd, Ordering::Release);
        s.windows.take()
    });
    drop(w);
}

pub fn stop() {
    // A recording that did not start has no content.
    let ready = with(|s| s.shared.cmd.load(Ordering::Relaxed) != WAIT) == Some(true);
    end(if ready { STOP } else { DISCARD });
}
pub fn discard() {
    end(DISCARD);
}
pub fn restart() {
    with(|s| s.again = true);
    end(DISCARD);
}

pub fn toggle_pause() {
    let paused = with(|s| {
        let c = &s.shared.cmd;
        match c.load(Ordering::Relaxed) {
            RUN => c.store(PAUSE, Ordering::Release),
            PAUSE => c.store(RUN, Ordering::Release),
            _ => return None,
        }
        Some(c.load(Ordering::Relaxed) == PAUSE)
    });
    if let Some(Some(p)) = paused {
        ipc::to_agent(if p { "recording?on=1&paused=1" } else { "recording?on=1&paused=0" });
        bar::invalidate();
    }
}

fn finished(id: u64, r: Result<Option<Done>, String>) {
    if with(|s| s.id == id) != Some(true) {
        return;
    }
    let Some(mut s) = SESSION.with(|x| x.borrow_mut().take()) else { return };
    s.windows = None;
    if !s.again {
        ipc::to_agent("recording?on=0");
        quiet(false);
    }
    match r {
        Err(m) => {
            crate::log!("recording: {m}");
            s.entry.delete();
            toast::error("The recording failed", &m);
        }
        Ok(None) => {
            s.entry.delete();
            if s.again {
                let (a, k) = (s.area, s.kind);
                app::defer(move || start(a, k));
            }
        }
        Ok(Some(d)) => {
            util::play(util::Sound::Stop);
            let mut e = s.entry.clone();
            (e.w, e.h, e.secs) = (d.w, d.h, d.secs);
            e.save_meta();
            e.save_thumb(&d.thumb);
            let mut todo = shot::steps(None, true);
            if s.kind == Kind::Studio {
                todo.edit = true;
                todo.overlay = false;
            }
            shot::deliver_recording(e, d.thumb, todo);
        }
    }
}
