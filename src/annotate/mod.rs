//! The annotation editor: open screenshots and files, and process images without a window.

pub mod background;
mod crop;
pub mod doc;
pub mod editor;
pub mod picker;
pub mod project;
pub mod render;
pub mod side;
mod stage;

use crate::gfx::*;
use crate::history::{self, Entry};
use crate::lang::tr;
use crate::{files, quick, toast};
use doc::State;
use std::path::Path;

/// Opens a history entry. `img` avoids reading the file again.
pub fn open_entry(e: Entry, img: Option<Image>) {
    if let Some(w) = editor::find_open(&e.id) {
        return w.show();
    }
    match load_state(&e, img) {
        Ok((mut st, edited)) => {
            if !edited {
                st.doc.bg = editor::remembered_background();
            }
            editor::open_state(st, e, None, false)
        }
        Err(m) => toast::error(tr("The screenshot could not be opened"), &m),
    }
}

/// Opens a document that is not in the file of the entry yet.
pub fn open_doc(st: State, e: Entry) {
    editor::open_state(st, e, None, false);
}

/// The document of an entry. The flag tells if the entry was edited before.
fn load_state(e: &Entry, img: Option<Image>) -> Result<(State, bool), String> {
    if e.doc_path().exists() {
        match project::load(&e.doc_path()) {
            Ok(s) => return Ok((s, true)),
            Err(m) => crate::log!("project file of {}: {m}", e.id),
        }
    }
    let img = match img {
        Some(i) => i,
        None => files::load(&e.path())?,
    };
    Ok((State::new(img, e.scale.max(1.0)), false))
}

/// Opens an image that is not a file, for example from the clipboard.
pub fn open_image(img: Image, _name: &str) {
    let e = editor::new_entry(&editor::suggest_name(tr("Clipboard")), &img);
    if let Err(m) = files::save(&img, &e.path()) {
        return toast::error(tr("The image could not be opened"), &m);
    }
    e.save_thumb(&img);
    e.save_meta();
    let scale = guess_scale(&img);
    editor::open_state(State::new(img, scale), e, None, false);
}

/// Opens an image file or a `.glint` project.
pub fn open_file(p: &Path) {
    if let Some(e) = history::of_file(p) {
        return open_entry(e, None);
    }
    let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let r = (|| -> Result<(), String> {
        let is_project = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("glint"));
        let st = if is_project {
            project::load(p)?
        } else {
            let img = files::load(p)?;
            let k = guess_scale(&img);
            State::new(img, k)
        };
        let shown = render::flatten(&st)?;
        let e = editor::new_entry(&name, &shown);
        files::save(&shown, &e.path())?;
        if is_project {
            project::save(&st, &e.doc_path())?;
        }
        e.save_thumb(&shown);
        e.save_meta();
        editor::open_state(st, e, Some(p.to_path_buf()), false);
        Ok(())
    })();
    if let Err(m) = r {
        toast::error(&trf!("{0} could not be opened", name), &m);
    }
}

/// Tool sizes follow the image size when the scale of the source is not known.
fn guess_scale(img: &Image) -> f32 {
    let m = crate::ui::window::monitor_at(crate::ui::window::cursor_pos());
    m.scale.max((img.w.max(img.h) as f32 / 2200.0).min(4.0)).max(1.0)
}

/// Changes a capture of the history without a window. An open editor follows the change.
pub fn change_entry(mut e: Entry, f: impl Fn(&mut State)) {
    let r = (|| -> Result<Image, String> {
        let (mut st, edited) = load_state(&e, None)?;
        f(&mut st);
        let img = render::flatten(&st)?;
        files::save(&img, &e.path())?;
        if edited {
            project::save(&st, &e.doc_path())?;
        }
        (e.w, e.h) = (img.w, img.h);
        e.save_thumb(&img);
        e.save_meta();
        Ok(img)
    })();
    match r {
        Ok(img) => {
            quick::update(&e, &img, true);
            if let Some(w) = editor::find_open(&e.id) {
                w.with::<editor::Editor, _>(|x| {
                    x.follow(&f);
                    x.entry.scale = e.scale;
                });
            }
        }
        Err(m) => toast::error(tr("The screenshot could not be changed"), &m),
    }
}

pub use render::{round_window, window_look};
