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

pub const THUMB_W: u32 = 560;
pub const THUMB_H: u32 = 400;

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
            if let Err(e) = std::fs::write(self.dir().join("meta.json"), b) {
                crate::log!("history entry could not be saved: {e}");
            }
        }
    }
    pub fn save_thumb(&self, img: &Image) {
        let t = img.fit_within(THUMB_W, THUMB_H);
        if let Ok(b) = crate::files::encode_png(&t) {
            let _ = std::fs::create_dir_all(self.dir());
            let _ = std::fs::write(self.thumb_path(), b);
        }
    }
    pub fn delete(&self) {
        if !self.id.is_empty() {
            let _ = std::fs::remove_dir_all(self.dir());
        }
    }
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

/// Deletes entries that are older than the limit in the settings.
pub fn clean() {
    let days = crate::settings::get().history_days as u64;
    // Without a history, the files stay for some hours, because the clipboard can point to them.
    let keep = if days == 0 { 6 * 3_600_000 } else { days * 86_400_000 };
    let limit = crate::util::unix_ms().saturating_sub(keep);
    for e in list() {
        if e.created < limit {
            e.delete();
        }
    }
}
