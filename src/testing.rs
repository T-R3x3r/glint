//! Remote control for automated tests. It works only when `GLINT_DATA_DIR` selects a
//! separate data folder. Input goes directly to a window and does not move the real pointer.
//!
//! Commands: `test?do=windows&out=file.json`, `test?do=snap&win=Title&out=file.png`,
//! `test?do=mouse&win=Title&ev=click&x=10&y=20`, `test?do=key&win=Title&key=Ctrl%2BC`,
//! `test?do=text&win=Title&text=abc`, `test?do=rec-down&x=1&y=2` for the recording input.

use crate::capture::WindowInfo;
use crate::command::Command;
use crate::gfx::{pt, rect, Image};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use crate::ui::window::{self, Win};
use crate::ui::Key;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub fn enabled() -> bool {
    std::env::var_os("GLINT_DATA_DIR").is_some()
}

/// With `GLINT_HEADLESS` no window becomes visible. Tests then do not disturb the desktop.
pub fn headless() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled() && std::env::var_os("GLINT_HEADLESS").is_some())
}

/// With `GLINT_CHECK_TEXTS`, the log contains each text that is larger than its place.
pub fn checks_texts() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| headless() && std::env::var_os("GLINT_CHECK_TEXTS").is_some())
}
pub fn text_fits(text: &str, over: f32) {
    static KNOWN: Mutex<Vec<String>> = Mutex::new(vec![]);
    let mut known = KNOWN.lock().unwrap();
    if over > 0.05 && !known.iter().any(|t| t == text) {
        known.push(text.into());
        crate::log!("text too large by {over}: {text}");
    }
}

/// The time between two searches for old captures: `GLINT_TIDY=2` for two seconds.
pub fn tidy_time() -> Option<std::time::Duration> {
    let secs = std::env::var("GLINT_TIDY").ok().filter(|_| headless())?;
    secs.parse().ok().map(std::time::Duration::from_secs)
}

/// The answer to a dialog in a headless test, because a dialog of Windows would be visible.
/// `GLINT_ANSWER=yes` selects the action, and all else cancels it.
pub fn answer(title: &str, text: &str) -> Option<bool> {
    headless().then(|| {
        crate::log!("dialog \"{title}\": {text}");
        std::env::var("GLINT_ANSWER").is_ok_and(|a| a == "yes")
    })
}

/// A picture that replaces the real screen content: `GLINT_FAKE_SCREEN=file.png`. The
/// optional file `file.png.json` lists windows and the scale of the monitor.
pub struct Fake {
    pub img: Image,
    pub scale: f32,
    pub windows: Vec<WindowInfo>,
}

pub fn fake() -> Option<&'static Fake> {
    static FAKE: OnceLock<Option<Fake>> = OnceLock::new();
    FAKE.get_or_init(|| {
        if !enabled() {
            return None;
        }
        let p = std::env::var("GLINT_FAKE_SCREEN").ok()?;
        let img = crate::files::load(std::path::Path::new(&p)).ok()?;
        let j: serde_json::Value = std::fs::read(format!("{p}.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let windows = j["windows"].as_array().cloned().unwrap_or_default();
        let windows = windows
            .iter()
            .map(|w| {
                let n = |k: &str| w[k].as_f64().unwrap_or(0.0) as f32;
                let s = |k: &str| w[k].as_str().unwrap_or("").to_string();
                WindowInfo { hwnd: 0, rect: rect(n("x"), n("y"), n("w"), n("h")), title: s("title"), app: s("app"), clear: true }
            })
            .collect();
        Some(Fake { img, scale: j["scale"].as_f64().unwrap_or(1.0) as f32, windows })
    })
    .as_ref()
}

/// The optional file `file.png.wallpaper.png` replaces the wallpaper of the desktop.
pub fn fake_wallpaper() -> Option<std::path::PathBuf> {
    fake()?;
    let p = std::env::var("GLINT_FAKE_SCREEN").ok()? + ".wallpaper.png";
    Some(std::path::PathBuf::from(p)).filter(|p| p.is_file())
}

static T0: AtomicI64 = AtomicI64::new(0);

fn micros() -> i64 {
    let (mut t, mut f) = (0, 1);
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (t as i128 * 1_000_000 / f as i128) as i64
}
/// Adds the current time to a command, so that the receiver can measure its delay.
pub fn stamp(cmd: &str) -> String {
    format!("{cmd}{}t0={}", if cmd.contains('?') { '&' } else { '?' }, micros())
}
pub fn start_clock(c: &Command) {
    if let Some(t) = c.get("t0").and_then(|t| t.parse().ok()) {
        T0.store(t, Ordering::Relaxed);
    }
}
/// Writes the time since the command to the log.
pub fn mark(what: &str) {
    let t0 = T0.load(Ordering::Relaxed);
    if t0 != 0 {
        crate::log!("{:6.1} ms: {what}", (micros() - t0) as f64 / 1000.0);
    }
}

static SCROLL: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

/// A long page that replaces the content of a scrolling area: `GLINT_FAKE_SCROLL=file.png`.
/// The second value is the current position.
pub fn fake_scroll() -> Option<(&'static Image, (f32, f32))> {
    static PAGE: OnceLock<Option<Image>> = OnceLock::new();
    let load = || {
        let p = std::env::var("GLINT_FAKE_SCROLL").ok().filter(|_| headless())?;
        crate::files::load(std::path::Path::new(&p)).ok()
    };
    PAGE.get_or_init(load).as_ref().map(|i| (i, *SCROLL.lock().unwrap()))
}
/// Moves the page of `fake_scroll`.
pub fn scroll_by(d: (f32, f32)) {
    let Some((i, at)) = fake_scroll() else { return };
    let max = (i.w as f32 - 200.0, i.h as f32 - 200.0);
    *SCROLL.lock().unwrap() = ((at.0 + d.0).clamp(0.0, max.0), (at.1 + d.1).clamp(0.0, max.1));
}

fn title(w: &Win) -> String {
    crate::capture::window_title(w.hwnd)
}

fn find(c: &Command) -> Option<Win> {
    let want = c.get("win").unwrap_or("");
    if let Ok(h) = want.parse::<isize>() {
        return window::get(h);
    }
    let mut v: Vec<Win> = window::all().into_iter().filter(|w| title(w).contains(want)).collect();
    v.sort_by_key(|w| w.hwnd.0 as isize);
    let n = c.num("n").unwrap_or(0.0) as usize;
    v.get(n).cloned()
}

/// Draws all windows on the test screen, as the desktop would show them.
fn scene() -> Option<Image> {
    let f = fake()?;
    let mut v = window::all();
    v.sort_by_key(|w| (w.opts.topmost, w.order));
    let shots: Vec<(Image, crate::gfx::Rect, bool, f32)> = v
        .iter()
        .filter(|w| !w.is_hidden())
        .filter_map(|w| Some((w.snapshot()?, w.screen_rect(), w.opts.round, w.opacity())))
        .collect();
    let s = f.scale;
    let out = crate::gfx::render_image(f.img.w, f.img.h, |c| {
        c.image_pixels(&f.img, f.img.rect());
        for (img, r, round, a) in &shots {
            let r = rect(r.l, r.t, img.w as f32, img.h as f32);
            c.opacity(*a, || {
                if *round {
                    c.shadow(r, 8.0 * s, 34.0 * s, 14.0 * s, crate::gfx::rgba(0, 0.36));
                    c.stroke_round(r.inset(-0.5), 8.0 * s, 1.0, crate::gfx::rgba(0x404040, 0.6));
                    c.clip_round(r, 8.0 * s, || c.image_pixels(img, r));
                } else {
                    c.image_pixels(img, r);
                }
            });
        }
    });
    v.iter().for_each(|w| w.invalidate());
    out.ok()
}

pub fn run(c: &Command) {
    if !enabled() {
        return;
    }
    let what = c.get("do").unwrap_or("");
    if what == "windows" {
        let list: Vec<serde_json::Value> = window::all()
            .iter()
            .map(|w| {
                let r = w.screen_rect();
                serde_json::json!({
                    "handle": w.hwnd.0 as isize, "title": title(w), "x": r.l, "y": r.t, "w": r.w(), "h": r.h(),
                    "scale": w.scale(), "visible": w.visible()
                })
            })
            .collect();
        if let Some(o) = c.get("out") {
            let _ = std::fs::write(o, serde_json::to_string_pretty(&list).unwrap_or_default());
        }
        return;
    }
    if what == "scene" {
        let out = c.get("out").unwrap_or("scene.png").to_string();
        match scene() {
            Some(i) => {
                if let Err(e) = crate::files::save(&i, std::path::Path::new(&out)) {
                    crate::log!("test scene: {e}");
                }
            }
            None => crate::log!("test scene: no screen picture"),
        }
        return;
    }
    if let Some(ev) = what.strip_prefix("rec-") {
        use crate::record::{audio::now, input};
        let at = pt(c.num("x").unwrap_or(0.0), c.num("y").unwrap_or(0.0));
        match ev {
            "move" => input::inject_move(at),
            "down" => input::inject(input::Raw::Down { t: now(), at, button: 0 }),
            "up" => input::inject(input::Raw::Up { t: now(), button: 0 }),
            "release" => input::inject_hold(false),
            "fail" => input::inject_error(),
            _ => {
                let keys: Vec<String> = c.get("keys").unwrap_or("").split('+').map(String::from).collect();
                let shortcut = keys.len() > 1;
                input::inject_hold(c.get("hold").is_some());
                input::inject(match ev {
                    "mods" => input::Raw::Mods { t: now(), keys },
                    _ => input::Raw::Key { t: now(), keys, shortcut },
                });
            }
        }
        return;
    }
    if what == "scroll" {
        return scroll_by((c.num("x").unwrap_or(0.0), c.num("y").unwrap_or(0.0)));
    }
    let Some(w) = find(c) else {
        crate::log!("test: no window for {:?}", c.get("win"));
        return;
    };
    match what {
        "snap" => {
            let r = w.snapshot().ok_or("no picture".to_string());
            let r = r.and_then(|i| crate::files::save(&i, std::path::Path::new(c.get("out").unwrap_or("snap.png"))));
            if let Err(e) = r {
                crate::log!("test snapshot: {e}");
            }
            w.invalidate();
        }
        "controls" => {
            let list = serde_json::to_string_pretty(&w.controls()).unwrap_or_default();
            let _ = std::fs::write(c.get("out").unwrap_or("controls.json"), list);
        }
        "mouse" => {
            let p = pt(c.num("x").unwrap_or(0.0), c.num("y").unwrap_or(0.0));
            let mods = c.get("mods").unwrap_or("").to_string();
            let set = |i: &mut crate::ui::Input| {
                i.mouse = p;
                i.inside = true;
                i.ctrl = mods.contains('c');
                i.shift = mods.contains('s');
                i.alt = mods.contains('a');
            };
            w.inject(set);
            let down = |double: bool| {
                w.inject(|i| {
                    set(i);
                    i.pressed = true;
                    i.down = true;
                    i.double = double;
                })
            };
            let up = || {
                w.inject(|i| {
                    set(i);
                    i.released = i.down;
                    i.down = false;
                })
            };
            match c.get("ev").unwrap_or("move") {
                "down" => down(false),
                "up" => up(),
                "click" => {
                    down(false);
                    up();
                }
                "double" => {
                    down(false);
                    up();
                    down(true);
                    up();
                }
                "rclick" => {
                    w.inject(|i| i.rpressed = true);
                    w.inject(|i| i.rreleased = true);
                }
                "wheel" => w.inject(|i| i.wheel = pt(c.num("dx").unwrap_or(0.0), c.num("dy").unwrap_or(0.0))),
                "leave" => w.inject(|i| i.inside = false),
                _ => {}
            }
        }
        "key" => {
            let Some((m, vk)) = crate::agent::parse_shortcut(&c.get("key").unwrap_or("").replace("Escape", "Esc")) else { return };
            let k = Key {
                vk,
                ctrl: m.0 & MOD_CONTROL.0 != 0,
                shift: m.0 & MOD_SHIFT.0 != 0,
                alt: m.0 & MOD_ALT.0 != 0,
                repeat: false,
            };
            w.inject(|i| i.keys.push(k));
        }
        "close" => {
            if !w.event(crate::ui::window::Event::Close) {
                w.close();
            }
            w.invalidate();
        }
        "text" => {
            let t = c.get("text").unwrap_or("").to_string();
            w.inject(|i| i.text = t);
        }
        _ => {}
    }
}
