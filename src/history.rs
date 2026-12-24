//! The local capture history. Each capture has its own directory with the media file, a
//! thumbnail, the metadata and, after an edit, the editable document.

use crate::gfx::Image;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug, Default)]
pub enum Media {
    #[default]
    Image,
    Video,
    Gif,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Entry {
    #[serde(skip)]
    pub id: String,
    pub media: Media,
    /// The file name of the media inside the entry directory.
    pub file: String,
    pub created: u64,
    pub w: u32,
    pub h: u32,
    /// Length in seconds.
    pub secs: f64,
    pub app: String,
    pub title: String,
    /// The monitor scale factor at the time of the capture.
    pub scale: f32,
    /// A copy that the user or the settings saved outside the history.
    pub saved: Option<PathBuf>,
    /// The entry has a studio project next to the media file.
    pub studio: bool,
}

/// A small copy of a picture for the history. It covers one place of the history, and it
/// keeps its shape. The limit prevents a large file for very long pictures.
pub fn small(img: &Image) -> Image {
    let (w, h) = (img.w as f32, img.h as f32);
    let k = (560.0 / w).max(400.0 / h).min(4096.0 / w.max(h)).min(1.0);
    img.resize((w * k).round() as u32, (h * k).round() as u32)
}

pub fn root() -> PathBuf {
    crate::app::data_dir().join("History")
}

impl Entry {
    pub fn dir(&self) -> PathBuf {
        root().join(&self.id)
    }
    pub fn path(&self) -> PathBuf {
        self.dir().join(&self.file)
    }
    pub fn thumb_path(&self) -> PathBuf {
        self.dir().join("thumb.png")
    }
    pub fn doc_path(&self) -> PathBuf {
        self.dir().join("edit.glint")
    }
    pub fn studio_dir(&self) -> PathBuf {
        self.dir().join("studio")
    }
    pub fn thumb(&self) -> Option<Image> {
        crate::files::load(&self.thumb_path()).ok()
    }
    pub fn save_meta(&self) {
        let _ = std::fs::create_dir_all(self.dir());
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            if let Err(e) = crate::util::write_file(&self.dir().join("meta.json"), &b) {
                crate::log!("history entry could not be saved: {e}");
                return;
            }
        }
        let _ = std::fs::remove_file(self.dir().join(MARK));
    }
    /// Notes that a recording into this entry starts. `save_meta` removes the note.
    pub fn mark_unfinished(&self) {
        let m = Mark { process: std::process::id(), entry: self.clone() };
        if let Ok(b) = serde_json::to_vec_pretty(&m) {
            let _ = std::fs::write(self.dir().join(MARK), b);
        }
    }
    pub fn save_thumb(&self, img: &Image) {
        if let Ok(b) = crate::files::encode_png(&small(img)) {
            let _ = std::fs::create_dir_all(self.dir());
            let _ = std::fs::write(self.thumb_path(), b);
        }
    }
    pub fn delete(&self) {
        if !self.id.is_empty() {
            let _ = std::fs::remove_dir_all(self.dir());
        }
    }
    /// Moves the capture to the recycle bin. The user can restore it there, and it then
    /// appears in the history again.
    pub fn trash(&self) {
        if self.id.is_empty() {
            return;
        }
        if !crate::testing::headless() {
            crate::util::recycle(&self.dir());
        }
        // Some drives have no recycle bin.
        self.delete();
    }
}

/// The file name of the note about a running recording.
const MARK: &str = "recording.json";

#[derive(Serialize, Deserialize)]
struct Mark {
    process: u32,
    entry: Entry,
}

/// Recordings of other processes that ended without their last steps.
pub fn unfinished() -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(root()) else { return vec![] };
    rd.flatten()
        .filter_map(|d| {
            let m: Mark = serde_json::from_slice(&std::fs::read(d.path().join(MARK)).ok()?).ok()?;
            let id = d.file_name().to_string_lossy().to_string();
            (m.process != std::process::id() && !d.path().join("meta.json").exists()).then_some(Entry { id, ..m.entry })
        })
        .collect()
}

/// Creates an entry with a new id. The caller fills and saves it.
pub fn create(media: Media) -> Entry {
    let t = crate::util::local_time();
    let id = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}{:02x}",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        t.wMilliseconds,
        crate::util::random() & 255
    );
    let e = Entry { id, media, created: crate::util::unix_ms(), scale: 1.0, ..Default::default() };
    let _ = std::fs::create_dir_all(e.dir());
    e
}

pub fn load(id: &str) -> Option<Entry> {
    let b = std::fs::read(root().join(id).join("meta.json")).ok()?;
    let mut e: Entry = serde_json::from_slice(&b).ok()?;
    e.id = id.to_string();
    Some(e)
}

/// All entries, the newest first.
pub fn list() -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(root()) else { return vec![] };
    let mut v: Vec<Entry> = rd
        .flatten()
        .filter_map(|d| load(&d.file_name().to_string_lossy()))
        .filter(|e| e.path().exists())
        .collect();
    v.sort_by(|a, b| b.id.cmp(&a.id));
    v
}

pub fn last(media: impl Fn(Media) -> bool) -> Option<Entry> {
    let mut ids: Vec<String> =
        std::fs::read_dir(root()).ok()?.flatten().map(|d| d.file_name().to_string_lossy().to_string()).collect();
    ids.sort_by(|a, b| b.cmp(a));
    ids.iter().filter_map(|i| load(i)).find(|e| media(e.media) && e.path().exists())
}

/// Finds the entry that contains the file.
pub fn of_file(p: &Path) -> Option<Entry> {
    let d = p.parent()?;
    if d.parent()? != root() {
        return None;
    }
    load(&d.file_name()?.to_string_lossy())
}

/// The entries that are older than the limit in the settings.
pub fn old() -> Vec<Entry> {
    let days = crate::settings::get().history_days as u64;
    // Without a history, the files stay for some hours, because the clipboard can point to them.
    let keep = if days == 0 { 6 * 3_600_000 } else { days * 86_400_000 };
    let limit = crate::util::unix_ms().saturating_sub(keep);
    list().into_iter().filter(|e| e.created < limit).collect()
}

/// Deletes the leftovers of interrupted exports. No other window or task may use the history
/// at this time.
pub fn clean() {
    let day = std::time::Duration::from_secs(24 * 3600);
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > day));
    for d in std::fs::read_dir(root()).into_iter().flatten().flatten() {
        let has = |n: &str| d.path().join(n).exists();
        if !has("meta.json") && !has(MARK) && old(&d.path()) {
            let _ = std::fs::remove_dir_all(d.path());
            continue;
        }
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if f.file_name().to_string_lossy().starts_with("render-") && old(&f.path()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}
