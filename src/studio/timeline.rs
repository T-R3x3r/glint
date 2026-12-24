//! The timeline: ruler, zoom track, clips with pictures, cuts and the playhead.

use super::editor::{Drag, Sel, Studio, Trim};
use super::project::{Project, Zoom, MIN_ZOOM};
use crate::gfx::*;
use crate::lang::tr;
use crate::ui::*;
use crate::util;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const HEIGHT: f32 = 226.0;
const PAD: f32 = 26.0;
const RULER: f32 = 34.0;
const TRACK_T: f32 = 62.0;
const TRACK_H: f32 = 28.0;
const CLIP_T: f32 = 98.0;
const CLIP_H: f32 = 60.0;
const MIN_CLIP: f64 = 0.2;

/// The step between two labels of the ruler in seconds.
fn ruler_step(px: f32) -> f64 {
    let all = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0];
    // Labels with parts of a second are longer.
    let room = |s: f64| if s < 1.0 { 120.0 } else { 62.0 };
    all.into_iter().find(|s| *s as f32 * px >= room(*s)).unwrap_or(3600.0)
}

fn precise(t: f64) -> String {
    let n = (t.max(0.0) * 100.0).round() as i64;
    format!("{}.{:02}", util::clock((n / 100) as f64), n % 100)
}

/// The mapping between time and position.
#[derive(Clone, Copy)]
pub struct Axis {
    x0: f32,
    px: f32,
}

impl Axis {
    fn x(&self, t: f64) -> f32 {
        self.x0 + t as f32 * self.px
    }
    fn t(&self, x: f32) -> f64 {
        ((x - self.x0) / self.px) as f64
    }
}

impl Studio {
    /// Drawing units for each second.
    fn px(&self, w: f32) -> f32 {
        let (fit, max) = self.scales(w);
        fit * (max / fit).powf(self.tl_zoom)
    }
    /// The smallest scale, which shows the complete video, and the largest one.
    fn scales(&self, w: f32) -> (f32, f32) {
        let fit = (w - PAD * 2.0) / self.p.secs().max(0.2) as f32;
        (fit, 420.0f32.max(fit * 2.0))
    }

    /// Moves the edge of a clip to the pointer. The result is the scale and the scroll position.
    fn trim_clip(&mut self, ui: &mut Ui, r: Rect) -> Option<(f32, f32)> {
        let (i, k, from, left) = match self.drag {
            Drag::ClipA(i, k, x) => (i, k, x, true),
            Drag::ClipB(i, k, x) => (i, k, x, false),
            _ => return None,
        };
        if i >= self.p.clips.len() {
            self.drag = Drag::None;
            self.trim = None;
            return None;
        }
        let now = self.glide.take().unwrap_or((self.px(r.w()), self.scroll));
        let mut t = self.trim.unwrap_or(Trim { px: now.0, scroll: now.1, moved: 0.0 });
        let (min, max) = if left {
            let min = if i > 0 { self.p.clips[i - 1].b } else { 0.0 };
            (min, (k.b - MIN_CLIP).max(min))
        } else {
            let max = self.p.clips.get(i + 1).map_or(self.src.secs, |c| c.a);
            ((k.a + MIN_CLIP).min(max), max)
        };
        // At the sides of the window the content moves, thus the edge is always visible.
        let mouse = ui.i.mouse.x;
        let x = mouse.clamp((r.l + PAD).min(from), (r.r - PAD).max(from));
        let old = if left { k.a } else { k.b };
        let at = |moved: f32| old + ((x - from + moved) / t.px) as f64;
        let over = if (mouse - x).abs() > 2.0 { (mouse - x).clamp(-60.0, 60.0) } else { 0.0 };
        if over > 0.0 && at(t.moved) < max || over < 0.0 && at(t.moved) > min {
            t.moved += over * ui.dt.min(0.05) * 12.0;
            ui.animating = true;
        }
        let v = at(t.moved).clamp(min, max);
        let start = self.p.start(i);
        self.scroll = t.scroll + t.moved;
        if left {
            // The end of the clip keeps its place, and the clips before it move with the edge.
            self.scroll -= (v - k.a) as f32 * t.px;
            self.p.clips[i].a = v;
            self.player.seek(start);
        } else {
            self.p.clips[i].b = v;
            self.player.seek(start + v - k.a - 0.02);
        }
        self.trim = Some(t);
        if !ui.i.down {
            self.drag = Drag::None;
            self.trim = None;
            self.p.separate_zooms();
            self.glide = Some((t.px, self.scroll));
            if self.tl_zoom > 0.0 {
                // The user selected this scale. It stays for the new length.
                let (fit, max) = self.scales(r.w());
                self.tl_zoom = ((t.px / fit).ln() / (max / fit).ln()).clamp(0.0, 1.0);
            }
            ui.animating = true;
            return None;
        }
        Some((t.px, self.scroll))
    }

    pub fn timeline(&mut self, ui: &mut Ui, r: Rect) {
        let th = ui.th;
        let c = ui.c;
        c.fill(r, th.canvas);
        c.fill(rect(r.l, r.t, r.w(), 1.0), th.line);
        let trim = self.trim_clip(ui, r);
        let mut px = trim.map_or_else(|| self.px(r.w()), |t| t.0);
        let secs = self.p.secs();
        let wide = secs as f32 * px + PAD * 2.0;
        let max = (wide - r.w()).max(0.0);

        // --- Scroll and scale ---
        if ui.hovering(r) && trim.is_none() {
            let w = ui.i.wheel;
            if ui.i.ctrl && w.y != 0.0 {
                let from = ui.i.mouse.x - r.l - PAD;
                let t = (from + self.scroll) / px;
                self.tl_zoom = (self.tl_zoom + w.y * 0.08).clamp(0.0, 1.0);
                self.scroll = t * self.px(r.w()) - from;
                ui.animating = true;
            } else {
                self.scroll -= (w.x + w.y) * 70.0;
            }
        }
        let pos = self.player.pos();
        if self.player.playing() && max > 0.0 {
            // The playhead stays visible during the playback.
            let x = pos as f32 * px - self.scroll + PAD;
            if x > r.w() - 60.0 {
                self.scroll += x - r.w() * 0.2;
            } else if x < 0.0 {
                self.scroll = pos as f32 * px;
            }
        }
        let mut scroll = self.scroll;
        if trim.is_none() {
            self.scroll = self.scroll.clamp(0.0, max);
            scroll = self.scroll;
            if let Some((p, s)) = self.glide {
                let k = 1.0 - (-ui.dt.min(0.05) * 16.0).exp();
                let v = (p + (px - p) * k, s + (scroll - s) * k);
                let done = (v.0 / px - 1.0).abs() < 0.002 && (v.1 - scroll).abs() < 0.5;
                self.glide = (!done).then_some(v);
                if !done {
                    (px, scroll) = v;
                    ui.animating = true;
                }
            }
        }
        let px = px;
        let ax = Axis { x0: r.l + PAD - scroll, px };
        let mouse = ui.i.mouse;

        // --- Ruler ---
        let step = ruler_step(px);
        let from = (ax.t(r.l).max(0.0) / step).floor() as i64;
        let to = (ax.t(r.r) / step).ceil() as i64;
        for i in from..=to {
            let t = i as f64 * step;
            let at = ax.x(t);
            c.fill(rect(at.round(), r.t + RULER, 1.0, r.h() - RULER - 14.0), th.line.alpha(0.55));
            let s = if step < 1.0 { precise(t) } else { util::clock(t) };
            let color = if t > secs + 1e-6 { th.text3 } else { th.text.alpha(0.8) };
            c.text(&s, rect(at - 40.0, r.t + 8.0, 80.0, 18.0), &ts(12.0, color).center());
        }

        // --- Zoom track ---
        let track = Rect { l: ax.x(0.0), t: r.t + TRACK_T, r: ax.x(secs), b: r.t + TRACK_T + TRACK_H };
        self.zoom_track(ui, r, track, ax);

        // --- Clips ---
        self.thumbs.begin();
        let n = self.p.clips.len();
        let mut start = 0.0;
        for i in 0..n {
            let k = self.p.clips[i];
            let gap = |on: bool| if on { 1.25 } else { 0.0 };
            let (t, b) = (r.t + CLIP_T, r.t + CLIP_T + CLIP_H);
            let q = Rect { l: ax.x(start) + gap(i > 0), r: ax.x(start + k.len()) - gap(i + 1 < n), t, b };
            start += k.len();
            if q.r >= r.l && q.l <= r.r {
                self.clip(ui, r, i, q, px);
            }
        }
        self.cuts(ui, r, ax);

        // --- Scroll bar ---
        if max > 0.0 {
            let t = Rect { l: r.l + 8.0, r: r.r - 8.0, t: r.b - 11.0, b: r.b - 5.0 };
            let w = (t.w() * r.w() / wide).max(40.0);
            let b = rect(t.l + (t.w() - w) * (self.scroll / max).clamp(0.0, 1.0), t.t, w, t.h());
            let o = ui.interact(id("tl-bar"), b.inset2(0.0, -4.0));
            c.fill_round(b, 3.0, th.strong.alpha(0.55 + 0.45 * o.h.max(o.p)));
            if o.held {
                self.scroll = (self.scroll + o.drag.x * max / (t.w() - w)).clamp(0.0, max);
            }
        }

        // --- Playhead ---
        let head = rect(r.l, r.t, r.w(), RULER + 16.0);
        let o = ui.interact_below(id("ruler"), head);
        let bg = ui.interact_below(id("tl"), r);
        if o.pressed || bg.pressed {
            self.drag = Drag::Seek { playing: self.player.playing() };
            self.player.pause();
            if bg.pressed {
                self.sel = Sel::None;
            }
        }
        if let Drag::Seek { playing } = self.drag {
            if ui.i.down {
                let edge = if mouse.x > r.r - 24.0 {
                    8.0
                } else if mouse.x < r.l + 24.0 {
                    -8.0
                } else {
                    0.0
                };
                self.scroll = (self.scroll + edge).clamp(0.0, max);
                ui.animating |= edge != 0.0 && max > 0.0;
                self.player.seek(ax.t(mouse.x).clamp(0.0, secs));
            } else {
                self.drag = Drag::None;
                if playing {
                    self.player.play();
                }
            }
        }
        let at = ax.x(self.player.pos()).round();
        let red = rgb(0xff453a);
        if at > r.l - 8.0 && at < r.r + 8.0 {
            c.fill(rect(at - 0.75, r.t + RULER + 4.0, 1.5, r.h() - RULER - 18.0), red);
            let y = r.t + RULER - 3.0;
            let p = [pt(at - 5.0, y), pt(at + 5.0, y), pt(at + 5.0, y + 7.0), pt(at, y + 12.0), pt(at - 5.0, y + 7.0)];
            if let Some(g) = c.poly(&p, true) {
                c.stroke_geo(&g, 2.0, red);
                c.fill_geo(&g, red);
            }
        }
    }

    fn zoom_track(&mut self, ui: &mut Ui, view: Rect, track: Rect, ax: Axis) {
        let th = ui.th;
        let c = ui.c;
        let mouse = ui.i.mouse;
        let secs = self.p.secs();
        c.fill_round(track, RADIUS, th.ctl.alpha(0.35));
        c.stroke_round(track.inset(0.5), RADIUS, 1.0, th.line);
        let to_src = |p: &Project, t: f64| p.source(t.clamp(0.0, secs)).1;
        for n in 0..self.p.zooms.len() {
            self.zoom_block(ui, view, track, n, ax);
        }
        let o = ui.interact_below(id("zoom-track"), track);
        let span = |p: &Project, z: &Zoom| (ax.x(p.timeline(z.a)) - 2.0)..(ax.x(p.timeline(z.b)) + 2.0);
        let over = self.p.zooms.iter().any(|z| span(&self.p, z).contains(&mouse.x));
        if !self.p.zooms.iter().any(|z| self.p.shows(z)) && !o.hover {
            let s = tr("Click or drag to add zoom");
            let vis = track.intersect(&view);
            let w = c.measure(s, &ts(12.0, th.text2), 0.0).0;
            let m = vis.center();
            if vis.w() > w + 40.0 {
                c.icon("plus", rect(m.x - w / 2.0 - 20.0, vis.t, 14.0, vis.h()), 13.0, th.text2);
                c.text(s, rect(m.x - w / 2.0, vis.t, w + 4.0, vis.h()), &ts(12.0, th.text2));
            }
        }
        if o.hover && !over && matches!(self.drag, Drag::None) {
            let t = ax.t(mouse.x).clamp(0.0, secs);
            let end = self.free_until(t, usize::MAX).min(t + 3.0);
            if end - t >= MIN_ZOOM {
                let g = Rect { l: ax.x(t), r: ax.x(end), ..track };
                c.fill_round(g, RADIUS, th.ctl_hover);
                c.clip(g, || c.text(tr("+ Zoom"), g, &ts(12.0, th.text2).center()));
                if o.pressed {
                    let s = to_src(&self.p, t);
                    self.p.zooms.push(Zoom { a: s, b: s, level: self.last_level, ..Default::default() });
                    self.drag = Drag::ZoomNew(self.p.zooms.len() - 1, t);
                }
            }
        }
        if let Drag::ZoomNew(n, a) = self.drag {
            // A click makes a block of three seconds. A drag sets both ends.
            let to = ax.t(mouse.x);
            let far = ((to - a) as f32 * ax.px).abs() > 6.0;
            let (lo, hi) = if far { (a.min(to), a.max(to)) } else { (a, a + 3.0) };
            let hi = hi.min(self.free_until(a, n)).max(a);
            let lo = lo.max(self.free_from(a, n)).min(a);
            let (sa, sb) = (to_src(&self.p, lo), to_src(&self.p, hi));
            (self.p.zooms[n].a, self.p.zooms[n].b) = (sa, sb);
            if !ui.i.down {
                self.drag = Drag::None;
                if hi - lo < MIN_ZOOM * 0.6 {
                    self.p.zooms.remove(n);
                    self.sel = Sel::None;
                } else {
                    let z = self.p.zooms[n];
                    self.p.zooms.sort_by(|a, b| a.a.total_cmp(&b.a));
                    self.sel = Sel::Zoom(self.p.zooms.iter().position(|k| *k == z).unwrap_or(0));
                }
            }
        }
    }

    /// The end of the free part of the zoom track after `t`, in timeline seconds.
    fn free_until(&self, t: f64, skip: usize) -> f64 {
        let v = self.p.zooms.iter().enumerate().filter(|(i, z)| *i != skip && self.p.shows(z)).map(|(_, z)| self.p.timeline(z.a));
        v.filter(|a| *a >= t - 1e-6).fold(self.p.secs(), f64::min)
    }
    /// The start of the free part before `t`.
    fn free_from(&self, t: f64, skip: usize) -> f64 {
        let v = self.p.zooms.iter().enumerate().filter(|(i, z)| *i != skip && self.p.shows(z)).map(|(_, z)| self.p.timeline(z.b));
        v.filter(|b| *b <= t + 1e-6).fold(0.0, f64::max)
    }

    fn zoom_block(&mut self, ui: &mut Ui, view: Rect, track: Rect, n: usize, ax: Axis) {
        let z = self.p.zooms[n];
        let (ta, tb) = (self.p.timeline(z.a), self.p.timeline(z.b));
        let r = Rect { l: ax.x(ta), r: ax.x(tb), ..track };
        if r.w() < 1.0 || r.r < view.l || r.l > view.r {
            return;
        }
        let th = ui.th;
        let edge = (r.w() * 0.25).min(9.0);
        let oa = ui.interact(idn("zoom-a", n), Rect { r: r.l + edge, ..r });
        let ob = ui.interact(idn("zoom-b", n), Rect { l: r.r - edge, ..r });
        let o = ui.interact_below(idn("zoom", n), r);
        ui.node(o.id, r.intersect(&view), Role::Radio, &trf!("Zoom {0}", n + 1)).on = Some(self.sel == Sel::Zoom(n));
        let h = o.h.max(oa.h).max(ob.h);
        let c = ui.c;
        c.fill_round(r, RADIUS, th.accent.mix(th.accent_hover, h));
        if self.sel == Sel::Zoom(n) {
            c.stroke_round(r.inset(-1.5), RADIUS + 1.5, 2.0, if th.dark { rgba(0xffffff, 0.9) } else { rgba(0, 0.75) });
        }
        let v = r.intersect(&view);
        if v.w() > 30.0 {
            let s = trf!("Zoom {0}%", (z.level * 100.0).round());
            c.clip(v, || c.text(&s, v, &ts(12.0, th.on_accent).w(600).center()));
        }
        if h > 0.01 && r.w() > 40.0 {
            for q in [r.l + 4.5, r.r - 6.0] {
                c.fill_round(rect(q, r.center().y - 6.0, 1.5, 12.0), 0.75, th.on_accent.alpha(0.7 * h));
            }
        }
        if oa.hover || ob.hover || matches!(self.drag, Drag::ZoomA(..) | Drag::ZoomB(..)) {
            ui.cursor = Cursor::SizeWE;
        }
        let x = ui.i.mouse.x;
        for (hit, d) in [(o.pressed, Drag::ZoomMove(n, z, x)), (oa.pressed, Drag::ZoomA(n, z, x)), (ob.pressed, Drag::ZoomB(n, z, x))] {
            if hit {
                self.drag = d;
                self.sel = Sel::Zoom(n);
            }
        }
        let mid = (ta + tb) / 2.0;
        // A selected zoom must be visible in the preview.
        if o.clicked && ui.drag_total().len() < 3.0 && !self.player.playing() && !(ta..tb).contains(&self.player.pos()) {
            self.player.seek(mid);
        }
        let (lo, hi) = (self.free_from(mid, n), self.free_until(mid, n));
        let src = |t: f64| self.p.source(t).1;
        let d = |from: f32| ((x - from) / ax.px) as f64;
        let (new, from) = match self.drag {
            Drag::ZoomMove(i, z, from) if i == n => {
                let (a, b) = (self.p.timeline(z.a), self.p.timeline(z.b));
                let t = (a + d(from)).clamp(lo, (hi - (b - a)).max(lo));
                ((src(t), src(t + b - a)), from)
            }
            Drag::ZoomA(i, z, from) if i == n => {
                let top = (self.p.timeline(z.b) - MIN_ZOOM).max(lo);
                ((src((self.p.timeline(z.a) + d(from)).clamp(lo, top)), z.b), from)
            }
            Drag::ZoomB(i, z, from) if i == n => {
                let low = (self.p.timeline(z.a) + MIN_ZOOM).min(hi);
                ((z.a, src((self.p.timeline(z.b) + d(from)).clamp(low, hi))), from)
            }
            _ => ((z.a, z.b), x),
        };
        if from != x || matches!(self.drag, Drag::ZoomMove(i, ..) | Drag::ZoomA(i, ..) | Drag::ZoomB(i, ..) if i == n) {
            if (from - x).abs() > 1.0 {
                (self.p.zooms[n].a, self.p.zooms[n].b) = (new.0, new.1.max(new.0 + 0.1));
            }
            if !ui.i.down {
                self.drag = Drag::None;
            }
        }
        if o.rclicked {
            self.sel = Sel::Zoom(n);
            let items = vec![MenuItem::new(tr("Delete Zoom")).key("Del").icon("trash-2")];
            ui.open_menu(id("zoom-menu"), Rect::centered(ui.i.mouse, 1.0, 1.0), items, 150.0);
        }
    }

    fn clip(&mut self, ui: &mut Ui, view: Rect, i: usize, r: Rect, px: f32) {
        let k = self.p.clips[i];
        let edge = (r.w() * 0.25).min(9.0);
        let oa = ui.interact(idn("clip-a", i), Rect { r: r.l + edge, ..r });
        let ob = ui.interact(idn("clip-b", i), Rect { l: r.r - edge, ..r });
        let o = ui.interact_below(idn("clip", i), r);
        ui.node(o.id, r.intersect(&view), Role::Radio, &trf!("Clip {0}", i + 1)).on = Some(self.sel == Sel::Clip(i));
        let c = ui.c;
        let th = ui.th;
        let vis = r.intersect(&view.inset(-20.0));
        c.clip_round(r, 8.0, || {
            c.fill(vis, rgb(0x2c2c30));
            let tw = CLIP_H * (self.src.w / self.src.h).clamp(0.4, 4.0);
            let span = (tw / px) as f64;
            let first = ((vis.l - r.l) / tw).floor().max(0.0) as i32;
            let last = ((vis.r - r.l) / tw).ceil() as i32;
            for q in first..last {
                let at = rect(r.l + q as f32 * tw, r.t, tw, CLIP_H);
                let t = k.a + ((at.center().x - r.l) / px) as f64;
                if let Some(img) = self.thumbs.get(t.min(k.b), span) {
                    c.image(&img, at, 1.0);
                    c.fill(rect(at.r - 0.5, at.t, 0.5, at.h()), rgba(0, 0.25));
                }
            }
            // The sound wave at the lower edge.
            let loud = [self.p.vol_computer, self.p.vol_mic];
            if (0..2).any(|n| loud[n] > 0.0 && !self.peaks[n].is_empty()) {
                let base = r.b - 1.0;
                let shade = [(0.0, rgba(0, 0.0)), (1.0, rgba(0, 0.55))];
                c.fill_gradient(Rect { t: r.b - 24.0, ..vis }, 0.0, true, &shade);
                let n = ((vis.l - r.l) / 2.4).floor().max(0.0) as i32;
                let mut at = r.l + n as f32 * 2.4;
                while at < vis.r {
                    let t = k.a + ((at - r.l) / px) as f64;
                    let p = |n: usize| self.peaks[n].get((t * 50.0) as usize).map_or(0.0, |p| p * loud[n]);
                    let h = (p(0).max(p(1)).min(1.0).sqrt() * 18.0).max(0.8);
                    c.fill(rect(at, base - h, 1.4, h), rgba(0xffffff, 0.55));
                    at += 2.4;
                }
            }
            c.fill(vis, rgba(0xffffff, 0.07 * o.h));
        });
        c.stroke_round(r.inset(0.5), RADIUS + 0.5, 1.0, rgba(0xffffff, 0.14));
        if self.sel == Sel::Clip(i) {
            c.stroke_round(r.inset(1.0), RADIUS, 2.5, th.accent);
        }
        let h = oa.h.max(ob.h);
        if h > 0.01 {
            let q = if oa.h > ob.h { r.l + 3.5 } else { r.r - 6.5 };
            c.fill_round(rect(q, r.center().y - 12.0, 3.0, 24.0), 1.5, rgba(0xffffff, 0.95 * h));
        }
        if oa.hover || ob.hover || matches!(self.drag, Drag::ClipA(..) | Drag::ClipB(..)) {
            ui.cursor = Cursor::SizeWE;
        }
        if o.pressed {
            self.sel = Sel::Clip(i);
            self.drag = Drag::Seek { playing: false };
            self.player.pause();
        }
        let x = ui.i.mouse.x;
        if oa.pressed || ob.pressed {
            self.drag = if oa.pressed { Drag::ClipA(i, k, x) } else { Drag::ClipB(i, k, x) };
            self.sel = Sel::Clip(i);
            self.player.pause();
        }
        match self.drag {
            Drag::ClipA(n, ..) if n == i => self.edge_hint(ui, pt(r.l, r.t), k.a),
            Drag::ClipB(n, ..) if n == i => self.edge_hint(ui, pt(r.r, r.t), k.b),
            _ => {}
        }
        if o.rclicked {
            self.sel = Sel::Clip(i);
            let items = vec![
                MenuItem::new(tr("Split at the Playhead")).key("S").icon("scissors"),
                MenuItem::new(tr("Delete Clip")).key("Del").icon("trash-2").enable(self.p.clips.len() > 1),
            ];
            ui.open_menu(id("clip-menu"), Rect::centered(ui.i.mouse, 1.0, 1.0), items, 190.0);
        }
    }

    /// Shows the source time of an edge while the user moves it.
    fn edge_hint(&self, ui: &mut Ui, at: Pt, t: f64) {
        let x = at.x.clamp(37.0, (ui.size.w() - 37.0).max(37.0));
        let r = Rect::centered(pt(x, at.y - 16.0), 66.0, 22.0);
        ui.c.fill_round(r, RADIUS, rgba(0x1c1c1c, 0.94));
        ui.c.text(&precise(t), r, &ts(12.0, Color::WHITE).w(600).center());
    }

    /// The chips below the cuts. A click brings the removed part back.
    fn cuts(&mut self, ui: &mut Ui, r: Rect, ax: Axis) {
        let secs = self.src.secs;
        let mut list: Vec<(f64, f64, usize)> = vec![];
        let n = self.p.clips.len();
        if self.p.clips[0].a > 0.02 {
            list.push((0.0, self.p.clips[0].a, 0));
        }
        for i in 1..n {
            list.push((self.p.start(i), self.p.clips[i].a - self.p.clips[i - 1].b, i));
        }
        if secs - self.p.clips[n - 1].b > 0.05 {
            list.push((self.p.secs(), secs - self.p.clips[n - 1].b, n));
        }
        let st = ts(12.0, ui.th.text2).w(600);
        let place = |t: f64, i: usize, w: f32| {
            let side = if i == 0 { 0.5 } else if i == n { -0.5 } else { 0.0 };
            Rect::centered(pt(ax.x(t) + w * side, r.t + CLIP_T + CLIP_H + 17.0), w, 21.0)
        };
        let mut chips: Vec<(Rect, String, f64, usize)> = vec![];
        for (t, gone, i) in list {
            let s = if gone < 0.05 {
                String::new()
            } else if gone < 9.95 {
                format!("{gone:.1}s").replace(".0s", "s")
            } else {
                util::clock(gone)
            };
            let w = if s.is_empty() { 26.0 } else { ui.c.measure(&s, &st, 0.0).0 + 32.0 };
            chips.push((place(t, i, w), s, t, i));
        }
        // Chips of cuts that are near each other show only the symbol. When this is not
        // sufficient, a larger scale of the timeline shows the others.
        let near = |a: &Rect, b: &Rect| a.r + 2.0 > b.l;
        let full: Vec<Rect> = chips.iter().map(|c| c.0).collect();
        let mut end = f32::MIN;
        for (k, (q, s, t, i)) in chips.into_iter().enumerate() {
            let tight = k > 0 && near(&full[k - 1], &q) || k + 1 < full.len() && near(&q, &full[k + 1]);
            let q = if tight { place(t, i, 26.0) } else { q };
            if q.l < end + 2.0 {
                continue;
            }
            end = q.r;
            if q.r < r.l || q.l > r.r {
                continue;
            }
            let tip = match (s.is_empty(), tight) {
                (true, _) => tr("Join the clips").to_string(),
                (_, true) => trf!("Bring this part back ({0})", s),
                _ => tr("Bring this part back").to_string(),
            };
            let o = ui.interact(idn("cut", i), q);
            ui.raised(q, RADIUS, ui.th.ctl.mix(ui.th.ctl_hover, o.h).mix(ui.th.ctl_press, o.p), 1.0);
            ui.c.icon("scissors", rect(q.l + 6.0, q.t, 14.0, q.h()), 12.0, ui.th.text2.mix(ui.th.text, o.h));
            if !tight {
                ui.c.text(&s, Rect { l: q.l + 23.0, ..q }, &st);
            }
            ui.tooltip(&o, q, &tip);
            if o.clicked {
                self.sel = Sel::None;
                if i == 0 {
                    self.p.clips[0].a = 0.0;
                } else if i == n {
                    self.p.clips[n - 1].b = secs;
                } else {
                    self.p.clips[i - 1].b = self.p.clips[i].b;
                    self.p.clips.remove(i);
                }
                self.p.separate_zooms();
                return;
            }
        }
    }

    pub fn split(&mut self) {
        let t = self.player.pos();
        if self.p.split(t) {
            self.sel = Sel::Clip(self.p.source(t + 0.01).0);
        }
    }

    pub fn delete_selection(&mut self) {
        match self.sel {
            Sel::Clip(i) if self.p.clips.len() > 1 && i < self.p.clips.len() => {
                let t = self.p.start(i);
                self.p.clips.remove(i);
                self.player.set_project(&self.p);
                self.player.seek(t.min(self.p.secs()));
            }
            Sel::Zoom(i) if i < self.p.zooms.len() => {
                self.p.zooms.remove(i);
            }
            _ => return,
        }
        self.sel = Sel::None;
    }

    pub fn timeline_menus(&mut self, ui: &mut Ui) {
        if ui.menu_pick(id("zoom-menu")).is_some() {
            self.delete_selection();
        }
        match ui.menu_pick(id("clip-menu")) {
            Some(0) => self.split(),
            Some(_) => self.delete_selection(),
            None => {}
        }
        if ui.m.focus.is_none() && (ui.key(VK_DELETE, "") || ui.key(VK_BACK, "")) {
            self.delete_selection();
        }
    }

    /// Adds a zoom at the playhead.
    pub fn zoom_here(&mut self) {
        let t = self.player.pos();
        let end = self.free_until(t, usize::MAX).min(t + 3.0);
        let busy = self.p.zooms.iter().any(|z| self.p.timeline(z.a) <= t && t < self.p.timeline(z.b));
        if busy || end - t < MIN_ZOOM {
            return;
        }
        let z = Zoom { a: self.p.source(t).1, b: self.p.source(end).1, level: self.last_level, ..Default::default() };
        self.p.zooms.push(z);
        self.p.zooms.sort_by(|a, b| a.a.total_cmp(&b.a));
        self.sel = Sel::Zoom(self.p.zooms.iter().position(|k| *k == z).unwrap_or(0));
    }
}
