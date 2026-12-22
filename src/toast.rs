//! Short status messages at the bottom of the screen.

use crate::gfx::*;
use crate::ui::window::{self, Opts, View, Win};
use crate::ui::*;

struct Toast {
    icon: &'static str,
    title: String,
    text: String,
    secs: f64,
}

const PAD: f32 = 30.0;

pub fn show(icon: &'static str, title: &str, text: &str) {
    show_for(icon, title, text, 1.9);
}
/// A message with more text, which stays longer.
pub fn show_long(icon: &'static str, title: &str, text: &str) {
    show_for(icon, title, text, 4.0);
}
/// A message for the time of a longer task. The message with the result replaces it.
pub fn busy(icon: &'static str, title: &str, text: &str) {
    show_for(icon, title, text, 30.0);
}
pub fn error(title: &str, text: &str) {
    crate::log!("{title}: {text}");
    show_for("triangle-alert", title, &crate::util::plain_error(text), 4.5);
}

fn show_for(icon: &'static str, title: &str, text: &str, secs: f64) {
    let text: String = {
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if one.chars().count() > 90 {
            one.chars().take(88).collect::<String>() + "…"
        } else {
            one
        }
    };
    let w = render_measure(|c| {
        let a = c.measure(title, &ts(14.0, Color::WHITE).w(600), 0.0).0;
        let b = c.measure(&text, &ts(12.5, Color::WHITE), 0.0).0;
        a.max(b)
    })
    .min(520.0)
        + 74.0;
    let h = if text.is_empty() { 48.0 } else { 62.0 };
    let m = window::monitor_at(window::cursor_pos());
    let s = m.scale;
    let (pw, ph) = ((w + PAD * 2.0) * s, (h + PAD * 2.0) * s);
    let r = rect((m.work.center().x - pw / 2.0).round(), (m.work.b - ph - 34.0 * s).round(), pw.round(), ph.round());
    if let Some(old) = window::find::<Toast>() {
        old.close();
    }
    let t = Toast { icon, title: title.into(), text, secs };
    let o = Opts { click_through: true, exclude: true, ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(t)) {
        crate::log!("toast: {e}");
    }
}

impl View for Toast {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, _w: &Win, _e: window::Event) -> bool {
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let leave = ui.now > self.secs;
        let t = ui.anim_from(id("in"), 0.0, if leave { 0.0 } else { 1.0 }, 16.0);
        if leave && t < 0.01 {
            ui.close = true;
            return;
        }
        if !leave {
            ui.wake_in(self.secs - ui.now + 0.01);
        }
        let r = ui.size.inset(PAD).offset(0.0, (1.0 - t) * 12.0);
        let c = ui.c;
        c.opacity(t, || {
            glass::panel(c, r, (r.h() / 2.0).min(22.0), None);
            let ic = rect(r.l + 14.0, r.t, 28.0, r.h());
            let col = if self.icon == "triangle-alert" { rgb(0xffcc00) } else { rgb(0x32d74b) };
            c.icon_w(self.icon, ic, 20.0, col, 2.2);
            let x = Rect { l: ic.r + 10.0, r: r.r - 16.0, ..r };
            if self.text.is_empty() {
                c.text(&self.title, x, &ts(14.0, rgba(0xffffff, 0.95)).w(600));
            } else {
                c.text(&self.title, Rect { b: r.center().y + 1.0, t: r.t + 9.0, ..x }, &ts(14.0, rgba(0xffffff, 0.95)).w(600));
                c.text(&self.text, Rect { t: r.center().y - 1.0, b: r.b - 9.0, ..x }, &ts(12.5, rgba(0xffffff, 0.6)));
            }
        });
    }
}
