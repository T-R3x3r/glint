//! Names of keyboard keys, for shortcuts and for the keystroke display.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

const NAMES: &[(&str, VIRTUAL_KEY)] = &[
    ("PrintScreen", VK_SNAPSHOT),
    ("Space", VK_SPACE),
    ("Enter", VK_RETURN),
    ("Tab", VK_TAB),
    ("Esc", VK_ESCAPE),
    ("Backspace", VK_BACK),
    ("Delete", VK_DELETE),
    ("Insert", VK_INSERT),
    ("Home", VK_HOME),
    ("End", VK_END),
    ("PageUp", VK_PRIOR),
    ("PageDown", VK_NEXT),
    ("Left", VK_LEFT),
    ("Right", VK_RIGHT),
    ("Up", VK_UP),
    ("Down", VK_DOWN),
    ("Pause", VK_PAUSE),
    ("ScrollLock", VK_SCROLL),
    ("Num*", VK_MULTIPLY),
    ("NumPlus", VK_ADD),
    ("Num-", VK_SUBTRACT),
    ("Num/", VK_DIVIDE),
    ("Num.", VK_DECIMAL),
    (";", VK_OEM_1),
    ("=", VK_OEM_PLUS),
    (",", VK_OEM_COMMA),
    ("-", VK_OEM_MINUS),
    (".", VK_OEM_PERIOD),
    ("/", VK_OEM_2),
    ("`", VK_OEM_3),
    ("[", VK_OEM_4),
    ("\\", VK_OEM_5),
    ("]", VK_OEM_6),
    ("'", VK_OEM_7),
];

/// The key code for a name such as `F5`, `A` or `PrintScreen`.
pub fn code(name: &str) -> Option<u16> {
    if let Some(k) = NAMES.iter().find(|n| n.0.eq_ignore_ascii_case(name)) {
        return Some(k.1 .0);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(VK_F1.0 + n - 1);
    }
    if let Some(n) = name.strip_prefix("Num").and_then(|n| n.parse::<u16>().ok()) {
        return (n < 10).then_some(VK_NUMPAD0.0 + n);
    }
    let mut c = name.chars();
    match (c.next(), c.next()) {
        (Some(k), None) if k.is_ascii_alphanumeric() => Some(k.to_ascii_uppercase() as u16),
        _ => None,
    }
}

pub fn name(vk: u16) -> Option<String> {
    if let Some(k) = NAMES.iter().find(|n| n.1 .0 == vk) {
        return Some(k.0.to_string());
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5a => Some((vk as u8 as char).to_string()),
        0x60..=0x69 => Some(format!("Num{}", vk - 0x60)),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6f)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_codes_match() {
        for vk in 1..255u16 {
            if let Some(n) = name(vk) {
                assert_eq!(code(&n), Some(vk), "{n}");
            }
        }
    }
}
