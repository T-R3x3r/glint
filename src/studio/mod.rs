//! The video editor: cuts, zooms, pointer effects, backgrounds, sound and export.

mod cursor;
pub mod decode;
pub mod editor;
mod export;
pub mod film;
mod motion;
mod player;
mod project;
mod scene;
mod thumbs;
mod timeline;

use crate::annotate::background;
use crate::capture::stream::read_texture;
use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::record::encode::{Mp4, Spec, SEC};
use crate::record::events::Events;
use crate::{app, clipboard, cloud, quick, settings, shot, toast, util};
use decode::Reader;
use export::{Format, Job};
use project::{Clip, Project};
use scene::{Loading, Source};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use editor::{exporting, renamed};

thread_local! {
    /// The files that a thread reads for an editor. Its window appears later.
    static OPENING: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
}

/// Opens a recording from the history.
pub fn open_entry(e: Entry) {
    if let Some(w) = editor::find_open(&e.id) {
        return w.show();
    }
    let file = e.path();
    let dir = e.studio_dir();
    let (raw, frames) = (dir.join("screen.mp4"), dir.join("frames.mp4"));
    let src = if raw.exists() {
        raw
    } else if frames.exists() && !is_gif(&e.path()) {
        // A GIF that was exported as a video. Its original pictures are still there.
        frames
    } else {
        // An edited recording keeps the path of its original.
        match std::fs::read_to_string(dir.join("source.txt")).map(PathBuf::from) {
            Ok(p) if p.exists() => p,
            _ => e.path(),
        }
    };
    load(e, src, file);
}

/// Opens a video or GIF file. The file itself does not change.
pub fn open_file(p: &Path) {
    if let Some(e) = history::of_file(p) {
        return open_entry(e);
    }
    let mut e = history::create(if is_gif(p) { Media::Gif } else { Media::Video });
    e.file = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    e.title = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    load(e, p.to_path_buf(), p.to_path_buf());
}

/// Shows a card for a video or GIF file, and can upload it. The file itself does not change.
pub fn add_to_overlay(p: &Path, upload: bool) {
    let mut e = history::create(if is_gif(p) { Media::Gif } else { Media::Video });
    e.file = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    e.title = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let (keep, p) = (shot::SendBox(app::KeepAlive::new()), p.to_path_buf());
    std::thread::spawn(move || {
        util::com_thread();
        let r = first_picture(&p).and_then(|x| {
            std::fs::create_dir_all(e.dir()).map_err(|x| x.to_string())?;
            if std::fs::hard_link(&p, e.path()).is_err() {
                std::fs::copy(&p, e.path()).map_err(|x| x.to_string())?;
            }
            Ok(x)
        });
        app::post(move || {
            let _keep = keep.take();
            match r {
                Ok((img, w, h, secs)) => {
                    (e.w, e.h, e.secs) = (w, h, secs);
                    e.save_thumb(&img);
                    e.save_meta();
                    quick::add(&e, &img, true);
                    if upload {
                        cloud::upload(&e, None);
                    }
                }
                Err(m) => {
                    e.delete();
                    toast::error(tr("The file could not be opened"), &m);
                }
            }
        });
    });
}

/// Puts a file of the user into the history. A second name for the same data needs no space.
/// Other drives need a copy. `None` means that the copy would be too large to wait for it.
fn adopt(p: &Path, to: &Path) -> Option<()> {
    let _ = std::fs::create_dir_all(to.parent()?);
    if std::fs::hard_link(p, to).is_ok() {
        return Some(());
    }
    const LARGE: u64 = 300 << 20;
    if p.metadata().ok()?.len() > LARGE {
        return None;
    }
    std::fs::copy(p, to).ok().map(|_| ())
}

/// Copies a large file into the history while its editor is open.
fn adopt_later(e: Entry, p: PathBuf, thumb: Image) {
    let keep = shot::SendBox(app::KeepAlive::new());
    std::thread::spawn(move || {
        let part = e.dir().join("render-copy");
        let done = std::fs::create_dir_all(e.dir()).and_then(|_| std::fs::copy(&p, &part));
        app::post(move || {
            let _keep = keep.take();
            // An export can be faster than the copy.
            let free = history::load(&e.id).is_none() && !e.path().exists();
            if done.is_ok() && free && std::fs::rename(&part, e.path()).is_ok() {
                e.save_thumb(&thumb);
                e.save_meta();
            } else {
                let _ = std::fs::remove_file(&part);
            }
        });
    });
}

/// The first picture of a video or GIF file, its size and its length in seconds.
pub fn first_picture(p: &Path) -> Result<(Image, u32, u32, f64), String> {
    if is_gif(p) {
        let file = std::fs::File::open(p).map_err(|e| e.to_string())?;
        let mut d = gif::DecodeOptions::new().read_info(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
        let mut time = 0u64;
        while let Ok(Some(f)) = d.next_frame_info() {
            time += f.delay as u64;
        }
        let img = crate::files::load(p)?;
        return Ok((img.clone(), img.w, img.h, time as f64 / 100.0));
    }
    let err = |e: windows::core::Error| e.message().to_string();
    let g = Gfx::new().map_err(err)?;
    let mut r = Reader::open(&g, p).map_err(err)?;
    let f = r.at(0.0).map_err(err)?.ok_or(tr("The file contains no pictures."))?;
    let img = read_texture(&g, &f.tex, f.w, f.h).map_err(err)?;
    Ok((img, f.w, f.h, r.secs))
}

fn is_gif(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gif"))
}

struct Loaded {
    src: Source,
    gif: bool,
}

/// Reads the file `path` on a thread and then opens the window. `file` is the file that the
/// user opens. Two editors for one file would replace the changes of each other.
fn load(e: Entry, path: PathBuf, file: PathBuf) {
    if OPENING.with(|o| o.borrow().contains(&file)) {
        return;
    }
    OPENING.with(|o| o.borrow_mut().push(file.clone()));
    let keep = shot::SendBox(app::KeepAlive::new());
    let mut e = e;
    std::thread::spawn(move || {
        // A file of the user has no entry in the history yet.
        let new = !e.dir().join("meta.json").exists();
        let inside = !new || adopt(&path, &e.path()).is_some();
        let src = if new && inside { e.path() } else { path.clone() };
        let r = read(&e, &src);
        if let (true, Ok(l)) = (new, &r) {
            (e.w, e.h, e.secs) = (l.src.w as u32, l.src.h as u32, l.src.secs);
            if inside {
                e.save_thumb(&l.src.first);
                e.save_meta();
            } else {
                adopt_later(e.clone(), path, l.src.first.clone());
            }
        }
        app::post(move || {
            let _keep = keep.take();
            OPENING.with(|o| o.borrow_mut().retain(|p| *p != file));
            match r {
                Ok(l) => editor::open(e, l),
                Err(m) => {
                    if new {
                        e.delete();
                    }
                    toast::error(tr("The video could not be opened"), &m);
                }
            }
        });
    });
}

fn read(e: &Entry, path: &Path) -> Result<Loaded, String> {
    let err = |e: windows::core::Error| e.message().to_string();
    util::com_thread();
    let dir = e.studio_dir();
    let gif = is_gif(path);
    let mut file = path.to_path_buf();
    if gif {
        file = dir.join("frames.mp4");
        if !file.exists() {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            gif_to_video(path, &file)?;
        }
    }
    let g = Gfx::new().map_err(err)?;
    let mut r = Reader::open(&g, &file).map_err(err)?;
    let f = r.at(0.0).map_err(err)?.ok_or(tr("The file contains no pictures."))?;
    let first = read_texture(&g, &f.tex, f.w, f.h).map_err(err)?.fit_within(1600, 1600);
    let raw = path == dir.join("screen.mp4");
    let mut ev = Events::load(&dir).unwrap_or_default();
    if ev.w <= 0.0 {
        ev = Events { w: r.w as f32, h: r.h as f32, scale: (r.h as f32 / 900.0).max(1.0), ..Default::default() };
    }
    let cam = dir.join("camera.mp4");
    let edge = background::edge_color(&first);
    let src = Source {
        camera: (raw && cam.exists()).then_some(cam),
        raw,
        ev,
        w: r.w as f32,
        h: r.h as f32,
        secs: r.secs.max(1.0 / r.fps),
        // The recorder writes a correct value.
        fps: if raw { r.fps } else { decode::frame_rate(&file).unwrap_or(r.fps) },
        cursors: vec![],
        first,
        edge,
        screen: file,
    };
    Ok(Loaded { src, gif })
}

/// Converts a GIF to a video, because the editor needs fast access to any time.
fn gif_to_video(p: &Path, to: &Path) -> Result<(), String> {
    use crate::capture::stream::texture;
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::*;
    let err = |e: windows::core::Error| e.message().to_string();
    let mut d = film::Pages::open(p)?;
    const FPS: u32 = 50;
    let (ow, oh) = crate::record::encode::fit_size(d.w as f32, d.h as f32, 0, FPS);
    let g = Gfx::new().map_err(err)?;
    let c = Canvas::new(&g).map_err(err)?;
    let tex = texture(&g, ow, oh, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).map_err(err)?;
    let bmp = c.surface_bitmap(&tex.cast().map_err(err)?, true).map_err(err)?;
    let mut m = Mp4::create(&g, to, Spec { w: ow, h: oh, fps: FPS, channels: 0, tracks: 1, quality: 90, live: false }).map_err(err)?;
    let (mut n, mut end) = (0i64, 0i64);
    while let Some((img, delay)) = d.next()? {
        c.begin(&bmp, 1.0);
        c.clear(Color::WHITE);
        c.image(&img, rect(0.0, 0.0, ow as f32, oh as f32), 1.0);
        c.end().map_err(err)?;
        end += delay as i64;
        while n * 100 < end * FPS as i64 {
            m.video(&tex, n * SEC / FPS as i64, SEC / FPS as i64).map_err(err)?;
            n += 1;
        }
    }
    m.finish()
}

/// The settings for a video that was not edited before.
fn fresh_project(src: &Source) -> Project {
    let s = settings::get();
    let mut p = Project {
        clips: vec![Clip { a: 0.0, b: src.secs }],
        vol_computer: if src.ev.computer_off { 0.0 } else { 1.0 },
        keys: !src.ev.keys_off,
        keys_all: s.keys_all,
        keys_size: s.keys_size,
        keys_light: s.keys_light,
        keys_pos: s.keys_pos,
        ripple: s.rec_clicks,
        ripple_color: s.click_color,
        ripple_size: s.click_size,
        cam_size: s.cam_size,
        cam_shape: s.cam_shape.clone(),
        cam_flip: s.cam_flip,
        ..Default::default()
    };
    if s.auto_zoom && src.raw {
        p.zoom_to_clicks(&src.ev, src.secs);
    }
    p
}

/// What happens with a finished export.
#[derive(Clone, PartialEq)]
enum Then {
    /// The recording in the history gets the new content and appears as a card.
    Card,
    /// The same as `Card`, and the file goes to the clipboard.
    Copy,
    /// The same as `Card`, and the file goes to the cloud.
    Upload,
    /// The file goes to a path that the user selected.
    File(PathBuf),
}

/// One export with its destination.
struct Order {
    src: Arc<Source>,
    p: Project,
    tracks: Loading,
    format: Format,
    entry: Entry,
    then: Then,
}

/// Renders the video on a thread. `done` receives the final path or an error text. An empty
/// text means that the user cancelled.
fn render(o: Order, job: Arc<Job>, done: impl FnOnce(Result<PathBuf, String>) + 'static) {
    let keep = shot::SendBox((app::KeepAlive::new(), done));
    let ext = if o.format.gif { "gif" } else { "mp4" };
    let part = o.entry.dir().join(format!("render-{:x}.{ext}", util::random()));
    let _ = std::fs::create_dir_all(o.entry.dir());
    std::thread::spawn(move || {
        util::com_thread();
        let run = || match o.tracks.wait(&job.cancel) {
            Some(t) => export::run(&o.src, &o.p, &t, o.format, part.clone(), &job),
            None => Ok(None),
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        let r = r.unwrap_or_else(|_| Err(tr("The export stopped because of an internal error.").into()));
        app::post(move || {
            let (_keep, done) = keep.take();
            let r = match r {
                Ok(Some(out)) => finish(o, &part, out),
                Ok(None) => Err(String::new()),
                Err(m) => {
                    crate::log!("export: {m}");
                    Err(m)
                }
            };
            if r.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            done(r);
        });
    });
}

/// Moves a rendered file to its final place.
fn finish(o: Order, part: &Path, out: export::Out) -> Result<PathBuf, String> {
    let text = |e: std::io::Error| e.to_string();
    if let Then::File(p) = o.then {
        if std::fs::rename(part, &p).is_err() {
            std::fs::copy(part, &p).map_err(text)?;
            let _ = std::fs::remove_file(part);
        }
        return Ok(p);
    }
    let mut e = history::load(&o.entry.id).unwrap_or(o.entry);
    let ext = if o.format.gif { "gif" } else { "mp4" };
    let stem = Path::new(&e.file).file_stem().unwrap_or_default().to_string_lossy().to_string();
    let mut to = e.dir().join(format!("{stem}.{ext}"));
    if !o.src.raw {
        // Later changes start again from the original file.
        let _ = std::fs::create_dir_all(e.studio_dir());
        let note = e.studio_dir().join("source.txt");
        if !note.exists() && !o.src.screen.starts_with(e.studio_dir()) {
            std::fs::write(note, o.src.screen.to_string_lossy().as_bytes()).map_err(text)?;
        }
        if o.src.screen == to {
            to = e.dir().join(format!("{stem} (edited).{ext}"));
        }
    }
    let old = e.path();
    if std::fs::rename(part, &to).is_err() {
        // Another app reads the old file.
        to = util::unique_path(&to);
        std::fs::rename(part, &to).map_err(text)?;
    }
    // Other apps can still use an earlier export with a different format.
    let same = old.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
    if same && old != to && old != o.src.screen && old.exists() {
        let _ = std::fs::remove_file(old);
    }
    e.file = to.file_name().unwrap_or_default().to_string_lossy().to_string();
    e.media = if o.format.gif { Media::Gif } else { Media::Video };
    (e.w, e.h, e.secs) = (out.w, out.h, out.secs);
    e.save_meta();
    e.save_thumb(&out.thumb);
    if quick::shows(&e.id) {
        quick::update(&e, &out.thumb, true);
    } else {
        quick::add(&e, &out.thumb, true);
    }
    let explicit = o.then == Then::Copy;
    if (explicit || settings::get().after_rec.copy) && clipboard::copy_files(&[e.path()]) && explicit {
        toast::show("check", tr("Copied to clipboard"), "");
    }
    if o.then == Then::Upload || settings::get().after_rec.upload && cloud::target().is_some() {
        cloud::upload(&e, None);
    }
    Ok(to)
}
