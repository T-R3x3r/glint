//! Uploads to the own clouds of the user, and links to the uploaded files.
//!
//! Glint has no server. It sends a file directly to the account of the user, and only after the
//! user connected the cloud in the settings. Each cloud is one module with the same functions.

mod auth;
mod dropbox;
mod google;
mod keys;
mod mega;
mod nextcloud;
mod onedrive;
mod rclone;
mod store;

pub use auth::{cancel_sign_in, connect, download, waiting};
pub use keys::{fields as key_fields, has_key, page as key_page};
pub use mega::{installed as mega_installed, PAGE as MEGA_PAGE};
pub use nextcloud::server as nextcloud_server;
pub use rclone::{installed as rclone_installed, serves as uses_rclone, APP as RCLONE, MEGABYTES as RCLONE_MEGABYTES};
pub use store::{accounts, disconnect, Account};

use crate::history::Entry;
use crate::lang::tr;
use crate::net::{Fail, Part, Reply, Request};
use crate::{app, clipboard, quick, settings, shot, toast, util};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cloud {
    OneDrive,
    Dropbox,
    Google,
    Mega,
    Nextcloud,
}
pub const ALL: [Cloud; 5] = [Cloud::OneDrive, Cloud::Dropbox, Cloud::Google, Cloud::Mega, Cloud::Nextcloud];

/// The folder for the uploads.
const FOLDER: &str = "Glint";

impl Cloud {
    /// The name in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Cloud::OneDrive => "onedrive",
            Cloud::Dropbox => "dropbox",
            Cloud::Google => "google",
            Cloud::Mega => "mega",
            Cloud::Nextcloud => "nextcloud",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Cloud::OneDrive => "OneDrive",
            Cloud::Dropbox => "Dropbox",
            Cloud::Google => "Google Drive",
            Cloud::Mega => "MEGA",
            Cloud::Nextcloud => "Nextcloud",
        }
    }
    fn api(self) -> &'static dyn Api {
        match self {
            Cloud::OneDrive => &onedrive::OneDrive,
            Cloud::Dropbox => &dropbox::Dropbox,
            Cloud::Google => &google::Google,
            Cloud::Mega => &mega::Mega,
            Cloud::Nextcloud => &nextcloud::Nextcloud,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Cancelled,
    Offline(String),
    /// The cloud does not accept the stored sign-in any more.
    SignIn,
    /// The account has no free space.
    Full,
    /// The file is not in the cloud any more.
    Gone,
    Other(String),
}
type Res<T> = Result<T, Error>;

impl From<Fail> for Error {
    fn from(f: Fail) -> Error {
        match f {
            Fail::Cancelled => Error::Cancelled,
            Fail::Offline(m) => Error::Offline(m),
        }
    }
}
impl Error {
    pub fn text(&self, cloud: Cloud) -> String {
        match self {
            Error::Cancelled => String::new(),
            Error::Offline(m) => {
                crate::log!("{}: {m}", cloud.name());
                tr("There is no connection to the server.").into()
            }
            Error::SignIn => trf!("Sign in to {0} again in the settings.", cloud.name()),
            Error::Full => trf!("There is no free space in {0}.", cloud.name()),
            Error::Gone => trf!("The file is not in {0} any more.", cloud.name()),
            Error::Other(m) => m.clone(),
        }
    }
}
/// An answer without the values that the next step needs.
fn incomplete() -> Error {
    Error::Other(tr("The answer of the server is not complete.").into())
}

/// A file that goes to the cloud.
struct Upload {
    path: PathBuf,
    name: String,
    size: u64,
    /// The id of the earlier version. The new content replaces it, and its link stays valid.
    old: Option<String>,
}
impl Upload {
    fn all(&self) -> Part {
        Part::File(self.path.clone(), 0, self.size)
    }
    /// The parts of a large file: the first byte and the number of bytes.
    fn pieces(&self, size: u64) -> impl Iterator<Item = (u64, u64)> {
        let all = self.size;
        (0..all.div_ceil(size)).map(move |i| (i * size, size.min(all - i * size)))
    }
    fn kind(&self) -> &'static str {
        match extension(&self.name).as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "heic" => "image/heic",
            "mp4" => "video/mp4",
            _ => "application/octet-stream",
        }
    }
}
fn extension(name: &str) -> String {
    Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// A file that is in the cloud.
struct Stored {
    /// The id or the path for later requests.
    id: String,
    /// The address, if the answer to the upload has it already.
    url: Option<String>,
}
/// A link to a stored file.
struct Shared {
    url: String,
    /// The rules of the organization do not permit a link for everyone.
    limited: bool,
}

/// The functions of a cloud.
trait Api: Sync {
    fn put(&self, c: &Client, f: &Upload) -> Res<Stored>;
    /// Makes a link that everyone can open.
    fn link(&self, c: &Client, s: &Stored) -> Res<Shared>;
    fn delete(&self, c: &Client, id: &str) -> Res<()>;
    /// Makes the stored sign-in useless.
    fn leave(&self, _c: &Client) {}
    /// Whether the link stays valid when a new version replaces the file.
    fn keeps_links(&self) -> bool {
        true
    }
}

/// An account for one task.
struct Client<'a> {
    acc: Account,
    job: Option<&'a Job>,
}

impl Client<'_> {
    fn go_on(&self) -> bool {
        self.job.is_none_or(|j| !j.stop.load(Relaxed))
    }
    /// Sends a request with the sign-in of the account.
    fn call(&self, r: Request) -> Res<Reply> {
        self.send(r, true, &|_| self.go_on())
    }
    /// Sends a request with a part of a file. `from` is the position in the file with `size` bytes.
    fn call_file(&self, r: Request, from: u64, size: u64, signed: bool) -> Res<Reply> {
        self.send(r, signed, &|n| {
            if let Some(j) = self.job {
                // The last part of the bar is for the link, which needs one or two more requests.
                j.done.store((((from + n) as f64 / size.max(1) as f64).min(1.0) * 940.0) as u32, Relaxed);
            }
            self.go_on()
        })
    }
    fn send(&self, mut r: Request, signed: bool, sent: &dyn Fn(u64) -> bool) -> Res<Reply> {
        let own = r.headers.len();
        let mut fresh = false;
        let mut turn = 0;
        loop {
            r.headers.truncate(own);
            if signed {
                r = r.head("Authorization", auth::header(&self.acc, fresh)?);
            }
            turn += 1;
            let reply = match r.send(sent) {
                // An open connection can end between two requests.
                Err(Fail::Offline(m)) if turn < 3 => {
                    crate::log!("{}: {m}", self.acc.cloud.name());
                    self.pause(1.0)?;
                    continue;
                }
                x => x?,
            };
            if reply.status == 401 && signed && !fresh {
                fresh = true;
                continue;
            }
            let limit = reply.status == 403 && reply.text().contains("ateLimitExceeded");
            if (matches!(reply.status, 429 | 500 | 502 | 503 | 504) || limit) && turn < 4 {
                let wait = reply.header("Retry-After").and_then(|s| s.parse::<f32>().ok()).unwrap_or(turn as f32);
                self.pause(wait.clamp(0.2, 20.0))?;
                continue;
            }
            return Ok(reply);
        }
    }
    fn pause(&self, secs: f32) -> Res<()> {
        for _ in 0..(secs * 10.0) as u32 {
            if !self.go_on() {
                return Err(Error::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}

/// The JSON of a good answer, or the reason of the error.
fn good(r: Reply) -> Res<serde_json::Value> {
    if r.ok() { Ok(r.json()) } else { Err(reason(&r)) }
}
/// Finds the reason in the error formats of all clouds.
fn reason(r: &Reply) -> Error {
    let v = r.json();
    let text = |v: &serde_json::Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    let code = text(&v["error_summary"]).or(text(&v["error"]["errors"][0]["reason"])).or(text(&v["error"]["code"])).unwrap_or_default();
    let message = text(&v["error"]["message"]).or(text(&v["ocs"]["meta"]["message"])).or(text(&v["user_message"]["text"]));
    let has = |list: &[&str]| list.iter().any(|c| code.contains(c));
    crate::log!("cloud: status {} {code} {}", r.status, message.as_deref().unwrap_or_default());
    match r.status {
        401 => Error::SignIn,
        507 => Error::Full,
        _ if has(&["insufficient_space", "quotaLimitReached", "storageQuotaExceeded", "insufficientStorage"]) => Error::Full,
        404 | 410 => Error::Gone,
        _ if has(&["not_found", "itemNotFound", "notFound"]) => Error::Gone,
        413 => Error::Other(tr("The server does not accept a file of this size.").into()),
        s => Error::Other(message.or(Some(code).filter(|c| !c.is_empty())).unwrap_or_else(|| trf!("The server answered with the error {0}.", s))),
    }
}

// --- The link of a capture ---

/// The version of a capture that is in a cloud. It is in the folder of the capture.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Link {
    pub cloud: Cloud,
    /// The address, or an empty text for a file without a link.
    pub url: String,
    id: String,
    name: String,
    /// The size and the time of the uploaded file.
    stamp: String,
}

fn link_file(dir: &Path) -> PathBuf {
    dir.join("link.json")
}
fn stamp(p: &Path) -> String {
    let m = p.metadata().ok();
    let time = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{} {}", m.map_or(0, |m| m.len()), time.map_or(0, |t| t.as_millis()))
}
/// The link of a capture, and whether the capture did not change since the upload.
pub fn link(e: &Entry) -> Option<(Link, bool)> {
    let l: Link = serde_json::from_slice(&std::fs::read(link_file(&e.dir())).ok()?).ok()?;
    let same = l.stamp == stamp(&e.path());
    Some((l, same))
}
impl Link {
    /// The address without the parts that nobody reads.
    pub fn short(&self) -> &str {
        let s = self.url.split_once("://").map_or(self.url.as_str(), |s| s.1);
        s.strip_prefix("www.").unwrap_or(s)
    }
    /// Whether the user can delete the file from Glint.
    pub fn connected(&self) -> bool {
        accounts().iter().any(|a| a.cloud == self.cloud)
    }
    pub fn copy(&self) -> bool {
        !self.url.is_empty() && clipboard::copy_text(&self.url)
    }
}

// --- Uploads ---

struct Job {
    entry: String,
    cloud: Cloud,
    /// The progress in thousandths.
    done: AtomicU32,
    stop: AtomicBool,
}
static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(vec![]);

fn job(id: &str) -> Option<Arc<Job>> {
    JOBS.lock().unwrap().iter().find(|j| j.entry == id).cloned()
}
/// The progress of the upload of a capture, from 0 to 1.
pub fn progress(id: &str) -> Option<f32> {
    job(id).map(|j| j.done.load(Relaxed) as f32 / 1000.0)
}
pub fn cancel(id: &str) {
    if let Some(j) = job(id) {
        j.stop.store(true, Relaxed);
    }
}
pub fn active() -> bool {
    !JOBS.lock().unwrap().is_empty()
}

/// The cloud for uploads: the one from the settings, or the first one.
pub fn target() -> Option<Cloud> {
    let all = accounts();
    let own = all.iter().find(|a| a.cloud.key() == settings::get().cloud);
    own.or(all.first()).map(|a| a.cloud)
}

/// Uploads a capture and copies its link. Without a connected cloud, the settings open.
pub fn upload(e: &Entry, to: Option<Cloud>) {
    let acc = to.or_else(target).and_then(|c| accounts().into_iter().find(|a| a.cloud == c));
    let Some(acc) = acc else {
        toast::show_long("cloud", tr("No cloud is connected"), tr("Connect your cloud here. Then try again."));
        return crate::prefs::open("cloud");
    };
    if job(&e.id).is_some() {
        return;
    }
    let cloud = acc.cloud;
    let j = Arc::new(Job { entry: e.id.clone(), cloud, done: AtomicU32::new(0), stop: AtomicBool::new(false) });
    JOBS.lock().unwrap().push(j.clone());
    quick::cloud_changed(&e.id);
    if !quick::shows(&e.id) {
        toast::busy("cloud-up", &trf!("Uploading to {0}...", cloud.name()), &e.file);
    }
    let (e, clip) = (e.clone(), clipboard::sequence());
    let keep = shot::SendBox(app::KeepAlive::new());
    let start = Instant::now();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&acc, &j, &e)));
        let r = r.unwrap_or_else(|_| Err(Error::Other(tr("The upload stopped because of an internal error.").into())));
        if r == Err(Error::SignIn) {
            store::lost(acc.id);
        }
        app::post(move || {
            let _keep = keep.take();
            JOBS.lock().unwrap().retain(|x| !Arc::ptr_eq(x, &j));
            // After a long upload, the clipboard can have something new that the user still needs.
            let free = start.elapsed().as_secs() < 2 || clipboard::sequence() == clip;
            finish(&e, cloud, r, free);
        });
    });
}

/// Uploads the file and makes its link. The text is a note for the user about the link.
fn run(acc: &Account, j: &Job, e: &Entry) -> Res<(Link, Option<String>)> {
    let c = Client { acc: acc.clone(), job: Some(j) };
    let api = acc.api();
    let path = e.path();
    let size = path.metadata().map_err(|x| Error::Other(x.to_string()))?.len();
    let old = link(e).map(|l| l.0).filter(|l| l.cloud == acc.cloud && extension(&l.name) == extension(&e.file));
    let mut f = Upload { name: e.file.clone(), size, old: old.as_ref().map(|l| l.id.clone()), path };
    let stamp = stamp(&f.path);
    let mut stored = api.put(&c, &f);
    // The user can delete or move the earlier version, or connect another account.
    if matches!(stored, Err(Error::Gone | Error::Other(_))) && f.old.take().is_some() {
        stored = api.put(&c, &f);
    }
    let stored = stored?;
    let mut l = Link { cloud: acc.cloud, url: String::new(), id: stored.id.clone(), name: f.name.clone(), stamp };
    let mut note = None;
    if settings::get().cloud_link {
        let before = old.filter(|o| f.old.is_some() && o.id == l.id && !o.url.is_empty() && api.keeps_links());
        match before {
            Some(o) => l.url = o.url,
            None => match api.link(&c, &stored) {
                Ok(s) => {
                    l.url = s.url;
                    note = s.limited.then(|| tr("Only people in your organization can open the link.").into());
                }
                Err(Error::Cancelled) => {}
                Err(x) => note = Some(x.text(acc.cloud)),
            },
        }
        // Other programs open the address.
        if !l.url.starts_with("https://") {
            l.url.clear();
        }
    }
    let b = serde_json::to_vec_pretty(&l).unwrap_or_default();
    if let Err(m) = util::write_file(&link_file(&e.dir()), &b) {
        crate::log!("link: {m}");
    }
    Ok((l, note))
}

fn finish(e: &Entry, cloud: Cloud, r: Res<(Link, Option<String>)>, free: bool) {
    let shown = quick::shows(&e.id);
    quick::cloud_changed(&e.id);
    match r {
        Ok((l, note)) => {
            let copied = free && settings::get().cloud_copy && l.copy();
            util::play(util::Sound::Done);
            let title = if copied { tr("Link copied").to_string() } else { trf!("Saved in {0}", cloud.name()) };
            if shown {
                quick::tell(&e.id, "cloud-check", &title);
            }
            if let Some(n) = note {
                let title = if l.url.is_empty() { trf!("{0} made no link", cloud.name()) } else { title };
                toast::show_long("cloud-check", &title, &n);
            } else if !shown {
                toast::show_long("cloud-check", &title, l.short());
            }
        }
        Err(Error::Cancelled) if shown => {}
        Err(Error::Cancelled) => toast::show("cloud", tr("Upload cancelled"), ""),
        Err(x) => toast::error(&trf!("The upload to {0} failed", cloud.name()), &x.text(cloud)),
    }
}

/// Deletes the uploaded file. The capture on this computer stays.
pub fn delete(e: &Entry) {
    let Some((l, _)) = link(e) else { return };
    let Some(acc) = accounts().into_iter().find(|a| a.cloud == l.cloud) else { return };
    let e = e.clone();
    let keep = shot::SendBox(app::KeepAlive::new());
    std::thread::spawn(move || {
        let r = acc.api().delete(&Client { acc, job: None }, &l.id);
        app::post(move || {
            let _keep = keep.take();
            match r {
                Ok(()) | Err(Error::Gone) => {
                    let _ = std::fs::remove_file(link_file(&e.dir()));
                    quick::cloud_changed(&e.id);
                    toast::show("trash-2", &trf!("Deleted from {0}", l.cloud.name()), "");
                }
                Err(x) => toast::error(&trf!("The file could not be deleted from {0}", l.cloud.name()), &x.text(l.cloud)),
            }
        });
    });
}

/// Stops all uploads to a cloud.
fn stop_all(cloud: Cloud) {
    JOBS.lock().unwrap().iter().filter(|j| j.cloud == cloud).for_each(|j| j.stop.store(true, Relaxed));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_files_have_parts() {
        let f = |size| Upload { path: PathBuf::new(), name: "a.PNG".into(), size, old: None };
        assert_eq!(f(25).pieces(10).collect::<Vec<_>>(), [(0, 10), (10, 10), (20, 5)]);
        assert_eq!(f(20).pieces(10).collect::<Vec<_>>(), [(0, 10), (10, 10)]);
        assert_eq!(f(1).kind(), "image/png");
    }

    #[test]
    fn short_addresses() {
        let l = |url: &str| Link { cloud: Cloud::Dropbox, url: url.into(), id: String::new(), name: String::new(), stamp: String::new() };
        assert_eq!(l("https://www.dropbox.com/scl/fi/a").short(), "dropbox.com/scl/fi/a");
        assert_eq!(l("").short(), "");
    }
}
