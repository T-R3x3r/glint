//! A large preview of one picture. Space, Esc or a click closes it.

use crate::gfx::*;
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{files, toast, util};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const PAD: f32 = 44.0;
const BAR: f32 = 42.0;

pub struct Look {
    img: Image,
    path: PathBuf,
    leave: bool,
}

/// Shows the file. Files that are not pictures open in their own app.
pub fn open(p: &Path) {
    if let Some(w) = window::find::<Look>() {
        w.with::<Look, _>(|l| l.leave = true);
        w.invalidate();
        return;
    }
    if util::is_video(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif")) {
        return util::open_path(p);
    }
    let img = match files::load(p) {
        Ok(i) => i,
        Err(e) => return toast::error("The picture could not be opened", &e),
    };
    let m = window::monitor_at(window::cursor_pos());
    let s = m.scale;
    let (w, h) = (img.w as f32 / s, img.h as f32 / s);
    let (mw, mh) = (m.work.w() / s * 0.86 - PAD * 2.0, m.work.h() / s * 0.9 - PAD * 2.0 - BAR);
    let k = (mw / w).min(mh / h).min(1.0);
    let (w, h) = ((w * k).max(320.0), (h * k).max(160.0));
    let r = Rect::centered(m.work.center(), (w + PAD * 2.0) * s, (h + BAR + PAD * 2.0) * s).round();
    let o = Opts { title: "Glint Preview".into(), activate: true, ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(Look { img, path: p.to_path_buf(), leave: false })) {
        crate::log!("preview window: {e}");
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
        let c = ui.c;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().to_string();
        c.opacity(t, || {
            glass::panel(c, r, 12.0, None);
            c.text(&name, rect(r.l + 60.0, r.t, r.w() - 220.0, BAR), &ts(13.0, rgba(0xffffff, 0.85)).w(600));
            let a = Rect { t: r.t + BAR, ..r };
            c.clip_round(Rect { t: a.t - 14.0, ..a }, 12.0, || {
                c.clip(a, || {
                    c.fill(a, rgb(0x161617));
                    let f = a.fit(self.img.w as f32, self.img.h as f32);
                    c.image(&self.img, f, 1.0);
                })
            });
        });
        let x = rect(r.l + 10.0, r.t + 6.0, 30.0, 30.0);
        let o = ui.icon_button(id("close"), x, ib("x", "Close\tSpace"));
        let b = rect(r.r - 118.0, r.t + 7.0, 108.0, 28.0);
        if ui.button(id("open"), b, "Open", Kind::Normal).clicked {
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
