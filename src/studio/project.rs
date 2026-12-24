//! The editable settings of a video and the relation between the source and the timeline.

use crate::annotate::background::Background;
use crate::gfx::*;
use crate::record::events::Events;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// A part of the source that stays in the video. Times are seconds in the source.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub struct Clip {
    pub a: f64,
    pub b: f64,
}
impl Clip {
    pub fn len(&self) -> f64 {
        self.b - self.a
    }
}

/// The smallest length of a zoom in seconds.
pub const MIN_ZOOM: f64 = 0.5;

/// An enlarged part of the video. Times are seconds in the source.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Zoom {
    pub a: f64,
    pub b: f64,
    pub level: f32,
    /// The view follows the pointer. Otherwise it stays at `at`.
    pub follow: bool,
    /// The center, relative to the picture.
    pub at: (f32, f32),
}
impl Default for Zoom {
    fn default() -> Self {
        Zoom { a: 0.0, b: 0.0, level: 1.5, follow: true, at: (0.5, 0.5) }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Project {
    pub clips: Vec<Clip>,
    pub zooms: Vec<Zoom>,

    pub cursor: bool,
    pub cursor_size: f32,
    /// 0 light arrow, 1 dark arrow, 2 circle.
    pub cursor_style: u32,
    pub cursor_smooth: bool,
    pub cursor_idle: bool,
    /// Hides the cursor while the user types text.
    pub cursor_typing: bool,
    pub press: bool,
    pub ripple: bool,
    pub ripple_color: Color,
    pub ripple_size: f32,
    pub ripple_filled: bool,

    pub keys: bool,
    pub keys_all: bool,
    pub keys_size: f32,
    pub keys_light: bool,
    pub keys_pos: u32,

    pub vol_computer: f32,
    pub vol_mic: f32,

    pub camera: bool,
    pub cam_size: f32,
    pub cam_shape: String,
    pub cam_flip: bool,
    /// Column and row of the camera picture, 0 to 2.
    pub cam_pos: (u32, u32),
    pub cam_shrink: bool,
    /// Uses the parts of the recording in which the camera covers the complete picture.
    pub cam_full: bool,

    pub bg: Background,

    /// The strength of the motion blur, 0 to 1.
    pub blur: f32,
    pub blur_cursor: bool,
    pub blur_view: bool,
    /// 0 slow, 1 normal, 2 fast.
    pub zoom_speed: u32,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            clips: vec![],
            zooms: vec![],
            cursor: true,
            cursor_size: 1.3,
            cursor_style: 0,
            cursor_smooth: true,
            cursor_idle: false,
            cursor_typing: true,
            press: true,
            ripple: false,
            ripple_color: rgb(0x0a7aff),
            ripple_size: 0.5,
            ripple_filled: false,
            keys: true,
            keys_all: false,
            keys_size: 0.4,
            keys_light: false,
            keys_pos: 0,
            vol_computer: 1.0,
            vol_mic: 1.0,
            camera: true,
            cam_size: 0.4,
            cam_shape: "rounded".into(),
            cam_flip: true,
            cam_pos: (2, 2),
            cam_shrink: true,
            cam_full: true,
            bg: Background::default(),
            blur: 0.5,
            blur_cursor: true,
            blur_view: true,
            zoom_speed: 1,
        }
    }
}

impl Project {
    pub fn load(file: &Path) -> Option<Project> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }
    pub fn save(&self, file: &Path) {
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = crate::util::write_file(file, &b);
        }
    }
    /// True when the clips fit to a source with this length.
    pub fn fits(&self, secs: f64) -> bool {
        let order = self.clips.windows(2).all(|w| w[0].b <= w[1].a + 1e-6);
        let inside = self.clips.iter().all(|c| c.a >= 0.0 && c.a < c.b && c.b <= secs + 0.05);
        !self.clips.is_empty() && order && inside && self.zooms.iter().all(|z| z.a < z.b && z.level >= 1.0)
    }

    /// The length of the finished video.
    pub fn secs(&self) -> f64 {
        self.clips.iter().map(|c| c.len()).sum()
    }
    /// The clip and the source time for a time of the finished video.
    pub fn source(&self, t: f64) -> (usize, f64) {
        let mut at = 0.0;
        for (i, c) in self.clips.iter().enumerate() {
            if t < at + c.len() || i + 1 == self.clips.len() {
                return (i, (c.a + t - at).clamp(c.a, c.b));
            }
            at += c.len();
        }
        (0, 0.0)
    }
    /// The start of a clip in the finished video.
    pub fn start(&self, clip: usize) -> f64 {
        self.clips[..clip].iter().map(|c| c.len()).sum()
    }
    /// The time in the finished video for a source time. Removed parts map to the cut.
    pub fn timeline(&self, s: f64) -> f64 {
        let mut at = 0.0;
        for c in &self.clips {
            if s < c.a {
                return at;
            }
            if s <= c.b {
                return at + s - c.a;
            }
            at += c.len();
        }
        at
    }

    /// Divides the clip at a time of the finished video. Returns false near an edge.
    pub fn split(&mut self, t: f64) -> bool {
        let (i, s) = self.source(t);
        let Some(c) = self.clips.get(i).copied() else { return false };
        if s - c.a < 0.1 || c.b - s < 0.1 {
            return false;
        }
        self.clips[i].b = s;
        self.clips.insert(i + 1, Clip { a: s, b: c.b });
        true
    }

    /// Whether a zoom is visible in the finished video. In a removed part it is not.
    pub fn shows(&self, z: &Zoom) -> bool {
        self.clips.is_empty() || self.timeline(z.b) - self.timeline(z.a) > 0.05
    }

    /// Corrects zooms that cover each other. This occurs when a part of the source comes back
    /// that contains a zoom and a newer zoom goes across the cut.
    pub fn separate_zooms(&mut self) {
        self.zooms.sort_by(|a, b| a.a.total_cmp(&b.a));
        let mut v: Vec<Zoom> = vec![];
        for mut z in self.zooms.drain(..) {
            if let Some(last) = v.last_mut().filter(|l| l.b > z.a) {
                if z.a - last.a >= MIN_ZOOM {
                    last.b = z.a;
                } else {
                    z.a = last.b;
                    if z.b - z.a < MIN_ZOOM {
                        continue;
                    }
                }
            }
            v.push(z);
        }
        self.zooms = v;
    }

    /// Adds a zoom for each group of clicks in the visible parts.
    pub fn zoom_to_clicks(&mut self, ev: &Events, secs: f64) {
        let mut v: Vec<Zoom> = vec![];
        let clicks = ev.clicks.iter().filter(|c| c.button == 0).map(|c| (c.t as f64, false));
        let mut all: Vec<(f64, bool)> = clicks.chain(ev.keys.iter().filter(|k| !k.shortcut).map(|k| (k.t as f64, true))).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (t, typed) in all {
            let (a, b) = ((t - 0.7).max(0.0), (t + 1.7).min(secs));
            match v.last_mut() {
                Some(z) if a - z.b < 1.2 => z.b = b,
                // Text without a click before it has no known position.
                _ if typed => {}
                _ => v.push(Zoom { a, b, level: 1.8, ..Default::default() }),
            }
        }
        v.retain(|z| z.b - z.a > 0.8 && self.shows(z) && !self.zooms.iter().any(|o| o.a < z.b && z.a < o.b));
        self.zooms.extend(v);
        self.zooms.sort_by(|a, b| a.a.total_cmp(&b.a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::events::Click;

    #[test]
    fn zooms_do_not_cover_each_other() {
        let z = |a: f64, b: f64| Zoom { a, b, ..Default::default() };
        let run = |v: Vec<Zoom>| {
            let mut p = Project { zooms: v, ..Default::default() };
            p.separate_zooms();
            p.zooms.iter().map(|z| (z.a, z.b)).collect::<Vec<_>>()
        };
        assert_eq!(run(vec![z(5.0, 8.0), z(3.0, 9.5)]), [(3.0, 5.0), (5.0, 8.0)]);
        assert_eq!(run(vec![z(3.0, 6.0), z(3.1, 9.0)]), [(3.0, 6.0), (6.0, 9.0)]);
        assert_eq!(run(vec![z(3.0, 6.0), z(3.1, 5.0)]), [(3.0, 6.0)]);
        assert_eq!(run(vec![z(1.0, 2.0), z(2.0, 2.1), z(4.0, 4.1)]), [(1.0, 2.0), (2.0, 2.1), (4.0, 4.1)]);
    }

    #[test]
    fn cuts_change_the_time() {
        let mut p = Project { clips: vec![Clip { a: 0.0, b: 10.0 }], ..Default::default() };
        assert!(p.split(4.0));
        assert!(!p.split(4.05));
        p.clips[1].a = 7.0;
        assert_eq!(p.secs(), 7.0);
        assert_eq!(p.source(5.0), (1, 8.0));
        assert_eq!(p.timeline(8.0), 5.0);
        assert_eq!(p.timeline(5.0), 4.0);
        assert_eq!(p.source(99.0), (1, 10.0));
    }

    #[test]
    fn clicks_make_groups() {
        let k = |t: f32| Click { t, up: t + 0.1, ..Default::default() };
        let ev = Events { clicks: vec![k(2.0), k(3.0), k(9.0)], ..Default::default() };
        let mut p = Project::default();
        p.zoom_to_clicks(&ev, 20.0);
        assert_eq!(p.zooms.len(), 2);
        assert!(p.zooms[0].a < 2.0 && p.zooms[0].b > 4.0);
        p.zoom_to_clicks(&ev, 20.0);
        assert_eq!(p.zooms.len(), 2);
    }

    #[test]
    fn typing_keeps_the_zoom() {
        let key = |t: f32| crate::record::events::Key { t, keys: vec!["A".into()], ..Default::default() };
        let clicks = vec![Click { t: 2.0, up: 2.1, ..Default::default() }];
        let ev = Events { clicks, keys: vec![key(0.1), key(3.0), key(5.0), key(7.0), key(15.0)], ..Default::default() };
        let mut p = Project::default();
        p.zoom_to_clicks(&ev, 20.0);
        assert_eq!(p.zooms.len(), 1);
        assert!((p.zooms[0].a - 1.3).abs() < 0.01 && (p.zooms[0].b - 8.7).abs() < 0.01);
    }
}
