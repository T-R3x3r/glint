//! Colors for the light and dark appearance. The values are the ones of the Windows 11 controls.
//! The accent color is the one that the user selected in the Windows settings.

use crate::gfx::*;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

pub struct Theme {
    pub dark: bool,
    /// The color of a window. Windows with a Mica backdrop do not use it.
    pub bg: Color,
    /// Toolbars and side bars.
    pub bar: Color,
    /// The area around the document in editors.
    pub canvas: Color,
    pub card: Color,
    pub card_line: Color,
    pub popover: Color,
    pub popover_line: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub line: Color,
    /// Buttons with a background.
    pub ctl: Color,
    pub ctl_hover: Color,
    pub ctl_press: Color,
    /// The edge of buttons and fields.
    pub ctl_line: Color,
    /// The edge of a control at the side of the light: the top in dark, the bottom in light mode.
    pub ctl_edge: Color,
    /// Controls that have a background only below the pointer.
    pub subtle: Color,
    pub subtle_press: Color,
    /// The outline of switches and check boxes, and the empty part of sliders.
    pub strong: Color,
    pub track: Color,
    pub field: Color,
    pub field_focus: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_press: Color,
    /// Text and icons on the accent color.
    pub on_accent: Color,
    /// Links and marks in the accent color on a normal background.
    pub accent_text: Color,
    pub knob: Color,
}

const fn dark_theme(p: &Palette) -> Theme {
    Theme {
        dark: true,
        bg: rgb(0x202020),
        bar: rgb(0x202020),
        canvas: rgb(0x191919),
        card: rgba(0xffffff, 0.051),
        card_line: rgba(0x000000, 0.20),
        popover: rgb(0x2c2c2c),
        popover_line: rgba(0xffffff, 0.085),
        text: rgb(0xffffff),
        text2: rgba(0xffffff, 0.786),
        text3: rgba(0xffffff, 0.544),
        line: rgba(0xffffff, 0.084),
        ctl: rgba(0xffffff, 0.061),
        ctl_hover: rgba(0xffffff, 0.084),
        ctl_press: rgba(0xffffff, 0.033),
        ctl_line: rgba(0xffffff, 0.070),
        ctl_edge: rgba(0xffffff, 0.093),
        subtle: rgba(0xffffff, 0.061),
        subtle_press: rgba(0xffffff, 0.042),
        strong: rgba(0xffffff, 0.544),
        track: rgba(0xffffff, 0.16),
        field: rgba(0xffffff, 0.061),
        field_focus: rgb(0x1f1f1f),
        accent: p.light2,
        accent_hover: p.light2.mix(rgb(0x202020), 0.1),
        accent_press: p.light2.mix(rgb(0x202020), 0.2),
        on_accent: rgb(0x000000),
        accent_text: p.light3,
        knob: rgb(0x454545),
    }
}

const fn light_theme(p: &Palette) -> Theme {
    Theme {
        dark: false,
        bg: rgb(0xf3f3f3),
        bar: rgb(0xf3f3f3),
        canvas: rgb(0xe6e6e6),
        card: rgba(0xffffff, 0.70),
        card_line: rgba(0x000000, 0.058),
        popover: rgb(0xfbfbfb),
        popover_line: rgba(0x000000, 0.09),
        text: rgba(0x000000, 0.894),
        text2: rgba(0x000000, 0.61),
        text3: rgba(0x000000, 0.447),
        line: rgba(0x000000, 0.08),
        ctl: rgba(0xffffff, 0.70),
        ctl_hover: rgba(0xf4f4f4, 0.60),
        ctl_press: rgba(0xf0f0f0, 0.40),
        ctl_line: rgba(0x000000, 0.058),
        ctl_edge: rgba(0x000000, 0.16),
        subtle: rgba(0x000000, 0.037),
        subtle_press: rgba(0x000000, 0.024),
        strong: rgba(0x000000, 0.447),
        track: rgba(0x000000, 0.14),
        field: rgba(0xffffff, 0.70),
        field_focus: rgb(0xffffff),
        accent: p.dark1,
        accent_hover: p.dark1.mix(rgb(0xf3f3f3), 0.1),
        accent_press: p.dark1.mix(rgb(0xf3f3f3), 0.2),
        on_accent: rgb(0xffffff),
        accent_text: p.dark2,
        knob: rgb(0xffffff),
    }
}

/// The variants of the accent color that Windows calculates.
#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    light3: Color,
    light2: Color,
    dark1: Color,
    dark2: Color,
}

/// The standard blue of Windows 11.
const BLUE: Palette = Palette { light3: rgb(0x99ebff), light2: rgb(0x4cc2ff), dark1: rgb(0x0067c0), dark2: rgb(0x003e92) };

static DARK: Theme = dark_theme(&BLUE);
static LIGHT: Theme = light_theme(&BLUE);
static DARK_NOW: AtomicPtr<Theme> = AtomicPtr::new(&raw const DARK as *mut Theme);
static LIGHT_NOW: AtomicPtr<Theme> = AtomicPtr::new(&raw const LIGHT as *mut Theme);
static IS_DARK: AtomicBool = AtomicBool::new(true);

/// Reads the 32 bytes of the registry value `AccentPalette`: three light variants, the color and
/// three dark variants, each with red, green, blue and an unused byte.
pub fn palette(b: &[u8]) -> Option<Palette> {
    let at = |n: usize| b.get(n * 4..n * 4 + 3).map(|v| rgb((v[0] as u32) << 16 | (v[1] as u32) << 8 | v[2] as u32));
    Some(Palette { light3: at(0)?, light2: at(1)?, dark1: at(4)?, dark2: at(5)? })
}

/// Changes the accent color. Drawing code keeps references to a theme, thus an old theme is not
/// released. A user changes the color only a few times.
pub fn set_accent(p: Option<Palette>) {
    let p = p.unwrap_or(BLUE);
    if p.light2 != dark().accent || p.dark1 != light().accent || p.light3 != dark().accent_text {
        DARK_NOW.store(Box::leak(Box::new(dark_theme(&p))), Ordering::Relaxed);
        LIGHT_NOW.store(Box::leak(Box::new(light_theme(&p))), Ordering::Relaxed);
    }
}

pub fn dark() -> &'static Theme {
    // The pointer is always a static or a leaked theme.
    unsafe { &*DARK_NOW.load(Ordering::Relaxed) }
}
pub fn light() -> &'static Theme {
    unsafe { &*LIGHT_NOW.load(Ordering::Relaxed) }
}
pub fn set_dark(d: bool) {
    IS_DARK.store(d, Ordering::Relaxed);
}
pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}
pub fn current() -> &'static Theme {
    if is_dark() {
        dark()
    } else {
        light()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accent_color_comes_from_the_palette() {
        let mut b = vec![0u8; 32];
        b[4..7].copy_from_slice(&[0x10, 0x20, 0x30]);
        b[16..19].copy_from_slice(&[0x40, 0x50, 0x60]);
        let p = palette(&b).unwrap();
        assert!(p.light2 == rgb(0x102030) && p.dark1 == rgb(0x405060));
        assert!(palette(&b[..10]).is_none());
    }
}
