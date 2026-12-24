//! A large preview of one capture. Space, Esc or a click beside it closes it.

use crate::gfx::*;
use crate::lang::tr;
use crate::studio::film::{self, Film};
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{app, files, shot, studio, toast, util};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const PAD: f32 = 44.0;
const BAR: f32 = 42.0;
/// The height of the controls below a video.
const CONTROLS: f32 = 46.0;

enum Content {
    Picture(Image),
    Film(Film),
}

pub struct Look {
    content: Content,
    /// The size of the content in pixels.
    w: f32,
    h: f32,
    path: PathBuf,
    leave: bool,
}

/// Shows a picture, or plays a video or a GIF.
pub fn open(p: &Path) {
    if let Some(w) = window::find::<Look>() {
        w.with::<Look, _>(|l| l.leave = true);
        return;
    }
    if !util::is_video(p) && !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")) {
        match files::load(p) {
            Ok(i) => _ = show(p, i.w, i.h, Content::Picture(i)),
            Err(e) => toast::error(tr("The picture could not be opened"), &e),
        }
        return;
    }
    let p = p.to_path_buf();
    let keep = shot::SendBox(app::KeepAlive::new());
    std::thread::spawn(move || {
        util::com_thread();
        let first = studio::first_picture(&p);
        app::post(move || {
            let _keep = keep.take();
            match first {
                Ok(_) if window::find::<Look>().is_some() => {}
                Ok((img, w, h, secs)) => play(p, img, w, h, secs),
                Err(e) => toast::error(tr("The file could not be opened"), &e),
            }
        });
    });
}

fn play(p: PathBuf, first: Image, w: u32, h: u32, secs: f64) {
    let hwnd = Arc::new(AtomicIsize::new(0));
    let win = hwnd.clone();
    let redraw = move || {
        let h = win.load(Ordering::Relaxed);
        app::post(move || {
            if let Some(w) = window::get(h) {
                w.invalidate();
            }
        });
    };
    let film = Film::new(&p, first, secs, redraw);
    let video = film.player().is_some();
    let Some(h) = show(&p, w, h, Content::Film(film)) else { return };
    hwnd.store(h, Ordering::Relaxed);
    if !video {
        return;
    }
    std::thread::spawn(move || {
        util::com_thread();
        let sound = film::sound(&p);
        app::post(move || {
            if let Some(w) = window::get(h) {
                w.with::<Look, _>(|l| {
                    if let Content::Film(f) = &l.content {
                        f.player().inspect(|p| p.set_tracks(sound));
                    }
                });
            }
        });
    });
}

/// Opens the window in the middle of the screen and returns its handle.
fn show(p: &Path, w: u32, h: u32, content: Content) -> Option<isize> {
    let m = window::monitor_at(window::cursor_pos());
    let s = m.scale;
    let l = Look { content, w: w as f32, h: h as f32, path: p.to_path_buf(), leave: false };
    let more = BAR + l.controls();
    let (w, h) = (l.w / s, l.h / s);
    let (mw, mh) = (m.work.w() / s * 0.86 - PAD * 2.0, m.work.h() / s * 0.9 - PAD * 2.0 - more);
    let k = (mw / w).min(mh / h).min(1.0);
    let (w, h) = ((w * k).max(320.0), (h * k).max(160.0));
    let r = Rect::centered(m.work.center(), (w + PAD * 2.0) * s, (h + more + PAD * 2.0) * s).round();
    let o = Opts { title: "Glint Preview".into(), activate: true, ..Opts::popup(r) };
    match window::open(o, Box::new(l)) {
        Ok(w) => Some(w.hwnd.0 as isize),
        Err(e) => {
            crate::log!("preview window: {e}");
            None
        }
    }
}

impl Look {
    fn controls(&self) -> f32 {
        match &self.content {
            Content::Film(f) if f.player().is_some() => CONTROLS,
            _ => 0.0,
        }
    }

    /// The controls of a video. `view` is the area of the picture.
    fn transport(&mut self, ui: &mut Ui, view: Rect, r: Rect) {
        let Content::Film(f) = &self.content else { return };
        let Some(p) = f.player() else { return };
        let playing = p.playing();
        let cy = r.center().y;
        let b = Rect::centered(pt(r.l + 27.0, cy), 34.0, 32.0);
        let (icon, tip) = if playing { ("f-pause", tr("Pause")) } else { ("f-play", tr("Play")) };
        let mut toggle = ui.icon_button(id("play"), b, ib(icon, tip).size(17.0)).clicked;
        toggle |= ui.interact_below(id("view"), view).clicked;
        if toggle && playing {
            p.pause();
        } else if toggle {
            p.play();
        }
        let pos = p.pos();
        let st = ts(12.0, rgba(0xffffff, 0.8));
        ui.c.text(&util::clock(pos + 0.02), rect(b.r + 4.0, r.t, 52.0, r.h()), &st.right());
        ui.c.text(&util::clock(f.secs + 0.02), rect(r.r - 64.0, r.t, 52.0, r.h()), &st);
        let bar = Rect { l: b.r + 68.0, r: r.r - 76.0, t: cy - 9.0, b: cy + 9.0 };
        let o = ui.interact(id("seek"), bar);
        let h = 3.0 + 2.0 * o.h.max(o.p);
        let q = Rect::centered(bar.center(), bar.w(), h);
        let x = q.l + q.w() * (pos / f.secs.max(0.01)).min(1.0) as f32;
        ui.c.fill_round(q, h / 2.0, rgba(0xffffff, 0.2));
        ui.c.fill_round(Rect { r: x, ..q }, h / 2.0, ui.th.accent);
        ui.c.circle(pt(x, q.center().y), 4.0 + 3.0 * o.h.max(o.p), Color::WHITE);
        let mut at = pos as f32;
        if ui.slider_keys(id("seek"), bar, tr("Position"), &mut at, 0.0, f.secs as f32) {
            p.seek(at as f64);
        }
        if o.held {
            p.seek(((ui.i.mouse.x - bar.l) / bar.w()).clamp(0.0, 1.0) as f64 * f.secs);
        }
        if ui.key(VK_LEFT, "") {
            p.seek(pos - 5.0);
        }
        if ui.key(VK_RIGHT, "") {
            p.seek(pos + 5.0);
        }
        ui.animating |= p.playing();
    }
}

impl View for Look {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let Event::Deactivated = e {
            self.leave = true;
            w.invalidate();
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let t = ui.anim_from(id("in"), 0.0, if self.leave { 0.0 } else { 1.0 }, 22.0);
        if self.leave && t < 0.02 {
            ui.close = true;
            return;
        }
        let full = ui.size.inset(PAD);
        let k = 0.94 + 0.06 * t;
        let r = Rect::centered(full.center(), full.w() * k, full.h() * k);
        let view = Rect { t: r.t + BAR, b: r.b - self.controls(), ..r };
        let c = ui.c;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().to_string();
        c.opacity(t, || {
            glass::panel(c, r, PANEL_RADIUS, None);
            c.text(&name, rect(r.l + 60.0, r.t, r.w() - 220.0, BAR), &ts(14.0, rgba(0xffffff, 0.85)).w(600));
            // The lower corners are round when there are no controls below the picture.
            let round = if view.b < r.b { 0.0 } else { 14.0 };
            c.clip_round(Rect { t: view.t - 14.0, b: view.b + 14.0 - round, ..view }, PANEL_RADIUS, || {
                c.clip(view, || {
                    c.fill(view, rgb(0x161617));
                    let f = view.fit(self.w, self.h);
                    match &mut self.content {
                        Content::Picture(i) => c.image(i, f, 1.0),
                        Content::Film(m) => m.draw(c, f),
                    }
                })
            });
        });
        if view.b < r.b {
            self.transport(ui, view, Rect { t: view.b, ..r });
        }
        let x = rect(r.l + 10.0, r.t + 6.0, 30.0, 30.0);
        let o = ui.icon_button(id("close"), x, ib("x", tr("Close\tSpace")));
        let b = rect(r.r - 118.0, r.t + 7.0, 108.0, 28.0);
        if ui.button(id("open"), b, tr("Open"), Kind::Normal).clicked {
            let p = self.path.clone();
            self.leave = true;
            ui.defer(move || crate::worker::open_file(p));
        }
        let outside = ui.i.pressed && !r.contains(ui.i.mouse);
        if o.clicked || outside || ui.key(VK_SPACE, "") || ui.key(VK_ESCAPE, "") {
            self.leave = true;
        }
        ui.animating |= self.leave;
    }
}
