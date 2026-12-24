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
pub mod restore;

use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::ui::window;
use crate::{app, countdown, dnd, ipc, quick, settings, shot, testing, toast, util};
use engine::{Config, Done, Shared, DISCARD, PAUSE, RUN, STOP, WAIT};
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// The frame rates for a video.
pub const FRAME_RATES: [u32; 5] = [15, 24, 30, 60, 120];
/// The frame rates that the user can select for a GIF.
pub const GIF_RATES: [u32; 7] = [8, 10, 15, 20, 25, 30, 50];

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
    /// A command that arrived while the last data was written. It runs after the end.
    next: Option<String>,
    /// The program ends after the recording. The value tells if editors ask about changes.
    quit: Option<bool>,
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
    e.file = format!("{}.{}", shot::next_name(tr("Recording"), ""), if kind == Kind::Gif { "gif" } else { "mp4" });
    e.scale = m.scale;
    e.studio = kind == Kind::Studio;

    let mut size = area;
    if s.rec_1x && kind != Kind::Gif {
        size = size.scale(1.0 / m.scale);
    }
    let (out, fps) = if kind == Kind::Gif {
        let w = if s.gif_width == 0 { size.w() } else { size.w().min(s.gif_width as f32) };
        (((w.round() as u32).max(16), ((size.h() * w / size.w()).round() as u32).max(16)), s.gif_fps.clamp(5, 50))
    } else {
        let mut fps = s.rec_fps.clamp(10, 120);
        if kind == Kind::Studio {
            // The file for the editor always has the full size.
            fps = encode::fit(area.w(), area.h(), 0, fps).2;
        }
        let (w, h, fps) = encode::fit(size.w(), size.h(), s.rec_max_h, fps);
        ((w, h), fps)
    };
    let cfg = Config {
        area,
        scale: m.scale,
        out,
        fps,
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
        split: s.rec_split_audio,
        mic: s.rec_mic.clone(),
        camera: s.rec_camera.clone(),
        cam_shape: s.cam_shape.clone(),
        cam_flip: s.cam_flip,
        gif_quality: s.gif_quality,
        own_keys: s.shortcuts.values().cloned().collect(),
    };
    e.mark_unfinished();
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
        next: None,
        quit: None,
        _keep: app::KeepAlive::new(),
    };
    SESSION.with(|s| *s.borrow_mut() = Some(sess));
    tell_agent(false);
    if s.rec_dnd && !testing::headless() {
        quiet(true);
    }

    let mic = s.rec_mic.clone();
    std::thread::spawn(move || {
        if audio::microphone_muted(&mic) {
            app::post(|| toast::show("mic-off", tr("Your microphone is muted"), tr("Turn it on in the sound settings of Windows.")));
        }
    });
    let sh = shared.clone();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::record(&cfg, &sh)));
        let r = r.unwrap_or_else(|_| Err(tr("The recording stopped because of an internal error.").into()));
        app::post(move || finished(id, r));
        sh.ended.store(true, Ordering::Release);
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

/// The agent shows the state in the tray and watches this process.
fn tell_agent(paused: bool) {
    ipc::to_agent(&format!("recording?on=1&paused={}&pid={}", paused as u8, std::process::id()));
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
    countdown::cancel();
}

/// Keeps a command until the running recording is stored. Returns false when the recording did
/// not get its end yet.
pub fn wait_for_end(command: &str) -> bool {
    with(|s| {
        let wait = s.ending && !s.again && s.quit.is_none();
        if wait {
            s.next = Some(command.to_string());
        }
        s.ending
    }) == Some(true)
}

pub fn stop() {
    // A recording that did not start has no content.
    let ready = with(|s| s.shared.cmd.load(Ordering::Relaxed) != WAIT) == Some(true);
    end(if ready { STOP } else { DISCARD });
}
pub fn discard() {
    end(DISCARD);
}
/// Stops and stores the recording. The program ends after that.
pub fn stop_and_quit(ask: bool) {
    with(|s| s.quit = Some(ask));
    stop();
}

/// Stores the recording while the user signs out. Windows ends the process soon after the
/// return, so this function waits for the recording thread.
pub fn stop_for_shutdown() {
    let Some(sh) = with(|s| s.shared.clone()) else { return };
    stop_and_quit(false);
    let t = std::time::Instant::now();
    while !sh.ended.load(Ordering::Acquire) && t.elapsed().as_millis() < 4500 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app::run_waiting_jobs();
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
        tell_agent(p);
        bar::invalidate();
    }
}

/// Completes the file of a recording that ended with an error.
fn rescue(mut e: Entry, error: String, discard: bool) {
    if discard {
        return e.delete();
    }
    let keep = shot::SendBox(app::KeepAlive::new());
    std::thread::spawn(move || {
        util::com_thread();
        let r = restore::restore(&mut e);
        app::post(move || {
            let _keep = keep.take();
            match r {
                Ok(thumb) => {
                    quick::add(&e, &thumb, true);
                    let text = trf!("The part until the error is saved. {0}", util::plain_error(&error));
                    toast::show_long("triangle-alert", tr("The recording stopped early"), &text);
                }
                Err(m) => {
                    crate::log!("recording {} has no usable content: {m}", e.id);
                    e.delete();
                    toast::error(tr("The recording failed"), &error);
                }
            }
        });
    });
}

fn finished(id: u64, r: Result<Option<Done>, String>) {
    if with(|s| s.id == id) != Some(true) {
        return;
    }
    let Some(mut s) = SESSION.with(|x| x.borrow_mut().take()) else { return };
    s.windows = None;
    let again = s.again && s.quit.is_none() && matches!(r, Ok(None));
    if !again {
        ipc::to_agent("recording?on=0");
        quiet(false);
    }
    match r {
        Err(m) => {
            crate::log!("recording: {m}");
            let discard = s.shared.cmd.load(Ordering::Relaxed) == DISCARD;
            // Without this, the next start of the program restores the recording.
            if discard || s.quit.is_none() {
                rescue(s.entry.clone(), m, discard);
            }
        }
        Ok(None) => {
            s.entry.delete();
            if again {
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
            if s.quit.is_some() {
                (todo.overlay, todo.edit, todo.upload) = (false, false, false);
            } else if s.kind == Kind::Studio {
                todo.edit = true;
                // The upload comes after the export.
                (todo.overlay, todo.upload) = (false, false);
            }
            shot::deliver_recording(e, d.thumb, todo);
        }
    }
    if let Some(ask) = s.quit {
        crate::worker::quit(ask);
    } else if let Some(c) = s.next {
        app::defer(move || crate::worker::run(&c));
    }
}
