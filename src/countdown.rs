//! A countdown in the center of an area, before a timed capture or a recording.

use crate::gfx::*;
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::util;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

struct Countdown {
    total: f64,
    /// The value is true when the time ran out and false after a cancel.
    done: Option<Box<dyn FnOnce(bool)>>,
    last: i32,
}

const SIZE: f32 = 172.0;

/// Calls `done` with true after `secs` seconds. A click or the Esc key cancels the
/// countdown and calls it with false.
pub fn run(area: Rect, secs: u32, done: impl FnOnce(bool) + 'static) {
    if secs == 0 {
        return done(true);
    }
    let m = window::monitor_at(area.center());
    let q = SIZE * m.scale;
    let r = Rect::centered(area.center(), q, q).clamp_into(&m.rect).round();
    let v = Countdown { total: secs as f64, done: Some(Box::new(done)), last: secs as i32 + 1 };
    match window::open(Opts { exclude: true, ..Opts::popup(r) }, Box::new(v)) {
        // Tests must not take keys from the user.
        Ok(_) if crate::testing::headless() => {}
        Ok(w) => unsafe {
            let _ = RegisterHotKey(Some(w.hwnd), 1, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
        },
        Err(e) => crate::log!("countdown: {e}"),
    }
}

/// Closes an open countdown. Its function is not called.
pub fn cancel() {
    if let Some(w) = window::find::<Countdown>() {
        w.with::<Countdown, _>(|c| c.done = None);
        w.close();
    }
}

impl View for Countdown {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let Event::Destroyed = e {
            unsafe {
                let _ = UnregisterHotKey(Some(HWND(w.hwnd.0)), 1);
            }
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let left = self.total - ui.now;
        if left <= 0.0 {
            ui.close = true;
            if let Some(f) = self.done.take() {
                ui.defer(move || f(true));
            }
            return;
        }
        ui.animating = true;
        let n = left.ceil() as i32;
        if n != self.last {
            self.last = n;
            ui.anim_set(id("pop"), 0.0);
            util::play(util::Sound::Tick);
        }
        let pop = ui.anim(id("pop"), 1.0, 11.0);
        let o = ui.interact(id("all"), ui.size);
        let c = ui.c;
        let m = ui.size.center();
        let rad = 58.0;
        let b = Rect::centered(m, rad * 2.0, rad * 2.0);
        glass::panel(c, b, rad, None);
        c.stroke_circle(m, rad - 9.0, 4.0, rgba(0xffffff, 0.12));
        // The arc shows the time that is left.
        let part = (left / self.total) as f32;
        let pts: Vec<Pt> = (0..=(96.0 * part).ceil() as i32)
            .map(|i| {
                let a = (i as f32 / 96.0).min(part) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                pt(m.x + a.cos() * (rad - 9.0), m.y + a.sin() * (rad - 9.0))
            })
            .collect();
        if pts.len() > 1 {
            if let Some(g) = c.poly(&pts, false) {
                c.stroke_geo(&g, 4.0, ui.th.accent);
            }
        }
        if o.hover {
            c.icon_w("x", b, 40.0, rgba(0xffffff, 0.95), 2.0);
            ui.cursor = Cursor::Hand;
        } else {
            let st = ts(50.0 + 12.0 * (1.0 - pop), rgba(0xffffff, 0.4 + 0.58 * pop)).w(600).center();
            c.text(&n.to_string(), b, &st);
        }
        if o.clicked || ui.key(VK_ESCAPE, "") {
            if let Some(f) = self.done.take() {
                ui.defer(move || f(false));
            }
            ui.close = true;
        }
    }
}
