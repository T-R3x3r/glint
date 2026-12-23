//! Draws one moment of the finished video: background, picture, pointer, clicks, keys and
//! camera. The preview and the export use the same code.

use super::cursor::Set;
use super::decode::{Frame, Pcm};
use super::motion::{Motion, View};
use super::project::Project;
use crate::annotate::background::Placement;
use crate::gfx::*;
use crate::record::events::{click_view, keys_view, Events};
use crate::record::paint::{self, ClickStyle, KeyStyle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;

/// The files and facts of a recording. They do not change during an edit.
pub struct Source {
    pub screen: PathBuf,
    pub camera: Option<PathBuf>,
    /// The picture has no pointer. The studio draws it.
    pub raw: bool,
    pub ev: Events,
    pub w: f32,
    pub h: f32,
    pub secs: f64,
    pub fps: f64,
    pub cursors: Vec<Set>,
    /// A picture from the start, for blurred backgrounds.
    pub first: Image,
    pub edge: Color,
}

/// The sound tracks. They load after the window opens.
#[derive(Clone, Default)]
pub struct Tracks {
    pub computer: Option<Arc<Pcm>>,
    pub mic: Option<Arc<Pcm>>,
}

/// The sound tracks of a video while a thread loads them.
#[derive(Clone, Default)]
pub struct Loading(Arc<(Mutex<Option<Tracks>>, Condvar)>);
impl Loading {
    pub fn set(&self, t: Tracks) {
        *self.0 .0.lock().unwrap() = Some(t);
        self.0 .1.notify_all();
    }
    /// The result is `None` until the tracks are complete.
    pub fn get(&self) -> Option<Tracks> {
        self.0 .0.lock().unwrap().clone()
    }
    /// Waits until the tracks are complete. The result is `None` after a cancel.
    pub fn wait(&self, cancel: &AtomicBool) -> Option<Tracks> {
        let mut t = self.0 .0.lock().unwrap();
        while t.is_none() && !cancel.load(Ordering::Relaxed) {
            t = self.0 .1.wait_timeout(t, Duration::from_millis(50)).unwrap().0;
        }
        t.clone()
    }
}

/// The pictures of one moment.
pub struct Pics<'a> {
    pub screen: Option<&'a ID2D1Bitmap1>,
    pub camera: Option<&'a ID2D1Bitmap1>,
}

pub struct Scene<'a> {
    pub src: &'a Source,
    pub p: &'a Project,
    pub motion: &'a Motion,
    /// The largest number of steps for motion blur.
    pub steps: u32,
    /// Uses the best and slowest filter for the picture.
    pub fine: bool,
}

pub fn bitmap(c: &Canvas, f: &Frame) -> Option<ID2D1Bitmap1> {
    f.tex.cast::<IDXGISurface>().and_then(|s| c.surface_bitmap(&s, false)).ok()
}

/// The size of the finished video in pixels of the source.
pub fn placement(src: &Source, p: &Project) -> Placement {
    let (w, h) = p.bg.visible(src.w, src.h);
    // The alignment selects the visible part of a cut video that has no pointer.
    let align = if p.bg.crop && p.bg.ratio.is_some() && src.ev.path.is_empty() { (1, 1) } else { p.bg.align };
    p.bg.place_at(w, h, align)
}

/// The place of the complete picture. Only the part in the content area is visible.
pub fn picture(src: &Source, m: &Motion, pl: &Placement, t: f64) -> Rect {
    let p = m.pan(t);
    let (kx, ky) = (src.w / src.ev.w.max(1.0), src.h / src.ev.h.max(1.0));
    rect(pl.content.l - p.0 * kx, pl.content.t - p.1 * ky, src.w, src.h)
}

/// Calculates the movement for the current settings.
pub fn motion(src: &Source, p: &Project) -> Motion {
    let pl = placement(src, p);
    let (kx, ky) = (src.w / src.ev.w.max(1.0), src.h / src.ev.h.max(1.0));
    let part = p.bg.visible(src.w, src.h);
    Motion::new(p, &src.ev, src.secs, (part.0 / kx, part.1 / ky), |x, y| ((pl.content.l + x * kx) / pl.w, (pl.content.t + y * ky) / pl.h))
}

impl Scene<'_> {
    pub fn draw(&self, c: &Canvas, out: Rect, t: f64, pics: &Pics) {
        let pl = placement(self.src, self.p);
        let k = out.w() / pl.w;
        let view = self.motion.view(t);
        // The time during which the shutter of the virtual camera is open.
        let open = self.p.blur as f64 * 0.032;
        let mut n = 1;
        if self.p.blur_view && self.p.blur > 0.0 {
            let (a, b) = (self.motion.view(t - open / 2.0), self.motion.view(t + open / 2.0));
            let far = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
                .iter()
                .map(|q| (project(&a, *q) - project(&b, *q)).len())
                .fold(0.0, f32::max);
            let (p, q) = (self.motion.pan(t - open / 2.0), self.motion.pan(t + open / 2.0));
            let far = far + (p.0 - q.0).hypot(p.1 - q.1) * view.zoom * self.src.w / self.src.ev.w.max(1.0) / pl.w;
            n = ((far * out.w() / c_unit(c) / 2.2).ceil() as u32).clamp(1, self.steps);
        }
        c.clip(out, || {
            for i in 0..n {
                let s = t + open * ((i as f64 + 0.5) / n as f64 - 0.5);
                let s = if n == 1 { t } else { s };
                // Equal weights for all steps: each one covers a smaller part of the sum.
                if i == 0 {
                    self.world(c, out, k, &pl, s, pics, n == 1);
                } else {
                    c.opacity(1.0 / (i + 1) as f32, || self.world(c, out, k, &pl, s, pics, false));
                }
            }
            self.overlay(c, out, t, &view, pics);
        });
    }

    /// Everything that a zoom enlarges.
    #[allow(clippy::too_many_arguments)]
    fn world(&self, c: &Canvas, out: Rect, k: f32, pl: &Placement, t: f64, pics: &Pics, blur: bool) {
        let v = self.motion.view(t);
        let z = k * v.zoom;
        let m = scale_translate(z, out.center().x - v.x * pl.w * z, out.center().y - v.y * pl.h * z);
        c.with(m, || {
            let all = rect(0.0, 0.0, pl.w, pl.h);
            self.p.bg.draw_fill(c, all, Some(&self.src.first));
            let full = picture(self.src, self.motion, pl, t);
            let content = || {
                if let Some(b) = pics.screen {
                    let mode = if self.fine {
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                    } else {
                        D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR
                    };
                    unsafe { c.dc.DrawBitmap(b, Some(&full.d2d()), 1.0, mode, None, None) };
                }
                self.pointer(c, &full, t, blur);
            };
            self.p.bg.draw_card(c, pl, self.src.edge, || {
                if full.w() > pl.content.w() + 0.5 || full.h() > pl.content.h() + 0.5 {
                    c.clip(pl.content, content);
                } else {
                    content();
                }
            });
        });
    }

    /// The pointer and the clicks. `full` is the place of the complete picture.
    fn pointer(&self, c: &Canvas, full: &Rect, t: f64, blur: bool) {
        let (ev, p) = (&self.src.ev, self.p);
        let kx = self.src.w / ev.w.max(1.0);
        let unit = ev.scale.max(0.5) * kx;
        let pos = |t: f64| self.motion.cursor(t).map(|(x, y)| pt(full.l + x * kx, full.t + y * kx));
        let secs = t as f32;
        if p.ripple && self.src.raw {
            let s = ClickStyle { color: p.ripple_color, size: p.ripple_size, filled: p.ripple_filled };
            for k in ev.clicks.iter().filter(|k| secs - k.t < 60.0 && k.t <= secs) {
                if let Some(v) = click_view(k, secs, true) {
                    let at = pt(full.l + k.x * kx, full.t + k.y * kx);
                    paint::click(c, at, &v, &s, unit);
                }
            }
        }
        if !p.cursor || !self.src.raw {
            return;
        }
        let Some((_, _, shape)) = ev.pointer(secs) else { return };
        let Some(art) = (shape >= 0).then(|| self.src.cursors.get(shape as usize)).flatten().and_then(|s| s.art(p.cursor_style)) else {
            return;
        };
        let idle = if p.cursor_idle { idle_alpha(ev, secs) } else { 1.0 };
        let alpha = if p.cursor_typing { idle.min(typing_alpha(ev, secs)) } else { idle };
        if alpha <= 0.0 {
            return;
        }
        let press = if p.press { pressed(ev, secs) } else { 0.0 };
        let q = unit * p.cursor_size * (1.0 - 0.2 * press);
        let one = |at: Pt, a: f32| {
            let r = rect(at.x - art.hot.x * q, at.y - art.hot.y * q, art.w * q, art.h * q);
            c.image(&art.img, r, a);
        };
        let Some(at) = pos(t) else { return };
        let open = p.blur as f64 * 0.03;
        let mut n = 1;
        if blur && p.blur_cursor && open > 0.0 {
            if let (Some(a), Some(b)) = (pos(t - open / 2.0), pos(t + open / 2.0)) {
                let m = c.transform();
                n = (((b - a).len() * m.M11 * c.px_scale() / 2.0).ceil() as u32).clamp(1, self.steps * 2);
            }
        }
        if n == 1 {
            return one(at, alpha);
        }
        // The sum of faint copies is a real mean when they are added in one layer.
        c.layer(None, alpha, || unsafe {
            c.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
            for i in 0..n {
                let s = t + open * ((i as f64 + 0.5) / n as f64 - 0.5);
                one(pos(s).unwrap_or(at), 1.0 / n as f32);
            }
            c.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        });
    }

    /// Everything that keeps its place during a zoom.
    fn overlay(&self, c: &Canvas, out: Rect, t: f64, v: &View, pics: &Pics) {
        let p = self.p;
        let unit = out.w().min(out.h() * 1.6) / 1250.0;
        if let (true, Some(b)) = (p.camera, pics.camera) {
            let full = if p.cam_full { self.src.ev.camera_full(t as f32) } else { 0.0 };
            let r = camera_rect(p, out, v.zoom).lerp(out, full);
            paint::camera_with(c, r, (&p.cam_shape, full), p.cam_flip, unit, |r| unsafe {
                let s = b.GetSize();
                let d = r.cover(s.width, s.height);
                c.dc.DrawBitmap(b, Some(&d.d2d()), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            });
        }
        if p.keys && self.src.raw {
            if let Some(k) = keys_view(&self.src.ev.keys, t as f32, p.keys_all) {
                paint::keys(c, out, &k, &KeyStyle { size: p.keys_size, light: p.keys_light, pos: p.keys_pos }, unit);
            }
        }
    }
}

fn c_unit(c: &Canvas) -> f32 {
    1.0 / c.px_scale()
}

/// The position of a scene point in the visible part.
fn project(v: &View, q: (f32, f32)) -> Pt {
    pt((q.0 - v.x) * v.zoom + 0.5, (q.1 - v.y) * v.zoom + 0.5)
}

pub fn camera_rect(p: &Project, out: Rect, zoom: f32) -> Rect {
    let shrink = if p.cam_shrink { 1.0 / (1.0 + (zoom - 1.0) * 0.5) } else { 1.0 };
    let h = out.h().min(out.w()) * (0.14 + 0.36 * p.cam_size) * shrink;
    let w = h * paint::camera_ratio(&p.cam_shape);
    let m = out.h().min(out.w()) * 0.035;
    let at = |i: u32, a: f32, b: f32, s: f32| match i {
        0 => a + m,
        1 => (a + b - s) / 2.0,
        _ => b - m - s,
    };
    rect(at(p.cam_pos.0, out.l, out.r, w), at(p.cam_pos.1, out.t, out.b, h), w, h)
}

/// 1 while a button is down, with a short movement before and after.
fn pressed(ev: &Events, t: f32) -> f32 {
    let i = ev.clicks.partition_point(|c| c.t <= t + 0.07);
    let Some(c) = i.checked_sub(1).map(|i| &ev.clicks[i]) else { return 0.0 };
    let up = if c.up < 0.0 { f32::MAX } else { c.up.max(c.t + 0.06) };
    let inn = ((t - (c.t - 0.07)) / 0.07).clamp(0.0, 1.0);
    let out = ((t - up) / 0.16).clamp(0.0, 1.0);
    let s = |x: f32| x * x * (3.0 - 2.0 * x);
    s(inn) * (1.0 - s(out))
}

/// The visibility of a pointer that hides while the user types. It appears again with the next
/// movement or click.
fn typing_alpha(ev: &Events, t: f32) -> f32 {
    let i = ev.path.partition_point(|p| p.0 <= t);
    let place = |i: usize| (ev.path[i].1, ev.path[i].2);
    // Some points change only the shape of the pointer.
    let last = (1..i).rev().find(|i| place(*i) != place(i - 1)).map_or(0.0, |i| ev.path[i].0);
    let click = ev.clicks.partition_point(|c| c.t <= t).checked_sub(1).map_or(0.0, |i| ev.clicks[i].t);
    let from = ev.keys.partition_point(|k| k.t <= last.max(click));
    let Some(key) = ev.keys[from..].iter().find(|k| !k.shortcut).filter(|k| k.t <= t) else { return 1.0 };
    let next = (i.max(1)..ev.path.len()).find(|i| place(*i) != place(i - 1)).map_or(9.0, |i| ev.path[i].0 - t);
    let hide = 1.0 - ((t - key.t) / 0.25).clamp(0.0, 1.0);
    let show = 1.0 - (next / 0.2).clamp(0.0, 1.0);
    hide.max(show)
}

/// The visibility of a pointer that hides after some time without a movement.
fn idle_alpha(ev: &Events, t: f32) -> f32 {
    let i = ev.path.partition_point(|p| p.0 <= t);
    let since = i.checked_sub(1).map_or(9.0, |i| t - ev.path[i].0);
    let until = ev.path.get(i).map_or(9.0, |p| p.0 - t);
    let hide = 1.0 - ((since - 1.6) / 0.35).clamp(0.0, 1.0);
    let show = 1.0 - (until / 0.25).clamp(0.0, 1.0);
    hide.max(show)
}
