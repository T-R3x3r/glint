//! Colors for the light and dark appearance.

use crate::gfx::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Theme {
    pub dark: bool,
    pub bg: Color,
    /// Toolbars and side bars.
    pub bar: Color,
    /// The area around the document in editors.
    pub canvas: Color,
    pub card: Color,
    pub popover: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub line: Color,
    pub ctl: Color,
    pub ctl_hover: Color,
    pub ctl_press: Color,
    pub track: Color,
    pub field: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub danger: Color,
    pub knob: Color,
}

pub static DARK: Theme = Theme {
    dark: true,
    bg: rgb(0x1c1c1e),
    bar: rgb(0x212123),
    canvas: rgb(0x171718),
    card: rgba(0xffffff, 0.05),
    popover: rgb(0x2a2a2d),
    text: rgba(0xffffff, 0.94),
    text2: rgba(0xffffff, 0.58),
    text3: rgba(0xffffff, 0.34),
    line: rgba(0xffffff, 0.09),
    ctl: rgba(0xffffff, 0.09),
    ctl_hover: rgba(0xffffff, 0.15),
    ctl_press: rgba(0xffffff, 0.07),
    track: rgba(0xffffff, 0.15),
    field: rgba(0x000000, 0.28),
    accent: rgb(0x0a7aff),
    accent_hover: rgb(0x2b8dff),
    danger: rgb(0xff453a),
    knob: rgb(0xe9e9ec),
};

pub static LIGHT: Theme = Theme {
    dark: false,
    bg: rgb(0xfafafb),
    bar: rgb(0xf1f1f4),
    canvas: rgb(0xe6e6ea),
    card: rgba(0x000000, 0.032),
    popover: rgb(0xffffff),
    text: rgba(0x000000, 0.88),
    text2: rgba(0x000000, 0.55),
    text3: rgba(0x000000, 0.33),
    line: rgba(0x000000, 0.09),
    ctl: rgba(0x000000, 0.06),
    ctl_hover: rgba(0x000000, 0.105),
    ctl_press: rgba(0x000000, 0.15),
    track: rgba(0x000000, 0.13),
    field: rgb(0xffffff),
    accent: rgb(0x0a7aff),
    accent_hover: rgb(0x2b8dff),
    danger: rgb(0xe5352b),
    knob: rgb(0xffffff),
};

static IS_DARK: AtomicBool = AtomicBool::new(true);

pub fn set_dark(d: bool) {
    IS_DARK.store(d, Ordering::Relaxed);
}
pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}
pub fn current() -> &'static Theme {
    if is_dark() {
        &DARK
    } else {
        &LIGHT
    }
}
