//! The annotation window: tool bar, side bar, bottom bar and all commands.

use super::crop::Crop;
use super::doc::*;
use super::picker::{panel, ColorPop, Pick};
use super::render::{self, *};
use super::side::{self, Side};
use super::stage::{line_at, text_bars};
use super::{background, project};
use crate::gfx::*;
use crate::history::{self, Entry, Media};
use crate::lang::{self, en, tr};
use crate::shot::SendBox;
use crate::ui::window::{self, caption_buttons, Event, Opts, View, Win};
use crate::ui::*;
use crate::{app, clipboard, cloud, files, ocr, pin, quick, settings, share, shot, toast, util};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const BAR: f32 = 52.0;
pub const FOOT: f32 = 50.0;
/// The width of the widest set of option chips beside the tools.
const CHIPS: f32 = 188.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Rect,
    RectFill,
    Ellipse,
    Line,
    Arrow,
    Text,
    Redact,
    Spotlight,
    Counter,
    Pencil,
    Highlight,
}
pub struct ToolInfo {
    pub tool: Tool,
    pub name: &'static str,
    pub icon: &'static str,
}
const fn ti(tool: Tool, name: &'static str, icon: &'static str) -> ToolInfo {
    ToolInfo { tool, name, icon }
}
pub const TOOLS: [ToolInfo; 12] = [
    ti(Tool::Select, "select", "f-cursor"),
    ti(Tool::Rect, "rect", "square"),
    ti(Tool::RectFill, "rect-fill", "f-square"),
    ti(Tool::Ellipse, "ellipse", "circle"),
    ti(Tool::Line, "line", "slash"),
    ti(Tool::Arrow, "arrow", "arrow-down-left"),
    ti(Tool::Text, "text", "f-text"),
    ti(Tool::Redact, "redact", "f-pixelate"),
    ti(Tool::Spotlight, "spotlight", "f-spotlight"),
    ti(Tool::Counter, "counter", "f-counter"),
    ti(Tool::Pencil, "pencil", "pencil"),
    ti(Tool::Highlight, "highlight", "f-highlighter"),
];

/// The editor functions with a one-letter shortcut: name, label and default letter.
pub const TOOL_KEYS: [(&str, &str, char); 15] = [
    ("select", en("Select"), 'V'),
    ("rect", en("Rectangle"), 'R'),
    ("rect-fill", en("Filled Rectangle"), 'F'),
    ("ellipse", en("Ellipse"), 'E'),
    ("line", en("Line"), 'L'),
    ("arrow", en("Arrow"), 'A'),
    ("text", en("Text"), 'T'),
    ("redact", en("Pixelate / Blur"), 'X'),
    ("spotlight", en("Spotlight"), 'S'),
    ("counter", en("Counter"), 'N'),
    ("pencil", en("Pencil"), 'P'),
    ("highlight", en("Highlighter"), 'H'),
    ("crop", en("Crop and Resize"), 'C'),
    ("add-image", en("Add Image"), 'I'),
    ("background", en("Background"), 'B'),
];
/// The letter of an editor function. The settings contain only the letters that the user changed.
pub fn tool_key(s: &settings::Settings, name: &str) -> Option<char> {
    match s.tool_keys.get(name) {
        Some(k) => k.chars().next(),
        None => TOOL_KEYS.iter().find(|t| t.0 == name).map(|t| t.2),
    }
}
/// The label of an editor function with its letter, for a tooltip.
fn tool_tip(name: &str) -> String {
    let label = TOOL_KEYS.iter().find(|t| t.0 == name).map_or("", |t| tr(t.1));
    tool_key(&settings::get(), name).map_or(label.to_string(), |k| format!("{label}\t{k}"))
}

/// Stroke widths in units of the original screen.
pub const WIDTHS: [f32; 6] = [2.0, 3.0, 4.0, 6.0, 9.0, 14.0];
const TEXT_SIZES: [f32; 12] = [12.0, 14.0, 16.0, 20.0, 24.0, 28.0, 36.0, 48.0, 64.0, 80.0, 96.0, 128.0];
const ZOOMS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0];

pub enum Gesture {
    None,
    Draw { id: Option<u32>, from: Pt },
    Move { from: Pt, objs: Vec<Obj>, moved: bool, dup: bool },
    Handle { h: Handle, obj: Obj },
    Marquee { from: Pt, keep: Vec<u32> },
    Pan { pan: Pt },
    /// Highlights text from the start position to the pointer.
    Smart { id: u32, from: Pt },
}

pub enum Pop {
    None,
    Color(ColorPop),
    Width,
    Style,
    Size(String, String),
    Emoji,
}

pub struct Editor {
    pub st: State,
    last: State,
    undo: Vec<State>,
    redo: Vec<State>,
    saved: State,
    pub entry: Entry,
    /// The file that the user opened from outside the history.
    origin: Option<PathBuf>,
    pub tool: Tool,
    pub sel: Vec<u32>,
    pub edit: Option<u32>,
    /// Screen pixels for each image pixel.
    pub zoom: f32,
    pub fit: bool,
    /// The output position in the center of the view.
    pub pan: Pt,
    pub gesture: Gesture,
    pub crop: Option<Crop>,
    pub side: Option<Side>,
    pub pop: Pop,
    pub lines: Option<Vec<ocr::Line>>,
    /// The picture that the text lines come from.
    lines_for: u64,
    /// Strokes of the highlighter that started before the text lines were available.
    pub early: Vec<u32>,
    pub drop_at: Option<Pt>,
    confirm: bool,
    anchors: [Rect; 4],
    pub paste_shift: f32,
    /// Texts with a new content or font. They must stay inside the picture.
    pub refit: Vec<u32>,
    /// The image itself is not stored yet.
    fresh: bool,
}

thread_local! {
    /// Objects that the user copied, with their pictures.
    /// Copied objects, and the state of the clipboard at that moment.
    static COPIED: RefCell<(u32, Vec<(Obj, Option<Image>)>)> = const { RefCell::new((0, vec![])) };
}

pub fn open_state(st: State, entry: Entry, origin: Option<PathBuf>, dirty: bool) {
    let m = window::monitor_at(window::cursor_pos());
    let s = m.scale;
    let cfg = settings::get();
    let side_w = if cfg.bg_open { side::WIDTH } else { 0.0 };
    let (ow, oh) = st.output_size();
    let (cw, ch) = (ow as f32 / s + 84.0 + side_w, oh as f32 / s + BAR + FOOT + 84.0);
    let (mw, mh) = (m.work.w() / s, m.work.h() / s);
    let (min_w, min_h) = (1130.0f32.min(mw - 20.0), 560.0f32.min(mh - 20.0));
    let w = cw.clamp(min_w, (mw * 0.9).max(min_w)) * s;
    let h = ch.clamp(min_h, (mh * 0.9).max(min_h)) * s;
    let r = Rect::centered(m.work.center(), w, h);
    let cascade = window::all().iter().filter(|w| w.is::<Editor>()).count() as f32 * 28.0 * s;
    let r = r.offset(cascade, cascade).clamp_into(&m.work).round();
    let side = cfg.bg_open.then(|| Side::new(false));
    let tool = TOOLS.iter().find(|t| t.name == cfg.tool).map_or(Tool::Arrow, |t| t.tool);
    let ed = Editor {
        last: st.clone(),
        saved: st.clone(),
        st,
        undo: vec![],
        redo: vec![],
        entry,
        origin,
        tool,
        sel: vec![],
        edit: None,
        zoom: 1.0,
        fit: true,
        pan: Pt::default(),
        gesture: Gesture::None,
        crop: None,
        side,
        pop: Pop::None,
        lines: None,
        lines_for: 0,
        early: vec![],
        drop_at: None,
        confirm: false,
        anchors: [Rect::EMPTY; 4],
        paste_shift: 0.0,
        refit: vec![],
        fresh: dirty,
    };
    let o = Opts { min: (1000, 460), topmost: cfg.annotate_top, ..Opts::app(tr("Annotate - Glint"), r) };
    if let Err(e) = window::open(o, Box::new(ed)) {
        crate::log!("annotation window: {e}");
    }
}

/// Finds the open editor for a history entry.
pub fn find_open(id: &str) -> Option<Win> {
    window::all().into_iter().find(|w| w.is::<Editor>() && w.with::<Editor, _>(|e| e.entry.id == id).unwrap_or(false))
}

/// Shows the question about changes in the first editor that has some. The result is false
/// when no editor has changes.
pub fn ask_next() -> bool {
    let changed = |w: &Win| {
        let test = |e: &mut Editor| {
            e.end_edit();
            e.dirty()
        };
        w.with::<Editor, _>(test).unwrap_or(false)
    };
    let Some(w) = window::all().into_iter().find(changed) else { return false };
    w.show();
    window::ask_to_close(w.hwnd.0 as isize);
    true
}
/// Stores the changes of all open editors without a question.
pub fn keep_all() {
    for w in window::all() {
        w.with::<Editor, _>(|e| e.keep());
    }
}
/// Uses the new file name after the user gave the capture another name.
pub fn renamed(new: &Entry) {
    if let Some(w) = find_open(&new.id) {
        w.with::<Editor, _>(|e| (e.entry.file, e.entry.saved) = (new.file.clone(), new.saved.clone()));
    }
}

/// Copies the stored picture of an entry to the clipboard. Another app can block the clipboard.
fn put_image(e: &Entry, img: &Image) -> bool {
    let png = if e.file.ends_with(".png") { std::fs::read(e.path()).ok() } else { None };
    let ok = clipboard::copy_image(img, png, Some(&e.path()));
    if !ok {
        toast::error(tr("The clipboard is in use"), tr("Another app blocks the clipboard. The changes are stored in the history."));
    }
    ok
}

impl Editor {
    /// The tool whose options are visible: that of the selected object, or the active one.
    pub fn kind(&self) -> Tool {
        let Some(o) = self.sel.first().and_then(|i| self.st.obj(*i)) else { return self.tool };
        match o.shape {
            Shape::Rect { filled: false, .. } => Tool::Rect,
            Shape::Rect { filled: true, .. } => Tool::RectFill,
            Shape::Ellipse { .. } => Tool::Ellipse,
            Shape::Line { .. } => Tool::Line,
            Shape::Arrow { .. } => Tool::Arrow,
            Shape::Text { .. } => Tool::Text,
            Shape::Redact { .. } => Tool::Redact,
            Shape::Spotlight { .. } => Tool::Spotlight,
            Shape::Counter { .. } => Tool::Counter,
            Shape::Pencil { .. } => Tool::Pencil,
            Shape::Highlight { .. } => Tool::Highlight,
            Shape::Picture { .. } => Tool::Select,
        }
    }
    pub fn color(&self) -> Color {
        let kind = self.kind();
        if let Some(o) = self.sel.first().and_then(|i| self.st.obj(*i)) {
            return o.color;
        }
        let s = settings::get();
        match kind {
            Tool::Highlight => s.hl_color,
            Tool::Redact => s.redact_color,
            _ => s.color,
        }
    }
    /// The stroke width for new objects in image pixels.
    pub fn stroke(&self) -> f32 {
        settings::get().stroke * self.st.doc.scale
    }

    pub fn set_tool(&mut self, t: Tool) {
        self.end_edit();
        self.tool = t;
        self.sel.clear();
        self.pop = Pop::None;
        let name = TOOLS.iter().find(|x| x.tool == t).map_or("arrow", |x| x.name);
        settings::update(|s| s.tool = name.into());
        if t == Tool::Highlight {
            self.read_lines();
        }
    }

    /// Finds the text lines for the highlighter in the background.
    fn read_lines(&mut self) {
        if self.lines_for == self.st.base.id || !settings::get().smart_highlight {
            return;
        }
        self.lines_for = self.st.base.id;
        self.lines = None;
        let (img, scale, id) = (self.st.base.clone(), self.st.doc.scale, self.entry.id.clone());
        std::thread::spawn(move || {
            util::com_thread();
            let v = ocr::lines(&img, scale, false);
            let base = img.id;
            app::post(move || {
                if let (Some(w), Ok(v)) = (find_open(&id), v) {
                    w.with::<Editor, _>(|e| {
                        if e.lines_for == base {
                            e.lines = Some(v);
                            e.snap_early();
                        }
                    });
                }
            });
        });
    }

    /// Moves the strokes that started before the text lines were available to the text.
    fn snap_early(&mut self) {
        let Some(lines) = &self.lines else { return };
        let mut early = std::mem::take(&mut self.early);
        // A picture that is already stored does not change.
        early.retain(|i| self.saved.obj(*i).is_none());
        if let Gesture::Draw { id: Some(i), from } = self.gesture {
            if early.contains(&i) && line_at(lines, from).is_some() {
                self.gesture = Gesture::Smart { id: i, from };
            }
        }
        // The change is a part of the stroke and not a step of its own.
        for st in self.undo.iter_mut().chain(&mut self.redo).chain([&mut self.last, &mut self.st]) {
            if st.base.id != self.lines_for {
                continue;
            }
            for o in st.doc.objs.iter_mut().filter(|o| early.contains(&o.id)) {
                if let Shape::Highlight { pts, bars } = &mut o.shape {
                    let new = text_bars(lines, pts[0], pts[pts.len() - 1]);
                    if bars.is_empty() && !new.is_empty() {
                        pts.truncate(1);
                        *bars = new;
                    }
                }
            }
        }
    }

    pub fn set_color(&mut self, c: Color) {
        let kind = self.kind();
        for id in self.sel.clone() {
            if let Some(o) = self.st.obj_mut(id) {
                o.color = c;
            }
        }
        settings::update(|s| match kind {
            Tool::Highlight => s.hl_color = c,
            Tool::Redact => s.redact_color = c,
            _ => s.color = c,
        });
    }
    /// Sets the stroke width, or the text size, to one of six steps.
    fn set_step(&mut self, n: usize) {
        let k = self.st.doc.scale;
        if self.kind() == Tool::Text {
            self.set_text_size([14.0, 20.0, 28.0, 36.0, 48.0, 64.0][n]);
            return;
        }
        for id in self.sel.clone() {
            if let Some(o) = self.st.obj_mut(id) {
                o.width = WIDTHS[n] * k;
            }
        }
        settings::update(|s| s.stroke = WIDTHS[n]);
    }
    fn set_text_size(&mut self, v: f32) {
        let k = self.st.doc.scale;
        for id in self.sel.clone().into_iter().chain(self.edit) {
            if let Some(Shape::Text { size, .. }) = self.st.obj_mut(id).map(|o| &mut o.shape) {
                *size = v * k;
                self.refit.push(id);
            }
        }
        settings::update(|s| s.text_size = v);
    }
    /// Changes the style of the selection and the default for new objects.
    fn set_style(&mut self, n: u32) {
        // The styles of the first object do not exist for other kinds of objects.
        let first = self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| std::mem::discriminant(&o.shape));
        for id in self.sel.clone().into_iter().chain(self.edit) {
            let Some(o) = self.st.obj_mut(id) else { continue };
            if first.is_some_and(|f| f != std::mem::discriminant(&o.shape)) {
                continue;
            }
            self.refit.push(id);
            match Some(&mut o.shape) {
                Some(Shape::Arrow { style, .. } | Shape::Text { style, .. } | Shape::Counter { style, .. }) => *style = n,
                Some(Shape::Redact { mode, .. }) => *mode = REDACTS[n as usize].0,
                Some(Shape::Spotlight { ellipse, .. }) => *ellipse = n == 1,
                Some(Shape::Rect { filled, .. } | Shape::Ellipse { filled, .. }) => *filled = n == 1,
                _ => {}
            }
        }
        let kind = self.kind();
        settings::update(|s| match kind {
            Tool::Arrow => s.arrow_style = n,
            Tool::Text => s.text_style = n,
            Tool::Counter => s.counter_style = n,
            Tool::Redact => s.redact_mode = n,
            Tool::Spotlight => s.spot_ellipse = n == 1,
            Tool::Ellipse => s.ellipse_fill = n == 1,
            _ => {}
        });
    }
    fn style(&self) -> u32 {
        let s = settings::get();
        match self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| &o.shape) {
            Some(Shape::Arrow { style, .. } | Shape::Text { style, .. } | Shape::Counter { style, .. }) => *style,
            Some(Shape::Redact { mode, .. }) => REDACTS.iter().position(|r| r.0 == *mode).unwrap_or(0) as u32,
            Some(Shape::Spotlight { ellipse, .. }) => *ellipse as u32,
            Some(Shape::Rect { filled, .. } | Shape::Ellipse { filled, .. }) => *filled as u32,
            _ => match self.kind() {
                Tool::Arrow => s.arrow_style,
                Tool::Text => s.text_style,
                Tool::Counter => s.counter_style,
                Tool::Redact => s.redact_mode,
                Tool::Spotlight => s.spot_ellipse as u32,
                Tool::Ellipse => s.ellipse_fill as u32,
                _ => 0,
            },
        }
    }
    fn strength(&self) -> f32 {
        match self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| &o.shape) {
            Some(Shape::Redact { strength, .. }) => *strength,
            _ if self.kind() == Tool::Spotlight => self.st.doc.dim,
            _ => settings::get().redact_strength,
        }
    }
    fn set_strength(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if self.kind() == Tool::Spotlight {
            self.st.doc.dim = v;
            settings::update(|s| s.spotlight_dim = v);
            return;
        }
        for id in self.sel.clone() {
            if let Some(Shape::Redact { strength, .. }) = self.st.obj_mut(id).map(|o| &mut o.shape) {
                *strength = v;
            }
        }
        settings::update(|s| s.redact_strength = v);
    }

    /// Ends the text input. A text without characters is deleted.
    pub fn end_edit(&mut self) {
        if let Some(id) = self.edit.take() {
            let empty = matches!(self.st.obj(id).map(|o| &o.shape), Some(Shape::Text { text, .. }) if text.trim().is_empty());
            if empty {
                self.st.doc.objs.retain(|o| o.id != id);
                self.sel.retain(|s| *s != id);
            }
            if matches!(self.pop, Pop::Emoji) {
                self.pop = Pop::None;
            }
        }
    }

    pub fn dirty(&self) -> bool {
        self.st != self.saved || self.fresh
    }

    fn step_history(&mut self, back: bool) {
        self.end_edit();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.st, s));
            self.last = self.st.clone();
            let st = &self.st;
            self.sel.retain(|i| st.obj(*i).is_some());
        }
    }
    /// Adds an undo step when a change is complete.
    fn track(&mut self, ui: &Ui) {
        let busy = ui.i.down || self.edit.is_some() || !matches!(self.gesture, Gesture::None) || self.crop.is_some();
        if !busy && self.st != self.last {
            self.undo.push(std::mem::replace(&mut self.last, self.st.clone()));
            self.redo.clear();
            if self.undo.len() > 120 {
                self.undo.remove(0);
            }
        }
    }

    // --- Commands ---

    pub fn delete_selection(&mut self) {
        let sel = std::mem::take(&mut self.sel);
        let had_picture = self.st.doc.objs.iter().any(|o| sel.contains(&o.id) && matches!(o.shape, Shape::Picture { .. }));
        self.st.doc.objs.retain(|o| !sel.contains(&o.id));
        if had_picture {
            self.st.fit_area();
        }
    }
    /// Copies objects with their pictures. The new objects are selected.
    fn insert(&mut self, objs: Vec<(Obj, Option<Image>)>, shift: f32) {
        self.sel.clear();
        for (o, img) in objs {
            let mut o = o.moved(pt(shift, shift));
            if let (Shape::Picture { img: slot, .. }, Some(i)) = (&mut o.shape, img) {
                *slot = self.st.pics.iter().position(|p| p.id == i.id).unwrap_or_else(|| {
                    self.st.pics.push(i);
                    self.st.pics.len() - 1
                });
            }
            let clip = o.clip;
            let id = self.st.add(o.shape, o.color, o.width);
            if let Some(o) = self.st.obj_mut(id) {
                o.clip = clip;
            }
            self.sel.push(id);
        }
    }
    fn selected(&self) -> Vec<(Obj, Option<Image>)> {
        let pic = |o: &Obj| if let Shape::Picture { img, .. } = o.shape { self.st.pics.get(img).cloned() } else { None };
        self.st.doc.objs.iter().filter(|o| self.sel.contains(&o.id)).map(|o| (o.clone(), pic(o))).collect()
    }
    fn duplicate(&mut self) {
        let v = self.selected();
        self.insert(v, 14.0 * self.st.doc.scale);
    }
    fn paste(&mut self) {
        // A newer clipboard content from any app has priority over copied objects.
        let (at, own) = COPIED.with(|c| c.borrow().clone());
        if !own.is_empty() && at == clipboard::sequence() {
            self.paste_shift += 14.0 * self.st.doc.scale;
            return self.insert(own, self.paste_shift);
        }
        match clipboard::read_media() {
            Some(clipboard::Pasted::Files(v)) => self.add_files(&v, None),
            Some(clipboard::Pasted::Image(i)) => self.add_picture(i, None),
            None => {
                if let Some(t) = clipboard::read_text().filter(|t| !t.trim().is_empty()) {
                    let s = settings::get();
                    let size = s.text_size * self.st.doc.scale;
                    let a = self.st.doc.area;
                    let wide = t.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * size * 0.5;
                    let shape = Shape::Text {
                        at: a.center() - pt((wide / 2.0).min(a.w() * 0.4), 0.0),
                        text: t.trim().replace("\r\n", "\n"),
                        style: s.text_style,
                        size,
                        wrap: None,
                        limit: None,
                        area: Rect::EMPTY,
                    };
                    let id = self.st.add(shape, s.color, 0.0);
                    self.refit.push(id);
                    self.sel = vec![id];
                }
            }
        }
    }
    /// Adds an image. Without a position it goes below the current image.
    pub fn add_picture(&mut self, img: Image, at: Option<Pt>) {
        self.end_edit();
        let a = self.st.doc.area;
        let id = match at {
            Some(p) if a.inset2(a.w() * 0.14, a.h() * 0.14).contains(p) => self.st.place(img, p),
            Some(p) => {
                let right = (p.x - a.r) / a.w() > (p.y - a.b) / a.h();
                self.st.append(img, !right)
            }
            None => self.st.append(img, true),
        };
        self.tool = Tool::Select;
        self.sel = vec![id];
        self.fit = true;
    }
    pub fn add_files(&mut self, v: &[PathBuf], at: Option<Pt>) {
        for p in v {
            match files::load(p) {
                Ok(i) => self.add_picture(i, at),
                Err(e) => {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                    app::defer(move || toast::error(&trf!("{0} could not be opened", name), &e));
                }
            }
        }
    }
    fn reorder(&mut self, front: bool) {
        let sel = &self.sel;
        let (mut a, mut b): (Vec<Obj>, Vec<Obj>) = self.st.doc.objs.drain(..).partition(|o| sel.contains(&o.id));
        self.st.doc.objs = if front {
            b.append(&mut a);
            b
        } else {
            a.append(&mut b);
            a
        };
    }

    /// Applies a change that a card made to the stored capture. It becomes a step in the
    /// history of the editor, and changes that are not stored yet stay.
    pub fn follow(&mut self, f: impl Fn(&mut State)) {
        self.end_edit();
        self.crop = None;
        let clean = !self.dirty();
        f(&mut self.st);
        if clean {
            self.saved = self.st.clone();
        } else {
            f(&mut self.saved);
        }
    }
    pub fn turn(&mut self, n: usize) {
        self.end_edit();
        match n {
            0 => self.st.turn(3),
            1 => self.st.turn(1),
            2 => self.st.flip(true),
            _ => self.st.flip(false),
        }
    }

    /// Opens or closes the background side bar.
    fn toggle_side(&mut self, ui: &mut Ui) {
        let open = self.side.is_none();
        settings::update(|s| s.bg_open = open);
        if !open {
            self.side = None;
            return;
        }
        let h = ui.win;
        ui.defer(move || {
            let s = Side::new(false);
            if let Some(w) = window::get(h) {
                w.with::<Editor, _>(|e| {
                    e.side = Some(s);
                    e.fit = true;
                });
            }
        });
    }

    // --- Tool bar ---

    fn toolbar(&mut self, ui: &mut Ui) {
        let th = ui.th;
        let bar = rect(0.0, 0.0, ui.size.w(), BAR);
        ui.bar(bar);
        ui.c.fill(rect(0.0, BAR - 1.0, bar.w(), 1.0), th.line);
        ui.caption(bar);
        let cw = caption_buttons(ui, bar);
        let mut right = rect(0.0, 0.0, bar.w() - cw - 10.0, BAR);
        let cy = BAR / 2.0;

        let w = ui.button_width(tr("Done")).max(64.0);
        let done = Rect::centered(right.cut_r(w + 4.0).center(), w, 32.0);
        let o = ui.button(id("done"), done, tr("Done"), Kind::Primary);
        ui.tooltip(&o, done, tr("Save the changes and copy\tCtrl+S"));
        if o.clicked {
            self.finish(ui, true);
        }
        right.cut_r(6.0);
        // The buttons at the left side, the tools and the widest set of option chips.
        let rest = 14.0 + 3.0 * 43.0 + 9.0 + TOOLS.len() as f32 * 28.0 + 4.0 + 14.0 + CHIPS + 12.0;
        let w = ui.button_width(tr("Save as..."));
        // In a narrow window, the button has only a picture.
        let narrow = right.w() - w < rest;
        let w = if narrow { 38.0 } else { w };
        let b = Rect::centered(right.cut_r(w).center(), w, 32.0);
        let o = if narrow {
            ui.name_next(tr("Save as..."));
            ui.icon_button(id("save-as"), b, ib("save", "").bg().size(17.0))
        } else {
            ui.button(id("save-as"), b, tr("Save as..."), Kind::Normal)
        };
        ui.tooltip(&o, b, tr("Save as\tCtrl+Shift+S"));
        if o.clicked {
            self.save_as(ui, ui.i.alt);
        }

        let mut x = 14.0;
        let mut round = |ui: &mut Ui, name: &str, b: IconBtn| {
            let r = rect(x, cy - 16.0, 38.0, 32.0);
            x += 43.0;
            let tip = tool_tip(name);
            ui.name_next(tip.split('\t').next().unwrap_or(name));
            let o = ui.icon_button(id(name), r, b.bg().size(17.0));
            ui.tooltip(&o, r, &tip);
            (o, r)
        };
        if round(ui, "crop", ib("crop", "")).0.clicked {
            self.start_crop();
        }
        let (o, r) = round(ui, "add-image", ib("image-plus", ""));
        if o.clicked {
            self.image_menu(ui, r);
        }
        if round(ui, "background", ib("f-bg", "").on(self.side.is_some())).0.clicked {
            self.toggle_side(ui);
        }
        if let Some(n) = ui.menu_pick(id("add-image")) {
            self.image_menu_pick(ui, n);
        }
        x += 9.0;

        // The tools
        let step = ((right.r - 12.0 - CHIPS - 14.0 - 4.0 - x) / TOOLS.len() as f32).clamp(20.0, 38.0).floor();
        let group = rect(x, cy - 16.0, step * TOOLS.len() as f32 + 4.0, 32.0);
        ui.c.fill_round(group, RADIUS, th.subtle);
        ui.c.hairline_round(group, RADIUS, th.ctl_line);
        let sel = TOOLS.iter().position(|t| t.tool == self.tool).unwrap_or(0);
        let pos = ui.anim(id("tool-pos"), sel as f32, 34.0);
        ui.c.fill_round(rect(group.l + 2.0 + step * pos, group.t + 2.0, step, 28.0), RADIUS, th.accent);
        for (i, t) in TOOLS.iter().enumerate() {
            let r = rect(group.l + 2.0 + step * i as f32, group.t + 2.0, step, 28.0);
            let o = ui.interact(idn("tool", i), r);
            let on = (1.0 - (pos - i as f32).abs()).clamp(0.0, 1.0);
            if o.h > 0.01 && on < 0.5 {
                ui.c.fill_round(r, RADIUS, th.ctl_hover.mix(th.subtle_press, o.p).alpha(o.h));
            }
            if i > 0 {
                let k = 1.0 - (1.0 - (pos - i as f32 + 0.5).abs()).clamp(0.0, 1.0);
                ui.c.fill(rect(r.l - 0.5, cy - 7.0, 1.0, 14.0), th.line.alpha(k));
            }
            let size = match t.tool {
                Tool::Redact | Tool::Spotlight => 16.0,
                _ => 18.0,
            };
            ui.c.icon(t.icon, r, size, th.text.mix(th.on_accent, on));
            let tip = tool_tip(t.name);
            ui.node(o.id, r, Role::Radio, tip.split('\t').next().unwrap_or(t.name)).on = Some(t.tool == self.tool);
            ui.tooltip(&o, r, &tip);
            if o.clicked {
                self.set_tool(t.tool);
            }
        }
        x = group.r + 14.0;
        self.options(ui, x, cy);
    }

    /// The color, width and style menus next to the tools.
    fn options(&mut self, ui: &mut Ui, mut x: f32, cy: f32) {
        let th = ui.th;
        let kind = self.kind();
        let picture = matches!(self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| &o.shape), Some(Shape::Picture { .. }));
        if kind == Tool::Select && self.sel.is_empty() || picture {
            return;
        }
        let mut chip = |ui: &mut Ui, name: &str, w: f32, tip: &str| {
            let r = rect(x, cy - 16.0, w, 32.0);
            x += w + 6.0;
            let o = ui.interact(id(name), r);
            ui.raised(r, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0);
            ui.c.icon("chevron-down", rect(r.r - 19.0, r.t, 12.0, r.h()), 12.0, th.text2);
            ui.tooltip(&o, r, tip);
            // The picture is at the left side of the arrow.
            (o, Rect { r: r.r - 17.0, ..r }, r)
        };
        let style = self.style();
        let has_color = !matches!(kind, Tool::Spotlight) && !(kind == Tool::Redact && style != 3);
        if has_color {
            let c = self.color();
            let (o, r, all) = chip(ui, "opt-color", 50.0, tr("Color"));
            self.anchors[0] = all;
            let at = pt(r.center().x + 1.0, cy);
            ui.c.circle(at, 8.5, c);
            ui.c.stroke_circle(at, 8.0, 1.0, if th.dark { rgba(0xffffff, 0.22) } else { rgba(0, 0.15) });
            if o.pressed {
                self.pop = if matches!(self.pop, Pop::Color(_)) { Pop::None } else { Pop::Color(ColorPop::new(c)) };
            }
        }
        if kind == Tool::Text {
            let k = self.st.doc.scale;
            let size = match self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| &o.shape) {
                Some(Shape::Text { size, .. }) => size / k,
                _ => settings::get().text_size,
            };
            let (o, r, all) = chip(ui, "opt-size", 68.0, tr("Text Size\t1 - 6"));
            ui.c.text(&format!("{size:.0} pt"), Rect { l: r.l + 2.0, ..r }, &ts(14.0, th.text).center());
            if o.pressed {
                let items = TEXT_SIZES.iter().map(|s| MenuItem::new(&format!("{s:.0} pt")).pick((s - size).abs() < 0.6)).collect();
                ui.open_menu(id("opt-size"), all, items, 90.0);
            }
            if let Some(n) = ui.menu_pick(id("opt-size")) {
                self.set_text_size(TEXT_SIZES[n]);
            }
        } else if !matches!(kind, Tool::Redact | Tool::Spotlight | Tool::RectFill) && !(kind == Tool::Ellipse && style == 1) {
            let (o, r, all) = chip(ui, "opt-width", 50.0, tr("Size\t1 - 6"));
            self.anchors[1] = all;
            let k = self.st.doc.scale;
            let w = self.sel.first().and_then(|i| self.st.obj(*i)).map_or(settings::get().stroke, |o| o.width / k);
            let c = pt(r.center().x + 1.0, cy);
            ui.c.line(c + pt(-5.0, 5.0), c + pt(5.0, -5.0), (w * 0.55 + 0.7).clamp(1.4, 6.5), th.text);
            if o.pressed {
                self.pop = if matches!(self.pop, Pop::Width) { Pop::None } else { Pop::Width };
            }
        }
        let tip = match kind {
            Tool::Arrow => tr("Arrow Style"),
            Tool::Text => tr("Text Style"),
            Tool::Redact => tr("Type and Intensity"),
            Tool::Spotlight => tr("Form and Intensity"),
            Tool::Counter => tr("Number Style"),
            Tool::Ellipse => tr("Outline or Filled"),
            _ => "",
        };
        if !tip.is_empty() {
            let (o, r, all) = chip(ui, "opt-style", 50.0, tip);
            self.anchors[2] = all;
            let q = Rect::centered(pt(r.center().x + 1.0, cy), 18.0, 18.0);
            match kind {
                Tool::Arrow => arrow_icon(ui.c, q.inset(1.0), style, th.text, 1.7),
                Tool::Text => {
                    let l = text_look(style);
                    ui.c.text("A", q.inset(-4.0), &ts(16.0, th.text).w(l.weight).font(l.family).center());
                }
                Tool::Redact => ui.c.icon(REDACTS[style as usize % 4].2, q, 16.0, th.text),
                Tool::Spotlight => ui.c.icon(if style == 1 { "circle" } else { "square-rounded" }, q, 15.0, th.text),
                Tool::Ellipse => ui.c.icon(if style == 1 { "f-circle" } else { "circle" }, q, 15.0, th.text),
                _ => {
                    let s = ["123", "ABC", "abc", "I II"][style as usize % 4];
                    ui.c.text(s, q.inset(-6.0), &ts(12.0, th.text).w(600).center());
                }
            }
            if o.pressed {
                self.pop = if matches!(self.pop, Pop::Style) { Pop::None } else { Pop::Style };
            }
        }
        if kind == Tool::Highlight {
            let r = rect(x, cy - 16.0, 36.0, 32.0);
            let on = settings::get().smart_highlight;
            if ui.icon_button(id("smart"), r, ib("scan-text", tr("Snap to Text\tHold Ctrl to draw freely")).bg().on(on)).clicked {
                settings::update(|s| s.smart_highlight = !on);
                self.lines_for = 0;
                self.lines = None;
                self.read_lines();
            }
        }
    }

    fn popovers(&mut self, ui: &mut Ui) {
        let th = ui.th;
        let esc = ui.key(VK_ESCAPE, "");
        let mut pop = std::mem::replace(&mut self.pop, Pop::None);
        let keep = match &mut pop {
            Pop::None => return,
            Pop::Color(p) => {
                let typing = ui.m.focus.is_some() && self.edit.is_none();
                match p.ui(ui, self.anchors[0], self.color()) {
                    Pick::Color(c) => {
                        self.set_color(c);
                        true
                    }
                    Pick::Close => false,
                    Pick::None => !esc || typing,
                }
            }
            Pop::Width => {
                let a = self.anchors[1];
                let r = rect(a.center().x - 26.0, a.b + 6.0, 52.0, 6.0 * 36.0 + 8.0).clamp_into(&ui.size.inset(8.0));
                let k = self.st.doc.scale;
                let cur = self.sel.first().and_then(|i| self.st.obj(*i)).map_or(settings::get().stroke, |o| o.width / k);
                let mut pick = None;
                ui.popover(r, |ui| {
                    ui.block(r);
                    panel(ui, r, PANEL_RADIUS);
                    for (i, w) in WIDTHS.iter().enumerate() {
                        let q = rect(r.l + 4.0, r.t + 4.0 + 36.0 * i as f32, 44.0, 36.0);
                        let o = ui.interact(idn("width", i), q);
                        let on = (cur - w).abs() < 0.4;
                        ui.node(o.id, q, Role::Radio, &trf!("Width {0}", i + 1)).on = Some(on);
                        ui.list_entry(q.inset2(0.0, 1.0), o.h, o.p, on);
                        let c = q.center();
                        ui.c.line(c + pt(-9.0, 0.0), c + pt(9.0, 0.0), (w * 0.85 + 0.3).min(11.0), th.text);
                        if o.clicked {
                            pick = Some(i);
                        }
                    }
                });
                if let Some(n) = pick {
                    self.set_step(n);
                }
                pick.is_none() && !esc && !(ui.pressed_outside(r) && !a.contains(ui.i.mouse))
            }
            Pop::Style => self.style_popover(ui) && !esc,
            Pop::Size(w, h) => {
                let a = self.anchors[3];
                let r = rect(a.center().x - 118.0, a.t - 200.0, 236.0, 190.0).clamp_into(&ui.size.inset(8.0));
                let mut apply = None;
                let area = self.st.doc.area;
                ui.popover(r, |ui| {
                    ui.block(r);
                    panel(ui, r, PANEL_RADIUS);
                    let b = r.inset(16.0);
                    ui.c.text(tr("Resize Image"), rect(b.l, b.t - 2.0, b.w(), 20.0), &ts(14.0, th.text).w(600));
                    let fw = (b.w() - 26.0) / 2.0;
                    let y = b.t + 28.0;
                    let st = ts(14.0, th.text).center();
                    ui.name_next(tr("Width"));
                    let (cw, s1, _) = ui.text_field(id("rw"), rect(b.l, y, fw, 30.0), w, "", Some(st));
                    ui.name_next(tr("Height"));
                    let (ch, s2, _) = ui.text_field(id("rh"), rect(b.r - fw, y, fw, 30.0), h, "", Some(st));
                    ui.c.icon("link", rect(b.l + fw, y, 26.0, 30.0), 13.0, th.text3);
                    let k = area.w() / area.h().max(1.0);
                    if let (true, Ok(v)) = (cw, w.trim().parse::<f32>()) {
                        *h = format!("{:.0}", (v / k).round());
                    }
                    if let (true, Ok(v)) = (ch, h.trim().parse::<f32>()) {
                        *w = format!("{:.0}", (v * k).round());
                    }
                    let y = y + 40.0;
                    let pw = (b.w() - 18.0) / 4.0;
                    for (i, p) in [25, 50, 75, 200].iter().enumerate() {
                        let q = rect(b.l + (pw + 6.0) * i as f32, y, pw, 26.0);
                        if ui.button(idn("pct", i), q, &lang::percent(*p as f32), Kind::Normal).clicked {
                            *w = format!("{:.0}", (area.w() * *p as f32 / 100.0).round());
                            *h = format!("{:.0}", (area.h() * *p as f32 / 100.0).round());
                        }
                    }
                    let ok = ui.button(id("resize-ok"), rect(b.l, b.b - 30.0, b.w(), 30.0), tr("Resize"), Kind::Primary).clicked;
                    if ok || s1 || s2 {
                        let size = |s: &str| s.trim().parse::<f32>().unwrap_or(0.0).round();
                        apply = Some((size(w), size(h)));
                    }
                });
                let fits = |v: f32| (1.0..=20000.0).contains(&v);
                if let Some((w, h)) = apply.filter(|v| fits(v.0) && fits(v.1)) {
                    self.st.resize(w, h);
                    self.fit = true;
                }
                apply.is_none() && !esc && !(ui.pressed_outside(r) && !a.contains(ui.i.mouse))
            }
            Pop::Emoji => {
                let Some(area) = self.edit.and_then(|i| self.st.obj(i)).and_then(|o| o.frame()) else { return };
                let at = self.to_screen(ui, pt(area.center().x, area.t));
                let cols = 10;
                let r = rect(at.x - 166.0, at.y - 40.0 - 212.0, 332.0, 204.0);
                let r = if r.t < BAR + 4.0 { rect(r.l, self.to_screen(ui, area.br()).y + 14.0, r.w(), r.h()) } else { r };
                let r = r.clamp_into(&ui.size.inset(8.0)).round();
                let mut pick = None;
                ui.popover(r, |ui| {
                    ui.block(r);
                    panel(ui, r, PANEL_RADIUS);
                    for (i, e) in EMOJI.iter().enumerate() {
                        let q = rect(r.l + 6.0 + 32.0 * (i % cols) as f32, r.t + 6.0 + 32.0 * (i / cols) as f32, 32.0, 32.0);
                        let o = ui.interact(idn("emoji", i), q);
                        ui.node(o.id, q, Role::Button, e);
                        ui.c.fill_round(q, RADIUS, th.subtle.alpha(o.h));
                        ui.c.text(e, q, &ts(19.0 + 2.0 * o.h, th.text).font("Segoe UI Emoji").center());
                        if o.clicked {
                            pick = Some(*e);
                        }
                    }
                });
                if let Some(e) = pick {
                    self.type_text(ui, e);
                }
                !esc && (!ui.pressed_outside(r) || pick.is_some())
            }
        };
        if keep && matches!(self.pop, Pop::None) {
            self.pop = pop;
        }
        ui.animating |= !keep;
    }

    /// Returns false when the popover must close.
    fn style_popover(&mut self, ui: &mut Ui) -> bool {
        let th = ui.th;
        let kind = self.kind();
        let a = self.anchors[2];
        let cur = self.style();
        let (names, slider): (Vec<&str>, Option<&str>) = match kind {
            Tool::Arrow => (ARROW_STYLES.map(tr).to_vec(), None),
            Tool::Text => (TEXT_STYLES.iter().map(|t| tr(t.name)).collect(), None),
            Tool::Redact => (REDACTS.iter().map(|r| tr(r.1)).collect(), (cur != 3).then_some(tr("Intensity"))),
            Tool::Spotlight => (vec![tr("Rounded Rectangle"), tr("Ellipse")], Some(tr("Darkness"))),
            Tool::Ellipse => (vec![tr("Outline"), tr("Filled")], None),
            Tool::Counter => (COUNTER_FORMATS.to_vec(), None),
            _ => return false,
        };
        let row = if kind == Tool::Text { 40.0 } else { 36.0 };
        let extra = if kind == Tool::Counter { 100.0 } else if slider.is_some() { 60.0 } else { 0.0 };
        let number_text = if self.sel.is_empty() { tr("Next number") } else { tr("Number") };
        let wide = if kind == Tool::Counter { ui.c.measure(number_text, &ts(14.0, th.text), 0.0).0 + 32.0 + 100.0 } else { 0.0 };
        let r = rect(a.center().x - 40.0, a.b + 6.0, wide.max(220.0), row * names.len() as f32 + 8.0 + extra).clamp_into(&ui.size.inset(8.0));
        let mut pick = None;
        let mut strength = self.strength() * 100.0;
        let mut changed = false;
        let mut number = None;
        let next = match self.sel.first().and_then(|i| self.st.obj(*i)).map(|o| &o.shape) {
            Some(Shape::Counter { n, .. }) => *n,
            _ => self.st.doc.start.unwrap_or(self.st.next_number()),
        };
        ui.popover(r, |ui| {
            ui.block(r);
            panel(ui, r, PANEL_RADIUS);
            for (i, name) in names.iter().enumerate() {
                let q = rect(r.l + 4.0, r.t + 4.0 + row * i as f32, r.w() - 8.0, row);
                let o = ui.interact(idn("style", i), q);
                let on = if kind == Tool::Counter { cur % 4 == i as u32 } else { cur == i as u32 };
                ui.node(o.id, q, Role::Radio, name).on = Some(on);
                ui.list_entry(q.inset2(0.0, 1.0), o.h, o.p, on);
                let fg = th.text;
                let ic = rect(q.l + 12.0, q.t, 26.0, q.h());
                match kind {
                    Tool::Arrow => arrow_icon(ui.c, Rect::centered(ic.center(), 20.0, 18.0), i as u32, fg, 2.0),
                    Tool::Redact => ui.c.icon(REDACTS[i].2, ic, 17.0, fg),
                    Tool::Spotlight => ui.c.icon(["square-rounded", "circle"][i], ic, 16.0, fg),
                    Tool::Ellipse => ui.c.icon(["circle", "f-circle"][i], ic, 16.0, fg),
                    Tool::Counter => {
                        let c = pt(ic.center().x, q.center().y);
                        ui.c.circle(c, 10.0, th.text);
                        ui.c.text(["1", "A", "a", "I"][i], Rect::centered(c, 20.0, 20.0), &ts(12.0, th.popover).w(600).center());
                    }
                    _ => {}
                }
                if kind == Tool::Text {
                    // Each entry shows its own style.
                    let l = &TEXT_STYLES[i];
                    let (w, _) = ui.c.measure(name, &ts(14.0, fg).w(l.weight).font(l.family), 0.0);
                    let b = rect(q.l + 12.0, q.center().y - 12.0, w + 16.0, 24.0);
                    let demo = rgb(0xff2d55);
                    let col = match l.look {
                        Look::Filled => {
                            ui.c.fill_round(b, RADIUS, demo);
                            Color::WHITE
                        }
                        Look::Light => {
                            ui.c.fill_round(b, RADIUS, Color::WHITE);
                            ui.c.hairline_round(b, RADIUS, rgba(0, 0.12));
                            demo
                        }
                        Look::Dark => {
                            ui.c.fill_round(b, RADIUS, rgb(0x1b1c20));
                            demo.mix(Color::WHITE, 0.2)
                        }
                        _ => fg,
                    };
                    ui.c.text(name, b, &ts(14.0, col).w(l.weight).font(l.family).center());
                } else {
                    ui.c.text(name, Rect { l: ic.r + 10.0, ..q }, &ts(14.0, fg));
                }
                if o.clicked {
                    pick = Some(if kind == Tool::Counter { i as u32 + (cur / 4) * 4 } else { i as u32 });
                }
            }
            let y = r.t + 4.0 + row * names.len() as f32;
            if let Some(s) = slider {
                ui.c.fill(rect(r.l, y + 4.0, r.w(), 1.0), th.line);
                ui.c.text(s, rect(r.l + 16.0, y + 9.0, 120.0, 18.0), &ts(12.0, th.text2));
                ui.c.text(&format!("{strength:.0}"), rect(r.l + 16.0, y + 9.0, r.w() - 32.0, 18.0), &ts(12.0, th.text2).right());
                ui.name_next(s);
                changed = ui.slider(id("strength"), rect(r.l + 14.0, y + 28.0, r.w() - 28.0, 24.0), &mut strength, 0.0, 100.0, 1.0);
            }
            if kind == Tool::Counter {
                ui.c.fill(rect(r.l, y + 4.0, r.w(), 1.0), th.line);
                ui.c.text(tr("Outline"), rect(r.l + 16.0, y + 14.0, 120.0, 30.0), &ts(14.0, th.text));
                let mut light = cur >= 4;
                ui.name_next(tr("Outline"));
                if ui.toggle(id("counter-light"), rect(r.l + 16.0, y + 14.0, r.w() - 32.0, 30.0), &mut light) {
                    pick = Some(cur % 4 + if light { 4 } else { 0 });
                }
                let q = rect(r.l + 16.0, y + 54.0, r.w() - 32.0, 30.0);
                ui.c.text(number_text, q, &ts(14.0, th.text));
                let b = rect(q.r - 92.0, q.t, 92.0, 30.0);
                ui.raised(b, RADIUS, th.ctl, 1.0);
                ui.c.text(&counter_label(next, cur), b, &ts(14.0, th.text).w(600).center());
                ui.name_next(tr("Smaller number"));
                if ui.icon_button(id("num-less"), rect(b.l, b.t, 30.0, 30.0), ib("minus", "").size(13.0)).clicked {
                    number = Some(next.saturating_sub(1));
                }
                ui.name_next(tr("Larger number"));
                if ui.icon_button(id("num-more"), rect(b.r - 30.0, b.t, 30.0, 30.0), ib("plus", "").size(13.0)).clicked {
                    number = Some((next + 1).min(9999));
                }
            }
        });
        if changed {
            self.set_strength(strength / 100.0);
        }
        if let Some(n) = number {
            match self.sel.first().copied().and_then(|i| self.st.obj_mut(i)).map(|o| &mut o.shape) {
                Some(Shape::Counter { n: v, .. }) => *v = n,
                _ => self.st.doc.start = Some(n),
            }
        }
        if let Some(n) = pick {
            self.set_style(n);
        }
        let stay = matches!(kind, Tool::Counter | Tool::Redact | Tool::Spotlight);
        (pick.is_none() || stay) && !(ui.pressed_outside(r) && !a.contains(ui.i.mouse))
    }

    // --- Bottom bar ---

    fn footer(&mut self, ui: &mut Ui) {
        let th = ui.th;
        let bar = rect(0.0, ui.size.h() - FOOT, ui.size.w(), FOOT);
        ui.bar(bar);
        ui.c.fill(rect(0.0, bar.t, bar.w(), 1.0), th.line);
        ui.caption(bar);
        let cy = bar.center().y;

        let z = rect(14.0, cy - 14.0, 76.0, 28.0);
        let o = ui.interact(id("zoom"), z);
        let full = self.full_size();
        let label = lang::percent(self.zoom / full * 100.0);
        ui.node(o.id, z, Role::Menu, tr("Zoom")).text = label.clone();
        ui.raised(z, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0);
        ui.c.text(&label, Rect { r: z.r - 16.0, ..z }, &ts(14.0, th.text).center());
        ui.c.icon("chevron-down", rect(z.r - 22.0, z.t, 12.0, 28.0), 12.0, th.text2);
        if o.pressed {
            let mut v = vec![
                MenuItem::new(tr("Fit to Window")).key("Ctrl+0").check(self.fit),
                MenuItem::new(tr("Zoom In")).key("Ctrl++"),
                MenuItem::new(tr("Zoom Out")).key("Ctrl+-"),
                MenuItem::sep(),
            ];
            let near = |z: &f32| !self.fit && (*z - self.zoom / full).abs() < 0.01;
            v.extend(ZOOMS.iter().map(|z| MenuItem::new(&lang::percent(z * 100.0)).pick(near(z))));
            ui.open_menu(id("zoom"), z, v, 170.0);
        }
        match ui.menu_pick(id("zoom")) {
            Some(0) => self.fit = true,
            Some(1) => self.zoom_by(1.25),
            Some(2) => self.zoom_by(0.8),
            Some(n) if n >= 4 => self.set_zoom(ZOOMS[n - 4] * full),
            _ => {}
        }

        let (w, h) = (self.st.doc.area.w().round(), self.st.doc.area.h().round());
        let (ow, oh) = super::render::out_size(&self.st);
        let label = format!("{:.0} × {:.0}", ow.round(), oh.round());
        let (lw, _) = ui.c.measure(&label, &ts(12.0, th.text2), 0.0);
        let r = rect(z.r + 8.0, cy - 14.0, lw + 20.0, 28.0);
        let o = ui.interact(id("dims"), r);
        self.anchors[3] = r;
        ui.c.fill_round(r, RADIUS, th.subtle.alpha(o.h).mix(th.subtle_press, o.p));
        ui.c.text(&label, r, &ts(12.0, th.text2.mix(th.text, o.h)).center());
        if self.st.doc.bg.active() {
            ui.tooltip(&o, r, &trf!("Resize Image\t{0} × {1} without the background", w.round(), h.round()));
        } else {
            ui.tooltip(&o, r, tr("Resize Image"));
        }
        if o.pressed {
            self.end_edit();
            self.pop = match self.pop {
                Pop::Size(..) => Pop::None,
                _ => Pop::Size(format!("{w:.0}"), format!("{h:.0}")),
            };
        }
        let mut x = r.r + 6.0;
        for (name, icon, tip, back) in [("undo", "undo-2", tr("Undo\tCtrl+Z"), true), ("redo", "redo-2", tr("Redo\tCtrl+Shift+Z"), false)] {
            let on = if back { !self.undo.is_empty() } else { !self.redo.is_empty() };
            let q = rect(x, cy - 14.0, 32.0, 28.0);
            if ui.icon_button(id(name), q, ib(icon, tip).size(15.0).enabled(on)).clicked {
                self.step_history(back);
            }
            x += 32.0;
        }

        // The grip that drags the finished picture into other apps.
        let d = Rect::centered(bar.center(), 158.0, 32.0);
        let o = ui.interact(id("drag"), d);
        ui.raised(d, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0);
        ui.c.text(tr("Drag Me"), d, &ts(14.0, th.text).center());
        for k in [-1.0, 1.0] {
            for i in -1..=1 {
                let c = pt(d.center().x + 54.0 * k, cy + 4.0 * i as f32);
                ui.c.line(c - pt(4.0, 0.0), c + pt(4.0, 0.0), 1.2, th.text3);
            }
        }
        ui.tooltip(&o, d, tr("Drag the picture into another app\tHold Alt to keep the window"));
        if o.hover {
            ui.cursor = Cursor::Grab;
        }
        if o.held && ui.drag_total().len() > 5.0 {
            self.drag_out(ui);
        }

        let mut x = bar.r - 14.0;
        let mut btn = |ui: &mut Ui, name: &str, icon: &'static str, tip: &'static str| {
            x -= 38.0;
            let r = rect(x, cy - 14.0, 38.0, 28.0);
            x -= 8.0;
            (ui.icon_button(id(name), r, ib(icon, tip).bg()), r)
        };
        // With a selected object, the key does not close the window.
        let tip = if self.sel.is_empty() { tr("Copy and Close\tCtrl+C") } else { tr("Copy and Close") };
        if btn(ui, "copy", "copy", tip).0.clicked {
            self.copy(ui, !ui.i.alt);
        }
        if btn(ui, "pin", "pin", tr("Pin to the Screen")).0.clicked {
            self.pin(ui);
        }
        if btn(ui, "share", "share", tr("Share")).0.clicked {
            self.with_file(ui, |win, p| share::files(win, &[p]));
        }
        if cloud::target().is_some() && btn(ui, "upload", "cloud-up", tr("Upload and copy the link\tCtrl+U")).0.clicked {
            self.upload(ui);
        }
        let (o, r) = btn(ui, "rotate", "rotate-cw", tr("Rotate and Flip"));
        if o.pressed {
            let i = |l: &str, k: &'static str| MenuItem::new(l).icon(k);
            let v = vec![
                i(tr("Rotate Left"), "rotate-ccw"),
                i(tr("Rotate Right"), "rotate-cw"),
                i(tr("Flip Horizontal"), "flip-horizontal"),
                i(tr("Flip Vertical"), "flip-vertical"),
            ];
            ui.open_menu(id("rotate"), r, v, 170.0);
        }
        if let Some(n) = ui.menu_pick(id("rotate")) {
            self.turn(n);
        }
    }

    fn image_menu(&mut self, ui: &mut Ui, r: Rect) {
        let v = vec![
            MenuItem::new(tr("Choose File...")).icon("folder-open"),
            MenuItem::new(tr("From Clipboard")).icon("clipboard").key("Ctrl+V"),
            MenuItem::new(tr("Capture Area")).icon("square-dashed"),
        ];
        ui.open_menu(id("add-image"), r, v, 200.0);
    }
    fn image_menu_pick(&mut self, ui: &mut Ui, n: usize) {
        let h = ui.win;
        match n {
            0 => ui.defer(move || {
                let v = util::pick_open(h, false, &[util::IMAGE_TYPES]);
                if let Some(w) = window::get(h) {
                    w.with::<Editor, _>(|e| e.add_files(&v, None));
                }
            }),
            1 => {
                COPIED.with(|c| c.borrow_mut().1.clear());
                self.paste();
            }
            _ => ui.defer(move || {
                crate::select::pick_image(move |img| {
                    if let Some(w) = window::get(h) {
                        w.with::<Editor, _>(|e| e.add_picture(img, None));
                    }
                })
            }),
        }
    }

    // --- Output ---

    /// Runs `f` with the final image after the current frame.
    fn output(&mut self, ui: &mut Ui, f: impl FnOnce(&Win, &mut Editor, Image) + 'static) {
        self.end_edit();
        let h = ui.win;
        ui.defer(move || {
            let Some(w) = window::get(h) else { return };
            let Some(img) = w.with::<Editor, _>(|e| render::flatten(&e.st)) else { return };
            match img {
                Ok(i) => {
                    let w2 = w.clone();
                    w.with::<Editor, _>(|e| f(&w2, e, i));
                }
                Err(m) => toast::error(tr("The image could not be created"), &m),
            }
        });
    }

    /// Other windows can save the capture to a file while the editor is open. The entry must
    /// keep the link to this file.
    fn follow_entry(&mut self) {
        if let Some(e) = history::load(&self.entry.id) {
            (self.entry.file, self.entry.saved) = (e.file, e.saved);
        }
    }

    /// Stores the changes in the current thread.
    fn keep(&mut self) {
        self.end_edit();
        if !self.dirty() {
            return;
        }
        self.follow_entry();
        let e = &mut self.entry;
        // The document has all changes. It comes first, because the picture can fail.
        let r = std::fs::create_dir_all(e.dir()).map_err(|x| x.to_string());
        let r = r.and_then(|_| project::save(&self.st, &e.doc_path())).and_then(|_| {
            let img = render::flatten(&self.st)?;
            (e.w, e.h) = (img.w, img.h);
            e.save_meta();
            e.save_thumb(&img);
            files::save(&img, &e.path())
        });
        match r {
            Ok(()) => (self.saved, self.fresh) = (self.st.clone(), false),
            Err(m) => crate::log!("changes of {}: {m}", e.id),
        }
    }

    /// Stores the document and the final image in the history, and then runs `then`. With
    /// `close`, the window disappears immediately. It comes back with its changes if they
    /// cannot be stored.
    fn store(&mut self, w: &Win, img: &Image, close: bool, then: impl FnOnce(&Entry) + 'static) {
        let changed = self.dirty();
        let before = (std::mem::replace(&mut self.saved, self.st.clone()), std::mem::take(&mut self.fresh));
        let before = SendBox(before);
        let h = w.hwnd.0 as isize;
        if close {
            let w = w.clone();
            app::defer(move || w.hide());
        }
        if settings::get().remember_bg {
            let bg = self.st.doc.bg.clone();
            settings::update(|s| s.last_bg = bg);
        }
        self.follow_entry();
        (self.entry.w, self.entry.h) = (img.w, img.h);
        let (st, e, img) = (self.st.clone(), self.entry.clone(), img.clone());
        let keep = SendBox(app::KeepAlive::new());
        let then = SendBox(then);
        let write = app::Write::new();
        std::thread::spawn(move || {
            let _write = write;
            let r = (|| -> Result<(), String> {
                std::fs::create_dir_all(e.dir()).map_err(|x| x.to_string())?;
                files::save(&img, &e.path())?;
                project::save(&st, &e.doc_path())?;
                e.save_meta();
                Ok(())
            })();
            app::post(move || {
                let _keep = keep.take();
                let (then, before) = (then.take(), before.take());
                let w = window::get(h);
                match r {
                    Ok(()) => {
                        e.save_thumb(&img);
                        quick::update(&e, &img, changed);
                        then(&e);
                        if let Some(w) = w.filter(|_| close) {
                            w.close();
                        }
                    }
                    Err(m) => {
                        crate::worker::stay();
                        if let Some(w) = w {
                            w.with::<Editor, _>(|e| (e.saved, e.fresh) = before);
                            if close {
                                w.show();
                            }
                        }
                        toast::error(tr("The changes could not be stored"), &m);
                    }
                }
            });
        });
    }

    /// Saves the changes, updates the overlay and closes the window.
    fn finish(&mut self, ui: &mut Ui, copy: bool) {
        self.output(ui, move |w, e, img| {
            let s = settings::get();
            let copy = copy && s.after_shot.copy;
            let show = s.after_shot.overlay;
            let pic = img.clone();
            e.store(w, &img, true, move |e| {
                if copy {
                    put_image(e, &pic);
                }
                if show && !quick::shows(&e.id) {
                    quick::show_entry(e);
                }
            });
        });
    }
    /// Makes the selected objects ready for `paste`.
    fn keep_objects(&mut self) {
        let v = self.selected();
        COPIED.with(|c| *c.borrow_mut() = (clipboard::sequence(), v));
        self.paste_shift = 0.0;
    }
    /// Other apps get the full picture from the clipboard. An editor inserts the selected objects.
    fn copy_objects(&mut self, ui: &mut Ui) {
        self.keep_objects();
        self.output(ui, |w, e, img| {
            let img2 = img.clone();
            e.store(w, &img, false, move |e| {
                let before = clipboard::sequence();
                if !put_image(e, &img2) {
                    return;
                }
                COPIED.with(|c| {
                    let mut c = c.borrow_mut();
                    if c.0 == before {
                        c.0 = clipboard::sequence();
                    }
                });
                toast::show("check", tr("Copied to clipboard"), tr("Ctrl+V adds the selected object again"));
            });
        });
    }
    fn copy(&mut self, ui: &mut Ui, close: bool) {
        self.output(ui, move |w, e, img| {
            let img2 = img.clone();
            e.store(w, &img, close, move |e| {
                if put_image(e, &img2) {
                    toast::show("check", tr("Copied to clipboard"), "");
                    if close {
                        quick::close_id(&e.id);
                    }
                }
            });
        });
    }
    fn pin(&mut self, ui: &mut Ui) {
        self.output(ui, |w, e, img| {
            let img2 = img.clone();
            e.store(w, &img, true, move |e| pin::open(img2, Some(e.path()), None));
        });
    }
    /// Stores the changes and then runs `f` with the image file.
    fn with_file(&mut self, ui: &mut Ui, f: impl FnOnce(isize, PathBuf) + 'static) {
        let h = ui.win;
        self.output(ui, move |w, e, img| e.store(w, &img, false, move |e| f(h, e.path())));
    }
    fn upload(&mut self, ui: &mut Ui) {
        self.output(ui, |w, e, img| e.store(w, &img, false, |e| cloud::upload(e, None)));
    }
    fn drag_out(&mut self, ui: &mut Ui) {
        ui.m.active = None;
        let alt = ui.i.alt;
        self.output(ui, move |w, e, img| {
            let dir = app::data_dir().join("Temp");
            let p = dir.join(&e.entry.file);
            let prev = clipboard::drag_preview(&img);
            if let Err(m) = files::save(&img, &p) {
                return toast::error(tr("The image could not be created"), &m);
            }
            let h = w.hwnd.0 as isize;
            let id = e.entry.id.clone();
            app::defer(move || {
                let ok = clipboard::drag_files(h, &[p], &prev);
                let Some(w) = window::get(h) else { return };
                w.release_mouse();
                if ok && !alt && settings::get().qa_close_after_drag {
                    w.with::<Editor, _>(|e| e.store(&w, &img, true, move |_| quick::close_id(&id)));
                }
            });
        });
    }

    /// Asks for a file name. With `direct`, the file goes to the export folder at once.
    fn save_as(&mut self, ui: &mut Ui, direct: bool) {
        self.output(ui, move |w, e, img| {
            let h = w.hwnd.0 as isize;
            let (st, mut entry, origin) = (e.st.clone(), e.entry.clone(), e.origin.clone());
            (entry.w, entry.h) = (img.w, img.h);
            e.store(w, &img, false, |_| {});
            app::defer(move || {
                let s = settings::get();
                let dst = if direct {
                    Some(util::unique_path(&s.export_path().join(&entry.file)))
                } else {
                    let dir = origin.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
                    let dir = dir.or((!s.last_save_dir.is_empty()).then(|| PathBuf::from(&s.last_save_dir)));
                    let dir = dir.unwrap_or(s.export_path());
                    let mut types = files::save_types();
                    types.push((tr("Glint project (editable)"), "*.glint"));
                    util::pick_save(h, &entry.file, Some(&dir), &types)
                };
                let Some(dst) = dst else { return };
                let is_project = dst.extension().is_some_and(|x| x.eq_ignore_ascii_case("glint"));
                let r = if is_project { project::save(&st, &dst) } else { files::save(&img, &dst) };
                match r {
                    Ok(()) => {
                        let dir = dst.parent().unwrap_or(Path::new("")).to_string_lossy().to_string();
                        settings::update(|s| s.last_save_dir = dir);
                        toast::show("check", tr("Image saved"), &dst.to_string_lossy());
                        // The entry in the history also needs its new picture before this.
                        app::finish_writes();
                        entry.saved = Some(dst);
                        entry.save_meta();
                        app::post(move || {
                            quick::saved(&entry);
                            // The window stays open if the history could not store the changes.
                            let w = window::get(h).filter(|w| w.with::<Editor, _>(|e| e.dirty()) == Some(false));
                            if let Some(w) = w {
                                w.close();
                            }
                        });
                    }
                    Err(m) => toast::error(tr("The image could not be saved"), &m),
                }
            });
        });
    }

    // --- Keyboard ---

    fn keyboard(&mut self, ui: &mut Ui) {
        if self.edit.is_none() && ui.m.focus == Some(super::stage::EDIT) {
            ui.m.focus = None;
        }
        if ui.m.focus.is_some() || self.edit.is_some() {
            if self.edit.is_some() && ui.key_ch('S', "c") {
                self.finish(ui, true);
            }
            return;
        }
        let cfg = settings::get();
        for (name, ..) in &TOOL_KEYS {
            if !tool_key(&cfg, name).is_some_and(|k| ui.key_ch(k, "")) {
                continue;
            }
            match *name {
                "crop" => self.start_crop(),
                "add-image" => self.image_menu_pick(ui, 0),
                "background" => self.toggle_side(ui),
                _ => {
                    if let Some(t) = TOOLS.iter().find(|t| t.name == *name) {
                        self.set_tool(t.tool);
                    }
                }
            }
        }
        for n in 0..6u8 {
            if ui.key_ch((b'1' + n) as char, "") {
                self.set_step(n as usize);
            }
        }
        if ui.key_ch('Z', "c") {
            self.step_history(true);
        }
        if ui.key_ch('Z', "cs") || ui.key_ch('Y', "c") {
            self.step_history(false);
        }
        if ui.key_ch('S', "c") {
            self.finish(ui, true);
        }
        if ui.key_ch('S', "cs") {
            self.save_as(ui, false);
        }
        if ui.key_ch('S', "ca") {
            self.save_as(ui, true);
        }
        if ui.key_ch('P', "c") {
            self.with_file(ui, |_, p| util::print(&p));
        }
        if ui.key_ch('U', "c") && cloud::target().is_some() {
            self.upload(ui);
        }
        if ui.key_ch('W', "c") {
            let h = ui.win;
            ui.defer(move || window::ask_to_close(h));
        }
        if ui.key_ch('A', "c") {
            self.tool = Tool::Select;
            self.sel = self.st.doc.objs.iter().filter(|o| o.in_sight()).map(|o| o.id).collect();
        }
        if ui.key_ch('D', "c") {
            self.duplicate();
        }
        if ui.key_ch('C', "c") {
            if self.sel.is_empty() {
                self.copy(ui, true);
            } else {
                self.copy_objects(ui);
            }
        }
        if ui.key_ch('X', "c") && !self.sel.is_empty() {
            self.keep_objects();
            self.delete_selection();
            self.paste_shift = -14.0 * self.st.doc.scale;
        }
        if ui.key_ch('C', "ca") || ui.key_ch('C', "cs") {
            self.copy(ui, false);
        }
        if ui.key_ch('V', "c") {
            self.paste();
        }
        if ui.key(VK_DELETE, "") || ui.key(VK_BACK, "") {
            self.delete_selection();
        }
        if ui.key_ch('0', "c") {
            self.fit = true;
        }
        if ui.key_ch('1', "c") {
            self.set_zoom(self.full_size());
        }
        if ui.key(VK_OEM_PLUS, "c") || ui.key(VK_ADD, "c") || ui.key(VK_OEM_PLUS, "cs") {
            self.zoom_by(1.25);
        }
        if ui.key(VK_OEM_MINUS, "c") || ui.key(VK_SUBTRACT, "c") {
            self.zoom_by(0.8);
        }
        if ui.key(VK_OEM_PLUS, "") || ui.key(VK_OEM_6, "") {
            self.set_strength(self.strength() + 0.1);
        }
        if ui.key(VK_OEM_MINUS, "") || ui.key(VK_OEM_4, "") {
            self.set_strength(self.strength() - 0.1);
        }
        for (vk, d) in [(VK_LEFT, pt(-1.0, 0.0)), (VK_RIGHT, pt(1.0, 0.0)), (VK_UP, pt(0.0, -1.0)), (VK_DOWN, pt(0.0, 1.0))] {
            let step = if ui.key(vk, "") { 1.0 } else if ui.key(vk, "s") { 10.0 } else { continue };
            for id in self.sel.clone() {
                if let Some(o) = self.st.obj_mut(id) {
                    *o = o.moved(d * step);
                }
            }
        }
        if ui.key(VK_RETURN, "") && self.sel.len() == 1 {
            if let Some(Shape::Text { .. }) = self.st.obj(self.sel[0]).map(|o| &o.shape) {
                self.begin_edit(ui, self.sel[0]);
            }
        }
        if ui.key(VK_ESCAPE, "") && matches!(self.pop, Pop::None) {
            if !self.sel.is_empty() {
                self.sel.clear();
            } else {
                self.tool = Tool::Select;
            }
        }
    }

    pub fn context_menu(&mut self, ui: &mut Ui) {
        let at = Rect::from_pts(ui.i.mouse, ui.i.mouse);
        let i = |l: &str, k: &'static str| MenuItem::new(l).icon(k);
        let v = if self.sel.is_empty() {
            vec![
                i(tr("Paste"), "clipboard").key("Ctrl+V"),
                i(tr("Select All"), "square-dashed").key("Ctrl+A"),
                i(tr("Copy Image"), "copy").key("Ctrl+C"),
                i(tr("Print..."), "printer").key("Ctrl+P"),
            ]
        } else {
            vec![
                i(tr("Copy"), "copy").key("Ctrl+C"),
                i(tr("Duplicate"), "copy").key("Ctrl+D"),
                i(tr("Bring to Front"), "bring-to-front"),
                i(tr("Send to Back"), "layers"),
                MenuItem::sep(),
                i(tr("Delete"), "trash-2").key("Del"),
            ]
        };
        let name = if self.sel.is_empty() { "ctx-empty" } else { "ctx-obj" };
        ui.open_menu(id(name), at, v, 190.0);
    }
    fn context_picks(&mut self, ui: &mut Ui) {
        match ui.menu_pick(id("ctx-empty")) {
            Some(0) => self.paste(),
            Some(1) => {
                self.tool = Tool::Select;
                self.sel = self.st.doc.objs.iter().filter(|o| o.in_sight()).map(|o| o.id).collect();
            }
            Some(2) => self.copy(ui, false),
            Some(3) => self.with_file(ui, |_, p| util::print(&p)),
            _ => {}
        }
        match ui.menu_pick(id("ctx-obj")) {
            Some(0) => {
                self.copy_objects(ui);
            }
            Some(1) => self.duplicate(),
            Some(2) => self.reorder(true),
            Some(3) => self.reorder(false),
            Some(5) => self.delete_selection(),
            _ => {}
        }
    }

    /// The question that appears when the window closes with changes.
    fn confirm_sheet(&mut self, ui: &mut Ui) {
        let full = ui.size;
        let t = ui.anim_from(id("sheet"), 0.0, 1.0, 18.0);
        ui.popover(full, |ui| {
            ui.block(full);
            ui.c.fill(full, rgba(0, 0.35 * t));
            let r = Rect::centered(full.center(), 372.0, 168.0).offset(0.0, -12.0 * (1.0 - t));
            panel(ui, r, PANEL_RADIUS);
            ui.c.text(tr("Keep the changes?"), rect(r.l + 22.0, r.t + 20.0, 320.0, 24.0), &ts(16.0, ui.th.text).w(600));
            let msg = tr("The screenshot has annotations that are not saved.");
            ui.c.text(msg, rect(r.l + 22.0, r.t + 48.0, r.w() - 44.0, 40.0), &ts(14.0, ui.th.text2).wrap());
            let y = r.b - 50.0;
            let [save, cancel] = ui.dialog_buttons(r.r - 22.0, y, [tr("Save"), tr("Cancel")]);
            if ui.button(id("sheet-save"), save, tr("Save"), Kind::Primary).clicked || ui.key(VK_RETURN, "") {
                self.confirm = false;
                self.finish(ui, false);
            }
            if ui.button(id("sheet-cancel"), cancel, tr("Cancel"), Kind::Normal).clicked || ui.key(VK_ESCAPE, "") {
                self.confirm = false;
                crate::worker::stay();
            }
            if ui.button(id("sheet-drop"), rect(r.l + 22.0, y, ui.button_width(tr("Discard")).max(90.0), 32.0), tr("Discard"), Kind::Normal).clicked {
                self.saved = self.st.clone();
                self.fresh = false;
                ui.close = true;
            }
        });
        if !self.confirm {
            ui.anim_set(id("sheet"), 0.0);
        }
    }
}

const EMOJI: [&str; 60] = [
    "😀", "😂", "🙂", "😉", "😍", "😎", "🤔", "😮", "😢", "😡", "👍", "👎", "👏", "🙌", "🙏", "👌", "✌️", "💪", "👀", "🧠", "❤️", "🔥", "⭐", "✨", "🎉",
    "🚀", "💡", "⚡", "🎯", "🏆", "✅", "❌", "❓", "❗", "⚠️", "🚫", "🔴", "🟢", "🔵", "🟡", "👉", "👈", "👆", "👇", "➡️", "⬅️", "🔍", "🔒", "🔑",
    "📌", "📷", "🎬", "🎨", "🐛", "💻", "📱", "⏰", "📈", "📉", "💬",
];

/// A small picture of an arrow style.
fn arrow_icon(c: &Canvas, r: Rect, style: u32, col: Color, w: f32) {
    let shape = Shape::Arrow { a: pt(r.r - 1.0, r.t + 1.0), b: pt(r.l + 1.0, r.b - 1.0), bend: None, style };
    let o = Obj { id: 0, shape, color: col, width: if style == 1 { w * 1.15 } else { w }, clip: None };
    draw_ink(c, &o, None);
}

impl Editor {
    /// The panel with the background settings at the left of the picture.
    fn background_panel(&mut self, ui: &mut Ui, stage: Rect) {
        if let Some(mut s) = self.side.take() {
            let base = self.st.base.clone();
            s.ui(ui, Rect { l: 0.0, r: stage.l, ..stage }, &mut self.st.doc.bg, Some(&base));
            self.side = Some(s);
        }
    }
}

impl View for Editor {
    fn event(&mut self, w: &Win, e: Event) -> bool {
        match e {
            Event::Close => {
                self.end_edit();
                // Only the buttons of the question close a window with changes.
                self.confirm = self.dirty();
                if self.confirm {
                    self.crop = None;
                }
                self.confirm
            }
            Event::Destroyed => {
                crate::worker::editor_closed();
                false
            }
            Event::Drop(files, p) => {
                self.drop_at = None;
                let _ = w;
                let at = self.from_screen_raw(p);
                self.add_files(&files, Some(at));
                true
            }
            Event::DragOver(p) => {
                self.drop_at = p;
                false
            }
            _ => false,
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        ui.c.clear(ui.th.canvas);
        let side_w = if self.side.is_some() && self.crop.is_none() { side::WIDTH } else { 0.0 };
        let stage = Rect { l: side_w, t: BAR, r: ui.size.r, b: ui.size.b - FOOT };
        if self.crop.is_some() {
            self.crop_ui(ui, stage);
            return;
        }
        if self.confirm {
            self.stage(ui, stage);
            self.background_panel(ui, stage);
            self.toolbar(ui);
            self.footer(ui);
            return self.confirm_sheet(ui);
        }
        self.keyboard(ui);
        self.context_picks(ui);
        if self.tool == Tool::Highlight {
            self.read_lines();
        }
        self.stage(ui, stage);
        self.background_panel(ui, stage);
        self.toolbar(ui);
        self.footer(ui);
        self.popovers(ui);
        // Text boxes depend on the font, the size and the wrap width.
        let page = page(&self.st);
        let refit = std::mem::take(&mut self.refit);
        ui.animating |= !refit.is_empty();
        for o in &mut self.st.doc.objs {
            if refit.contains(&o.id) {
                keep_inside(ui.c, o, page);
            }
            if matches!(o.shape, Shape::Text { .. }) {
                measure(ui.c, o);
            }
        }
        self.track(ui);
    }
}

/// Applies the default background of the last document, if the user wants that.
pub fn remembered_background() -> background::Background {
    let s = settings::get();
    if s.remember_bg {
        s.last_bg.clone()
    } else {
        Default::default()
    }
}

/// Creates a history entry for an image that does not come from a capture.
pub fn new_entry(name: &str, img: &Image) -> Entry {
    let mut e = history::create(Media::Image);
    e.file = format!("{}.png", util::clean_name(name));
    (e.w, e.h) = (img.w, img.h);
    e.title = name.into();
    e
}

pub fn suggest_name(app_name: &str) -> String {
    shot::next_name(app_name, "")
}
