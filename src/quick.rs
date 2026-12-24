//! The Quick Access overlay: a stack of cards with the latest captures.

use crate::annotate::background::soft_blur;
use crate::cloud::Cloud;
use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::ui::window::{self, Event, Opts, View, Win};
use crate::ui::*;
use crate::{annotate, app, clipboard, cloud, files, pin, settings, share, shot, studio, toast, util};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const MARGIN: f32 = 22.0;
const GAP: f32 = 10.0;
const PEEK_H: f32 = 28.0;

thread_local! {
    /// Window handles from the oldest to the newest card.
    static CARDS: RefCell<Vec<isize>> = const { RefCell::new(vec![]) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, PartialEq)]
enum Leave {
    /// Slides out to the side of the screen.
    Slide,
    /// Fades after the media was dropped in another app.
    Fade,
}

struct Card {
    e: Entry,
    thumb: Image,
    blur: Image,
    ready: bool,
    /// The card shows its last version in the folder for exports.
    saved: bool,
    /// The saved file is older than the last change.
    outdated: bool,
    fresh: bool,
    pos: Pt,
    target: Pt,
    status: Option<(&'static str, String, f64)>,
    info: Option<Info>,
    /// The uploaded version, and whether the capture did not change since then.
    link: Option<(cloud::Link, bool)>,
    /// A message from another part of the app for the next frame.
    news: Option<(&'static str, String)>,
    /// The entries of the open menu.
    acts: Vec<Act>,
    leave: Option<Leave>,
    leave_after: Option<f64>,
    dragging: bool,
    hot: bool,
    /// The last position of the pointer on the screen while it is on the card.
    pointer: Option<Pt>,
    /// The time of the last pointer movement on the card.
    moved: f64,
    idle_since: f64,
}

/// The card takes keys for this time after a pointer movement. A resting pointer must not
/// change the keys of the app in which the user types.
const KEY_SECS: f64 = 4.0;

fn card_size() -> (f32, f32) {
    let w = 156.0 + settings::get().qa_size * 150.0;
    (w.round(), (w * 0.71).round())
}

fn order() -> Vec<isize> {
    CARDS.with(|c| c.borrow().clone())
}
fn with(h: isize, f: impl FnOnce(&mut Card)) {
    if let Some(w) = window::get(h) {
        w.with::<Card, _>(f);
    }
}
fn by_id(id: &str, f: impl FnOnce(&mut Card)) {
    for h in order() {
        let hit = window::get(h).and_then(|w| w.with::<Card, _>(|c| c.e.id == id)).unwrap_or(false);
        if hit {
            return with(h, f);
        }
    }
}

/// The monitor for the stack: the one with the pointer or the primary one.
fn stack_monitor() -> window::Monitor {
    if settings::get().qa_follow_mouse {
        window::monitor_at(window::cursor_pos())
    } else {
        window::monitors().into_iter().find(|m| m.primary).unwrap_or_else(|| window::monitor_at(pt(0.0, 0.0)))
    }
}

/// Shows a new card. `ready` is true when the media file is already on disk.
pub fn add(e: &Entry, img: &Image, ready: bool) {
    restore();
    let m = stack_monitor();
    let (w, h) = card_size();
    let s = m.scale;
    let (pw, ph) = ((w * s).round(), (h * s).round());
    let thumb = fit_thumb(img, pw as u32, ph as u32);
    let blur = soft_blur(&thumb, 48);
    for h in order() {
        with(h, |c| c.fresh = false);
    }
    let right = settings::get().qa_right;
    let x = if right { m.work.r - MARGIN * s - pw } else { m.work.l + MARGIN * s };
    let y = m.work.b - MARGIN * s - ph;
    let n = order().len() as f32;
    let target = pt(x.round(), (y - n * (ph + GAP * s)).round());
    let from = pt(target.x + if right { 70.0 * s } else { -70.0 * s }, target.y);
    let card = Card {
        e: e.clone(),
        thumb,
        blur,
        ready,
        saved: false,
        outdated: false,
        fresh: true,
        pos: from,
        target,
        status: None,
        info: None,
        link: cloud::link(e),
        news: None,
        acts: vec![],
        leave: None,
        leave_after: None,
        dragging: false,
        hot: false,
        pointer: None,
        moved: f64::MIN,
        idle_since: 0.0,
    };
    let o = Opts { round: true, exclude: true, title: "Glint Quick Access".into(), ..Opts::popup(rect(from.x, from.y, pw, ph)) };
    match window::open(o, Box::new(card)) {
        Ok(w) => {
            CARDS.with(|c| c.borrow_mut().push(w.hwnd.0 as isize));
            relayout();
        }
        Err(x) => crate::log!("quick access: {x}"),
    }
}

/// A thumbnail that fills the card. Very long or flat captures keep their full shape.
fn fit_thumb(img: &Image, w: u32, h: u32) -> Image {
    let (cw, ch) = (w as f32, h as f32);
    let ratio = (img.w as f32 / img.h as f32) / (cw / ch);
    let b = soft_blur(img, 40);
    render_image(w, h, |c| {
        let r = rect(0.0, 0.0, cw, ch);
        if (0.62..1.7).contains(&ratio) {
            c.fill(r, rgb(0x2a2a2d));
            c.image_cover(img, r, 0.0, 1.0);
        } else {
            c.image_cover(&b, r.inset(-6.0), 0.0, 1.0);
            c.fill(r, rgba(0x101012, 0.45));
            let f = r.inset(cw * 0.05).fit(img.w as f32, img.h as f32);
            let f = if f.w() > img.w as f32 { Rect::centered(f.center(), img.w as f32, img.h as f32) } else { f };
            c.shadow(f, 3.0, cw * 0.05, 2.0, rgba(0, 0.4));
            c.image_round(img, f.round(), 3.0, 1.0);
        }
    })
    .unwrap_or_else(|_| img.fit_within(w, h))
}

/// Calculates the positions of all cards. The newest card is at the top.
fn relayout() {
    CARDS.with(|c| c.borrow_mut().retain(|h| window::get(*h).is_some()));
    let list: Vec<isize> = order()
        .into_iter()
        .filter(|h| window::get(*h).and_then(|w| w.with::<Card, _>(|c| c.leave.is_none())).unwrap_or(false))
        .collect();
    let Some(first) = list.first().and_then(|h| window::get(*h)) else { return };
    let m = if settings::get().qa_follow_mouse { stack_monitor() } else { window::monitor_at(first.screen_rect().center()) };
    let s = m.scale;
    let (w, h) = card_size();
    let (pw, ph) = ((w * s).round(), (h * s).round());
    let fit = (((m.work.h() - 2.0 * MARGIN * s + GAP * s) / (ph + GAP * s)).floor() as usize).max(1);
    let extra = list.len().saturating_sub(fit);
    // The oldest cards make room. Their captures stay in the history.
    for h in list.iter().take(extra) {
        with(*h, |c| c.leave = Some(Leave::Slide));
    }
    let right = settings::get().qa_right;
    let x = if right { m.work.r - MARGIN * s - pw } else { m.work.l + MARGIN * s };
    for (i, h) in list.iter().skip(extra).enumerate() {
        let y = m.work.b - MARGIN * s - ph - i as f32 * (ph + GAP * s);
        with(*h, |c| c.target = pt(x.round(), y.round()));
    }
}

/// Marks the media file of a card as complete.
pub fn ready(id: &str) {
    by_id(id, |c| {
        c.ready = true;
    });
}
pub fn saved(e: &Entry) {
    by_id(&e.id, |c| {
        c.e.saved = e.saved.clone();
        (c.saved, c.outdated) = (true, false);
    });
}
/// Replaces the picture and the metadata of a card after an edit. An earlier saved file and a
/// pin do not contain a `changed` picture.
pub fn update(e: &Entry, img: &Image, changed: bool) {
    if changed {
        crate::pin::separate(&e.path());
    }
    by_id(&e.id, |c| {
        if changed {
            (c.saved, c.outdated) = (false, true);
        }
        c.thumb = fit_thumb(img, c.thumb.w, c.thumb.h);
        c.blur = soft_blur(&c.thumb, 48);
        c.e = e.clone();
        c.info = None;
        c.link = cloud::link(e);
        c.ready = true;
    });
}
/// Uses new metadata after the user gave the capture another name.
pub fn renamed(e: &Entry) {
    by_id(&e.id, |c| c.e = e.clone());
}
/// Shows the start or the end of an upload.
pub fn cloud_changed(id: &str) {
    by_id(id, |c| c.link = cloud::link(&c.e));
}
/// Shows a short message on a card.
pub fn tell(id: &str, icon: &'static str, text: &str) {
    by_id(id, |c| c.news = Some((icon, text.into())));
}
pub fn shows(id: &str) -> bool {
    let mut hit = false;
    by_id(id, |_| hit = true);
    hit
}
pub fn close_id(id: &str) {
    by_id(id, |c| c.leave = Some(Leave::Slide));
    app::defer(relayout);
}
pub fn close_all() {
    restore();
    for h in order() {
        with(h, |c| c.leave = Some(Leave::Slide));
    }
}
pub fn save_all() {
    for h in order() {
        with(h, |c| {
            if c.saved || c.save(false) {
                c.leave = Some(Leave::Slide);
            }
        });
    }
}

// --- Temporary hiding ---

struct Peek {
    blur: Image,
}

/// Slides the stack out of the screen and leaves a small handle at the lower edge.
pub fn hide_temporarily() {
    let list = order();
    let Some(top) = list.last().and_then(|h| window::get(*h)) else { return };
    let r = top.screen_rect();
    let m = window::monitor_at(r.center());
    let Some(blur) = top.with::<Card, _>(|c| c.blur.clone()) else { return };
    for h in &list {
        if let Some(w) = window::get(*h) {
            w.hide();
        }
    }
    HIDDEN.set(true);
    let h = (PEEK_H * m.scale).round();
    let o = Opts { round: true, exclude: true, ..Opts::popup(rect(r.l, m.work.b - h, r.w(), h)) };
    let _ = window::open(o, Box::new(Peek { blur }));
}
/// Hides all cards or shows them again.
pub fn toggle_hidden() {
    if HIDDEN.get() {
        restore();
    } else {
        hide_temporarily();
    }
}
pub fn restore() {
    if !HIDDEN.replace(false) {
        return;
    }
    if let Some(p) = window::find::<Peek>() {
        p.close();
    }
    for h in order() {
        if let Some(w) = window::get(h) {
            w.show();
            w.with::<Card, _>(|c| c.pos.y = c.target.y + 60.0);
        }
    }
}

impl View for Peek {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn ui(&mut self, ui: &mut Ui) {
        let o = ui.interact(id("peek"), ui.size);
        ui.node(o.id, ui.size, Role::Button, tr("Show the cards"));
        ui.c.image_cover(&self.blur, ui.size.inset(-4.0), 0.0, 1.0);
        ui.c.fill(ui.size, rgba(0xffffff, 0.42 + 0.2 * o.h));
        ui.c.icon("chevron-up", ui.size, 20.0 + 2.0 * o.h, rgba(0, 0.85));
        if o.clicked {
            ui.defer(restore);
        }
    }
}

// --- One card ---

/// The entries of the context menu.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Edit,
    Pin,
    Turn,
    Flip,
    Scale,
    Line,
    Copy,
    CopyPath,
    CopyText,
    Save,
    SaveAs,
    SaveAll,
    Look,
    Reveal,
    OpenWith,
    Print,
    Share,
    /// Without a cloud, the settings open.
    Upload(Option<Cloud>),
    CancelUpload,
    CopyLink,
    OpenLink,
    Unshare,
    Hide,
    Delete,
    Close,
    CloseAll,
}

/// Facts about the file that the card shows.
struct Info {
    size: String,
    bytes: String,
    sound: bool,
}

impl Card {
    fn path(&self) -> PathBuf {
        self.e.path()
    }
    /// Whether the card accepts clicks and keys. A second click while the card goes away must
    /// not start the same action again.
    fn active(&self) -> bool {
        self.leave.is_none() && self.leave_after.is_none()
    }
    fn done(&mut self, icon: &'static str, text: &str, now: f64, keep: bool) {
        self.status = Some((icon, text.into(), now + 0.9));
        if !keep {
            self.leave_after = Some(now + 0.55);
        }
    }
    fn copy(&mut self) -> bool {
        if self.e.media == Media::Image {
            let Ok(img) = files::load(&self.path()) else { return false };
            let png = if self.e.file.ends_with(".png") { std::fs::read(self.path()).ok() } else { None };
            clipboard::copy_image(&img, png, Some(&self.path()))
        } else {
            clipboard::copy_files(&[self.path()])
        }
    }
    fn save(&mut self, other: bool) -> bool {
        // `other` uses the opposite of the save behavior in the settings.
        match shot::save_copy_to(&mut self.e, settings::get().qa_ask_dest != other) {
            Ok(_) => {
                (self.saved, self.outdated) = (true, false);
                true
            }
            Err(m) => {
                if !m.is_empty() {
                    app::defer(move || toast::error(tr("The file could not be saved"), &m));
                }
                false
            }
        }
    }
    fn edit(&self) {
        let e = self.e.clone();
        app::defer(move || match e.media {
            Media::Image => annotate::open_entry(e, None),
            _ => studio::open_entry(e),
        });
    }

    /// The card never has the keyboard focus. Its shortcuts work while the pointer is on it.
    fn hotkeys(&mut self, win: isize, on: bool) {
        if on == self.hot || crate::testing::headless() {
            return;
        }
        self.hot = on;
        const KEYS: [(HOT_KEY_MODIFIERS, u16); 8] = [
            (MOD_CONTROL, b'C' as u16),
            (MOD_CONTROL, b'S' as u16),
            (MOD_CONTROL, b'W' as u16),
            (MOD_CONTROL, b'E' as u16),
            (MOD_CONTROL, b'P' as u16),
            (HOT_KEY_MODIFIERS(0), VK_SPACE.0),
            (HOT_KEY_MODIFIERS(0), VK_DELETE.0),
            // The last key works only with a connected cloud.
            (MOD_CONTROL, b'U' as u16),
        ];
        let n = KEYS.len() - cloud::target().is_none() as usize;
        app::defer(move || unsafe {
            let h = windows::Win32::Foundation::HWND(win as _);
            for (i, (m, k)) in KEYS.iter().enumerate() {
                if on && i < n {
                    let _ = RegisterHotKey(Some(h), 100 + i as i32, *m, *k as u32);
                } else {
                    let _ = UnregisterHotKey(Some(h), 100 + i as i32);
                }
            }
        });
    }

    fn menu(&self) -> Vec<(Act, MenuItem)> {
        let img = self.e.media == Media::Image;
        let i = MenuItem::new;
        let mut v = vec![
            (Act::Edit, i(if img { tr("Open Annotation Tool...") } else { tr("Open Video Editor...") }).icon(if img { "pencil" } else { "scissors" }).key("Ctrl+E")),
            (Act::Pin, i(tr("Pin to the Screen")).icon("pin").key("Ctrl+P").enable(img)),
            (Act::Turn, i(tr("Rotate Left")).icon("rotate-ccw").enable(img)),
            (Act::Flip, i(tr("Flip Horizontally")).icon("flip-horizontal").enable(img)),
            (Act::Scale, i(tr("Scale to 1x")).icon("scaling").enable(img && self.e.scale > 1.01)),
            (Act::Line, MenuItem::sep()),
            (Act::Copy, i(tr("Copy")).icon("copy").key("Ctrl+C")),
            (Act::CopyText, i(tr("Copy Text")).icon("scan-text").enable(img)),
            (Act::CopyPath, i(tr("Copy File Path")).icon("link")),
            (Act::Save, i(tr("Save")).icon("download").key("Ctrl+S")),
            (Act::SaveAs, i(tr("Save As...")).icon("save")),
            (Act::SaveAll, i(tr("Save All")).icon("arrow-down-to-line").enable(order().len() > 1)),
            (Act::Line, MenuItem::sep()),
        ];
        let free = cloud::progress(&self.e.id).is_none();
        // The menu shows the shortcut beside the function that the shortcut has now.
        let main = self.cloud_button().2;
        let with_key = |act: Act, m: MenuItem| if act == main { (act, m.key("Ctrl+U")) } else { (act, m) };
        let accounts = cloud::accounts();
        for a in &accounts {
            let item = i(&trf!("Upload to {0}", a.cloud.name())).icon("cloud-up").enable(free);
            v.push(with_key(Act::Upload(Some(a.cloud)), item));
        }
        if accounts.is_empty() {
            v.push((Act::Upload(None), i(tr("Upload to the Cloud...")).icon("cloud-up")));
        }
        if let Some((l, _)) = &self.link {
            let has = !l.url.is_empty();
            v.push(with_key(Act::CopyLink, i(tr("Copy Link")).icon("link").enable(has)));
            v.push((Act::OpenLink, i(tr("Open the Link")).icon("external-link").enable(has)));
            v.push((Act::Unshare, i(&trf!("Delete from {0}", l.cloud.name())).icon("cloud").enable(free && l.connected())));
        }
        v.extend([
            (Act::Line, MenuItem::sep()),
            (Act::Look, i(tr("Quick Look")).icon("eye").key("Space")),
            (Act::Reveal, i(tr("Show in File Explorer")).icon("folder-open")),
            (Act::OpenWith, i(tr("Open With...")).icon("external-link")),
            (Act::Print, i(tr("Print...")).icon("printer").enable(img)),
            (Act::Share, i(tr("Share...")).icon("share")),
            (Act::Line, MenuItem::sep()),
            (Act::Hide, i(tr("Temporarily Hide")).icon("eye-off")),
            (Act::Delete, i(tr("Delete")).icon("trash-2").key("Del")),
            (Act::Close, i(tr("Close")).icon("x").key("Ctrl+W")),
            (Act::CloseAll, i(tr("Close All")).icon("circle-x")),
        ]);
        v
    }
    fn run(&mut self, act: Act, ui: &mut Ui) {
        let p = self.path();
        let win = ui.win;
        match act {
            Act::Line => {}
            Act::Edit => self.edit(),
            Act::Pin => self.pin(ui),
            Act::Turn => {
                let e = self.e.clone();
                ui.defer(move || annotate::change_entry(e, |s| s.turn(3)));
            }
            Act::Flip => {
                let e = self.e.clone();
                ui.defer(move || annotate::change_entry(e, |s| s.flip(true)));
            }
            Act::Scale => {
                let mut e = self.e.clone();
                let k = std::mem::replace(&mut e.scale, 1.0);
                ui.defer(move || annotate::change_entry(e, |s| s.resize((s.doc.area.w() / k).round(), (s.doc.area.h() / k).round())));
            }
            Act::Copy => self.act_copy(ui, true),
            Act::CopyText => {
                let scale = self.e.scale;
                ui.defer(move || {
                    if let Ok(img) = files::load(&p) {
                        crate::ocr::capture(img, scale, None);
                    }
                });
            }
            Act::CopyPath => {
                clipboard::copy_text(&p.to_string_lossy());
                self.done("check", tr("Path copied"), ui.now, true);
            }
            Act::Save => self.act_save(ui, false),
            Act::SaveAs => {
                let mut e = self.e.clone();
                ui.defer(move || {
                    let Some(d) = shot::save_as(&e, win, &settings::get().export_path()) else { return };
                    match shot::export(&e.path(), &d) {
                        Ok(()) => {
                            e.saved = Some(d);
                            e.save_meta();
                            saved(&e);
                        }
                        Err(m) => toast::error(tr("The file could not be saved"), &m),
                    }
                });
            }
            Act::SaveAll => ui.defer(save_all),
            Act::Look => ui.defer(move || crate::look::open(&p)),
            Act::Reveal => {
                let p = self.e.saved.clone().filter(|p| p.exists() && !self.outdated).unwrap_or(p);
                ui.defer(move || util::reveal(&p));
            }
            Act::OpenWith => ui.defer(move || util::open_with(&p)),
            Act::Print => ui.defer(move || util::print(&p)),
            Act::Share => ui.defer(move || share::files(win, &[p])),
            Act::Upload(to) => {
                let e = self.e.clone();
                ui.defer(move || cloud::upload(&e, to));
            }
            Act::CancelUpload => cloud::cancel(&self.e.id),
            Act::CopyLink => {
                if self.link.as_ref().is_some_and(|l| l.0.copy()) {
                    self.done("clipboard-check", tr("Link copied"), ui.now, true);
                } else {
                    self.done("triangle-alert", tr("Clipboard is busy"), ui.now, true);
                }
                ui.animating = true;
            }
            Act::OpenLink => {
                if let Some(u) = self.link.as_ref().map(|l| l.0.url.clone()).filter(|u| u.starts_with("https://")) {
                    ui.defer(move || util::open_url(&u));
                }
            }
            Act::Unshare => {
                let e = self.e.clone();
                ui.defer(move || cloud::delete(&e));
            }
            Act::Hide => ui.defer(hide_temporarily),
            Act::Delete => {
                self.leave = Some(Leave::Slide);
                cloud::cancel(&self.e.id);
                let e = self.e.clone();
                ui.defer(move || {
                    e.trash();
                    toast::show("trash-2", tr("Moved to the Recycle Bin"), "");
                    relayout();
                });
            }
            Act::Close => self.close(ui),
            Act::CloseAll => ui.defer(close_all),
        }
    }
    fn close(&mut self, ui: &mut Ui) {
        self.leave = Some(Leave::Slide);
        ui.animating = true;
        ui.defer(relayout);
    }
    fn act_copy(&mut self, ui: &mut Ui, keep: bool) {
        if self.copy() {
            self.done("clipboard-check", tr("Copied"), ui.now, keep);
        } else {
            self.done("triangle-alert", tr("Clipboard is busy"), ui.now, true);
        }
        ui.animating = true;
    }
    fn act_save(&mut self, ui: &mut Ui, other: bool) {
        if self.save(other) {
            self.done("check", tr("Saved"), ui.now, false);
        }
        ui.animating = true;
    }
    fn pin(&mut self, ui: &mut Ui) {
        if self.e.media != Media::Image {
            return;
        }
        let p = self.path();
        self.leave = Some(Leave::Fade);
        ui.animating = true;
        ui.defer(move || {
            if let Ok(img) = files::load(&p) {
                pin::open(img, Some(p), None);
            }
            relayout();
        });
    }

    /// Moves the window toward its target and fades it in or out.
    fn motion(&mut self, ui: &mut Ui) {
        let win = ui.win;
        let place = move |a: f32, p: Pt| {
            if let Some(w) = window::get(win) {
                w.set_alpha(a);
                w.set_pos(p);
            }
        };
        if let Some(l) = self.leave {
            let gone = ui.anim_from(id("gone"), 0.0, 1.0, if l == Leave::Slide { 14.0 } else { 18.0 });
            let dir = if settings::get().qa_right { 1.0 } else { -1.0 };
            let p = if l == Leave::Slide { pt(self.target.x + dir * gone * 90.0, self.pos.y) } else { self.pos };
            ui.defer(move || place(1.0 - gone, p));
            if gone > 0.985 {
                ui.close = true;
            }
            return;
        }
        let d = self.target - self.pos;
        if d.len() > 0.4 {
            self.pos = self.pos + d * (1.0 - (-17.0 * ui.dt).exp());
            ui.animating = true;
        } else {
            self.pos = self.target;
        }
        let p = self.pos;
        let a = ui.anim_from(id("fade"), 0.0, 1.0, 20.0);
        if d.len() > 0.0 || a < 1.0 {
            ui.defer(move || place(a, p));
            ui.animating = true;
        }
    }
}

impl View for Card {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }

    fn event(&mut self, w: &Win, e: Event) -> bool {
        if let Event::Destroyed = e {
            self.hotkeys(w.hwnd.0 as isize, false);
            app::defer(relayout);
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let s = settings::get();
        let win = ui.win;
        self.motion(ui);
        if let Some(t) = self.leave_after {
            if ui.now >= t && self.leave.is_none() {
                self.close(ui);
            } else {
                ui.wake_in((t - ui.now).max(0.01));
            }
        }

        let r = ui.size;
        let c = ui.c;
        let hover = ui.i.inside && self.leave.is_none() && !self.dragging;
        if hover {
            let p = window::cursor_pos();
            if self.pointer.is_some_and(|o| o != p) {
                self.moved = ui.now;
            }
            self.pointer = Some(p);
        } else {
            (self.pointer, self.moved) = (None, f64::MIN);
        }
        let left = self.moved + KEY_SECS - ui.now;
        self.hotkeys(win, hover && self.ready && left > 0.0);
        if left > 0.0 {
            ui.wake_in(left + 0.01);
        }
        if let Some((icon, text)) = self.news.take() {
            self.status = Some((icon, text, ui.now + 1.2));
        }
        let show_status = self.status.as_ref().is_some_and(|x| ui.now < x.2);
        let h = ui.anim(id("hover"), if hover && !show_status { 1.0 } else { 0.0 }, 16.0);
        let st = ui.anim(id("status"), if show_status { 1.0 } else { 0.0 }, 18.0);
        let veil = h.max(st);

        c.image_pixels(&self.thumb, r);
        if veil > 0.01 {
            c.image(&self.blur, r.inset(-r.w() * 0.03), veil);
            c.fill(r, rgba(0x1c1c1c, 0.6 * veil));
        }
        let dim = ui.anim(id("dim"), if self.dragging { 1.0 } else { 0.0 }, 20.0);
        if dim > 0.01 {
            c.fill(r, rgba(0x1b2436, 0.62 * dim));
        }

        if self.e.media != Media::Image && veil < 0.99 {
            let a = 1.0 - veil;
            let label = if self.e.media == Media::Gif { "GIF".to_string() } else { util::clock(self.e.secs) };
            let st = ts(12.0, rgba(0xffffff, 0.95 * a)).w(600).center();
            let sound = if self.info.as_ref().is_some_and(|i| i.sound) { 17.0 } else { 0.0 };
            let w = c.measure(&label, &st, 0.0).0 + 14.0 + sound;
            // The line about the upload needs the lower edge.
            let y = if self.link.is_some() || cloud::progress(&self.e.id).is_some() { r.t + 8.0 } else { r.b - 28.0 };
            let mut b = rect(r.r - w - 8.0, y, w, 20.0);
            c.fill_round(b, RADIUS, rgba(0, 0.6 * a));
            if sound > 0.0 {
                let i = b.cut_l(sound + 5.0);
                c.icon("volume-2", Rect::centered(i.center(), 13.0, 13.0).offset(1.0, 0.0), 13.0, rgba(0xffffff, 0.95 * a));
                b.l -= 6.0;
            }
            c.text(&label, b, &st);
            let m = Rect::centered(r.center(), 38.0, 38.0);
            c.circle(m.center(), 19.0, rgba(0, 0.42 * a));
            c.icon("f-play", m.offset(1.0, 0.0), 17.0, rgba(0xffffff, 0.95 * a));
        }

        if self.ready && self.info.is_none() {
            let p = self.path();
            let bytes = p.metadata().map_or(String::new(), |m| util::human_size(m.len()));
            let size = format!("{} × {}", self.e.w, self.e.h);
            self.info = Some(Info { size, bytes, sound: self.e.media == Media::Video && crate::mp4::has_sound(&p) });
        }
        let body = ui.interact(id("body"), r);
        if h > 0.01 {
            self.buttons(ui, r, h);
        }
        self.cloud_line(ui, r, 1.0 - st);
        if st > 0.01 {
            if let Some((icon, text, _)) = &self.status {
                let mid = r.center();
                let a = rgba(0xffffff, 0.95 * st);
                c.icon(icon, Rect::centered(pt(mid.x, mid.y - 11.0), 30.0, 30.0), 22.0, a);
                c.text(text, rect(r.l, mid.y + 6.0, r.w(), 22.0), &ts(14.0, a).w(600).center());
            }
            if show_status {
                ui.wake_in(0.1);
            }
        }

        // The ring marks the newest capture. A thin line separates light captures from the desktop.
        let ring = ui.anim(id("ring"), if self.fresh && h < 0.5 { 1.0 } else { 0.0 }, 10.0);
        let px = 1.0 / c.px_scale();
        c.stroke_round(r.inset(px / 2.0), 8.0, px, rgba(0xffffff, 0.16));
        if ring > 0.01 {
            c.stroke_round(r.inset(1.0), 7.5, 2.0, ui.th.accent.alpha(ring));
        }

        // Dragging the card drags the file.
        if body.held && ui.drag_total().len() > 5.0 && self.ready && !self.dragging && self.leave.is_none() {
            self.dragging = true;
            let (p, thumb) = (self.path(), self.thumb.clone());
            ui.m.active = None;
            ui.defer(move || {
                let dropped = clipboard::drag_files(win, &[p], &clipboard::drag_preview(&thumb));
                let keep = util::alt_down();
                with(win, |c| {
                    c.dragging = false;
                    if dropped && !keep && settings::get().qa_close_after_drag {
                        c.leave = Some(Leave::Fade);
                    }
                });
                if let Some(w) = window::get(win) {
                    w.release_mouse();
                }
                relayout();
            });
        }
        if body.double && self.ready && self.active() {
            self.edit();
            self.close(ui);
        }
        if ui.i.wheel.x.abs() > 0.4 && hover {
            self.close(ui);
        }
        if ui.i.rpressed && hover {
            let p = ui.i.mouse;
            let items;
            (self.acts, items) = self.menu().into_iter().unzip();
            ui.open_menu(id("ctx"), rect(p.x, p.y, 1.0, 1.0), items, 0.0);
        }
        if let Some(act) = ui.menu_pick(id("ctx")).and_then(|n| self.acts.get(n).copied()) {
            self.run(act, ui);
        }
        if self.ready && hover && self.active() {
            self.keys(ui);
        }

        // Automatic closing pauses while the pointer is on the card or its menu is open.
        if s.qa_auto_close && self.leave.is_none() {
            if hover || self.dragging || ui.m.menu_open || cloud::progress(&self.e.id).is_some() {
                self.idle_since = ui.now;
            }
            let left = self.idle_since + s.qa_auto_secs as f64 - ui.now;
            if left <= 0.0 {
                if s.qa_auto_action == "save" && !self.saved {
                    self.save(false);
                }
                self.close(ui);
            } else {
                ui.wake_in(left);
            }
        }
    }
}

impl Card {
    fn keys(&mut self, ui: &mut Ui) {
        if ui.key_ch('C', "c") {
            self.act_copy(ui, false);
        }
        if ui.key_ch('S', "c") {
            self.act_save(ui, false);
        }
        if ui.key_ch('W', "c") {
            self.close(ui);
        }
        if ui.key_ch('P', "c") {
            self.pin(ui);
        }
        if ui.key_ch('E', "c") {
            self.edit();
            self.close(ui);
        }
        if ui.key_ch('U', "c") {
            let act = self.cloud_button().2;
            if act != Act::Share {
                self.run(act, ui);
            }
        }
        if ui.key(VK_DELETE, "") {
            self.run(Act::Delete, ui);
        }
        if ui.key(VK_SPACE, "") {
            self.run(Act::Look, ui);
        }
    }

    /// The function of the button at the lower right side: icon, tooltip and action.
    fn cloud_button(&self) -> (&'static str, String, Act) {
        if cloud::progress(&self.e.id).is_some() {
            return ("x", tr("Cancel the upload\tCtrl+U").into(), Act::CancelUpload);
        }
        match (&self.link, cloud::target()) {
            (Some((l, true)), _) if !l.url.is_empty() => ("link", tr("Copy link\tCtrl+U").into(), Act::CopyLink),
            (Some((l, false)), _) if l.connected() => ("cloud-up", tr("Upload the changes\tCtrl+U").into(), Act::Upload(Some(l.cloud))),
            (_, Some(c)) => ("cloud-up", trf!("Upload to {0}\tCtrl+U", c.name()), Act::Upload(Some(c))),
            _ => ("share", tr("Share").into(), Act::Share),
        }
    }

    /// The progress of an upload or the link, between the two lower buttons.
    fn cloud_line(&mut self, ui: &mut Ui, r: Rect, a: f32) {
        let (m, q) = if r.w() < 190.0 { (8.0, 23.0) } else { (8.0, 26.0) };
        let area = Rect { l: r.l + m + q + 5.0, r: r.r - m - q - 5.0, t: r.b - m - q + 2.0, b: r.b - m - 2.0 };
        let now = cloud::progress(&self.e.id);
        let shown = ui.anim(id("up"), if now.is_some() { 1.0 } else { 0.0 }, 14.0);
        let v = ui.anim_from(id("up-bar"), 0.0, now.unwrap_or(if self.link.is_some() { 1.0 } else { 0.0 }), 12.0);
        if shown > 0.01 {
            let bar = Rect { t: r.b - 4.0, ..r };
            ui.c.fill(bar, rgba(0, 0.45 * shown));
            ui.c.fill(Rect { r: r.l + r.w() * v, ..bar }, ui.th.accent.alpha(shown));
        }
        if now.is_some() {
            ui.wake_in(0.08);
        }
        let (icon, full, color) = match (&now, &self.link) {
            (Some(p), _) => ("cloud-up", crate::lang::percent(p * 100.0), Color::WHITE),
            (_, Some((l, _))) if l.url.is_empty() => ("cloud-check", l.cloud.name().to_string(), Color::WHITE),
            (_, Some((l, same))) => ("link", l.short().to_string(), if *same { Color::WHITE } else { rgb(0xfce100) }),
            _ => return,
        };
        if a < 0.01 {
            return;
        }
        let st = ts(11.0, rgba(0xffffff, 0.95 * a)).w(600);
        let room = area.w() - 28.0;
        let text = shorten(&full, |s| ui.c.measure(s, &st, 0.0).0 <= room);
        let w = ui.c.measure(&text, &st, 0.0).0 + 28.0;
        let b = Rect::centered(area.center(), w, area.h()).round();
        ui.c.fill_round(b, 5.0, rgba(0x1c1c1c, 0.86 * a));
        ui.c.hairline_round(b, 5.0, rgba(0xffffff, 0.16 * a));
        ui.c.icon(icon, rect(b.l + 7.0, b.t, 12.0, b.h()), 12.0, color.alpha(0.95 * a));
        ui.c.text(&text, Rect { l: b.l + 22.0, r: b.r, ..b }, &st);
        if icon != "link" {
            return;
        }
        let o = ui.interact(id("chip"), b);
        ui.node(o.id, b, Role::Button, tr("Copy Link"));
        ui.c.fill_round(b, 5.0, rgba(0xffffff, 0.1 * o.h * a));
        let old = self.link.as_ref().is_some_and(|l| !l.1);
        ui.tooltip(&o, b, if old { tr("Copy the link. It shows the version before your last change") } else { tr("Copy link\tCtrl+U") });
        if o.clicked && self.active() {
            self.run(Act::CopyLink, ui);
        }
    }

    fn buttons(&mut self, ui: &mut Ui, r: Rect, h: f32) {
        let active = self.active();
        let small = r.w() < 190.0;
        let q = if small { 23.0 } else { 26.0 };
        let img = self.e.media == Media::Image;
        let m = 8.0;
        let (l, t, rr, b) = (r.l + m, r.t + m, r.r - m - q, r.b - m - q);
        let corner = |x: f32, y: f32| rect(x, y, q, q);
        if corner_button(ui, id("close"), corner(l, t), "x", tr("Close\tCtrl+W"), h).clicked && active {
            self.close(ui);
        }
        // Automatic saving makes a file that the user does not always want.
        let s = settings::get();
        let auto = if img { s.after_shot.save } else { s.after_rec.save };
        if auto && self.e.saved.is_some() {
            let tip = tr("Delete the capture and the saved file");
            if corner_button(ui, id("trash"), corner(l + q + 7.0, t), "trash-2", tip, h).clicked && active {
                if let Some(p) = self.e.saved.clone() {
                    ui.defer(move || util::recycle(&p));
                }
                self.run(Act::Delete, ui);
            }
        }
        if img {
            if corner_button(ui, id("pin"), corner(rr, t), "pin", tr("Pin to the screen\tCtrl+P"), h).clicked && active {
                self.pin(ui);
            }
        } else if corner_button(ui, id("look"), corner(rr, t), "eye", tr("Quick look\tSpace"), h).clicked && active {
            self.run(Act::Look, ui);
        }
        let (icon, tip) = if img { ("pencil", tr("Annotate\tCtrl+E")) } else { ("scissors", tr("Edit\tCtrl+E")) };
        if corner_button(ui, id("edit"), corner(l, b), icon, tip, h).clicked && active {
            self.edit();
            self.close(ui);
        }
        let (icon, tip, act) = self.cloud_button();
        if corner_button(ui, id("share"), corner(rr, b), icon, &tip, h).clicked && active {
            self.run(act, ui);
        }
        let (pw, ph) = if small { (60.0, 25.0) } else { (66.0, 28.0) };
        let label = if self.saved { tr("Saved") } else { tr("Save") };
        let text = |s: &str| ui.c.measure(s, &ts(14.0, Color::WHITE).w(600), 0.0).0.ceil() + 24.0;
        let pw = text(tr("Copy")).max(text(label)).max(pw).min(r.w() - 2.0 * (m + 4.0));
        let mid = r.center();
        let gap = 7.0;
        if pill(ui, id("copy"), rect(mid.x - pw / 2.0, mid.y - ph - gap / 2.0, pw, ph), tr("Copy"), h).clicked && active {
            self.act_copy(ui, ui.i.alt);
        }
        let busy = self.link.is_some() || cloud::progress(&self.e.id).is_some();
        if let Some(i) = self.info.as_ref().filter(|i| !i.bytes.is_empty() && !busy) {
            // The text is between the two lower buttons.
            let area = rect(l + q + 4.0, b, rr - l - q - 8.0, q);
            let st = ts(10.5, rgba(0xffffff, 0.92 * h)).w(600).center();
            let long = format!("{}  ·  {}", i.size, i.bytes);
            let fits = |t: &str| ui.c.measure(t, &st, 0.0).0 < area.w();
            let text = if fits(&long) { &long } else { &i.size };
            if fits(text) {
                ui.c.text(text, area, &st);
            }
        }
        if pill(ui, id("save"), rect(mid.x - pw / 2.0, mid.y + gap / 2.0, pw, ph), label, h).clicked && active {
            self.act_save(ui, ui.i.alt);
        }
    }
}

/// Cuts the end of a text until it fits.
fn shorten(s: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(s) {
        return s.into();
    }
    let ends: Vec<usize> = s.char_indices().map(|c| c.0).collect();
    let n = ends.partition_point(|n| fits(&format!("{}…", &s[..*n])));
    format!("{}…", &s[..ends[n.max(1) - 1]])
}

fn corner_button(ui: &mut Ui, wid: Id, r: Rect, icon: &'static str, tip: &str, a: f32) -> Resp {
    let o = ui.interact(wid, r);
    ui.c.fill_round(r, 5.0, rgba(0x2c2c2c, 0.62 * a).mix(rgba(0x4a4a4a, 0.9 * a), o.h).mix(rgba(0x383838, 0.9 * a), o.p));
    ui.c.hairline_round(r, 5.0, rgba(0xffffff, 0.16 * a));
    ui.c.icon(icon, r, 16.0, rgba(0xffffff, (0.96 - 0.2 * o.p) * a));
    ui.tooltip(&o, r, tip);
    o
}

fn pill(ui: &mut Ui, wid: Id, r: Rect, label: &str, a: f32) -> Resp {
    let o = ui.interact(wid, r);
    ui.node(wid, r, Role::Button, label);
    ui.c.fill_round(r, 5.0, rgb(0xe9e9e9).mix(Color::WHITE, o.h).mix(rgb(0xd6d6d6), o.p).alpha(a * 0.96));
    ui.c.text(label, r, &ts(14.0, rgba(0x1a1a1a, a)).w(600).center());
    o
}

/// Brings a capture from the history back as a card.
pub fn show_entry(e: &Entry) {
    if shows(&e.id) {
        return;
    }
    if let Some(t) = e.thumb() {
        add(e, &t, true);
    }
}
pub fn restore_last() {
    match history::list().iter().find(|e| !shows(&e.id)) {
        Some(e) => show_entry(e),
        None => toast::show("history", tr("No earlier capture in the history"), ""),
    }
}
