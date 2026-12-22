//! The dark translucent material of toolbars that float above the screen.

use super::core::*;
use super::theme::{self, Theme};
use crate::gfx::*;

/// Draws a panel. `behind` is the picture below the panel and its position.
pub fn panel(c: &Canvas, r: Rect, radius: f32, behind: Option<(&Image, Rect)>) {
    c.shadow(r, radius, 26.0, 8.0, rgba(0, 0.38));
    c.shadow(r, radius, 4.0, 1.0, rgba(0, 0.3));
    match behind {
        Some((img, at)) => {
            c.blurred(img, at, r, radius, 22.0);
            c.fill_round(r, radius, rgba(0x1f1f22, 0.78));
        }
        None => c.fill_round(r, radius, rgba(0x262629, 0.97)),
    }
    c.hairline_round(r, radius, rgba(0, 0.5));
    let px = 1.0 / c.px_scale();
    c.hairline_round(r.inset(px), radius - px, rgba(0xffffff, 0.13));
}

pub fn theme() -> &'static Theme {
    &theme::DARK
}

/// A light or dark pill button for use above dimmed screen content.
pub fn pill(ui: &mut Ui, id: Id, r: Rect, icon: Option<&'static str>, label: &str, light: bool) -> Resp {
    let o = ui.interact(id, r);
    let rad = r.h() / 2.0;
    let r = r.inset(0.8 * o.p);
    ui.c.shadow(r, rad, 12.0, 3.0, rgba(0, 0.35));
    let (bg, fg) = if light {
        (rgb(0xf4f4f6).mix(Color::WHITE, o.h), rgb(0x1a1a1c))
    } else {
        (rgba(0x2b2b2e, 0.96).mix(rgba(0x3b3b3f, 1.0), o.h), rgba(0xffffff, 0.92))
    };
    ui.c.fill_round(r, rad, bg);
    if !light {
        ui.c.hairline_round(r, rad, rgba(0xffffff, 0.14));
    }
    let st = ts(13.0, fg).w(600);
    let (w, _) = ui.c.measure(label, &st, 0.0);
    let iw = if icon.is_some() { 21.0 } else { 0.0 };
    let x = r.center().x - (w + iw) / 2.0;
    if let Some(i) = icon {
        ui.c.icon_w(i, rect(x - 1.0, r.t, 16.0, r.h()), 15.0, fg, 2.2);
    }
    ui.c.text(label, rect(x + iw, r.t, w + 2.0, r.h()), &st);
    if o.hover {
        ui.cursor = Cursor::Arrow;
    }
    o
}

pub fn pill_width(c: &Canvas, icon: bool, label: &str) -> f32 {
    c.measure(label, &ts(13.0, Color::WHITE).w(600), 0.0).0.ceil() + if icon { 21.0 } else { 0.0 } + 28.0
}

/// A text hint in a light capsule, centered at `at`.
pub fn hint(ui: &mut Ui, at: Pt, text: &str, opacity: f32) {
    let st = ts(14.0, rgba(0x1a1a1c, opacity)).w(500).center();
    let (w, _) = ui.c.measure(text, &st, 0.0);
    let r = Rect::centered(at, w + 36.0, 38.0).round();
    ui.c.shadow(r, 19.0, 22.0, 6.0, rgba(0, 0.35 * opacity));
    ui.c.fill_round(r, 19.0, rgba(0xf4f4f6, opacity));
    ui.c.text(text, r, &st);
}
