//! A small window that asks for the name of a new capture.

use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{annotate, app, clipboard, files, pin, quick, studio, toast, util};
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const PAD: f32 = 36.0;

struct Prompt {
    e: Entry,
    name: String,
    ext: String,
    /// The clipboard contains the file. It needs the new path after the change.
    copied: bool,
    thumb: Option<Image>,
    started: bool,
}

pub fn rename(e: Entry, copied: bool) {
    if let Some(w) = window::find::<Prompt>() {
        w.close();
    }
    let p = Path::new(&e.file);
    let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    let m = window::monitor_at(window::cursor_pos());
    let r = Rect::centered(m.work.center(), (420.0 + PAD * 2.0) * m.scale, (150.0 + PAD * 2.0) * m.scale).round();
    let thumb = e.thumb();
    let v = Prompt { e, name, ext, copied, thumb, started: false };
    let o = Opts { title: "Glint Name".into(), activate: true, exclude: true, nav: true, ..Opts::popup(r) };
    if let Err(e) = window::open(o, Box::new(v)) {
        crate::log!("name window: {e}");
    }
}

/// Gives the media file of an entry a new name.
fn apply(e: Entry, file: String, copied: bool) {
    // Other windows can change the capture while the user types.
    let mut e = history::load(&e.id).unwrap_or(e);
    if file == e.file {
        return;
    }
    // A change from small to capital letters gives the same file for Windows.
    let free = |old: &Path, new: PathBuf| {
        let same = new.to_string_lossy().to_lowercase() == old.to_string_lossy().to_lowercase();
        if same { new } else { util::unique_path(&new) }
    };
    let to = free(&e.path(), e.dir().join(&file));
    let from = e.path();
    if let Err(m) = std::fs::rename(&from, &to) {
        return toast::error("The name could not be changed", &m.to_string());
    }
    e.file = to.file_name().unwrap_or_default().to_string_lossy().to_string();
    if let Some(old) = e.saved.clone().filter(|p| p.exists()) {
        let new = free(&old, old.with_file_name(&e.file));
        if std::fs::rename(&old, &new).is_ok() {
            e.saved = Some(new);
        }
    }
    e.save_meta();
    quick::renamed(&e);
    annotate::editor::renamed(&e);
    studio::renamed(&e);
    pin::renamed(&from, &to);
    if copied {
        match files::load(&e.path()) {
            Ok(img) if e.media == Media::Image => clipboard::copy_image(&img, None, Some(&e.path())),
            _ => clipboard::copy_files(&[e.path()]),
        };
    }
}

impl View for Prompt {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let Event::Deactivated = e {
            w.close();
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let t = ui.anim_from(id("in"), 0.0, 1.0, 20.0);
        let r = ui.size.inset(PAD).offset(0.0, 8.0 * (1.0 - t));
        glass::panel(ui.c, r, 16.0, None);
        let b = r.inset(18.0);
        let th = ui.th;
        let mut x = b.l;
        if let Some(i) = &self.thumb {
            let q = rect(b.l, b.t, 74.0, 52.0);
            ui.c.image_cover(i, q, 7.0, 1.0);
            ui.c.hairline_round(q, 7.0, rgba(0xffffff, 0.16));
            x = q.r + 14.0;
        }
        ui.c.text("Name this capture", rect(x, b.t - 4.0, b.r - x, 20.0), &ts(13.0, th.text).w(600));
        let fid = id("name");
        if !self.started {
            self.started = true;
            ui.m.focus = Some(fid);
            edit::select_all(ui, fid, &self.name);
        }
        let ew = ui.c.measure(&self.ext, &ts(13.0, th.text2), 0.0).0 + 8.0;
        let f = rect(x, b.t + 22.0, b.r - x - ew, 32.0);
        ui.name_next("Name");
        let (_, submit, _) = ui.text_field(fid, f, &mut self.name, "", None);
        ui.c.text(&self.ext, rect(f.r + 6.0, f.t, ew, f.h()), &ts(13.0, th.text2));
        let y = b.b - 30.0;
        let ok = ui.button(id("ok"), rect(b.r - 84.0, y, 84.0, 30.0), "Save", Kind::Primary).clicked || submit;
        let cancel = ui.button(id("cancel"), rect(b.r - 176.0, y, 84.0, 30.0), "Cancel", Kind::Normal).clicked || ui.key(VK_ESCAPE, "");
        if ui.button(id("discard"), rect(b.l, y, 84.0, 30.0), "Discard", Kind::Normal).clicked {
            let e = self.e.clone();
            app::defer(move || {
                quick::close_id(&e.id);
                if let Some(p) = e.saved.as_ref().filter(|p| p.exists()) {
                    util::recycle(p);
                }
                e.trash();
                toast::show("trash-2", "Moved to the Recycle Bin", "");
            });
            ui.close = true;
        }
        if ok {
            let name = util::clean_name(&self.name);
            if !name.is_empty() {
                let (e, file, copied) = (self.e.clone(), format!("{name}{}", self.ext), self.copied);
                app::defer(move || apply(e, file, copied));
            }
        }
        if ok || cancel {
            ui.close = true;
        }
    }
}
