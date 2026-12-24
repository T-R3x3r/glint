//! The dark translucent material of toolbars that float above the screen. It looks like the
//! Acrylic surfaces of Windows 11.

use super::access::Role;
use super::core::*;
use super::widgets::RADIUS;
use crate::gfx::*;

/// Draws a panel. `behind` is the picture below the panel and its position.
pub fn panel(c: &Canvas, r: Rect, radius: f32, behind: Option<(&Image, Rect)>) {
    c.shadow(r, radius, 24.0, 8.0, rgba(0, 0.32));
    c.shadow(r, radius, 3.0, 1.0, rgba(0, 0.25));
    match behind {
        Some((img, at)) => {
            c.blurred(img, at, r, radius, 28.0);
            c.fill_round(r, radius, rgba(0x242424, 0.86));
        }
        None => c.fill_round(r, radius, rgba(0x2c2c2c, 0.98)),
    }
    let px = 1.0 / c.px_scale();
    c.hairline_round(r.inset(-px), radius + px, rgba(0, 0.36));
    c.hairline_round(r, radius, rgba(0xffffff, 0.10));
}

/// A button for use above dimmed screen content. The main button has the accent color.
pub fn pill(ui: &mut Ui, id: Id, r: Rect, icon: Option<&'static str>, label: &str, main: bool) -> Resp {
    let o = ui.interact(id, r);
    ui.node(id, r, Role::Button, label);
    let th = ui.th;
    ui.c.shadow(r, RADIUS, 12.0, 3.0, rgba(0, 0.3));
    let (bg, fg) = if main {
        (th.accent.mix(th.accent_hover, o.h).mix(th.accent_press, o.p), th.on_accent)
    } else {
        (rgba(0x2c2c2c, 0.97).mix(rgba(0x3a3a3a, 1.0), o.h).mix(rgba(0x323232, 1.0), o.p), Color::WHITE)
    };
    ui.c.fill_round(r, RADIUS, bg);
    if !main {
        ui.c.hairline_round(r, RADIUS, rgba(0xffffff, 0.12));
    }
    let st = ts(14.0, fg.alpha(1.0 - 0.2 * o.p));
    let (w, _) = ui.c.measure(label, &st, 0.0);
    let iw = if icon.is_some() { 24.0 } else { 0.0 };
    let x = r.center().x - (w + iw) / 2.0;
    if let Some(i) = icon {
        ui.c.icon(i, rect(x, r.t, 16.0, r.h()), 16.0, fg);
    }
    ui.c.text(label, rect(x + iw, r.t, w + 2.0, r.h()), &st);
    if o.hover {
        ui.cursor = Cursor::Arrow;
    }
    o
}

pub fn pill_width(c: &Canvas, icon: bool, label: &str) -> f32 {
    c.measure(label, &ts(14.0, Color::WHITE), 0.0).0.ceil() + if icon { 24.0 } else { 0.0 } + 28.0
}

/// A text hint in a dark panel, centered at `at`.
pub fn hint(ui: &mut Ui, at: Pt, text: &str, opacity: f32) {
    let st = ts(14.0, rgba(0xffffff, opacity)).center();
    let (w, _) = ui.c.measure(text, &st, 0.0);
    let r = Rect::centered(at, w + 32.0, 40.0).round();
    ui.c.shadow(r, 8.0, 20.0, 6.0, rgba(0, 0.3 * opacity));
    ui.c.fill_round(r, 8.0, rgba(0x2c2c2c, 0.97 * opacity));
    ui.c.hairline_round(r, 8.0, rgba(0xffffff, 0.12 * opacity));
    ui.c.text(text, r, &st);
}
