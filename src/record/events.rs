//! The pointer path, the clicks and the keys of a recording. The live recorder and the
//! studio editor use the same data to draw their effects.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A pointer picture. The file is next to the event list.
#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Shape {
    pub file: String,
    /// The name of a system pointer such as "arrow", or an empty text.
    pub kind: String,
    pub hot: (f32, f32),
    pub size: (f32, f32),
}

#[derive(Clone, Copy, Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Click {
    pub t: f32,
    /// The time of the release. It is negative while the button is down.
    pub up: f32,
    pub x: f32,
    pub y: f32,
    /// 0 left, 1 right, 2 middle.
    pub button: u8,
}

#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Key {
    pub t: f32,
    /// The modifiers and the key, or one typed character. The list is empty when only the time
    /// of a typed character is known.
    pub keys: Vec<String>,
    /// A key with modifiers or a function key. Other keys are typed text.
    pub shortcut: bool,
    /// Only modifiers, without another key.
    pub mods: bool,
    /// The time when the last key of a shortcut went up. It is negative while a key is down.
    pub end: f32,
}

/// Times are in seconds from the start. Positions are pixels inside the recorded area.
#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Events {
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub shapes: Vec<Shape>,
    /// Time, position and index of the shape. The index is -1 while the pointer is hidden.
    pub path: Vec<(f32, f32, f32, i16)>,
    pub clicks: Vec<Click>,
    pub keys: Vec<Key>,
    /// Changes of the camera picture between its small form (0) and the complete area (1).
    pub cam_full: Vec<(f32, f32)>,
    /// The user did not want the computer sound, but it was recorded for later use.
    pub computer_off: bool,
    /// The user did not want the keystroke display. The shortcuts are here for later use.
    pub keys_off: bool,
}

impl Events {
    /// How far the camera picture covers the video at a time.
    pub fn camera_full(&self, t: f32) -> f32 {
        let i = self.cam_full.partition_point(|p| p.0 <= t);
        let a = if i == 0 { (0.0, 0.0) } else { self.cam_full[i - 1] };
        match self.cam_full.get(i) {
            Some(b) if b.0 - a.0 < 0.1 => a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0).max(1e-4),
            _ => a.1,
        }
    }

    pub fn load(dir: &Path) -> Option<Events> {
        let mut e: Events = serde_json::from_slice(&std::fs::read(dir.join("events.json")).ok()?).ok()?;
        // After a crash, the list does not contain the release of the last keys.
        e.keys.iter_mut().filter(|k| k.end < 0.0).for_each(|k| k.end = k.t);
        Some(e)
    }
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        // The recorder saves the list again and again. A crash must not leave half a file.
        let tmp = dir.join(format!("events-{:x}.part", crate::util::random()));
        std::fs::write(&tmp, serde_json::to_vec(self).unwrap_or_default())?;
        std::fs::rename(&tmp, dir.join("events.json"))
    }
    /// The position and the shape at a time.
    pub fn pointer(&self, t: f32) -> Option<(f32, f32, i16)> {
        let i = self.path.partition_point(|p| p.0 <= t);
        let a = self.path.get(i.saturating_sub(1))?;
        let Some(b) = self.path.get(i) else { return Some((a.1, a.2, a.3)) };
        // A long time between two points means that the pointer did not move.
        if t < a.0 || b.0 - a.0 > 0.1 {
            return Some((a.1, a.2, a.3));
        }
        let k = (t - a.0) / (b.0 - a.0).max(1e-4);
        Some((a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k, a.3))
    }
}

/// How visible a click effect is at a time after the press.
pub struct ClickView {
    /// The growth of the ring. The value is 1 while the button is down.
    pub size: f32,
    pub alpha: f32,
}

const HOLD: f32 = 0.16;

pub fn click_view(c: &Click, t: f32, animate: bool) -> Option<ClickView> {
    let age = t - c.t;
    if age < 0.0 {
        return None;
    }
    // Short clicks stay visible for some frames.
    let up = if c.up < 0.0 { f32::MAX } else { (c.up - c.t).max(HOLD) };
    let after = (age - up).max(0.0);
    if !animate {
        return (after <= 0.0).then_some(ClickView { size: 1.0, alpha: 1.0 });
    }
    let (inn, out) = ((age / 0.14).min(1.0), after / 0.3);
    if out >= 1.0 {
        return None;
    }
    let ease = 1.0 - (1.0 - inn).powi(3);
    Some(ClickView { size: 0.45 + 0.55 * ease + 0.35 * (1.0 - (1.0 - out).powi(2)), alpha: ease * (1.0 - out) })
}

impl Key {
    /// The key is text with a known character.
    pub fn text(&self) -> bool {
        !self.shortcut && !self.keys.is_empty()
    }

    /// The end of the label at the time `t`. `None` means that there is no label.
    fn visible(&self, t: f32) -> Option<f32> {
        let end = if self.end < 0.0 { t.max(self.t) } else { self.end };
        if self.mods {
            // Modifiers are usually the first part of a shortcut. They count only when the user
            // holds them for some time.
            return (t >= self.t + HELD && end >= self.t + HELD).then_some(end);
        }
        Some(end.max(self.t + SHOW))
    }
}

pub struct KeysView {
    pub parts: Vec<String>,
    pub alpha: f32,
    /// The size factor of the entry animation.
    pub pop: f32,
}

const SHOW: f32 = 1.5;
const HELD: f32 = 0.3;
const FADE: f32 = 0.25;

/// The key label at a time. `all` adds typed text to the shortcuts.
pub fn keys_view(keys: &[Key], t: f32, all: bool) -> Option<KeysView> {
    let n = keys.partition_point(|k| k.t <= t);
    let shown = |k: &Key| (k.shortcut || all && k.text()) && k.visible(t).is_some();
    let last = keys[..n].iter().rposition(shown)?;
    let k = &keys[last];
    let end = k.visible(t)?;
    if t > end + FADE {
        return None;
    }
    let (mut parts, mut start) = (k.keys.clone(), k.t);
    if k.mods {
        start = k.t + HELD;
    } else if k.shortcut {
        // The same shortcut again shows a counter.
        let same = keys[..=last].iter().rev().filter(|p| !p.mods).take_while(|p| p.keys == k.keys && k.t - p.t < 2.5).count();
        if same > 1 {
            parts.push(format!("×{same}"));
        }
    } else {
        let mut text: Vec<&str> = vec![];
        let mut at = k.t;
        for p in keys[..=last].iter().rev() {
            if !p.text() || at - p.t > 1.2 || text.len() >= 18 {
                break;
            }
            text.push(p.keys.last().map_or("", |s| s.as_str()));
            at = p.t;
        }
        start = at;
        text.reverse();
        parts = vec![text.concat()];
    }
    let pop = ((t - start) / 0.12).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - pop) * (1.0 - pop);
    let out = ((t - end) / FADE).clamp(0.0, 1.0);
    Some(KeysView { parts, alpha: ease * (1.0 - out), pop: 0.86 + 0.14 * ease })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: f32, s: &str, shortcut: bool) -> Key {
        Key { t, keys: s.split('+').map(String::from).collect(), shortcut, ..Default::default() }
    }

    #[test]
    fn held_keys_stay_visible() {
        let label = |k: &[Key], t: f32| keys_view(k, t, false).map(|v| v.parts.join("+"));
        let ctrl = Key { mods: true, end: -1.0, ..key(1.0, "Ctrl", true) };
        assert_eq!(label(std::slice::from_ref(&ctrl), 1.1), None);
        assert_eq!(label(std::slice::from_ref(&ctrl), 9.0).unwrap(), "Ctrl");
        assert_eq!(label(&[Key { end: 1.1, ..ctrl.clone() }], 1.5), None);
        assert_eq!(label(&[Key { end: 4.0, ..ctrl.clone() }], 4.5), None);
        let save = Key { end: -1.0, ..key(1.5, "Ctrl+S", true) };
        assert_eq!(label(&[ctrl.clone(), save.clone()], 8.0).unwrap(), "Ctrl+S");
        assert_eq!(label(&[ctrl.clone(), Key { end: 1.6, ..save.clone() }], 2.9).unwrap(), "Ctrl+S");
        // The same shortcut again counts also with a new press of the modifiers.
        let two = [ctrl.clone(), Key { end: 1.6, ..save }, Key { t: 1.9, end: 2.2, ..ctrl }, key(2.0, "Ctrl+S", true)];
        assert_eq!(label(&two, 2.3).unwrap(), "Ctrl+S+×2");
    }

    #[test]
    fn typed_text_is_joined() {
        let k = [key(1.0, "h", false), key(1.2, "i", false), key(3.0, "Ctrl+S", true), key(3.3, "Ctrl+S", true)];
        assert_eq!(keys_view(&k, 1.5, true).unwrap().parts, ["hi"]);
        assert!(keys_view(&k, 1.5, false).is_none());
        assert_eq!(keys_view(&k, 3.1, false).unwrap().parts, ["Ctrl", "S"]);
        assert_eq!(keys_view(&k, 3.4, false).unwrap().parts, ["Ctrl", "S", "×2"]);
        assert!(keys_view(&k, 6.0, true).is_none());
        // Without the characters, there is nothing to show.
        assert!(keys_view(&[Key { t: 1.0, ..Default::default() }], 1.5, true).is_none());
    }

    #[test]
    fn pointer_between_points() {
        let e = Events { path: vec![(0.0, 0.0, 0.0, 0), (0.05, 10.0, 0.0, 0), (2.0, 50.0, 0.0, 0)], ..Default::default() };
        assert!((e.pointer(0.025).unwrap().0 - 5.0).abs() < 0.01);
        assert_eq!(e.pointer(1.0).unwrap().0, 10.0);
        assert_eq!(e.pointer(9.0).unwrap().0, 50.0);
    }

    #[test]
    fn click_has_an_end() {
        let c = Click { t: 1.0, up: 1.05, x: 0.0, y: 0.0, button: 0 };
        assert!(click_view(&c, 0.9, true).is_none());
        assert!(click_view(&c, 1.1, true).is_some());
        assert!(click_view(&c, 2.0, true).is_none());
        assert!(click_view(&Click { up: -1.0, ..c }, 5.0, false).is_some());
    }
}
