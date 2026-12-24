//! What happens after a screenshot is taken: history, clipboard, saving and overlays.

use crate::annotate::background::Background;
use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::settings::AfterCapture;
use crate::{annotate, app, clipboard, cloud, files, pin, quick, settings, toast, util};
use std::path::{Path, PathBuf};

pub struct Shot {
    pub img: Image,
    pub app: String,
    pub title: String,
    pub scale: f32,
    /// The captured area in screen pixels.
    pub rect: Option<Rect>,
    /// The background behind the picture. It stays editable in the annotation editor.
    pub bg: Background,
    pub held: Held,
}

/// The keys that the user held at the end of the capture.
#[derive(Clone, Copy, Default)]
pub struct Held {
    /// Shift: no background preset, and a transparent background for windows.
    pub plain: bool,
    /// Ctrl: the picture also goes to the clipboard.
    pub copy: bool,
}

/// The steps for a capture. An explicit action replaces the steps from the settings.
pub fn steps(action: Option<&str>, video: bool) -> AfterCapture {
    let none = AfterCapture { overlay: false, copy: false, save: false, edit: false, pin: false, upload: false };
    let own = |a: &AfterCapture| AfterCapture { upload: a.upload && cloud::target().is_some(), ..a.clone() };
    match action {
        Some("copy") => AfterCapture { copy: true, ..none },
        Some("save") => AfterCapture { save: true, ..none },
        Some("annotate" | "edit") => AfterCapture { edit: true, ..none },
        Some("pin") => AfterCapture { pin: true, ..none },
        Some("overlay") => AfterCapture { overlay: true, ..none },
        // The card shows the progress and the link.
        Some("upload") => AfterCapture { overlay: true, upload: true, ..none },
        _ if video => own(&settings::get().after_rec),
        _ => own(&settings::get().after_shot),
    }
}

thread_local! {
    static PICK: std::cell::RefCell<Option<Box<dyn FnOnce(Image)>>> = const { std::cell::RefCell::new(None) };
}
/// Sets the receiver for the next capture with the action "pick".
pub fn on_pick(f: impl FnOnce(Image) + 'static) {
    PICK.with(|p| *p.borrow_mut() = Some(Box::new(f)));
}

pub fn deliver(shot: Shot, action: Option<&str>) {
    if action == Some("pick") {
        if let Some(f) = PICK.with(|p| p.borrow_mut().take()) {
            f(shot.img);
        }
        return;
    }
    util::play(util::Sound::Shutter);
    let s = settings::get();
    let mut img = shot.img;
    let mut scale = shot.scale;
    if s.scale_1x && scale > 1.01 {
        img = img.resize((img.w as f32 / scale).round() as u32, (img.h as f32 / scale).round() as u32);
        scale = 1.0;
    }
    if s.border && !img.has_alpha() {
        img = with_border(&img);
    }
    img = img.with_scale(scale);
    let preset = s.presets.iter().find(|p| !shot.held.plain && !s.auto_preset.is_empty() && p.name == s.auto_preset);
    let bg = preset.map_or(shot.bg, |p| p.bg.clone());
    let mut doc = None;
    if bg.active() {
        let mut st = annotate::doc::State::new(img.clone(), scale.max(1.0));
        st.doc.bg = bg;
        match annotate::render::flatten(&st) {
            Ok(i) => {
                img = i;
                doc = Some(st);
            }
            Err(m) => crate::log!("background: {m}"),
        }
    }
    let mut todo = steps(action, false);
    todo.copy |= shot.held.copy;
    let mut e = history::create(Media::Image);
    let suffix = if s.name_scale { scale_suffix(scale) } else { String::new() };
    e.file = format!("{}{suffix}.{}", next_name(&shot.title, &shot.app), files::ready_format(&s.format));
    (e.w, e.h, e.app, e.title, e.scale) = (img.w, img.h, shot.app, shot.title, scale);

    if todo.overlay {
        quick::add(&e, &img, false);
    }
    if todo.edit {
        match doc.clone() {
            Some(st) => annotate::open_doc(st, e.clone()),
            None => annotate::open_entry(e.clone(), Some(img.clone())),
        }
    }
    if todo.pin {
        pin::open(img.clone(), Some(e.path()), shot.rect);
    }
    let keep = SendBox(app::KeepAlive::new());
    let busy = app::Write::new();
    std::thread::spawn(move || {
        let _busy = busy;
        let r = write(e, &img, doc.as_ref());
        app::post(move || {
            let _keep = keep.take();
            match r {
                Ok((e, png)) => finish(e, img, png, todo),
                Err(m) => toast::error(tr("The screenshot could not be stored"), &m),
            }
        });
    });
}

/// Moves a value that belongs to the UI thread through another thread without use there.
pub struct SendBox<T>(pub T);
unsafe impl<T> Send for SendBox<T> {}
impl<T> SendBox<T> {
    pub fn take(self) -> T {
        self.0
    }
}

/// Stores the image file and the editable document. Returns the PNG bytes for the clipboard.
/// A picture that its format cannot store becomes a PNG file.
fn write(mut e: Entry, img: &Image, doc: Option<&annotate::doc::State>) -> Result<(Entry, Vec<u8>), String> {
    let png = files::encode_png(img)?;
    std::fs::create_dir_all(e.dir()).map_err(|x| x.to_string())?;
    if !e.file.ends_with(".png") {
        if let Err(m) = files::save(img, &e.path()) {
            crate::log!("{}: {m}", e.file);
            let _ = std::fs::remove_file(e.path());
            e.file = Path::new(&e.file).with_extension("png").to_string_lossy().to_string();
        }
    }
    if e.file.ends_with(".png") {
        util::write_file(&e.path(), &png)?;
    }
    if let Some(Err(m)) = doc.map(|st| annotate::project::save(st, &e.doc_path())) {
        crate::log!("document: {m}");
    }
    e.save_meta();
    Ok((e, png))
}

fn finish(mut e: Entry, img: Image, png: Vec<u8>, todo: AfterCapture) {
    e.save_thumb(&img);
    quick::renamed(&e);
    quick::ready(&e.id);
    if todo.copy && !clipboard::copy_image(&img, Some(png), Some(&e.path())) {
        toast::error(tr("The clipboard is in use"), tr("Another app blocks the clipboard. Use Copy on the overlay to try again."));
    } else if todo.copy && !todo.overlay && !todo.edit {
        toast::show("check", tr("Copied to clipboard"), "");
    }
    if todo.save {
        match save_copy(&mut e) {
            Ok(p) => {
                quick::saved(&e);
                if !todo.overlay {
                    toast::show("check", tr("Screenshot saved"), &p.to_string_lossy());
                }
            }
            Err(m) if m.is_empty() => {}
            Err(m) => toast::error(tr("The screenshot could not be saved"), &m),
        }
    }
    end(e, &todo);
}

/// The last steps, which can use the new name of the capture.
fn end(e: Entry, todo: &AfterCapture) {
    if settings::get().ask_name {
        crate::prompt::rename(e, todo.copy, todo.upload);
    } else if todo.upload {
        cloud::upload(&e, None);
    }
}

/// Continues with a finished recording.
pub fn deliver_recording(mut e: Entry, thumb: Image, todo: AfterCapture) {
    if todo.overlay {
        quick::add(&e, &thumb, true);
    }
    if todo.copy && clipboard::copy_files(&[e.path()]) && !todo.overlay && !todo.edit {
        toast::show("check", tr("Recording copied to clipboard"), "");
    }
    if todo.save {
        match save_copy(&mut e) {
            Ok(p) => {
                quick::saved(&e);
                if !todo.overlay {
                    toast::show("check", tr("Recording saved"), &p.to_string_lossy());
                }
            }
            Err(m) if m.is_empty() => {}
            Err(m) => toast::error(tr("The recording could not be saved"), &m),
        }
    }
    if todo.edit {
        crate::studio::open_entry(e.clone());
        if todo.upload {
            cloud::upload(&e, None);
        }
    } else {
        end(e, &todo);
    }
}

/// The end of a file name that tells the scale of the picture, such as "@2x" or "@1.5x".
pub fn scale_suffix(scale: f32) -> String {
    if scale < 1.01 {
        return String::new();
    }
    format!("@{}x", (scale * 100.0).round() / 100.0)
}

/// The name for the next file, without an extension.
pub fn next_name(title: &str, app: &str) -> String {
    let s = settings::get();
    let n = util::clean_name(&util::expand_name(s.name_format(), s.name_utc, s.name_counter, title, app));
    if s.name_format.contains("%i") {
        settings::update(|s| s.name_counter += 1);
    }
    if n.is_empty() {
        tr("Capture").into()
    } else {
        n
    }
}

/// Copies the media of an entry to the export folder. The error text is empty when the
/// user cancels the file dialog.
pub fn save_copy(e: &mut Entry) -> Result<PathBuf, String> {
    save_copy_to(e, settings::get().qa_ask_dest)
}
/// Like `save_copy`, but the caller decides if a file dialog appears.
pub fn save_copy_to(e: &mut Entry, ask: bool) -> Result<PathBuf, String> {
    let s = settings::get();
    let dst = if ask {
        let dir = if s.last_save_dir.is_empty() { s.export_path() } else { PathBuf::from(&s.last_save_dir) };
        save_as(e, 0, &dir).ok_or_else(String::new)?
    } else {
        let dir = s.export_path();
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        util::unique_path(&dir.join(&e.file))
    };
    export(&e.path(), &dst)?;
    e.saved = Some(dst.clone());
    e.save_meta();
    Ok(dst)
}

/// Asks for a target file with the types that fit to the entry.
pub fn save_as(e: &Entry, owner: isize, dir: &Path) -> Option<PathBuf> {
    let types = match e.media {
        Media::Image => files::save_types(),
        Media::Gif => vec![("GIF", "*.gif")],
        Media::Video => vec![(tr("MP4 video"), "*.mp4")],
    };
    let p = util::pick_save(owner, &e.file, Some(dir), &types)?;
    if let Some(d) = p.parent() {
        let d = d.to_string_lossy().to_string();
        settings::update(|s| s.last_save_dir = d);
    }
    Some(p)
}

/// Copies a file. Converts images when the extension of the target is different.
pub fn export(src: &Path, dst: &Path) -> Result<(), String> {
    let ext = |p: &Path| p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if ext(src) == ext(dst) || util::is_video(src) {
        std::fs::copy(src, dst).map(|_| ()).map_err(|x| x.to_string())
    } else {
        files::save(&files::load(src)?, dst)
    }
}

fn with_border(img: &Image) -> Image {
    let (w, h) = (img.w as f32, img.h as f32);
    render_image(img.w, img.h, |c| {
        c.image_pixels(img, rect(0.0, 0.0, w, h));
        c.stroke(rect(0.5, 0.5, w - 1.0, h - 1.0), 1.0, rgba(0x808080, 0.55));
    })
    .unwrap_or_else(|_| img.clone())
}
