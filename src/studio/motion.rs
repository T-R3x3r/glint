//! Calculates the movement of the view and of the pointer for a complete recording.
//!
//! The result is a table with a fixed rate. Preview and export read the same table and
//! thus show the same movement at any time, also after a jump.

use super::project::{Clip, Project, Zoom};
use crate::record::events::Events;

pub const RATE: f64 = 120.0;

/// The visible part of the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}
impl View {
    pub const FULL: View = View { zoom: 1.0, x: 0.5, y: 0.5 };
    fn mix(self, o: View, t: f32) -> View {
        View { zoom: self.zoom + (o.zoom - self.zoom) * t, x: self.x + (o.x - self.x) * t, y: self.y + (o.y - self.y) * t }
    }
}

#[derive(Default)]
pub struct Motion {
    view: Vec<View>,
    /// Pointer positions in pixels of the source.
    cursor: Vec<(f32, f32)>,
    /// The left upper corner of the visible part of the source, if a part is cut off.
    pan: Vec<(f32, f32)>,
}

/// A critically damped spring. It reaches its target without an overshoot.
#[derive(Clone, Copy)]
struct Spring {
    x: f64,
    v: f64,
}
impl Spring {
    fn step(&mut self, target: f64, omega: f64, dt: f64) {
        // The exact solution stays stable for every step size.
        let d = self.x - target;
        let e = (-omega * dt).exp();
        let c = self.v + omega * d;
        self.x = target + (d + c * dt) * e;
        self.v = (self.v - omega * c * dt) * e;
    }
}

fn at<T: Copy>(v: &[T], t: f64, mix: impl Fn(T, T, f32) -> T) -> Option<T> {
    let p = (t * RATE).max(0.0);
    let i = (p as usize).min(v.len().checked_sub(1)?);
    let j = (i + 1).min(v.len() - 1);
    Some(mix(v[i], v[j], (p - i as f64).clamp(0.0, 1.0) as f32))
}

impl Motion {
    /// `part` is the size of the visible part of the source in pixels. `place` converts a
    /// position in it to a position relative to the scene.
    pub fn new(p: &Project, ev: &Events, secs: f64, part: (f32, f32), place: impl Fn(f32, f32) -> (f32, f32)) -> Motion {
        let n = (secs * RATE).ceil() as usize + 2;
        let cursor = if ev.path.is_empty() { vec![] } else { pointer(ev, n, p.cursor_smooth) };
        let pan = follow(&cursor, n, (ev.w.max(1.0), ev.h.max(1.0)), part, p.bg.align);
        let inside: Vec<(f32, f32)> = cursor.iter().zip(pan.iter().chain(std::iter::repeat(&(0.0, 0.0)))).map(|(c, p)| (c.0 - p.0, c.1 - p.1)).collect();
        let view = if p.zooms.is_empty() { vec![] } else { source_views(p, &inside, n, secs, place) };
        Motion { view, cursor, pan }
    }
    pub fn pan(&self, t: f64) -> (f32, f32) {
        at(&self.pan, t, |a, b, k| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)).unwrap_or_default()
    }
    pub fn view(&self, t: f64) -> View {
        at(&self.view, t, |a, b, k| a.mix(b, k)).unwrap_or(View::FULL)
    }
    pub fn cursor(&self, t: f64) -> Option<(f32, f32)> {
        at(&self.cursor, t, |a, b, k| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k))
    }
}

/// The pointer path. Smoothing removes small shakes but keeps the position of each click.
fn pointer(ev: &Events, n: usize, smooth: bool) -> Vec<(f32, f32)> {
    let raw: Vec<(f32, f32)> = (0..n)
        .map(|i| ev.pointer(i as f32 / RATE as f32).map_or((0.0, 0.0), |p| (p.0, p.1)))
        .collect();
    if !smooth {
        return raw;
    }
    // Prefix sums give the mean of any window in constant time. Two passes of a mean
    // are close to a bell curve.
    let pass = |src: &[(f32, f32)]| -> Vec<(f32, f32)> {
        let mut sum = Vec::with_capacity(n + 1);
        sum.push((0.0f64, 0.0f64));
        for p in src {
            let l = *sum.last().unwrap();
            sum.push((l.0 + p.0 as f64, l.1 + p.1 as f64));
        }
        let mut next = 0;
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                while next < ev.clicks.len() && ev.clicks[next].t < t {
                    next += 1;
                }
                let dist = |c: &crate::record::events::Click| {
                    let up = if c.up < 0.0 { c.t } else { c.up };
                    if t < c.t { c.t - t } else { (t - up).max(0.0) }
                };
                let near = ev.clicks[next.saturating_sub(1)..(next + 1).min(ev.clicks.len())].iter().map(dist).fold(9.0, f32::min);
                let half = ((0.16f32).min(near * 0.8) * RATE as f32) as usize;
                let (a, b) = (i.saturating_sub(half), (i + half + 1).min(n));
                // The window stays symmetric at both ends of the recording.
                let h = (i - a).min(b - 1 - i);
                let (a, b) = (i - h, i + h + 1);
                let k = (b - a) as f64;
                (((sum[b].0 - sum[a].0) / k) as f32, ((sum[b].1 - sum[a].1) / k) as f32)
            })
            .collect()
    };
    pass(&pass(&raw))
}

/// Moves the visible part of the source with the pointer. Without a pointer, the alignment
/// selects the part.
fn follow(cursor: &[(f32, f32)], n: usize, all: (f32, f32), part: (f32, f32), align: (u32, u32)) -> Vec<(f32, f32)> {
    let room = (all.0 - part.0, all.1 - part.1);
    if room.0 < all.0 * 0.001 && room.1 < all.1 * 0.001 {
        return vec![];
    }
    if cursor.is_empty() {
        return vec![(room.0 * align.0 as f32 / 2.0, room.1 * align.1 as f32 / 2.0); n];
    }
    let side = |c: fn(&(f32, f32)) -> f32, room: f32, part: f32| {
        let list: Vec<f64> = (0..n).map(|i| c(&cursor[i.min(cursor.len() - 1)]) as f64).collect();
        follow_side(&list, room.max(0.0) as f64, part as f64, 0.3, 0.25)
    };
    side(|c| c.0, room.0, part.0).into_iter().zip(side(|c| c.1, room.1, part.1)).collect()
}

/// The movement of the visible part in one direction. The part stays at its place while the
/// pointer is in its middle. The table is complete before the video plays, thus the part can
/// start to move before the pointer comes to its edge. `edge` is the size of the zone at each
/// side in which the pointer moves the part. `calm` is the time for a smooth movement.
fn follow_side(cursor: &[f64], room: f64, part: f64, edge: f64, calm: f64) -> Vec<f32> {
    // Keeps the pointer inside with a margin relative to the size of the part.
    let keep = |v: f64, c: f64, margin: f64| v.clamp(c - part * (1.0 - margin), c - part * margin).clamp(0.0, room);
    let mut goal = cursor.first().map_or(0.0, |c| c - part / 2.0);
    let steps: Vec<f64> = cursor
        .iter()
        .map(|c| {
            goal = keep(goal, *c, edge);
            goal
        })
        .collect();
    let hold = |list: Vec<f64>, margin: f64| -> Vec<f64> { list.iter().zip(cursor).map(|(v, c)| keep(*v, *c, margin)).collect() };
    let slow = hold(smooth(&steps, calm), 0.1);
    hold(smooth(&slow, calm / 3.0), 0.03).into_iter().map(|v| v as f32).collect()
}

/// Three passes of a mean over `half` seconds to each side. The result has no delay.
fn smooth(src: &[f64], half: f64) -> Vec<f64> {
    let (n, half) = (src.len(), (half * RATE) as usize);
    let mut list = src.to_vec();
    for _ in 0..3 {
        let mut sum = Vec::with_capacity(n + 1);
        sum.push(0.0);
        for v in &list {
            sum.push(sum[sum.len() - 1] + v);
        }
        for (i, v) in list.iter_mut().enumerate() {
            // The window stays symmetric at both ends of the recording.
            let h = half.min(i).min(n - 1 - i);
            *v = (sum[i + h + 1] - sum[i - h]) / (2 * h + 1) as f64;
        }
    }
    list
}

/// The view for each time of the source. The zooms move in the time of the finished video. Thus a
/// movement continues across a cut, and a zoom in a removed part has no effect.
fn source_views(p: &Project, cursor: &[(f32, f32)], n: usize, secs: f64, place: impl Fn(f32, f32) -> (f32, f32)) -> Vec<View> {
    let all = Project { clips: vec![Clip { a: 0.0, b: secs }], ..Default::default() };
    let cuts = if p.clips.is_empty() { &all } else { p };
    let zooms: Vec<Zoom> = p.zooms.iter().filter(|z| p.shows(z)).map(|z| Zoom { a: cuts.timeline(z.a), b: cuts.timeline(z.b), ..*z }).collect();
    let m = (cuts.secs() * RATE).ceil() as usize + 2;
    let point = |i: usize| cursor[((cuts.source(i as f64 / RATE).1 * RATE).round() as usize).min(cursor.len() - 1)];
    let path: Vec<(f32, f32)> = if cursor.is_empty() { vec![] } else { (0..m).map(point).collect() };
    let v = views(&zooms, &path, m, p.zoom_speed, place);
    (0..n).filter_map(|i| at(&v, cuts.timeline(i as f64 / RATE), |a: View, b, k| a.mix(b, k))).collect()
}

fn views(zooms: &[Zoom], cursor: &[(f32, f32)], n: usize, speed: u32, place: impl Fn(f32, f32) -> (f32, f32)) -> Vec<View> {
    let omega = [4.2, 6.2, 9.5][speed.min(2) as usize];
    // A zoom ends when the view is back. Thus the movement starts a little earlier.
    let lead = 1.6 / omega;
    let dt = 1.0 / RATE;
    let start = |k: &Zoom| (k.a.max(0.0) * RATE) as usize;
    // The center of the view for each zoom, from its start until the view is back.
    let paths: Vec<Vec<(f64, f64)>> = zooms
        .iter()
        .map(|k| {
            let part = 1.0 / k.level.max(1.0) as f64;
            let end = (((k.b + 1.0) * RATE) as usize).min(cursor.len());
            if !k.follow || start(k) >= end {
                let at = |v: f32| (v as f64).clamp(part / 2.0, 1.0 - part / 2.0);
                return vec![(at(k.at.0), at(k.at.1))];
            }
            let c: Vec<(f32, f32)> = cursor[start(k)..end].iter().map(|c| place(c.0, c.1)).collect();
            let side = |c: Vec<f64>| follow_side(&c, 1.0 - part, part, 0.25, 1.55 / omega).into_iter().map(move |v| v as f64 + part / 2.0);
            side(c.iter().map(|c| c.0 as f64).collect()).zip(side(c.iter().map(|c| c.1 as f64).collect())).collect()
        })
        .collect();
    let center = |k: usize, i: usize| paths[k][i.saturating_sub(start(&zooms[k])).min(paths[k].len() - 1)];
    let still = Spring { x: 0.0, v: 0.0 };
    // `x` and `y` are the distances to the path of the zoom. They are not zero after a change
    // from one zoom to the next.
    let (mut z, mut x, mut y) = (still, still, still);
    let mut now = (0.5f64, 0.5f64);
    let mut speed = (0.0f64, 0.0f64);
    let mut inside: Option<usize> = None;
    (0..n)
        .map(|i| {
            let t = i as f64 * dt;
            let hit = zooms.iter().position(|k| t >= k.a && t < k.b);
            let next_near = |k: &Zoom| zooms.iter().any(|o| o.a >= k.b && o.a - k.b < lead);
            let active = hit.filter(|h| t < zooms[*h].b - lead.min((zooms[*h].b - zooms[*h].a) * 0.4) || next_near(&zooms[*h]));
            if let Some(k) = active.filter(|k| inside != Some(*k)) {
                let c = center(k, i);
                // The first movement goes straight to the target.
                (x, y) = if z.x < 0.02 { (still, still) } else { (Spring { x: now.0 - c.0, v: speed.0 }, Spring { x: now.1 - c.1, v: speed.1 }) };
                inside = active;
            }
            z.step(active.map_or(0.0, |k| (zooms[k].level.max(1.0) as f64).ln()), omega, dt);
            if let Some(k) = inside {
                x.step(0.0, omega * 0.8, dt);
                y.step(0.0, omega * 0.8, dt);
                let c = center(k, i);
                let next = (c.0 + x.x, c.1 + y.x);
                speed = ((next.0 - now.0) / dt, (next.1 - now.1) / dt);
                now = next;
            }
            if active.is_none() && z.x < 0.02 {
                inside = None;
            }
            let zoom = z.x.max(0.0).exp();
            let half = 0.5 / zoom;
            View { zoom: zoom as f32, x: now.0.clamp(half, 1.0 - half) as f32, y: now.1.clamp(half, 1.0 - half) as f32 }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::events::Click;

    fn ev() -> Events {
        let mut path = vec![];
        for i in 0..600 {
            let t = i as f32 / 60.0;
            let shake = if i % 2 == 0 { 6.0 } else { -6.0 };
            path.push((t, 100.0 + t * 80.0 + shake, 300.0, 0));
        }
        Events { w: 1000.0, h: 600.0, path, clicks: vec![Click { t: 5.0, up: 5.1, ..Default::default() }], ..Default::default() }
    }

    #[test]
    fn smoothing_removes_shakes_and_keeps_clicks() {
        let e = ev();
        let m = Motion::new(&Project::default(), &e, 10.0, (1000.0, 600.0), |x, y| (x / 1000.0, y / 600.0));
        let c = m.cursor(3.0).unwrap();
        assert!((c.0 - 340.0).abs() < 1.5, "{c:?}");
        let raw = e.pointer(5.0).unwrap();
        assert!((m.cursor(5.0).unwrap().0 - raw.0).abs() < 0.6);
    }

    #[test]
    fn a_narrow_part_follows_the_pointer() {
        let e = ev();
        let m = Motion::new(&Project::default(), &e, 10.0, (337.0, 600.0), |x, y| (x / 337.0, y / 600.0));
        assert_eq!(m.pan(0.0), (0.0, 0.0));
        for i in 0..100 {
            let t = i as f64 / 10.0;
            let (p, c) = (m.pan(t), m.cursor(t).unwrap());
            assert!((0.0..=663.0).contains(&p.0) && p.1 == 0.0, "{p:?}");
            assert!((0.0..=337.0).contains(&(c.0 - p.0)), "{t} {p:?} {c:?}");
        }
        assert!(m.pan(9.9).0 > 500.0);
    }

    #[test]
    fn a_narrow_part_keeps_a_quick_pointer_visible() {
        // The pointer jumps between the sides of the picture and then stays there.
        let path = (0..900).map(|i| (i as f32 / 60.0, if (i / 180) % 2 == 0 { 80.0 } else { 900.0 }, 300.0, 0)).collect();
        let e = Events { w: 1000.0, h: 600.0, path, ..Default::default() };
        for cursor_smooth in [false, true] {
            let p = Project { cursor_smooth, ..Default::default() };
            let m = Motion::new(&p, &e, 15.0, (337.0, 600.0), |x, y| (x / 337.0, y / 600.0));
            for i in 0..1500 {
                let t = i as f64 / 100.0;
                let (p, c) = (m.pan(t), m.cursor(t).unwrap());
                // The table has fixed steps. Between two steps, a jump has no exact place.
                let exact = (t * RATE).fract() < 0.01;
                assert!(!exact || (0.0..=337.0).contains(&(c.0 - p.0)), "{t} {p:?} {c:?}");
            }
            // The part rests while the pointer rests.
            assert!((m.pan(7.3).0 - m.pan(7.7).0).abs() < 0.01);
        }
    }

    #[test]
    fn a_zoom_keeps_a_quick_pointer_visible() {
        let path = (0..900).map(|i| (i as f32 / 60.0, if (i / 180) % 2 == 0 { 80.0 } else { 900.0 }, 300.0, 0)).collect();
        let e = Events { w: 1000.0, h: 600.0, path, ..Default::default() };
        let zoom = |a, b, level| Zoom { a, b, level, follow: true, ..Default::default() };
        for zoom_speed in 0..3 {
            let p = Project { zooms: vec![zoom(1.0, 7.5, 2.0), zoom(7.5, 13.0, 3.0)], zoom_speed, ..Default::default() };
            let m = Motion::new(&p, &e, 15.0, (1000.0, 600.0), |x, y| (x / 1000.0, y / 600.0));
            for i in 0..1800 {
                // The change to the second zoom needs some time.
                let t = i as f64 / RATE;
                if (7.5..9.0).contains(&t) {
                    continue;
                }
                let (v, c) = (m.view(t), m.cursor(t).unwrap());
                assert!((c.0 / 1000.0 - v.x).abs() <= 0.5 / v.zoom, "{t} {v:?} {c:?}");
            }
            // The view has no jumps.
            for i in 1..1800 {
                let (a, b) = (m.view((i - 1) as f64 / RATE), m.view(i as f64 / RATE));
                assert!((a.x - b.x).abs() < 0.09 && (a.zoom - b.zoom).abs() < 0.12, "{i} {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_alignment_selects_the_part_without_a_pointer() {
        let e = Events { w: 1000.0, h: 600.0, ..Default::default() };
        for (align, want) in [((0, 1), 0.0), ((1, 1), 331.5), ((2, 0), 663.0)] {
            let mut p = Project::default();
            p.bg.align = align;
            let m = Motion::new(&p, &e, 3.0, (337.0, 600.0), |x, y| (x / 337.0, y / 600.0));
            assert_eq!(m.pan(1.0), (want, 0.0));
        }
    }

    #[test]
    fn a_zoom_in_a_removed_part_has_no_effect() {
        let zoom = |a, b| Zoom { a, b, level: 2.0, ..Default::default() };
        let clips = vec![Clip { a: 0.0, b: 3.0 }, Clip { a: 6.0, b: 10.0 }];
        let new = |p: &Project| Motion::new(p, &ev(), 10.0, (1000.0, 600.0), |x, y| (x / 1000.0, y / 600.0));
        let p = Project { zooms: vec![zoom(3.5, 5.5)], clips: clips.clone(), ..Default::default() };
        let m = new(&p);
        for i in (0..300).chain(601..1000) {
            assert_eq!(m.view(i as f64 / 100.0).zoom, 1.0, "{i}");
        }
        // A movement continues across the cut. The time of the removed part does not count.
        let m = new(&Project { zooms: vec![zoom(2.8, 8.0)], clips, ..Default::default() });
        assert!((m.view(3.0).zoom - m.view(6.0).zoom).abs() < 0.03, "{:?} {:?}", m.view(3.0), m.view(6.0));
        assert!(m.view(6.05).zoom < 1.8 && (m.view(7.2).zoom - 2.0).abs() < 0.05);
    }

    #[test]
    fn zoom_reaches_its_level_and_returns() {
        let p = Project { zooms: vec![Zoom { a: 2.0, b: 6.0, level: 2.0, ..Default::default() }], ..Default::default() };
        let m = Motion::new(&p, &ev(), 10.0, (1000.0, 600.0), |x, y| (x / 1000.0, y / 600.0));
        assert_eq!(m.view(1.0), View::FULL);
        assert!((m.view(4.5).zoom - 2.0).abs() < 0.05);
        assert!(m.view(7.0).zoom < 1.05);
        // The pointer stays inside the visible part.
        for i in 25..55 {
            let t = i as f64 / 10.0;
            let (v, c) = (m.view(t), m.cursor(t).unwrap());
            assert!((c.0 / 1000.0 - v.x).abs() <= 0.5 / v.zoom + 0.02, "{t} {v:?} {c:?}");
        }
    }
}
