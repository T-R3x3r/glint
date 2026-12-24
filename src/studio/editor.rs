//! The window of the video editor: top bar, tool rail, settings, preview and transport.

use super::cursor::{Art, Set};
use super::decode::Pcm;
use super::export::{self, output_size, Format, Job, Last, SizeJob};
use super::motion::Motion;
use super::player::Player;
use super::project::{Clip, Project, Zoom};
use super::scene::{self, Loading, Pics, Scene, Source, Tracks};
use super::thumbs::Thumbs;
use super::{fresh_project, render, timeline, Loaded, Order, Then};
use crate::annotate::picker::{panel, ColorPop, Pick};
use crate::annotate::side::{Side, PLACES};
use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::{self, tr};
use crate::ui::window::{self, caption_buttons, Event, Opts, View, Win};
use crate::ui::*;
use crate::{app, cloud, settings, toast, util};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const BAR: f32 = 48.0;
const RAIL: f32 = 54.0;
const PANEL: f32 = 268.0;
const TRANSPORT: f32 = 50.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Cursor,
    Keys,
    Audio,
    Camera,
    Background,
    Blur,
}

/// The selected block of the timeline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sel {
    None,
    Clip(usize),
    Zoom(usize),
}

/// The running mouse action in the timeline. The values are the state at its start.
#[derive(Clone, Copy)]
pub enum Drag {
    None,
    Seek { playing: bool },
    ZoomNew(usize, f64),
    ZoomMove(usize, Zoom, f32),
    ZoomA(usize, Zoom, f32),
    ZoomB(usize, Zoom, f32),
    ClipA(usize, Clip, f32),
    ClipB(usize, Clip, f32),
}

/// The timeline at the start of a movement of a clip edge. The scale does not change during
/// the movement, thus the edge stays below the pointer.
#[derive(Clone, Copy)]
pub struct Trim {
    pub px: f32,
    pub scroll: f32,
    /// The distance of the automatic scrolling at the sides of the window.
    pub moved: f32,
}

pub struct Studio {
    entry: Entry,
    pub src: Arc<Source>,
    pub p: Project,
    last: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The settings of the media file in the history.
    saved: Project,
    pub player: Player,
    tracks: Loading,
    /// The loudness of the computer sound and of the microphone, 50 values for each second.
    pub peaks: [Vec<f32>; 2],
    motion: Motion,
    motion_for: Project,
    side: Side,
    samples: [Option<Art>; 3],
    tab: Tab,
    pub sel: Sel,
    pub drag: Drag,
    pub scroll: f32,
    pub tl_zoom: f32,
    pub trim: Option<Trim>,
    /// The visible scale and scroll position while they move to their new values.
    pub glide: Option<(f32, f32)>,
    pub last_level: f32,
    pub thumbs: Thumbs,
    shown: (Last, Last),
    /// Only the preview is visible.
    big: bool,
    color: Option<(ColorPop, Rect)>,
    /// The export settings while their popover is open.
    menu: bool,
    gif: bool,
    sizing: Option<Sizing>,
    job: Option<Arc<Job>>,
    confirm: bool,
    /// The user moves the camera picture in the preview.
    cam_drag: bool,
    /// An export that starts with the next frame.
    pending: Option<Then>,
    /// The user closes the window without an export.
    leave: bool,
}

/// The measurement of the file size for one format and one project.
struct Sizing {
    format: Format,
    p: Project,
    /// The time of the request.
    from: f64,
    job: Option<Arc<SizeJob>>,
}
impl Drop for Sizing {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}
fn measure(src: Arc<Source>, p: Project, tracks: Tracks, f: Format, win: isize) -> Arc<SizeJob> {
    let job = Arc::new(SizeJob::default());
    let j = job.clone();
    std::thread::spawn(move || {
        util::com_thread();
        let changed = || {
            app::post(move || {
                if let Some(w) = window::get(win) {
                    w.invalidate();
                }
            })
        };
        if let Err(e) = export::size(&src, &p, &tracks, f, &j, changed) {
            crate::log!("size of the export: {e}");
        }
    });
    job
}

fn project_file(e: &Entry) -> PathBuf {
    e.studio_dir().join("project.json")
}
/// The settings of the last export.
fn exported_file(e: &Entry) -> PathBuf {
    e.studio_dir().join("exported.json")
}

/// Finds the open editor for a history entry.
pub fn find_open(id: &str) -> Option<Win> {
    window::all().into_iter().find(|w| w.is::<Studio>() && w.with::<Studio, _>(|e| e.entry.id == id).unwrap_or(false))
}

/// Uses the new file name after the user gave the recording another name.
pub fn renamed(new: &Entry) {
    if let Some(w) = find_open(&new.id) {
        w.with::<Studio, _>(|s| (s.entry.file, s.entry.saved) = (new.file.clone(), new.saved.clone()));
    }
}
/// The window with a running export.
pub fn exporting() -> Option<Win> {
    window::all().into_iter().find(|w| w.with::<Studio, _>(|s| s.job.is_some()) == Some(true))
}

pub(super) fn open(e: Entry, l: Loaded) {
    let Loaded { mut src, gif } = l;
    let dir = e.studio_dir();
    src.cursors = src.ev.shapes.iter().map(|s| Set::new(s, &dir, src.ev.scale)).collect();
    let src = Arc::new(src);
    let load = |f: PathBuf| Project::load(&f).filter(|p| p.fits(src.secs));
    let fresh = fresh_project(&src);
    let p = load(project_file(&e)).unwrap_or_else(|| fresh.clone());
    let saved = load(exported_file(&e)).unwrap_or(fresh);

    let hwnd = Arc::new(AtomicIsize::new(0));
    let redraw = {
        let hwnd = hwnd.clone();
        move || {
            let h = hwnd.load(Ordering::Relaxed);
            app::post(move || {
                if let Some(w) = window::get(h) {
                    w.invalidate();
                }
            });
        }
    };
    let tab = if src.raw { Tab::Cursor } else { Tab::Background };
    let mut side = Side::new(true);
    side.still = src.ev.path.is_empty();
    let tracks = Loading::default();
    let st = Studio {
        player: Player::new(src.screen.clone(), src.camera.clone(), p.clone(), redraw.clone()),
        thumbs: Thumbs::new(src.screen.clone(), redraw),
        motion: scene::motion(&src, &p),
        motion_for: p.clone(),
        last: p.clone(),
        undo: vec![],
        redo: vec![],
        saved,
        tracks: tracks.clone(),
        peaks: Default::default(),
        side,
        samples: Set::samples(),
        tab,
        sel: Sel::None,
        drag: Drag::None,
        scroll: 0.0,
        tl_zoom: 0.0,
        trim: None,
        glide: None,
        last_level: 1.8,
        shown: Default::default(),
        big: false,
        color: None,
        menu: false,
        gif: gif || e.media == Media::Gif || settings::get().exp_gif,
        sizing: None,
        job: None,
        confirm: false,
        cam_drag: false,
        pending: None,
        leave: false,
        src: src.clone(),
        entry: e,
        p,
    };

    let m = window::monitor_at(window::cursor_pos());
    let s = m.scale;
    let (w, h) = ((1240.0 * s).min(m.work.w() * 0.94), (860.0 * s).min(m.work.h() * 0.94));
    let cascade = window::all().iter().filter(|w| w.is::<Studio>()).count() as f32 * 28.0 * s;
    let r = Rect::centered(m.work.center(), w, h).offset(cascade, cascade).clamp_into(&m.work).round();
    let o = Opts { min: (900, 640), ..Opts::app(tr("Video Editor - Glint"), r) };
    let w = match window::open(o, Box::new(st)) {
        Ok(w) => w,
        Err(e) => return crate::log!("video editor: {e}"),
    };
    let h = w.hwnd.0 as isize;
    hwnd.store(h, Ordering::Relaxed);

    // The sound of a long video takes some time to decode.
    std::thread::spawn(move || {
        util::com_thread();
        let open = |file: &str, n: usize| {
            let p = dir.join(file);
            match (src.raw, gif) {
                (true, _) if p.exists() => Pcm::open(&p).map(|t| Some(Arc::new(t))),
                (false, false) => Pcm::track(&src.screen, n),
                _ => Ok(None),
            }
        };
        let both = [open("computer.wav", 0), open("mic.wav", 1)];
        let error = both.iter().find_map(|t| t.as_ref().err()).map(|e| e.message());
        let [computer, mic] = both.map(|t| t.ok().flatten());
        let t = Tracks { computer, mic };
        let peaks = [&t.computer, &t.mic].map(|p| p.as_ref().map_or(vec![], |p| p.peaks(50)));
        tracks.set(t.clone());
        app::post(move || {
            let Some(w) = window::get(h) else { return };
            if let Some(m) = error {
                toast::error(tr("The sound of the video could not be read"), &trf!("The video plays and exports without it. {0}", m));
            }
            w.with::<Studio, _>(|s| {
                s.player.set_tracks(t);
                s.peaks = peaks;
            });
            w.invalidate();
        });
    });
}

/// Draws the rows of a settings panel from top to bottom.
struct Rows<'u, 'a> {
    ui: &'u mut Ui<'a>,
    l: f32,
    w: f32,
    y: f32,
}

impl Rows<'_, '_> {
    fn alpha(&self) -> f32 {
        if self.ui.enabled {
            1.0
        } else {
            0.4
        }
    }
    fn head(&mut self, s: &str) {
        self.ui.c.text(s, rect(self.l, self.y, self.w, 22.0), &ts(15.0, self.ui.th.text).w(600));
        self.y += 34.0;
    }
    fn label(&mut self, s: &str) {
        let c = self.ui.th.text2.alpha(self.alpha());
        self.ui.c.text(s, rect(self.l, self.y, self.w, 18.0), &ts(12.0, c));
        self.y += 24.0;
    }
    fn toggle(&mut self, s: &str, v: &mut bool) {
        let r = rect(self.l, self.y, self.w - 2.0, 26.0);
        self.ui.c.text(s, r, &ts(14.0, self.ui.th.text.alpha(self.alpha())));
        self.ui.name_next(s);
        self.ui.toggle(id(s) ^ 0x701, r, v);
        self.y += 38.0;
    }
    fn check(&mut self, s: &str, v: &mut bool) {
        self.ui.checkbox(id(s) ^ 0x702, rect(self.l, self.y, self.w, 24.0), s, v);
        self.y += 29.0;
    }
    #[allow(clippy::too_many_arguments)]
    fn slider(&mut self, s: &str, value: String, v: &mut f32, min: f32, max: f32, step: f32, ticks: usize) -> bool {
        let th = self.ui.th;
        let a = self.alpha();
        let r = rect(self.l, self.y, self.w, 18.0);
        self.ui.c.text(s, r, &ts(12.0, th.text2.alpha(a)));
        self.ui.c.text(&value, r, &ts(12.0, th.text.alpha(a)).right());
        self.ui.name_next(s);
        let hit = self.ui.slider_ticks(id(s) ^ 0x703, rect(self.l, self.y + 21.0, self.w, 24.0), v, min, max, step, ticks);
        self.y += 58.0;
        hit
    }
    fn seg(&mut self, s: &str, items: &[&str], sel: usize) -> Option<usize> {
        let r = self.ui.segmented(id(s) ^ 0x704, rect(self.l, self.y, self.w, 28.0), items, sel);
        self.y += 42.0;
        r
    }
    fn line(&mut self) {
        self.ui.c.fill(rect(self.l, self.y, self.w, 1.0), self.ui.th.line);
        self.y += 15.0;
    }
    fn note(&mut self, s: &str) {
        let st = ts(12.0, self.ui.th.text2).wrap().top();
        let h = self.ui.c.measure(s, &st, self.w).1;
        self.ui.c.text(s, rect(self.l, self.y, self.w, h + 4.0), &st);
        self.y += h + 16.0;
    }
}

const COLORS: [u32; 7] = [0x0a7aff, 0xff453a, 0xff9f0a, 0xffd60a, 0x30d158, 0xbf5af2, 0xffffff];

impl Studio {
    fn edited(&self) -> bool {
        self.p != self.saved
    }
    /// The settings that the user sees in the export popover.
    fn format(&self) -> Format {
        let s = settings::get();
        if self.gif {
            Format { gif: true, height: s.exp_gif_height, fps: s.gif_fps, quality: (s.gif_quality * 100.0) as u32 }
        } else {
            let mut fps = if self.src.raw { s.exp_fps } else { s.exp_fps.min(self.src.fps.round().max(10.0) as u32) };
            if fps > 60 && !export::fast(&self.src, &self.p, s.exp_height) {
                fps = 60;
            }
            Format { gif: false, height: s.exp_height, fps, quality: s.exp_quality }
        }
    }

    // --- Changes ---

    fn track(&mut self, ui: &Ui) {
        if self.p != self.last && ui.m.active.is_none() {
            self.undo.push(std::mem::replace(&mut self.last, self.p.clone()));
            self.redo.clear();
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.p.save(&project_file(&self.entry));
        }
    }
    fn step_history(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.p, p));
            self.last = self.p.clone();
            self.sel = Sel::None;
            self.p.save(&project_file(&self.entry));
        }
    }

    fn select_tab(&mut self, t: Tab) {
        self.tab = t;
        self.color = None;
        if matches!(self.sel, Sel::Zoom(_)) {
            self.sel = Sel::None;
        }
    }

    fn auto_zoom(&mut self) {
        let n = self.p.zooms.len();
        self.p.zoom_to_clicks(&self.src.ev, self.src.secs);
        match self.p.zooms.len() - n {
            0 if self.src.ev.clicks.is_empty() => toast::show("info", tr("No clicks found"), tr("This recording contains no mouse clicks.")),
            0 => toast::show("info", tr("All clicks have a zoom"), ""),
            1 => toast::show("wand-sparkles", tr("1 zoom added"), ""),
            k => toast::show("wand-sparkles", &trf!("{0} zooms added", k), ""),
        }
    }

    // --- Export ---

    fn export(&mut self, ui: &mut Ui, then: Then) {
        if self.job.is_some() {
            return;
        }
        self.player.pause();
        self.menu = false;
        let job = Arc::new(Job::default());
        self.job = Some(job.clone());
        let o = Order {
            src: self.src.clone(),
            p: self.p.clone(),
            tracks: self.tracks.clone(),
            format: self.format(),
            entry: self.entry.clone(),
            then: then.clone(),
        };
        let h = ui.win;
        let p = self.p.clone();
        render(o, job, move |r| {
            let Some(w) = window::get(h) else { return };
            let ok = w.with::<Studio, _>(|s| {
                s.job = None;
                match &r {
                    Ok(path) => {
                        if let Then::File(_) = then {
                            toast::show("check", tr("Video saved"), &path.to_string_lossy());
                            return false;
                        }
                        p.save(&exported_file(&s.entry));
                        s.saved = p;
                        s.entry = history::load(&s.entry.id).unwrap_or(s.entry.clone());
                        then == Then::Card
                    }
                    Err(m) => {
                        if !m.is_empty() {
                            toast::error(tr("The video could not be exported"), m);
                        }
                        false
                    }
                }
            });
            if ok == Some(true) {
                w.close();
            } else {
                w.invalidate();
            }
        });
    }

    fn save_as(&mut self, ui: &mut Ui) {
        let h = ui.win;
        self.menu = false;
        self.player.pause();
        let stem = std::path::Path::new(&self.entry.file).file_stem().unwrap_or_default().to_string_lossy().to_string();
        let (name, kind) = if self.gif { (format!("{stem}.gif"), ("GIF", "*.gif")) } else { (format!("{stem}.mp4"), (tr("MP4 video"), "*.mp4")) };
        ui.defer(move || {
            let s = settings::get();
            let dir = if s.last_save_dir.is_empty() { s.export_path() } else { PathBuf::from(&s.last_save_dir) };
            let Some(to) = util::pick_save(h, &name, Some(&dir), &[kind]) else { return };
            if let Some(d) = to.parent() {
                let d = d.to_string_lossy().to_string();
                settings::update(|s| s.last_save_dir = d);
            }
            let Some(w) = window::get(h) else { return };
            w.with::<Studio, _>(|s| s.pending = Some(Then::File(to)));
            w.invalidate();
        });
    }

    // --- Top bar ---

    fn toolbar(&mut self, ui: &mut Ui) {
        let th = ui.th;
        let bar = rect(0.0, 0.0, ui.size.w(), BAR);
        ui.bar(bar);
        ui.c.fill(rect(0.0, BAR - 1.0, bar.w(), 1.0), th.line);
        ui.caption(bar);
        let cw = caption_buttons(ui, bar);
        let cy = BAR / 2.0;

        let b = |i, t, on: bool| ib(i, t).enabled(on).size(16.0);
        if ui.icon_button(id("undo"), rect(12.0, cy - 16.0, 34.0, 32.0), b("undo-2", tr("Undo\tCtrl+Z"), !self.undo.is_empty())).clicked {
            self.step_history(true);
        }
        if ui.icon_button(id("redo"), rect(48.0, cy - 16.0, 34.0, 32.0), b("redo-2", tr("Redo\tCtrl+Y"), !self.redo.is_empty())).clicked {
            self.step_history(false);
        }

        let ew = ui.button_width(tr("Export")).max(82.0);
        let ex = rect(bar.r - cw - 10.0 - ew, cy - 16.0, ew, 32.0);
        let o = ui.button(id("export"), ex, tr("Export"), Kind::Primary);
        ui.tooltip(&o, ex, tr("Export\tCtrl+E"));
        if o.clicked || ui.key_ch('E', "c") {
            self.menu = !self.menu;
        }
        let cp = rect(ex.l - 42.0, cy - 16.0, 36.0, 32.0);
        let tip = if self.gif { tr("Export and copy as GIF\tCtrl+C") } else { tr("Export and copy as MP4\tCtrl+C") };
        if ui.icon_button(id("copy"), cp, ib("copy", tip).bg().size(16.0)).clicked {
            self.export(ui, Then::Copy);
        }
        let mut left = cp;
        if cloud::target().is_some() {
            left = cp.offset(-42.0, 0.0);
            let tip = tr("Export, upload and copy the link\tCtrl+U");
            if ui.icon_button(id("upload"), left, ib("cloud-up", tip).bg().size(16.0)).clicked || ui.key_ch('U', "c") {
                self.export(ui, Then::Upload);
            }
        }

        let title = std::path::Path::new(&self.entry.file).file_stem().unwrap_or_default().to_string_lossy().to_string();
        let st = ts(14.0, th.text).w(600);
        let mark = if self.edited() { tr("Edited") } else { "" };
        let sm = ts(12.0, th.text3);
        let room = Rect { l: 92.0, r: left.l - 14.0, ..bar };
        let mw = if mark.is_empty() { 0.0 } else { ui.c.measure(mark, &sm, 0.0).0 + 10.0 };
        let w = (ui.c.measure(&title, &st, 0.0).0 + 2.0).min(room.w() - mw);
        let x = (bar.center().x - (w + mw) / 2.0).clamp(room.l, (room.r - w - mw).max(room.l));
        ui.c.text(&title, rect(x, 0.0, w, BAR), &st);
        ui.c.text(mark, rect(x + w + 10.0, 0.0, 80.0, BAR), &sm);
    }

    // --- Tool rail and settings ---

    fn rail(&mut self, ui: &mut Ui, r: Rect) {
        ui.bar(r);
        ui.c.fill(rect(r.r - 1.0, r.t, 1.0, r.h()), ui.th.line);
        let raw = self.src.raw;
        let all = [
            (Tab::Cursor, "mouse-pointer-2", tr("Cursor"), raw),
            (Tab::Keys, "keyboard", tr("Keystrokes"), raw && self.src.ev.keys.iter().any(|k| !k.keys.is_empty())),
            (Tab::Audio, "volume-2", tr("Audio"), true),
            (Tab::Camera, "video", tr("Camera"), self.src.camera.is_some()),
            (Tab::Background, "image", tr("Background"), true),
            (Tab::Blur, "blend", tr("Motion Blur"), true),
        ];
        let zooms = !self.src.ev.path.is_empty();
        // In a low window, the buttons move together.
        let n = all.iter().filter(|t| t.3).count() + 2 + zooms as usize;
        let step = ((r.h() - 24.0) / n as f32).floor().clamp(20.0, 42.0);
        let high = (step - 2.0).min(36.0);
        let mut y = r.t + 10.0_f32.min(step - high + 4.0);
        for (t, icon, tip, on) in all {
            if !on {
                continue;
            }
            let b = rect(r.l + 8.0, y, 38.0, high);
            let active = self.tab == t && !matches!(self.sel, Sel::Zoom(_));
            if ui.icon_button(id(tip) ^ 0x31, b, ib(icon, tip).page(active).size(18.0)).clicked {
                self.select_tab(t);
            }
            y += step;
        }
        let mut y = r.b - high - 10.0_f32.min(step - high + 4.0);
        let b = rect(r.l + 8.0, y, 38.0, high);
        if ui.icon_button(id("split"), b, ib("scissors", tr("Split at the Playhead\tS")).size(18.0)).clicked {
            self.split();
        }
        y -= step;
        let b = rect(r.l + 8.0, y, 38.0, high);
        if ui.icon_button(id("add-zoom"), b, ib("zoom-in", tr("Add Zoom at the Playhead\tZ")).size(18.0)).clicked {
            self.zoom_here();
        }
        if zooms {
            y -= step;
            let b = rect(r.l + 8.0, y, 38.0, high);
            if ui.icon_button(id("auto-zoom"), b, ib("wand-sparkles", tr("Add Zooms to All Clicks")).size(18.0)).clicked {
                self.auto_zoom();
            }
        }
    }

    fn panel(&mut self, ui: &mut Ui, r: Rect) {
        let zoom = match self.sel {
            Sel::Zoom(n) if n < self.p.zooms.len() => Some(n),
            _ => None,
        };
        if self.tab == Tab::Background && zoom.is_none() {
            let mut bg = self.p.bg.clone();
            self.side.ui(ui, r, &mut bg, Some(&self.src.first));
            self.p.bg = bg;
            return;
        }
        let th = ui.th;
        ui.bar(r);
        ui.c.fill(rect(r.r - 1.0, r.t, 1.0, r.h()), th.line);
        let area = zoom.map_or(id("panel") ^ self.tab as u64, |_| id("panel-zoom"));
        ui.scroll_area(area, Rect { r: r.r - 1.0, ..r }, |ui, top| {
            let mut v = Rows { ui, l: r.l + 18.0, w: r.w() - 37.0, y: top + 16.0 };
            match (zoom, self.tab) {
                (Some(n), _) => self.zoom_panel(&mut v, n),
                (_, Tab::Cursor) => self.cursor_panel(&mut v),
                (_, Tab::Keys) => self.keys_panel(&mut v),
                (_, Tab::Audio) => self.audio_panel(&mut v),
                (_, Tab::Camera) => self.camera_panel(&mut v),
                (_, Tab::Blur) => self.blur_panel(&mut v),
                (_, Tab::Background) => {}
            }
            v.y + 10.0 - top
        });
        if let Some((pop, at)) = &mut self.color {
            match pop.ui(ui, *at, self.p.ripple_color) {
                Pick::Color(c) => self.p.ripple_color = c,
                Pick::Close => self.color = None,
                _ => {}
            }
        }
    }

    fn cursor_panel(&mut self, v: &mut Rows) {
        v.head(tr("Cursor"));
        v.toggle(tr("Show cursor"), &mut self.p.cursor);
        v.ui.enabled = self.p.cursor;
        let s = format!("{:.1}\u{d7}", self.p.cursor_size);
        v.slider(tr("Size"), s, &mut self.p.cursor_size, 0.5, 3.5, 0.1, 7);
        v.label(tr("Style"));
        let w = (v.w - 16.0) / 3.0;
        for n in 0..3usize {
            let r = rect(v.l + (w + 8.0) * n as f32, v.y, w, 54.0);
            let o = v.ui.interact(idn("cursor-style", n), r);
            let on = self.p.cursor_style == n as u32;
            v.ui.node(o.id, r, Role::Radio, &trf!("Cursor style {0}", n + 1)).on = Some(on);
            let t = v.ui.anim(idn("cursor-style-on", n), if on { 1.0 } else { 0.0 }, 24.0);
            let (c, th) = (v.ui.c, v.ui.th);
            v.ui.raised(r, RADIUS, th.ctl.mix(th.ctl_hover, o.h), 1.0 - t);
            if t > 0.01 {
                c.stroke_round(r.inset(1.0), RADIUS - 1.0, 2.0, th.accent.alpha(t));
            }
            if let Some(a) = &self.samples[n] {
                let k = 27.0 / a.h;
                c.image(&a.img, Rect::centered(r.center(), a.w * k, a.h * k), v.alpha());
            }
            if o.clicked && v.ui.enabled {
                self.p.cursor_style = n as u32;
            }
        }
        v.y += 70.0;
        v.label(tr("Motion"));
        if let Some(n) = v.seg(tr("Motion"), &[tr("Natural"), tr("Smooth")], self.p.cursor_smooth as usize) {
            self.p.cursor_smooth = n == 1;
        }
        v.check(tr("Hide the cursor when idle"), &mut self.p.cursor_idle);
        v.check(tr("Hide the cursor while typing"), &mut self.p.cursor_typing);
        v.y += 4.0;
        v.ui.enabled = true;
        v.line();
        v.label(tr("Clicks"));
        v.ui.enabled = self.p.cursor;
        v.check(tr("Press effect"), &mut self.p.press);
        v.ui.enabled = true;
        v.check(tr("Ripple animation"), &mut self.p.ripple);
        if self.p.ripple {
            v.y += 6.0;
            if let Some(n) = v.seg(tr("Ripple style"), &[tr("Outline"), tr("Filled")], self.p.ripple_filled as usize) {
                self.p.ripple_filled = n == 1;
            }
            let step = (v.w - 20.0) / COLORS.len() as f32;
            for (i, k) in COLORS.iter().enumerate() {
                let at = pt(v.l + 10.0 + step * i as f32, v.y + 10.0);
                let c = rgb(*k);
                if v.ui.swatch(idn("ripple-color", i), at, 9.0, c, self.p.ripple_color == c).clicked {
                    self.p.ripple_color = c;
                }
            }
            let at = pt(v.l + v.w - 10.0, v.y + 10.0);
            let own = !COLORS.iter().any(|k| rgb(*k) == self.p.ripple_color);
            if v.ui.wheel_swatch(id("ripple-wheel"), at, 9.0, own).clicked {
                self.color = Some((ColorPop::full(self.p.ripple_color), Rect::centered(at, 18.0, 18.0)));
            }
            v.y += 36.0;
            let s = lang::percent(self.p.ripple_size * 100.0);
            v.slider(tr("Ripple size"), s, &mut self.p.ripple_size, 0.0, 1.0, 0.05, 0);
        }
    }

    fn keys_panel(&mut self, v: &mut Rows) {
        v.head(tr("Keystrokes"));
        v.toggle(tr("Show keystrokes"), &mut self.p.keys);
        v.ui.enabled = self.p.keys;
        // Typed text is only there when the recording showed the keystrokes.
        if self.src.ev.keys.iter().any(|k| k.text()) {
            v.label(tr("Keys"));
            if let Some(n) = v.seg(tr("Keys"), &[tr("Shortcuts"), tr("All keys")], self.p.keys_all as usize) {
                self.p.keys_all = n == 1;
            }
        }
        let s = lang::percent(self.p.keys_size * 100.0);
        v.slider(tr("Keystroke size"), s, &mut self.p.keys_size, 0.0, 1.0, 0.05, 0);
        v.label(tr("Appearance"));
        if let Some(n) = v.seg(tr("Appearance"), &[tr("Dark"), tr("Light")], self.p.keys_light as usize) {
            self.p.keys_light = n == 1;
        }
        v.label(tr("Position"));
        let names = [tr("Bottom center"), tr("Bottom left"), tr("Bottom right"), tr("Top center")];
        let sel = (self.p.keys_pos as usize).min(3);
        v.ui.name_next(tr("Position"));
        if let Some(n) = v.ui.dropdown(id("keys-pos"), rect(v.l, v.y, v.w, 28.0), names[sel], &names, Some(sel)) {
            self.p.keys_pos = n as u32;
        }
        v.y += 42.0;
        v.ui.enabled = true;
    }

    fn audio_panel(&mut self, v: &mut Rows) {
        v.head(tr("Audio"));
        let mut any = false;
        let Some(t) = self.tracks.get() else {
            return v.note(tr("The sound is loading..."));
        };
        // A video file does not tell what its tracks contain.
        let names = match (self.src.raw, t.mic.is_some()) {
            (true, _) => [tr("Computer audio"), tr("Microphone")],
            (false, true) => [tr("Track 1"), tr("Track 2")],
            (false, false) => [tr("Volume"), ""],
        };
        let tracks = [
            (t.computer.is_some(), names[0], &mut self.p.vol_computer),
            (t.mic.is_some(), names[1], &mut self.p.vol_mic),
        ];
        for (on, name, vol) in tracks {
            if !on {
                continue;
            }
            any = true;
            let mut n = *vol * 100.0;
            let s = if n < 0.5 { tr("Off").to_string() } else { lang::percent(n) };
            if v.slider(name, s, &mut n, 0.0, 200.0, 5.0, 5) {
                *vol = n / 100.0;
            }
        }
        if !any {
            v.note(tr("This recording has no sound."));
        } else if self.gif {
            v.note(tr("A GIF has no sound. Export an MP4 file to keep it."));
        }
    }

    fn camera_panel(&mut self, v: &mut Rows) {
        v.head(tr("Camera"));
        v.toggle(tr("Show camera"), &mut self.p.camera);
        v.ui.enabled = self.p.camera;
        let s = lang::percent(self.p.cam_size * 100.0);
        v.slider(tr("Camera size"), s, &mut self.p.cam_size, 0.0, 1.0, 0.05, 0);
        v.label(tr("Shape"));
        let w = (v.w - 24.0) / 5.0;
        for (n, s) in ["circle", "square", "rounded", "rect", "vertical"].iter().enumerate() {
            let r = rect(v.l + (w + 6.0) * n as f32, v.y, w, 42.0);
            let o = v.ui.interact(idn("cam-shape", n), r);
            let on = self.p.cam_shape == *s;
            let name = [tr("Circle"), tr("Square"), tr("Rounded square"), tr("Wide"), tr("Vertical")][n];
            v.ui.node(o.id, r, Role::Radio, name).on = Some(on);
            let (c, th) = (v.ui.c, v.ui.th);
            v.ui.raised(r, RADIUS, th.ctl.mix(th.ctl_hover, o.h), if on { 0.0 } else { 1.0 });
            if on {
                c.stroke_round(r.inset(1.0), RADIUS - 1.0, 2.0, th.accent);
            }
            let (qw, qh) = [(19.0, 19.0), (19.0, 19.0), (19.0, 19.0), (27.0, 17.0), (17.0, 25.0)][n];
            let q = Rect::centered(r.center(), qw, qh);
            let radius = [9.5, 2.5, 6.0, 4.0, 4.0][n];
            c.stroke_round(q, radius, 1.5, th.text.alpha(v.alpha()));
            if o.clicked && v.ui.enabled {
                self.p.cam_shape = s.to_string();
            }
        }
        v.y += 58.0;
        v.label(tr("Position"));
        let g = rect(v.l, v.y, 102.0, 69.0);
        v.ui.c.fill_round(g, RADIUS, v.ui.th.subtle);
        v.ui.c.hairline_round(g, RADIUS, v.ui.th.ctl_line);
        for i in 0..9u32 {
            let (cx, cy) = (i % 3, i / 3);
            let q = rect(g.l + 3.0 + 32.0 * cx as f32, g.t + 3.0 + 21.0 * cy as f32, 32.0, 21.0);
            let o = v.ui.interact(idn("cam-pos", i as usize), q);
            let on = self.p.cam_pos == (cx, cy);
            v.ui.node(o.id, q, Role::Radio, tr(PLACES[i as usize])).on = Some(on);
            if on {
                v.ui.c.fill_round(q.inset(1.0), RADIUS - 1.0, v.ui.th.accent.alpha(v.alpha()));
            }
            let col = if on { v.ui.th.on_accent } else { v.ui.th.text3.mix(v.ui.th.text, o.h) };
            v.ui.c.fill_round(Rect::centered(q.center(), 10.0, 7.0), 2.0, col.alpha(v.alpha()));
            if o.clicked && v.ui.enabled {
                self.p.cam_pos = (cx, cy);
            }
        }
        v.y += 84.0;
        v.check(tr("Mirror the picture"), &mut self.p.cam_flip);
        v.check(tr("Smaller during a zoom"), &mut self.p.cam_shrink);
        if !self.src.ev.cam_full.is_empty() {
            v.check(tr("Full screen as recorded"), &mut self.p.cam_full);
        }
        v.ui.enabled = true;
    }

    fn blur_panel(&mut self, v: &mut Rows) {
        v.head(tr("Motion Blur"));
        let s = if self.p.blur <= 0.0 { tr("Off").to_string() } else { lang::percent(self.p.blur * 100.0) };
        v.slider(tr("Intensity"), s, &mut self.p.blur, 0.0, 1.0, 0.05, 5);
        v.ui.enabled = self.p.blur > 0.0;
        if self.src.raw {
            v.check(tr("Cursor movement"), &mut self.p.blur_cursor);
        }
        v.check(tr("Zoom and pan"), &mut self.p.blur_view);
        v.ui.enabled = true;
        v.y += 4.0;
        v.note(tr("Motion blur makes fast movements look smooth, as in a film."));
    }

    fn zoom_panel(&mut self, v: &mut Rows, n: usize) {
        v.head(tr("Zoom"));
        let mut k = self.p.zooms[n].level * 100.0;
        if v.slider(tr("Zoom level"), lang::percent(k), &mut k, 110.0, 400.0, 5.0, 0) {
            self.p.zooms[n].level = k / 100.0;
            self.last_level = k / 100.0;
        }
        let same = self.p.zooms.iter().all(|z| z.level == self.p.zooms[n].level);
        v.ui.enabled = !same;
        let r = rect(v.l, v.y - 4.0, v.w, 30.0);
        if v.ui.button(id("zoom-all"), r, tr("Apply Zoom Level to All"), Kind::Normal).clicked && !same {
            for z in &mut self.p.zooms {
                z.level = k / 100.0;
            }
        }
        v.ui.enabled = true;
        v.y += 40.0;
        v.line();
        v.label(tr("Zoom mode"));
        let path = !self.src.ev.path.is_empty();
        let follow = self.p.zooms[n].follow && path;
        if let Some(i) = v.seg(tr("Zoom mode"), &[tr("Follow Cursor"), tr("Manual")], !follow as usize) {
            if i == 0 && !path {
                toast::show("info", tr("No cursor data"), tr("This video contains no cursor positions."));
            } else {
                self.p.zooms[n].follow = i == 0;
            }
        }
        if !follow {
            // A small picture with the visible part of the zoom.
            let pl = scene::placement(&self.src, &self.p);
            let m = rect(v.l, v.y, v.w, 150.0).fit(pl.w, pl.h);
            let m = m.offset(0.0, v.y - m.t);
            let c = v.ui.c;
            let k = m.w() / pl.w;
            c.clip_round(m, 6.0, || {
                self.p.bg.draw_fill(c, m, Some(&self.src.first));
                let z = &self.p.zooms[n];
                let mid = (z.a + z.b) / 2.0;
                let at = |t: &Rect| rect(m.l + t.l * k, m.t + t.t * k, t.w() * k, t.h() * k);
                let img = self.thumbs.get(mid, 1.0).unwrap_or(self.src.first.clone());
                c.clip(at(&pl.content), || c.image(&img, at(&scene::picture(&self.src, &self.motion, &pl, mid)), 1.0));
            });
            let o = v.ui.interact(id("zoom-map"), m);
            let z = &mut self.p.zooms[n];
            let (w, h) = (m.w() / z.level, m.h() / z.level);
            if o.held {
                let q = v.ui.i.mouse;
                let x = q.x.clamp(m.l + w / 2.0, m.r - w / 2.0);
                let y = q.y.clamp(m.t + h / 2.0, m.b - h / 2.0);
                z.at = ((x - m.l) / m.w(), (y - m.t) / m.h());
            }
            let q = Rect::centered(pt(m.l + z.at.0 * m.w(), m.t + z.at.1 * m.h()), w, h).clamp_into(&m);
            let dim = rgba(0, 0.5);
            c.fill(Rect { b: q.t, ..m }, dim);
            c.fill(Rect { t: q.b, ..m }, dim);
            c.fill(Rect { l: m.l, r: q.l, ..q }, dim);
            c.fill(Rect { l: q.r, r: m.r, ..q }, dim);
            c.stroke_round(q, 3.0, 2.0, v.ui.th.accent);
            if o.hover || o.held {
                v.ui.cursor = Cursor::Move;
            }
            v.y += m.h() + 16.0;
        }
        v.line();
        v.label(tr("Animation speed"));
        if let Some(i) = v.seg(tr("Animation speed"), &[tr("Slow"), tr("Normal"), tr("Fast")], self.p.zoom_speed.min(2) as usize) {
            self.p.zoom_speed = i as u32;
        }
        v.line();
        if v.ui.button_icon(id("zoom-del"), rect(v.l, v.y, v.w, 30.0), tr("Delete Zoom"), Some("trash-2"), Kind::Normal).clicked {
            self.delete_selection();
        }
        v.y += 40.0;
    }

    // --- Preview ---

    fn preview(&mut self, ui: &mut Ui, r: Rect) {
        let c = ui.c;
        let th = ui.th;
        c.fill(r, if self.big { rgb(0x0b0b0d) } else { th.canvas });
        // The zooms move in the time of the finished video.
        let key = |a: &Project, b: &Project| {
            a.zooms == b.zooms && (a.zooms.is_empty() || a.clips == b.clips) && a.cursor_smooth == b.cursor_smooth && a.zoom_speed == b.zoom_speed && a.bg == b.bg
        };
        if !key(&self.p, &self.motion_for) {
            self.motion = scene::motion(&self.src, &self.p);
            self.motion_for = self.p.clone();
        }
        let pl = scene::placement(&self.src, &self.p);
        // The symbol for the large preview has its place beside the picture.
        let area = if self.big { r } else { r.inset2(50.0, 20.0) };
        let mut out = area.fit(pl.w, pl.h);
        // A small video does not grow to a blurred picture.
        let k = out.w() * c.px_scale() / pl.w;
        if k > 2.0 {
            out = Rect::centered(out.center(), out.w() * 2.0 / k, out.h() * 2.0 / k);
        }
        let s = c.px_scale();
        let out = out.scale(s).round().scale(1.0 / s);
        if !self.big {
            c.shadow(out, 2.0, 28.0, 8.0, rgba(0, if th.dark { 0.45 } else { 0.22 }));
        }
        let t = self.p.source(self.player.pos()).1;
        let (a, b) = self.player.frames();
        let ready = a.is_some();
        let pics = Pics { screen: self.shown.0.get(c, a), camera: self.shown.1.get(c, b) };
        let sc = Scene { src: &self.src, p: &self.p, motion: &self.motion, steps: 6, fine: false };
        sc.draw(c, out, t, &pics);
        if self.player.failed.load(Ordering::Relaxed) {
            c.fill(out, rgba(0, 0.7));
            c.text(tr("This video cannot be shown."), out, &ts(14.0, Color::WHITE).center());
        } else if !ready {
            ui.animating = true;
        }

        let ex = rect(r.r - 42.0, r.t + 10.0, 32.0, 30.0);
        let (icon, tip) = if self.big { ("minimize-2", tr("Show the Tools\tF")) } else { ("maximize-2", tr("Large Preview\tF")) };
        if self.big {
            // The button can be above a light picture.
            c.fill_round(ex, RADIUS, rgba(0x202020, 0.78));
        }
        if ui.icon_button(id("expand"), ex, ib(icon, tip).size(15.0)).clicked {
            self.big = !self.big;
        }
        // The camera picture moves to the nearest of nine places.
        if self.p.camera && self.src.camera.is_some() {
            let cam = scene::camera_rect(&self.p, out, self.motion.view(t).zoom);
            let o = ui.interact_below(id("camera-drag"), cam);
            if o.h > 0.01 {
                c.stroke_round(cam.inset(-3.0), 8.0, 1.5, th.accent.alpha(o.h));
            }
            if o.hover || o.held {
                ui.cursor = Cursor::Move;
            }
            self.cam_drag = o.held && (self.cam_drag || ui.drag_total().len() > 4.0);
            if self.cam_drag {
                let f = |v: f32, a: f32, b: f32| (((v - a) / (b - a) * 3.0).floor().clamp(0.0, 2.0)) as u32;
                self.p.cam_pos = (f(ui.i.mouse.x, out.l, out.r), f(ui.i.mouse.y, out.t, out.b));
            }
        }
        let o = ui.interact_below(id("preview"), out);
        if o.clicked && ui.drag_total().len() < 4.0 {
            self.toggle_play();
        }
        if ui.interact_below(id("preview-back"), r).pressed {
            self.sel = Sel::None;
        }
    }

    fn toggle_play(&mut self) {
        if self.player.playing() {
            self.player.pause();
        } else {
            self.player.play();
        }
    }

    fn transport(&mut self, ui: &mut Ui, r: Rect) {
        let th = ui.th;
        ui.c.fill(r, if self.big { rgb(0x0b0b0d) } else { th.canvas });
        let cy = r.center().y - 2.0;
        let secs = self.p.secs();
        let pos = self.player.pos();
        let st = ts(14.0, th.text).w(600);
        // The player is at the start of a frame, which can be a little before the full second.
        let now = util::clock(pos + 0.02);
        let w = ui.c.measure(&now, &st, 0.0).0;
        ui.c.text(&now, rect(r.l + 22.0, r.t - 2.0, w + 4.0, r.h()), &st);
        let rest = format!("/ {}", util::clock(secs + 0.02));
        ui.c.text(&rest, rect(r.l + 22.0 + w + 6.0, r.t - 2.0, 90.0, r.h()), &ts(14.0, th.text2));

        let m = r.center().x;
        if ui.icon_button(id("to-start"), Rect::centered(pt(m - 48.0, cy), 36.0, 32.0), ib("skip-back", tr("Go to Start\tHome")).size(17.0)).clicked {
            self.player.seek(0.0);
        }
        let playing = self.player.playing();
        let pr = Rect::centered(pt(m, cy), 42.0, 38.0);
        let o = ui.interact(id("play"), pr);
        ui.c.fill_round(pr, RADIUS, th.subtle.alpha(o.h).mix(th.subtle_press, o.p));
        ui.c.icon(if playing { "f-pause" } else { "f-play" }, pr, 23.0 * (1.0 - 0.08 * o.p), th.text);
        ui.tooltip(&o, pr, if playing { tr("Pause\tSpace") } else { tr("Play\tSpace") });
        if o.clicked {
            self.toggle_play();
        }
        if ui.icon_button(id("to-end"), Rect::centered(pt(m + 48.0, cy), 36.0, 32.0), ib("skip-forward", tr("Go to End\tEnd")).size(17.0)).clicked {
            self.player.seek(secs);
        }
        if self.big {
            // A position bar replaces the timeline.
            let b = rect(r.l + 22.0, r.t - 5.0, r.w() - 44.0, 14.0);
            let o = ui.interact(id("seek"), b);
            let h = 3.0 + 2.0 * o.h.max(o.p);
            let q = Rect::centered(b.center(), b.w(), h);
            let k = (pos / secs.max(0.01)) as f32;
            ui.c.fill_round(q, h / 2.0, rgba(0xffffff, 0.2));
            ui.c.fill_round(Rect { r: q.l + q.w() * k, ..q }, h / 2.0, rgb(0xff453a));
            ui.c.circle(pt(q.l + q.w() * k, q.center().y), 4.0 + 3.0 * o.h.max(o.p), Color::WHITE);
            let mut at = pos as f32;
            if ui.slider_keys(id("seek"), b, tr("Position"), &mut at, 0.0, secs as f32) {
                self.player.seek(at as f64);
            }
            if o.held {
                self.player.seek(((ui.i.mouse.x - b.l) / b.w()).clamp(0.0, 1.0) as f64 * secs);
            }
            return;
        }
        let x = r.r - 22.0;
        if ui.icon_button(id("tl-plus"), rect(x - 26.0, cy - 13.0, 26.0, 26.0), ib("plus", tr("Enlarge the Timeline")).size(14.0)).clicked {
            self.tl_zoom = (self.tl_zoom + 0.15).min(1.0);
        }
        let sr = rect(x - 26.0 - 6.0 - 96.0, cy - 12.0, 96.0, 24.0);
        ui.name_next(tr("Timeline zoom"));
        ui.slider(id("tl-zoom"), sr, &mut self.tl_zoom, 0.0, 1.0, 0.0);
        if ui.icon_button(id("tl-minus"), rect(sr.l - 32.0, cy - 13.0, 26.0, 26.0), ib("minus", tr("Reduce the Timeline")).size(14.0)).clicked {
            self.tl_zoom = (self.tl_zoom - 0.15).max(0.0);
        }
    }

    // --- Popovers ---

    fn export_menu(&mut self, ui: &mut Ui) {
        let f = self.format();
        let (w, h) = (316.0, 338.0);
        let r = rect(ui.size.r - w - 14.0, BAR + 6.0, w, h);
        let anchor = rect(ui.size.r - 300.0, 0.0, 300.0, BAR);
        if (ui.pressed_outside(r) && !anchor.contains(ui.i.mouse)) || ui.key(VK_ESCAPE, "") {
            self.menu = false;
        }
        let t = ui.anim_from(id("export-menu"), 0.0, 1.0, 26.0);
        let r = r.offset(0.0, -6.0 * (1.0 - t));
        ui.popover(r, |ui| {
            ui.block(r);
            panel(ui, r, PANEL_RADIUS);
            let th = ui.th;
            let (l, w) = (r.l + 18.0, r.w() - 36.0);
            let mut y = r.t + 18.0;
            if let Some(n) = ui.segmented(id("exp-format"), rect(l, y, w, 30.0), &["MP4", "GIF"], f.gif as usize) {
                self.gif = n == 1;
                settings::update(|s| s.exp_gif = n == 1);
            }
            y += 46.0;
            let label = |ui: &mut Ui, y: f32, s: &str| ui.c.text(s, rect(l, y, 110.0, 28.0), &ts(14.0, th.text));

            label(ui, y, tr("Resolution"));
            let pl = scene::placement(&self.src, &self.p);
            let side = pl.w.min(pl.h) as u32;
            let sizes: Vec<(String, u32)> = [("4K", 2160), ("1440p", 1440), ("1080p", 1080), ("720p", 720), ("480p", 480), ("360p", 360)]
                .iter()
                .filter(|s| s.1 < side)
                .map(|s| (s.0.to_string(), s.1))
                .collect();
            let mut all = vec![(tr("Original").to_string(), 0)];
            all.extend(sizes);
            let names: Vec<&str> = all.iter().map(|s| s.0.as_str()).collect();
            let sel = all.iter().position(|s| s.1 == f.height).unwrap_or(0);
            ui.name_next(tr("Resolution"));
            if let Some(n) = ui.dropdown(id("exp-size"), rect(l + 110.0, y, w - 110.0, 28.0), names[sel], &names, Some(sel)) {
                let v = all[n].1;
                settings::update(|s| if f.gif { s.exp_gif_height = v } else { s.exp_height = v });
            }
            y += 40.0;

            label(ui, y, tr("Frame rate"));
            let list: &[u32] = match f.gif {
                true => &crate::record::GIF_RATES,
                false if self.src.fps > 90.0 && export::fast(&self.src, &self.p, f.height) => &[120, 60, 30, 24],
                false => &[60, 30, 24],
            };
            let names: Vec<String> = list.iter().map(|n| format!("{n} FPS")).collect();
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let sel = list.iter().position(|n| *n == f.fps);
            let now = format!("{} FPS", f.fps);
            ui.name_next(tr("Frame rate"));
            if let Some(n) = ui.dropdown(id("exp-fps"), rect(l + 110.0, y, w - 110.0, 28.0), &now, &names, sel) {
                let v = list[n];
                settings::update(|s| if f.gif { s.gif_fps = v } else { s.exp_fps = v });
            }
            y += 40.0;

            label(ui, y, tr("Quality"));
            let mut q = f.quality as f32;
            ui.name_next(tr("Quality"));
            if ui.slider_ticks(id("exp-quality"), rect(l + 110.0, y + 2.0, w - 110.0, 24.0), &mut q, 30.0, 95.0, 1.0, 5) {
                settings::update(|s| if f.gif { s.gif_quality = q / 100.0 } else { s.exp_quality = q as u32 });
            }
            let st = ts(12.0, th.text3);
            let ends = rect(l + 110.0, y + 26.0, w - 110.0, 16.0);
            ui.c.text(tr("Small file"), ends, &st);
            ui.c.text(tr("Best picture"), ends, &st.right());
            y += 56.0;

            ui.c.fill(rect(l, y, w, 1.0), th.line);
            y += 12.0;
            let (ow, oh) = output_size(&self.src, &self.p, &f);
            let mut s = format!("{ow} \u{d7} {oh}  \u{b7}  {}", util::clock(self.p.secs()));
            s += "  \u{b7}  ";
            s += &self.size(ui, f).map_or("\u{2026}".into(), |b| trf!("about {0}", util::human_size(b)));
            ui.c.text(&s, rect(l, y, w, 20.0), &ts(12.0, th.text2).center());
            y += 34.0;

            let b = (w - 8.0) / 2.0;
            if ui.button_icon(id("exp-as"), rect(l, y, b, 32.0), tr("Save as..."), Some("folder"), Kind::Normal).clicked || ui.key_ch('S', "cs") {
                self.save_as(ui);
            }
            if ui.button_icon(id("exp-copy"), rect(l + b + 8.0, y, b, 32.0), tr("Copy"), Some("copy"), Kind::Normal).clicked {
                self.export(ui, Then::Copy);
            }
            y += 40.0;
            let o = ui.button(id("exp-go"), rect(l, y, w, 32.0), tr("Export"), Kind::Primary);
            ui.tooltip(&o, rect(l, y, w, 34.0), tr("Update the recording and show it as a card\tCtrl+S"));
            if o.clicked || (ui.key(VK_RETURN, "") && ui.m.focus.is_none()) {
                self.export(ui, Then::Card);
            }
        });
        if !self.menu {
            ui.anim_set(id("export-menu"), 0.0);
            self.sizing = None;
        }
    }

    /// The size of the finished file. A thread measures it with parts of the video.
    fn size(&mut self, ui: &mut Ui, f: Format) -> Option<u64> {
        if self.sizing.as_ref().is_none_or(|s| s.format != f || s.p != self.p) {
            self.sizing = Some(Sizing { format: f, p: self.p.clone(), from: ui.now, job: None });
        }
        let s = self.sizing.as_mut()?;
        if s.job.is_none() {
            // A slider changes the format many times before it stops.
            ui.animating = true;
            if let Some(t) = self.tracks.get().filter(|_| ui.now - s.from > 0.2) {
                s.job = Some(measure(self.src.clone(), s.p.clone(), t, f, ui.win));
            }
        }
        s.job.as_ref().map(|j| j.bytes.load(Ordering::Relaxed)).filter(|n| *n > 0)
    }

    fn job_sheet(&mut self, ui: &mut Ui) {
        let Some(job) = self.job.clone() else { return };
        let full = ui.size;
        let v = job.progress();
        ui.animating = true;
        let t = ui.anim_from(id("job"), 0.0, 1.0, 18.0);
        ui.popover(full, |ui| {
            ui.block(full);
            ui.c.fill(full, rgba(0, 0.45 * t));
            let r = Rect::centered(full.center(), 360.0, 146.0).offset(0.0, -10.0 * (1.0 - t));
            panel(ui, r, PANEL_RADIUS);
            let th = ui.th;
            let title = if self.gif { tr("Exporting GIF...") } else { tr("Exporting video...") };
            let h = rect(r.l + 22.0, r.t + 20.0, r.w() - 44.0, 24.0);
            ui.c.text(title, h, &ts(16.0, th.text).w(600));
            ui.c.text(&lang::percent(v * 100.0), h, &ts(14.0, th.text2).right());
            let b = rect(r.l + 22.0, r.t + 58.0, r.w() - 44.0, 6.0);
            ui.c.fill_round(b, 3.0, th.track);
            let w = ui.anim_from(id("job-bar"), 0.0, v, 14.0);
            ui.c.fill_round(Rect { r: b.l + (b.w() * w).max(6.0), ..b }, 3.0, th.accent);
            let [cancel] = ui.dialog_buttons(r.r - 22.0, r.b - 50.0, [tr("Cancel")]);
            if ui.button(id("job-cancel"), cancel, tr("Cancel"), Kind::Normal).clicked || ui.key(VK_ESCAPE, "") {
                job.cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    fn confirm_sheet(&mut self, ui: &mut Ui) {
        let full = ui.size;
        let t = ui.anim_from(id("sheet"), 0.0, 1.0, 18.0);
        ui.popover(full, |ui| {
            ui.block(full);
            ui.c.fill(full, rgba(0, 0.4 * t));
            let r = Rect::centered(full.center(), 404.0, 172.0).offset(0.0, -12.0 * (1.0 - t));
            panel(ui, r, PANEL_RADIUS);
            ui.c.text(tr("Export the changes?"), rect(r.l + 22.0, r.t + 20.0, 320.0, 24.0), &ts(16.0, ui.th.text).w(600));
            let msg = tr("Glint keeps your edits. But the video file does not contain them before you export it.");
            ui.c.text(msg, rect(r.l + 22.0, r.t + 50.0, r.w() - 44.0, 40.0), &ts(14.0, ui.th.text2).wrap().top());
            let y = r.b - 50.0;
            let [save, cancel] = ui.dialog_buttons(r.r - 22.0, y, [tr("Export"), tr("Cancel")]);
            if ui.button(id("sheet-save"), save, tr("Export"), Kind::Primary).clicked || ui.key(VK_RETURN, "") {
                self.confirm = false;
                self.export(ui, Then::Card);
            }
            if ui.button(id("sheet-cancel"), cancel, tr("Cancel"), Kind::Normal).clicked || ui.key(VK_ESCAPE, "") {
                self.confirm = false;
            }
            if ui.button(id("sheet-later"), rect(r.l + 22.0, y, ui.button_width(tr("Not Now")).max(90.0), 32.0), tr("Not Now"), Kind::Normal).clicked {
                self.leave = true;
                ui.close = true;
            }
        });
        if !self.confirm {
            ui.anim_set(id("sheet"), 0.0);
        }
    }

    // --- Keyboard ---

    fn keyboard(&mut self, ui: &mut Ui) {
        if ui.key_ch('Z', "c") {
            self.step_history(true);
        }
        if ui.key_ch('Y', "c") || ui.key_ch('Z', "cs") {
            self.step_history(false);
        }
        if ui.key_ch('S', "c") {
            self.export(ui, Then::Card);
        }
        if ui.key_ch('S', "cs") {
            self.save_as(ui);
        }
        if ui.m.focus.is_some() || self.menu {
            return;
        }
        if ui.key_ch('C', "c") {
            self.export(ui, Then::Copy);
        }
        if ui.key(VK_SPACE, "") {
            self.toggle_play();
        }
        if ui.key_ch('S', "") || ui.key_ch('C', "") {
            self.split();
        }
        if ui.key_ch('Z', "") {
            self.zoom_here();
        }
        if ui.key_ch('F', "") {
            self.big = !self.big;
        }
        let frame = 1.0 / self.src.fps.max(1.0);
        for (vk, dir) in [(VK_LEFT, -1.0), (VK_RIGHT, 1.0)] {
            for (mods, step) in [("", frame), ("s", 1.0)] {
                if ui.key(vk, mods) {
                    self.player.pause();
                    self.player.seek(self.player.pos() + dir * step);
                }
            }
        }
        if ui.key_ch('W', "c") {
            let h = ui.win;
            ui.defer(move || window::ask_to_close(h));
        }
        if ui.key(VK_HOME, "") {
            self.player.seek(0.0);
        }
        if ui.key(VK_END, "") {
            self.player.seek(self.p.secs());
        }
        if ui.key(VK_ESCAPE, "") {
            if self.big {
                self.big = false;
            } else {
                self.sel = Sel::None;
                self.color = None;
            }
        }
    }
}

impl View for Studio {
    fn event(&mut self, _w: &Win, e: Event) -> bool {
        match e {
            Event::Close => {
                if let Some(j) = &self.job {
                    j.cancel.store(true, Ordering::Relaxed);
                    return true;
                }
                if self.edited() && !self.leave && !self.confirm {
                    self.player.pause();
                    self.menu = false;
                    self.confirm = true;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        ui.c.clear(ui.th.canvas);
        if let Some(t) = self.pending.take() {
            self.export(ui, t);
        }
        if self.job.is_none() && !self.confirm {
            self.keyboard(ui);
            self.timeline_menus(ui);
        }
        let size = ui.size;
        let k = 1.0 - ui.anim(id("big"), if self.big { 1.0 } else { 0.0 }, 16.0);
        let left = ((RAIL + PANEL) * k).round();
        let tl = Rect { t: size.b - (timeline::HEIGHT * k).round(), ..size };
        let tr = Rect { l: left, t: tl.t - TRANSPORT, r: size.r, b: tl.t };
        let view = Rect { l: left, t: BAR, r: size.r, b: tr.t };
        // The large preview is always dark.
        let th = ui.th;
        if self.big {
            ui.th = theme::dark();
        }
        ui.clipped(view, |ui| self.preview(ui, view));
        self.transport(ui, tr);
        ui.th = th;
        if k > 0.0 {
            let x = left - RAIL - PANEL;
            let rail = Rect { l: x, t: BAR, r: x + RAIL, b: tl.t };
            self.rail(ui, rail);
            self.panel(ui, Rect { l: rail.r, r: rail.r + PANEL, ..rail });
            let t = Rect { b: tl.t + timeline::HEIGHT, ..tl };
            ui.clipped(t, |ui| self.timeline(ui, t));
        }
        self.toolbar(ui);
        if self.menu {
            self.export_menu(ui);
        }
        if self.job.is_some() {
            self.job_sheet(ui);
        }
        if self.confirm {
            self.confirm_sheet(ui);
        }
        self.track(ui);
        self.player.set_project(&self.p);
        ui.animating |= self.player.playing();
    }
}
