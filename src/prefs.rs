//! The settings window and the welcome window.

use crate::annotate::editor::{tool_key, TOOL_KEYS};
use crate::annotate::picker::{panel, ColorPop, Pick};
use crate::cloud::{self, Cloud};
use crate::gfx::*;
use crate::lang::{self, en, tr};
use crate::settings::{self, Settings, ACTIONS};
use crate::ui::window::{self, caption_buttons, Event, Opts, View, Win};
use crate::ui::*;
use crate::{annotate::background, app, files, history, install, ipc, keys, ocr, record, toast, util};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const SIDE: f32 = 248.0;
const TOP: f32 = 48.0;
/// The height of the page title below the caption.
const HEAD: f32 = 48.0;

/// id, label and icon.
const PAGES: [(&str, &str, &str); 10] = [
    ("general", en("General"), "settings"),
    ("shortcuts", en("Shortcuts"), "keyboard"),
    ("quick", en("Quick Access"), "gallery-horizontal-end"),
    ("cloud", en("Cloud"), "cloud"),
    ("wallpaper", en("Wallpaper"), "image"),
    ("screenshots", en("Screenshots"), "camera"),
    ("recording", en("Screen Recording"), "video"),
    ("annotate", en("Annotate"), "pencil"),
    ("advanced", en("Advanced"), "sliders-horizontal"),
    ("about", en("About"), "info"),
];

pub fn logo() -> Option<Image> {
    files::decode(include_bytes!("../assets/icon/app.png")).ok()
}
/// The logo of a cloud. `tools/licenses/logos.txt` has the sources.
fn cloud_logo(c: Cloud) -> Option<Image> {
    let png: &[u8] = match c {
        Cloud::OneDrive => include_bytes!("../assets/cloud/onedrive.png"),
        Cloud::Dropbox => include_bytes!("../assets/cloud/dropbox.png"),
        Cloud::Google => include_bytes!("../assets/cloud/google.png"),
        Cloud::Mega => include_bytes!("../assets/cloud/mega.png"),
        Cloud::Nextcloud => include_bytes!("../assets/cloud/nextcloud.png"),
    };
    files::decode(png).ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Clicks,
    Keys,
    Camera,
}

struct Prefs {
    page: usize,
    /// The page that another window selects.
    next: Option<usize>,
    s: Settings,
    /// The command whose shortcut the user records.
    rec: Option<String>,
    search: String,
    /// The file name format while its editor is open.
    naming: Option<String>,
    /// The other values of the name dialog before it opened: UTC, scale and next number.
    before_naming: (bool, bool, u32),
    /// The text of the field for the next number. It can be empty while the user types.
    number: Option<String>,
    sheet: Option<(Sheet, Rect)>,
    color: Option<ColorPop>,
    color_at: Rect,
    mics: Option<Vec<(String, String)>>,
    cams: Option<Vec<(String, String)>>,
    langs: Option<Vec<(String, String)>>,
    blocked: Vec<String>,
    logo: Option<Image>,
    wall: Option<Image>,
    print_free: bool,
    history_size: Option<u64>,
    /// The cloud whose fields are open, and the address of the server that the user types.
    cloud_form: Option<Cloud>,
    /// Whether the fields are the ones for an own app key.
    cloud_own: bool,
    cloud_server: String,
    cloud_wrong: bool,
    /// The logos in the order of `cloud::ALL`. They load when the page opens.
    cloud_logos: Vec<Option<Image>>,
}

pub fn open(page: &str) {
    let page = PAGES.iter().position(|p| p.0 == page).unwrap_or(0);
    if let Some(w) = window::find::<Prefs>() {
        w.with::<Prefs, _>(|p| p.next = Some(page));
        w.show();
        w.invalidate();
        return;
    }
    let m = window::monitor_at(window::cursor_pos());
    let (w, h) = (940.0f32, 700.0f32);
    let r = Rect::centered(m.work.center(), w * m.scale, h.min(m.work.h() / m.scale - 40.0) * m.scale);
    let p = Prefs {
        page,
        next: None,
        s: (*settings::get()).clone(),
        rec: None,
        search: String::new(),
        naming: None,
        before_naming: Default::default(),
        number: None,
        sheet: None,
        color: None,
        color_at: Rect::EMPTY,
        mics: None,
        cams: None,
        langs: None,
        blocked: blocked(),
        logo: logo(),
        wall: background::desktop().map(|i| i.fit_within(520, 400)),
        print_free: install::print_screen_free(),
        history_size: None,
        cloud_form: None,
        cloud_own: false,
        cloud_server: String::new(),
        cloud_wrong: false,
        cloud_logos: vec![],
    };
    let o = Opts { min: (780, 480), ..Opts::app(tr("Glint Settings"), r.round()) };
    if let Err(e) = window::open(o, Box::new(p)) {
        crate::log!("settings window: {e}");
    }
}

/// Shortcuts that the agent could not register.
fn blocked() -> Vec<String> {
    std::fs::read_to_string(app::data_dir().join("blocked.txt")).map(|s| s.lines().map(String::from).collect()).unwrap_or_default()
}

/// Tells the agent about new settings. Many changes in a short time cause one message.
fn notify() {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if !WAITING.swap(true, Ordering::Relaxed) {
        app::after(250, || {
            WAITING.store(false, Ordering::Relaxed);
            ipc::to_agent("settings-changed");
            if let Some(w) = window::find::<Prefs>() {
                w.with::<Prefs, _>(|p| p.blocked = blocked());
                w.invalidate();
            }
        });
    }
}

// --- Layout helpers ---

/// Places the rows of a page from top to bottom.
struct Flow {
    x: f32,
    w: f32,
    y: f32,
    /// Rows without a card around them, for the small panels.
    plain: bool,
    /// Room that the next row keeps free at the left side of its control.
    room: f32,
    /// The inner area of the last row and the width of its control.
    last: Rect,
    used: f32,
}

/// The space between a card and its content.
const PAD: f32 = 16.0;
const CTL: f32 = 32.0;

impl Flow {
    fn new(x: f32, w: f32, y: f32) -> Flow {
        Flow { x, w, y, plain: false, room: 0.0, last: Rect::EMPTY, used: 0.0 }
    }
    fn head(&mut self, ui: &Ui, title: &str, note: &str) {
        ui.c.text(title, rect(self.x + 1.0, self.y, self.w, 20.0), &ts(14.0, ui.th.text).w(600));
        self.y += 20.0;
        if !note.is_empty() {
            ui.c.text(note, rect(self.x + 1.0, self.y + 1.0, self.w, 18.0), &ts(12.0, ui.th.text2));
            self.y += 19.0;
        }
        self.y += 8.0;
    }
    /// A row with a title and an explanation. The control at the right side has the width `used`.
    /// The height follows the length of the explanation. Returns the inner area.
    fn row(&mut self, ui: &Ui, title: &str, note: &str, used: f32) -> Rect {
        let pad = if self.plain { 0.0 } else { PAD };
        let text = ts(12.0, ui.th.text2.alpha(if ui.enabled { 1.0 } else { 0.4 })).wrap().top();
        let w = self.w - pad * 2.0 - used - std::mem::take(&mut self.room) - if used > 0.0 { 16.0 } else { 0.0 };
        let nh = if note.is_empty() { 0.0 } else { ui.c.measure(note, &text, w).1.ceil() };
        let h = if self.plain { 40.0 } else if nh > 0.0 { nh + 48.0 } else { 48.0 };
        let r = rect(self.x, self.y, self.w, h);
        if !self.plain {
            card(ui, r);
        }
        let q = r.inset2(pad, 0.0);
        let st = ts(14.0, ui.th.text.alpha(if ui.enabled { 1.0 } else { 0.4 }));
        if nh > 0.0 {
            ui.c.text(title, rect(q.l, r.t + 13.0, w, 20.0), &st);
            ui.c.text(note, rect(q.l, r.t + 34.0, w, nh + 1.0), &text);
        } else {
            ui.c.text(title, Rect { r: q.l + w, ..q }, &st);
        }
        self.y += h + if self.plain { 0.0 } else { 4.0 };
        (self.last, self.used) = (q, used);
        q
    }
    /// Draws one card with a line between its rows. Returns the inner areas of the rows.
    fn table(&mut self, ui: &Ui, rows: &[f32]) -> Vec<Rect> {
        let h: f32 = rows.iter().sum();
        let r = rect(self.x, self.y, self.w, h);
        card(ui, r);
        let mut v = vec![];
        let mut y = self.y;
        for (i, h) in rows.iter().enumerate() {
            if i > 0 {
                let px = 1.0 / ui.c.px_scale();
                ui.c.fill(rect(r.l + px, y, r.w() - px * 2.0, px), ui.th.card_line.mix(ui.th.line, 0.5));
            }
            v.push(rect(r.l + PAD, y, r.w() - PAD * 2.0, *h));
            y += h;
        }
        self.y = y + 4.0;
        v
    }
    fn gap(&mut self) {
        self.y += 20.0;
    }
}

/// The background of a group of settings.
fn card(ui: &Ui, r: Rect) {
    ui.c.fill_round(r, RADIUS, ui.th.card);
    ui.c.hairline_round(r, RADIUS, ui.th.card_line);
}

/// The place for a control at the right side of a row.
fn ctl(r: Rect, w: f32, h: f32) -> Rect {
    rect(r.r - w, r.center().y - h / 2.0, w, h).round()
}
/// A switch. The word at its left side tells the state.
fn toggle(ui: &mut Ui, f: &mut Flow, name: &str, title: &str, note: &str, v: &mut bool) -> bool {
    let st = ts(14.0, ui.th.text.alpha(if ui.enabled { 1.0 } else { 0.4 }));
    let w = |s: &str| ui.c.measure(s, &st, 0.0).0.ceil();
    let word = w(tr("On")).max(w(tr("Off")));
    let r = f.row(ui, title, note, 40.0 + 12.0 + word);
    ui.name_next(title);
    let b = ctl(r, 40.0, 20.0);
    let changed = ui.toggle(id(name), b, v);
    let s = if *v { tr("On") } else { tr("Off") };
    ui.c.text(s, rect(b.l - 12.0 - word, r.t, word, r.h()), &st.right());
    changed
}
/// A value with a menu at the right side of a row.
fn select(ui: &mut Ui, f: &mut Flow, name: &str, title: &str, note: &str, items: &[&str], sel: usize) -> Option<usize> {
    let text = items.get(sel).copied().unwrap_or("");
    let w = (ui.c.measure(text, &ts(14.0, ui.th.text), 0.0).0.min(260.0).ceil() + 44.0).max(96.0);
    let r = f.row(ui, title, note, w);
    ui.name_next(title);
    ui.dropdown(id(name), ctl(r, w, CTL), text, items, Some(sel))
}
fn slider(ui: &mut Ui, f: &mut Flow, name: &str, title: &str, v: &mut f32, ends: Option<(&str, &str)>, ticks: usize) {
    let st = ts(12.0, ui.th.text2);
    let w = |s: &str| ui.c.measure(s, &st, 0.0).0.ceil();
    let (lw, hw) = ends.map_or((0.0, 0.0), |(lo, hi)| (w(lo) + 10.0, w(hi) + 10.0));
    let r = f.row(ui, title, "", 170.0 + lw + hw);
    let b = ctl(r, 170.0, 24.0).offset(-hw, 0.0);
    if let Some((lo, hi)) = ends {
        ui.c.text(hi, rect(b.r + 10.0, b.t, hw, b.h()), &st);
        ui.c.text(lo, rect(b.l - lw, b.t, lw - 10.0, b.h()), &st);
    }
    ui.name_next(title);
    ui.slider_ticks(id(name), b, v, 0.0, 1.0, 0.01, ticks);
}
/// A row with a button.
fn action(ui: &mut Ui, f: &mut Flow, name: &str, title: &str, note: &str, text: &str) -> bool {
    let w = ui.button_width(text);
    let r = f.row(ui, title, note, w);
    ui.button(id(name), ctl(r, w, CTL), text, Kind::Normal).clicked
}
fn pick_str(items: &[(&str, &str)], v: &mut String, n: Option<usize>) {
    if let Some(i) = n.and_then(|n| items.get(n)) {
        *v = i.0.to_string();
    }
}
fn pos(items: &[(&str, &str)], v: &str) -> usize {
    items.iter().position(|i| i.0 == v).unwrap_or(0)
}
fn names<'a>(items: &[(&'a str, &'a str)]) -> Vec<&'a str> {
    items.iter().map(|i| i.1).collect()
}

// --- Pages ---

impl Prefs {
    fn general(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("App"), "");
        let mut langs = vec![("", tr("Automatic (Windows)")), ("-", "")];
        langs.extend(lang::list());
        let n = select(ui, f, "language", tr("Language"), "", &names(&langs), pos(&langs, &self.s.language));
        if n.is_some() {
            pick_str(&langs, &mut self.s.language, n);
            ui.defer(|| {
                window::all().iter().for_each(|w| w.invalidate());
                if let Some(w) = window::find::<Prefs>() {
                    w.set_title(tr("Glint Settings"));
                }
            });
        }
        if toggle(ui, f, "login", tr("Launch at login"), "", &mut self.s.launch_at_login) {
            install::set_autostart(self.s.launch_at_login);
        }
        let th = [("system", tr("Match Windows")), ("light", tr("Light")), ("dark", tr("Dark"))];
        let n = select(ui, f, "theme", tr("Appearance"), "", &names(&th), pos(&th, &self.s.theme));
        if n.is_some() {
            pick_str(&th, &mut self.s.theme, n);
            ui.defer(|| {
                app::refresh_theme();
                window::all().iter().for_each(|w| w.invalidate());
            });
        }
        toggle(ui, f, "warm", tr("Keep Glint ready"), tr("Captures open at once. The waiting process does not use the CPU."), &mut self.s.keep_warm);
        f.gap();

        f.head(ui, tr("Capture"), "");
        toggle(ui, f, "hide-icons", tr("Hide desktop icons while capturing"), tr("The icons come back after the capture."), &mut self.s.hide_icons);
        f.gap();

        f.head(ui, tr("Sounds"), "");
        toggle(ui, f, "sounds", tr("Play sounds"), "", &mut self.s.sounds);
        let kinds = [("camera", tr("Camera")), ("pop", "Pop"), ("click", tr("Click")), ("glass", tr("Glass"))];
        ui.enabled = self.s.sounds;
        let n = select(ui, f, "shutter", tr("Capture sound"), "", &names(&kinds), pos(&kinds, &self.s.shutter));
        if n.is_some() {
            pick_str(&kinds, &mut self.s.shutter, n);
            // The new sound plays after the settings are stored.
            app::after(60, || util::play(util::Sound::Shutter));
        }
        ui.enabled = true;
        f.gap();

        f.head(ui, tr("Export"), "");
        let p = self.s.export_path();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(p.display().to_string());
        let st = ts(14.0, ui.th.text2);
        let w = ui.c.measure(&name, &st, 0.0).0.min(200.0).ceil() + 25.0;
        f.room = w + 16.0;
        let chosen = action(ui, f, "export-dir", tr("Export location"), tr("The folder for all Save actions of the app."), tr("Choose..."));
        let q = ctl(f.last, w, CTL).offset(-f.used - 16.0, 0.0);
        let o = ui.interact(id("export-open"), q);
        ui.c.icon("folder", rect(q.l, q.t, 16.0, q.h()), 16.0, ui.th.accent_text);
        ui.c.text(&name, Rect { l: q.l + 23.0, r: q.r + 2.0, ..q }, &TextStyle { color: ui.th.accent_text.mix(ui.th.text, 0.3 * o.h), ..st });
        ui.tooltip(&o, q, &p.display().to_string());
        if o.clicked {
            let _ = std::fs::create_dir_all(&p);
            util::open_path(&p);
        }
        if chosen {
            let h = ui.win;
            ui.defer(move || {
                if let Some(d) = util::pick_open(h, true, &[]).into_iter().next() {
                    change(h, move |s| s.export_dir = d.to_string_lossy().to_string());
                }
            });
        }
        f.gap();

        f.head(ui, tr("After Capture"), tr("What happens after a screenshot or a recording."));
        let mut list = vec![
            (tr("Show Quick Access Overlay"), true, true),
            (tr("Copy to clipboard"), true, true),
            (tr("Save to the export location"), true, true),
            (tr("Open Annotate"), true, false),
            (tr("Open Video Editor"), false, true),
            (tr("Pin to the screen"), true, false),
        ];
        if cloud::target().is_some() {
            list.push((tr("Upload to the cloud"), true, true));
        }
        let mut hs = vec![36.0];
        hs.extend(vec![42.0; list.len()]);
        let r = f.table(ui, &hs);
        let st = ts(12.0, ui.th.text2);
        let col = |r: Rect, n: usize| rect(r.r - 208.0 + 108.0 * n as f32, r.t, 104.0, r.h());
        ui.c.text(tr("Action"), r[0], &st);
        ui.c.text(tr("Screenshot"), col(r[0], 0), &st.center());
        ui.c.text(tr("Recording"), col(r[0], 1), &st.center());
        for (i, (name, shot, rec)) in list.iter().enumerate() {
            let row = r[i + 1];
            ui.c.text(name, row, &ts(14.0, ui.th.text));
            for (k, on) in [shot, rec].iter().enumerate() {
                let c = col(row, k).center();
                if !**on {
                    ui.c.fill(Rect::centered(c, 8.0, 1.0), ui.th.text3);
                    continue;
                }
                let a = if k == 0 { &mut self.s.after_shot } else { &mut self.s.after_rec };
                let v = [&mut a.overlay, &mut a.copy, &mut a.save, &mut a.edit, &mut a.pin, &mut a.upload];
                let v = v.into_iter().nth([0, 1, 2, 3, 3, 4, 5][i]).unwrap();
                ui.name_next(&format!("{name}, {}", [tr("Screenshot"), tr("Recording")][k]));
                ui.checkbox(idn("after", i * 2 + k), Rect::centered(c, 18.0, 28.0), "", v);
            }
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui, f: &mut Flow) {
        let q = self.search.trim().to_lowercase();
        let mut group = "";
        let hit = |a: &(&str, &'static str, &'static str, &str)| q.is_empty() || tr(a.1).to_lowercase().contains(&q) || tr(a.2).to_lowercase().contains(&q);
        let mut any = false;
        if !self.print_free && self.s.shortcuts.values().any(|v| v == "PrintScreen") {
            let at = f.y;
            f.room = 32.0;
            let (title, note) = (tr("Windows uses the PrintScreen key for the Snipping Tool"), tr("Glint can take over the key."));
            // The row moves to the right of the warning sign.
            let used = ui.button_width(tr("Use for Glint"));
            let h = f.row(ui, "", " ", used).h();
            let r = rect(f.x, at, f.w, h);
            ui.c.fill_round(r, RADIUS, if ui.th.dark { rgb(0x433519) } else { rgb(0xfff4ce) });
            ui.c.hairline_round(r, RADIUS, ui.th.card_line);
            ui.c.icon("f-warning", rect(r.l + PAD, r.t, 20.0, h), 18.0, if ui.th.dark { rgb(0xfce100) } else { rgb(0x9d5d00) });
            ui.c.text(title, rect(r.l + PAD + 32.0, r.t + 13.0, r.w() - used - 80.0, 20.0), &ts(14.0, ui.th.text));
            ui.c.text(note, rect(r.l + PAD + 32.0, r.t + 34.0, r.w() - used - 80.0, 17.0), &ts(12.0, ui.th.text2));
            if ui.button(id("take-print"), ctl(f.last, used, CTL), tr("Use for Glint"), Kind::Normal).clicked {
                install::take_print_screen();
                self.print_free = true;
                notify();
            }
            f.gap();
        }
        for i in 0..ACTIONS.len() {
            if ACTIONS[i].2 == group {
                continue;
            }
            group = ACTIONS[i].2;
            let list: Vec<usize> = (0..ACTIONS.len()).filter(|k| ACTIONS[*k].2 == group && hit(&ACTIONS[*k])).collect();
            if list.is_empty() {
                continue;
            }
            any = true;
            f.head(ui, tr(group), "");
            let r = f.table(ui, &vec![44.0; list.len()]);
            for (k, a) in list.iter().enumerate() {
                self.shortcut_row(ui, r[k], *a);
            }
            f.gap();
        }
        let list: Vec<usize> = (0..TOOL_KEYS.len()).filter(|k| q.is_empty() || tr(TOOL_KEYS[*k].1).to_lowercase().contains(&q)).collect();
        if !list.is_empty() {
            any = true;
            f.head(ui, tr("Annotate Tools"), tr("One letter for each tool. The letters work in the image editor."));
            let r = f.table(ui, &vec![44.0; list.len()]);
            for (k, n) in list.into_iter().enumerate() {
                let (name, label, _) = TOOL_KEYS[n];
                let cur = tool_key(&self.s, name).map(String::from);
                if self.key_field(ui, r[k], 1000 + n, tr(label), &format!("tool:{name}"), cur) {
                    self.s.tool_keys.insert(name.into(), String::new());
                }
            }
            f.gap();
        }
        if !any {
            ui.c.text(tr("No shortcut has this name."), rect(f.x, f.y + 40.0, f.w, 24.0), &ts(14.0, ui.th.text2).center());
            f.y += 80.0;
            return;
        }
        let w = ui.button_width(tr("Reset Defaults"));
        let b = rect(f.x + f.w - w, f.y, w, CTL);
        if ui.button(id("keys-reset"), b, tr("Reset Defaults"), Kind::Normal).clicked {
            self.s.shortcuts = Settings::default().shortcuts;
            self.s.tool_keys.clear();
        }
        f.y += CTL;
    }

    fn shortcut_row(&mut self, ui: &mut Ui, r: Rect, n: usize) {
        let (cmd, name, ..) = ACTIONS[n];
        let cur = self.s.shortcuts.get(cmd).cloned();
        if self.key_field(ui, r, n, tr(name), cmd, cur) {
            self.s.shortcuts.remove(cmd);
        }
    }

    /// A row with a field that records a shortcut. Returns true when the user removes the shortcut.
    fn key_field(&mut self, ui: &mut Ui, r: Rect, n: usize, name: &str, cmd: &str, cur: Option<String>) -> bool {
        let th = ui.th;
        let mut remove = false;
        ui.c.text(name, Rect { r: r.r - 230.0, ..r }, &ts(14.0, th.text));
        let b = ctl(r, 190.0, CTL);
        let on = self.rec.as_deref() == Some(cmd);
        let tool = cmd.starts_with("tool:");
        // The small button that removes the shortcut lies on top of the field.
        let x = rect(b.r - 28.0, b.t + 4.0, 24.0, 24.0);
        let ox = (cur.is_some() && !on && ui.hovering(b)).then(|| ui.interact(idn("sc-x", n), x));
        let o = ui.interact_below(idn("sc", n), b);
        ui.node(o.id, b, Role::Button, name).text = cur.as_ref().map_or(tr("Not set").into(), |k| lang::keys(k));
        let t = ui.anim(idn("sc-on", n), if on { 1.0 } else { 0.0 }, 24.0);
        ui.raised(b, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p).mix(th.field_focus, t), 1.0);
        if t > 0.01 {
            ui.c.clip(Rect { t: b.b - 2.0, ..b }, || ui.c.fill_round(b, RADIUS, th.accent.alpha(t)));
        }
        if on {
            ui.c.text(if tool { tr("Press a letter...") } else { tr("Press the keys...") }, b, &ts(14.0, th.text2).center());
        } else if let Some(k) = &cur {
            ui.c.text(&lang::keys(k).replace('+', " + "), b, &ts(14.0, th.text).center());
            if self.blocked.contains(k) {
                let w = rect(b.l - 28.0, b.t, 18.0, b.h());
                ui.c.icon("triangle-alert", w, 16.0, if th.dark { rgb(0xfce100) } else { rgb(0x9d5d00) });
                let ow = ui.interact(idn("sc-warn", n), w);
                ui.tooltip(&ow, w, tr("Another app uses this shortcut"));
            }
            if let Some(ox) = ox {
                ui.c.fill_round(x, RADIUS, th.popover);
                ui.c.fill_round(x, RADIUS, th.subtle.alpha(ox.h));
                ui.c.icon("x", x, 13.0, th.text2.mix(th.text, ox.h));
                remove = ox.clicked;
            }
        } else {
            ui.c.text(if tool { tr("Record letter") } else { tr("Record shortcut") }, b, &ts(14.0, th.text3).center());
        }
        if o.clicked && !on {
            self.rec = Some(cmd.to_string());
            ui.m.focus = None;
            ui.defer(|| {
                ipc::to_agent("suspend-keys");
            });
        }
        remove
    }

    /// Gives a letter to an editor tool. Another tool with this letter loses it.
    fn set_tool_key(&mut self, ui: &mut Ui, tool: &str, key: char) {
        let old = TOOL_KEYS.iter().find(|t| t.0 != tool && tool_key(&self.s, t.0) == Some(key));
        if let Some((name, before, _)) = old {
            self.s.tool_keys.insert(name.to_string(), String::new());
            ui.defer(move || toast::show_long("keyboard", &trf!("{0} moved", key), &trf!("\"{0}\" has no letter now.", tr(before))));
        }
        self.s.tool_keys.insert(tool.into(), key.into());
    }

    /// Takes the next key combination for the shortcut that the user records.
    fn record_keys(&mut self, ui: &mut Ui) {
        let Some(cmd) = self.rec.clone() else { return };
        let mut done = false;
        for k in &ui.i.keys {
            let vk = VIRTUAL_KEY(k.vk);
            let modifier = matches!(
                vk,
                VK_CONTROL | VK_SHIFT | VK_MENU | VK_LWIN | VK_RWIN | VK_LCONTROL | VK_RCONTROL | VK_LSHIFT | VK_RSHIFT | VK_LMENU | VK_RMENU
            );
            if modifier {
                continue;
            }
            let win = unsafe { (GetKeyState(VK_LWIN.0 as i32) | GetKeyState(VK_RWIN.0 as i32)) < 0 };
            let plain = !k.ctrl && !k.alt && !win;
            if vk == VK_ESCAPE && plain && !k.shift {
                done = true;
                break;
            }
            if let Some(tool) = cmd.strip_prefix("tool:") {
                if matches!(vk, VK_BACK | VK_DELETE) && plain {
                    self.s.tool_keys.insert(tool.into(), String::new());
                } else if plain && (b'A' as u16..=b'Z' as u16).contains(&k.vk) {
                    self.set_tool_key(ui, tool, k.vk as u8 as char);
                } else {
                    continue;
                }
                done = true;
                break;
            }
            if matches!(vk, VK_BACK | VK_DELETE) && plain && !k.shift {
                self.s.shortcuts.remove(&cmd);
                done = true;
                break;
            }
            let Some(name) = keys::name(k.vk) else { continue };
            // A letter or a digit alone would block normal typing.
            let alone_ok = (VK_F1.0..=VK_F24.0).contains(&k.vk) || matches!(vk, VK_SNAPSHOT | VK_PAUSE | VK_SCROLL | VK_INSERT);
            if plain && !alone_ok {
                continue;
            }
            let mut s = String::new();
            for (on, n) in [(k.ctrl, "Ctrl+"), (win, "Win+"), (k.alt, "Alt+"), (k.shift, "Shift+")] {
                if on {
                    s += n;
                }
            }
            s += &name;
            // One combination belongs to one action.
            let old = self.s.shortcuts.iter().find(|(c, v)| **v == s && **c != cmd).map(|(c, _)| c.clone());
            if let Some(a) = old.and_then(|c| ACTIONS.iter().find(|a| a.0 == c)) {
                let (keys, before) = (lang::keys(&s).replace('+', " + "), tr(a.1));
                ui.defer(move || toast::show_long("keyboard", &trf!("{0} moved", keys), &trf!("\"{0}\" has no shortcut now.", before)));
            }
            self.s.shortcuts.retain(|_, v| *v != s);
            self.s.shortcuts.insert(cmd.clone(), s);
            done = true;
            break;
        }
        if done || ui.i.pressed && ui.m.active.is_none() {
            self.rec = None;
            ui.defer(|| {
                ipc::to_agent("resume-keys");
            });
        }
    }

    fn quick(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("Appearance"), "");
        if let Some(n) = select(ui, f, "qa-side", tr("Position on screen"), "", &[tr("Left"), tr("Right")], self.s.qa_right as usize) {
            self.s.qa_right = n == 1;
        }
        toggle(ui, f, "qa-follow", tr("Move to active screen"), tr("The active screen is the screen with the cursor."), &mut self.s.qa_follow_mouse);
        slider(ui, f, "qa-size", tr("Overlay size"), &mut self.s.qa_size, None, 5);
        f.gap();
        f.head(ui, tr("Behavior"), "");
        toggle(ui, f, "qa-auto", tr("Auto-close"), "", &mut self.s.qa_auto_close);
        ui.enabled = self.s.qa_auto_close;
        let acts = [("close", tr("Close")), ("save", tr("Save and Close"))];
        let n = select(ui, f, "qa-act", tr("Action"), "", &names(&acts), pos(&acts, &self.s.qa_auto_action));
        pick_str(&acts, &mut self.s.qa_auto_action, n);
        let secs = [5, 10, 15, 30, 60, 120, 300, 600];
        let labels = [tr("5 seconds"), tr("10 seconds"), tr("15 seconds"), tr("30 seconds"), tr("1 minute"), tr("2 minutes"), tr("5 minutes"), tr("10 minutes")];
        let cur = secs.iter().position(|s| *s == self.s.qa_auto_secs).unwrap_or(3);
        if let Some(n) = select(ui, f, "qa-secs", tr("Interval"), "", &labels, cur) {
            self.s.qa_auto_secs = secs[n];
        }
        ui.enabled = true;
        toggle(ui, f, "qa-drag", tr("Close after dragging"), tr("Hold Alt to keep the item on the overlay after a drag."), &mut self.s.qa_close_after_drag);
        let n = select(
            ui,
            f,
            "qa-save",
            tr("Save button behavior"),
            tr("Hold Alt to use the other behavior."),
            &[tr("Save to export location"), tr("Ask for destination")],
            self.s.qa_ask_dest as usize,
        );
        if let Some(n) = n {
            self.s.qa_ask_dest = n == 1;
        }
    }

    fn cloud(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("Your Clouds"), tr("Glint sends a file only to your own account, and only when you upload it."));
        let all = cloud::accounts();
        for c in cloud::ALL {
            self.cloud_row(ui, f, c, all.iter().find(|a| a.cloud == c));
        }
        f.gap();

        f.head(ui, tr("Uploads"), "");
        ui.enabled &= !all.is_empty();
        let on = ui.enabled;
        if all.len() > 1 {
            let names: Vec<&str> = all.iter().map(|a| a.cloud.name()).collect();
            let cur = all.iter().position(|a| Some(a.cloud) == cloud::target()).unwrap_or(0);
            if let Some(n) = select(ui, f, "cloud-to", tr("Upload to"), "", &names, cur) {
                self.s.cloud = all[n].cloud.key().into();
            }
        }
        toggle(ui, f, "cloud-shot", tr("Upload each screenshot"), "", &mut self.s.after_shot.upload);
        toggle(ui, f, "cloud-rec", tr("Upload each recording"), "", &mut self.s.after_rec.upload);
        toggle(ui, f, "cloud-link", tr("Create a link"), tr("Everyone who has the link can open the file."), &mut self.s.cloud_link);
        ui.enabled = on && self.s.cloud_link;
        toggle(ui, f, "cloud-copy", tr("Copy the link"), tr("After an upload, the link replaces the content of the clipboard."), &mut self.s.cloud_copy);
        ui.enabled = true;
    }

    /// One cloud with its account and the button for the sign-in.
    fn cloud_row(&mut self, ui: &mut Ui, f: &mut Flow, c: Cloud, acc: Option<&cloud::Account>) {
        let th = ui.th;
        let (key, waits) = (c.key(), cloud::waiting() == Some(c));
        let ready = c != Cloud::Mega || cloud::mega_installed();
        let form = self.cloud_form == Some(c) && !waits;
        let note = match acc {
            _ if waits && c == Cloud::Mega => tr("Sign in to the window of MEGAcmd: login name@example.com").to_string(),
            _ if waits => match cloud::download() {
                Some(100..) => tr("Installing rclone...").into(),
                Some(p) => trf!("Downloading rclone: {0} %", p),
                None if cloud::uses_rclone(c) => tr("Continue in your browser. The page shows the name rclone.").into(),
                None => tr("Continue in your browser...").into(),
            },
            Some(a) if a.lost => tr("The sign-in is not valid any more.").into(),
            Some(a) if a.app == cloud::RCLONE && a.name.is_empty() => tr("Connected with rclone. Files go to the folder Glint.").into(),
            Some(a) if a.app == cloud::RCLONE => trf!("{0} through rclone", a.name),
            Some(a) => a.name.clone(),
            None if !ready => tr("Needs the free app MEGAcmd from MEGA.").into(),
            None if c == Cloud::Nextcloud => tr("Your own server.").into(),
            None if c == Cloud::Google && !cloud::has_key(c) => tr("Needs a free app key from Google.").into(),
            None if c == Cloud::Dropbox && !cloud::uses_rclone(c) => tr("Files go to the folder Apps/Glint.").into(),
            None => tr("Files go to the folder Glint.").into(),
        };
        if waits && cloud::download().is_some() {
            ui.wake_in(0.2);
        }
        let high = 64.0 + if form { self.cloud_form_height(ui, f.w - 2.0 * PAD, c) } else { 0.0 };
        let r = rect(f.x, f.y, f.w, high);
        card(ui, r);
        f.y += high + 4.0;
        let q = rect(r.l + PAD, r.t, r.w() - 2.0 * PAD, 64.0);
        let tile = rect(q.l, q.center().y - 18.0, 36.0, 36.0);
        if self.cloud_logos.is_empty() {
            self.cloud_logos = cloud::ALL.into_iter().map(cloud_logo).collect();
        }
        if let Some(i) = &self.cloud_logos[c as usize] {
            ui.c.image(i, tile, 1.0);
        }

        // --- Buttons, from right to left ---
        let mut x = q.r;
        let mut button = |ui: &mut Ui, name: &str, label: &str, kind: Kind| {
            let w = ui.button_width(label).max(96.0);
            x -= w;
            let b = rect(x, q.center().y - CTL / 2.0, w, CTL);
            x -= 8.0;
            // Without the name of the cloud, all these buttons sound the same in a screen reader.
            ui.node(id(name) ^ id(key), b, Role::Button, &format!("{}: {label}", c.name()));
            ui.button(id(name) ^ id(key), b, label, kind).clicked
        };
        let lost = acc.is_some_and(|a| a.lost);
        if waits {
            if button(ui, "cloud-stop", tr("Cancel"), Kind::Normal) {
                cloud::cancel_sign_in();
            }
        } else if !ready && acc.is_none() {
            if button(ui, "cloud-get", tr("Get MEGAcmd"), Kind::Normal) {
                util::open_url(cloud::MEGA_PAGE);
            }
        } else {
            if acc.is_some() && button(ui, "cloud-off", tr("Disconnect"), Kind::Normal) {
                cloud::disconnect(c);
            }
            if (acc.is_none() || lost) && button(ui, "cloud-on", if lost { tr("Sign In") } else { tr("Connect") }, Kind::Normal) {
                // The user must agree to the download of a tool.
                let tool = cloud::uses_rclone(c);
                if c == Cloud::Nextcloud || if tool { !cloud::rclone_installed() } else { !cloud::has_key(c) } {
                    self.cloud_form = if form && self.cloud_own != tool { None } else { Some(c) };
                    self.cloud_own = !tool;
                    self.cloud_server = acc.map(|a| a.server.clone()).unwrap_or_default();
                    self.cloud_wrong = false;
                    ui.m.focus = Some(id(if tool { "cloud-go" } else { "cloud-field" }));
                } else {
                    self.cloud_form = None;
                    cloud::connect(c, "");
                }
            }
            // The user can enter an own app key, and change it again.
            let free = acc.is_none_or(|a| a.app == cloud::RCLONE) && matches!(c, Cloud::OneDrive | Cloud::Dropbox);
            if free || self.s.cloud_keys.get(key).is_some_and(|k| !k.is_empty()) {
                x -= 32.0;
                let b = rect(x, q.center().y - CTL / 2.0, 32.0, CTL);
                x -= 8.0;
                if ui.icon_button(id("cloud-key") ^ id(key), b, ib("settings", tr("App key"))).clicked {
                    self.cloud_form = if form && self.cloud_own { None } else { Some(c) };
                    self.cloud_own = true;
                    ui.m.focus = Some(id("cloud-field"));
                }
            }
        }
        let text = rect(tile.r + 14.0, q.t, x - tile.r - 22.0, q.h());
        ui.c.text(c.name(), rect(text.l, q.t + 13.0, text.w(), 20.0), &ts(14.0, th.text));
        let warn = if th.dark { rgb(0xfce100) } else { rgb(0x9d5d00) };
        let mut line = rect(text.l, q.t + 34.0, text.w(), 17.0);
        if acc.is_some() && !lost && !waits {
            ui.c.icon("check", rect(line.l, line.t + 1.0, 15.0, 15.0), 15.0, if th.dark { rgb(0x6ccb5f) } else { rgb(0x0f7b0f) });
            line.l += 20.0;
        }
        ui.c.text(&note, line, &ts(12.0, if lost { warn } else { th.text2 }));
        if form {
            self.cloud_fields(ui, Rect { t: r.t + 64.0, l: q.l, r: q.r, b: r.b }, c);
        }
    }

    /// The text above the fields for a cloud.
    fn form_note(&self, c: Cloud) -> String {
        if !self.cloud_own {
            let first = trf!("Glint signs in through the free open source tool rclone. It downloads this tool from rclone.org one time ({0} MB).", cloud::RCLONE_MEGABYTES);
            let second = trf!("The sign-in page shows the name rclone. The access includes all files in {0}, but Glint uses only the folder Glint.", c.name());
            return format!("{first}\n{second}");
        }
        if matches!(c, Cloud::OneDrive | Cloud::Dropbox) {
            return trf!("With an own app key, Glint signs in to {0} without rclone. Register Glint one time in your account. This is free.", c.name());
        }
        trf!("{0} needs to know the app. Register Glint one time in your account. This is free, and Glint then uses your key.", c.name())
    }
    fn cloud_form_height(&self, ui: &Ui, w: f32, c: Cloud) -> f32 {
        if c == Cloud::Nextcloud {
            return if self.cloud_wrong { 72.0 } else { 48.0 };
        }
        let st = ts(12.0, ui.th.text2).wrap().top();
        let fields = if self.cloud_own { cloud::key_fields(c).len() } else { 0 };
        ui.c.measure(&self.form_note(c), &st, w).1.ceil() + 12.0 + 40.0 * fields as f32 + 52.0
    }
    /// The fields for the address of a server or for an own app key.
    fn cloud_fields(&mut self, ui: &mut Ui, r: Rect, c: Cloud) {
        let th = ui.th;
        let connect = tr("Connect");
        let bw = ui.button_width(connect).max(96.0);
        if c == Cloud::Nextcloud {
            let b = rect(r.r - bw, r.t, bw, CTL);
            let hint = tr("Address, such as cloud.example.com");
            let (changed, enter, _) = ui.text_field(id("cloud-field"), rect(r.l, r.t, r.w() - bw - 8.0, CTL), &mut self.cloud_server, hint, None);
            self.cloud_wrong &= !changed;
            if self.cloud_wrong {
                let warn = if th.dark { rgb(0xfce100) } else { rgb(0x9d5d00) };
                ui.c.text(tr("Enter the address of a server with https."), rect(r.l, r.t + CTL + 5.0, r.w(), 18.0), &ts(12.0, warn));
            }
            if ui.button(id("cloud-go"), b, connect, Kind::Primary).clicked || enter {
                match cloud::nextcloud_server(&self.cloud_server) {
                    Some(s) => {
                        self.cloud_form = None;
                        cloud::connect(c, &s);
                    }
                    None => self.cloud_wrong = true,
                }
            }
            return;
        }
        let st = ts(12.0, th.text2).wrap().top();
        let note = self.form_note(c);
        let nh = ui.c.measure(&note, &st, r.w()).1.ceil();
        ui.c.text(&note, rect(r.l, r.t, r.w(), nh + 1.0), &st);
        let mut y = r.t + nh + 12.0;
        if !self.cloud_own {
            let label = tr("Download and Connect");
            let w = ui.button_width(label);
            if ui.button(id("cloud-go"), rect(r.r - w, y, w, CTL), label, Kind::Primary).clicked {
                self.cloud_form = None;
                cloud::connect(c, "");
            }
            let label = tr("Use an Own App Key");
            if ui.button(id("cloud-own"), rect(r.l, y, ui.button_width(label), CTL), label, Kind::Normal).clicked {
                self.cloud_own = true;
                ui.m.focus = Some(id("cloud-field"));
            }
            return;
        }
        let mut full = true;
        for (i, (name, label)) in cloud::key_fields(c).iter().enumerate() {
            ui.c.text(tr(label), rect(r.l, y, 176.0, CTL), &ts(14.0, th.text));
            let v = self.s.cloud_keys.entry(name.to_string()).or_default();
            ui.name_next(tr(label));
            ui.text_field(if i == 0 { id("cloud-field") } else { idn("cloud-field", i) }, rect(r.l + 184.0, y, r.w() - 184.0, CTL), v, "", None);
            full &= !v.trim().is_empty();
            y += 40.0;
        }
        let b = rect(r.r - bw, y, bw, CTL);
        ui.enabled &= full;
        let go = ui.button(id("cloud-go"), b, connect, Kind::Primary).clicked && full;
        ui.enabled = true;
        let mut x = r.l;
        for (name, label) in [("cloud-steps", tr("Show the Steps")), ("cloud-page", tr("Open Web Page"))] {
            let w = ui.button_width(label);
            if ui.button(id(name), rect(x, y, w, CTL), label, Kind::Normal).clicked {
                if name == "cloud-page" {
                    util::open_url(cloud::key_page(c));
                } else {
                    let p = app::data_dir().join("cloud-setup.txt");
                    if std::fs::write(&p, include_str!("../docs/cloud-setup.md")).is_ok() {
                        util::open_path(&p);
                    }
                }
            }
            x += w + 8.0;
        }
        if go {
            self.cloud_form = None;
            // The sign-in uses the stored settings.
            let s = self.s.clone();
            settings::update(|x| *x = s);
            notify();
            cloud::connect(c, "");
        }
    }

    fn wallpaper(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("Desktop"), "");
        let kind = if self.s.wallpaper == "desktop" { 0 } else if self.s.wallpaper.starts_with('#') { 1 } else { 2 };
        let own = Path::new(&self.s.wallpaper).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let list = [tr("Desktop wallpaper").to_string(), tr("Plain color").into(), if kind == 2 { own } else { tr("Image...").into() }];
        let list: Vec<&str> = list.iter().map(|s| s.as_str()).collect();
        let note = tr("Glint shows this picture behind window screenshots. Your real desktop does not change.");
        match select(ui, f, "wall", tr("Wallpaper"), note, &list, kind) {
            Some(0) => self.s.wallpaper = "desktop".into(),
            Some(1) => self.s.wallpaper = "#3A6EA5".into(),
            Some(_) => {
                let h = ui.win;
                ui.defer(move || {
                    if let Some(p) = util::pick_open(h, false, &[util::IMAGE_TYPES]).into_iter().next() {
                        change(h, move |s| s.wallpaper = p.to_string_lossy().to_string());
                    }
                });
            }
            None => {}
        }
        f.gap();
        let p = rect(f.x, f.y, 320.0, 190.0);
        ui.c.clip_round(p, PANEL_RADIUS, || self.draw_wall(ui.c, p));
        ui.c.hairline_round(p, PANEL_RADIUS, ui.th.line);
        if kind == 1 {
            let cur = Color::parse_hex(&self.s.wallpaper).unwrap_or(rgb(0x3a6ea5));
            let at = pt(p.r + 34.0, p.t + 18.0);
            if ui.wheel_swatch(id("wall-color"), at, 14.0, false).clicked {
                self.color = Some(ColorPop::full(cur));
                self.sheet = None;
            }
            ui.c.text(tr("Change the color"), rect(at.x + 24.0, at.y - 12.0, 200.0, 24.0), &ts(14.0, ui.th.text2));
            self.color_at = Rect::centered(at, 28.0, 28.0);
        }
        f.y += 206.0;
    }

    fn wall_color(&mut self, ui: &mut Ui) {
        let cur = Color::parse_hex(&self.s.wallpaper).unwrap_or(rgb(0x3a6ea5));
        if let Some(c) = &mut self.color {
            match c.ui(ui, self.color_at, cur) {
                Pick::Color(c) => self.s.wallpaper = c.hex(),
                Pick::Close => self.color = None,
                _ => {}
            }
        }
    }

    /// Draws the wallpaper that window screenshots get.
    fn draw_wall(&self, c: &Canvas, r: Rect) {
        let s = &self.s.wallpaper;
        if s == "desktop" {
            match &self.wall {
                Some(i) => c.image_cover(i, r, 0.0, 1.0),
                None => c.fill(r, crate::capture::desktop_color()),
            }
        } else if let Some(k) = Color::parse_hex(s).filter(|_| s.starts_with('#')) {
            c.fill(r, k);
        } else if let Some(i) = background::picture(s) {
            c.image_cover(&i, r, 0.0, 1.0);
        }
    }

    fn screenshots(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("Output"), "");
        let heic = crate::files::heic_ready();
        let mut fm = vec![("png", "PNG"), ("jpg", "JPEG"), ("webp", "WebP")];
        if heic {
            fm.push(("heic", "HEIC"));
        }
        let lossy = matches!(crate::files::ready_format(&self.s.format), "jpg" | "heic");
        let note = if heic { "" } else { tr("HEIC needs the HEVC extension from the Microsoft Store.") };
        let n = select(ui, f, "format", tr("File format"), note, &names(&fm), pos(&fm, &self.s.format));
        pick_str(&fm, &mut self.s.format, n);
        if lossy {
            let mut q = (self.s.jpg_quality as f32 - 40.0) / 60.0;
            slider(ui, f, "jpg-q", tr("Quality"), &mut q, Some((tr("Low"), tr("High"))), 0);
            self.s.jpg_quality = (40.0 + q * 60.0).round() as u32;
        }
        toggle(ui, f, "scale-1x", tr("Scale screenshots to 1x"), tr("Screens with a scale above 100 % give smaller files."), &mut self.s.scale_1x);
        toggle(ui, f, "border", tr("Add a 1 px border to all screenshots"), "", &mut self.s.border);
        let presets: Vec<String> = self.s.presets.iter().map(|p| p.name.clone()).collect();
        let mut items = vec![tr("None")];
        items.extend(presets.iter().map(|p| p.as_str()));
        let cur = presets.iter().position(|p| *p == self.s.auto_preset).map_or(0, |i| i + 1);
        let note = tr("Adds a background to each screenshot. You make presets in Annotate. Hold Shift during a capture to skip it.");
        if let Some(n) = select(ui, f, "preset", tr("Background preset"), note, &items, cur) {
            self.s.auto_preset = if n == 0 { String::new() } else { presets[n - 1].clone() };
        }
        f.gap();

        f.head(ui, tr("Capture"), "");
        let secs = [3, 5, 10, 15];
        let cur = secs.iter().position(|s| *s == self.s.timer_secs).unwrap_or(1);
        if let Some(n) = select(ui, f, "timer", tr("Self-Timer interval"), "", &[tr("3 seconds"), tr("5 seconds"), tr("10 seconds"), tr("15 seconds")], cur) {
            self.s.timer_secs = secs[n];
        }
        toggle(ui, f, "shot-cursor", tr("Show cursor on screenshots"), tr("For Fullscreen and Self-Timer captures."), &mut self.s.shot_cursor);
        toggle(ui, f, "freeze", tr("Freeze the screen"), tr("Menus and videos stay still while you select an area."), &mut self.s.freeze);
        f.gap();

        f.head(ui, tr("Window Screenshots"), "");
        let r = f.table(ui, &[128.0]);
        ui.c.text(tr("Background"), rect(r[0].l, r[0].t + 13.0, 200.0, 20.0), &ts(14.0, ui.th.text));
        let t = tr("Hold Shift during the capture to get a transparent background.");
        ui.c.text(t, rect(r[0].l, r[0].t + 34.0, r[0].w() - 272.0, 80.0), &ts(12.0, ui.th.text2).wrap().top());
        for (i, name) in [tr("With wallpaper"), tr("Transparent")].iter().enumerate() {
            let q = rect(r[0].r - 236.0 + 122.0 * i as f32, r[0].t + 16.0, 114.0, 74.0);
            let on = self.s.window_wallpaper == (i == 0);
            let o = ui.interact(idn("win-bg", i), q);
            ui.node(o.id, q, Role::Radio, name).on = Some(on);
            let c = ui.c;
            c.clip_round(q, RADIUS, || {
                if i == 0 {
                    self.draw_wall(c, q);
                } else {
                    crate::annotate::picker::checker(c, q, 8.0, ui.th.dark);
                }
                let w = Rect::centered(q.center(), 56.0, 38.0);
                c.shadow(w, 4.0, 10.0, 3.0, rgba(0, 0.45));
                c.fill_round(w, 4.0, rgb(0xf7f7f9));
                c.fill(rect(w.l + 6.0, w.t + 6.0, 20.0, 3.0), rgba(0, 0.3));
                c.line_flat(pt(w.r - 8.0, w.t + 5.0), pt(w.r - 5.0, w.t + 8.0), 0.8, rgba(0, 0.6));
                c.line_flat(pt(w.r - 5.0, w.t + 5.0), pt(w.r - 8.0, w.t + 8.0), 0.8, rgba(0, 0.6));
            });
            ui.c.hairline_round(q, RADIUS, ui.th.line);
            if on {
                ui.c.stroke_round(q.inset(-2.0), RADIUS + 2.0, 2.0, ui.th.accent);
            }
            let st = ts(12.0, if on { ui.th.text } else { ui.th.text2 }).center();
            ui.c.text(name, rect(q.l - 6.0, q.b + 6.0, q.w() + 12.0, 18.0), &st);
            if o.clicked {
                self.s.window_wallpaper = i == 0;
            }
        }
        slider(ui, f, "win-pad", tr("Padding"), &mut self.s.window_padding, None, 6);
        toggle(ui, f, "win-shadow", tr("Capture window shadow"), "", &mut self.s.window_shadow);
        f.gap();

        f.head(ui, tr("Crosshair"), "");
        let cm = [("off", tr("Disabled")), ("on", tr("Always enabled")), ("key", tr("While Ctrl is held"))];
        let n = select(ui, f, "cross", tr("Crosshair mode"), "", &names(&cm), pos(&cm, &self.s.crosshair));
        pick_str(&cm, &mut self.s.crosshair, n);
        toggle(ui, f, "magnifier", tr("Show magnifier"), tr("Shows the pixels and the color below the cursor."), &mut self.s.magnifier);
    }

    fn recording(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("General"), "");
        toggle(ui, f, "rec-ctl", tr("Show controls while recording"), "", &mut self.s.rec_controls);
        toggle(ui, f, "rec-rem", tr("Remember last selection"), tr("Record Now uses this area with one click."), &mut self.s.rec_remember);
        toggle(ui, f, "rec-dim", tr("Dim screen while recording"), "", &mut self.s.rec_dim);
        toggle(ui, f, "rec-count", tr("Show countdown"), "", &mut self.s.rec_countdown);
        toggle(ui, f, "rec-dnd", tr("\"Do Not Disturb\" while recording"), tr("Windows shows no notifications during a recording."), &mut self.s.rec_dnd);
        f.gap();

        f.head(ui, tr("Cursor"), "");
        toggle(ui, f, "rec-cursor", tr("Show cursor"), "", &mut self.s.rec_cursor);
        f.room = ui.button_width(tr("Options...")) + 12.0;
        toggle(ui, f, "rec-clicks", tr("Highlight clicks"), "", &mut self.s.rec_clicks);
        self.options(ui, f, "clicks-opt", Sheet::Clicks);
        f.gap();

        f.head(ui, tr("Keystrokes"), "");
        let note = tr("Without it, Studio Mode stores shortcuts but no typed text.");
        f.room = ui.button_width(tr("Options...")) + 12.0;
        toggle(ui, f, "rec-keys", tr("Show keystrokes"), note, &mut self.s.rec_keys);
        self.options(ui, f, "keys-opt", Sheet::Keys);
        f.gap();

        f.head(ui, tr("Video"), "");
        let fps = record::FRAME_RATES;
        let cur = fps.iter().position(|s| *s == self.s.rec_fps).unwrap_or(3);
        let names = fps.map(|n| format!("{n} fps"));
        if let Some(n) = select(ui, f, "fps", tr("Frame rate"), "", &names.each_ref().map(|s| s.as_str()), cur) {
            self.s.rec_fps = fps[n];
        }
        let hs = [0, 2160, 1440, 1080, 720];
        let cur = hs.iter().position(|s| *s == self.s.rec_max_h).unwrap_or(0);
        let note = tr("A lower resolution makes smaller files.");
        if let Some(n) = select(ui, f, "max-h", tr("Max resolution"), note, &[tr("Original"), "4K", "1440p", "1080p", "720p"], cur) {
            self.s.rec_max_h = hs[n];
        }
        toggle(ui, f, "rec-1x", tr("Scale videos to 1x"), "", &mut self.s.rec_1x);
        f.gap();

        f.head(ui, tr("Audio"), "");
        if self.mics.is_none() {
            self.mics = Some(record::audio::microphones());
        }
        let list = self.mics.clone().unwrap_or_default();
        device(ui, f, "mic", tr("Microphone"), &list, &mut self.s.rec_mic);
        let note = tr("Studio Mode always records it and mutes it when this is off.");
        toggle(ui, f, "sys-audio", tr("Record system audio"), note, &mut self.s.rec_sys_audio);
        let note = tr("Most players play only the first track, the microphone.");
        if let Some(n) = select(ui, f, "tracks", tr("Audio tracks"), note, &[tr("Single track"), tr("Separate tracks")], self.s.rec_split_audio as usize) {
            self.s.rec_split_audio = n == 1;
        }
        toggle(ui, f, "mono", tr("Record audio in mono"), "", &mut self.s.rec_mono);
        f.gap();

        f.head(ui, tr("Camera"), "");
        if self.cams.is_none() {
            self.cams = Some(record::camera::list());
        }
        let list = self.cams.clone().unwrap_or_default();
        let cam = &mut self.s.rec_camera;
        f.room = ui.button_width(tr("Options...")) + 12.0;
        device(ui, f, "cam", tr("Camera"), &list, cam);
        self.options(ui, f, "cam-opt", Sheet::Camera);
        f.gap();

        f.head(ui, tr("Studio Mode"), "");
        toggle(ui, f, "auto-zoom", tr("Zoom automatically"), tr("New recordings open with a zoom at each click."), &mut self.s.auto_zoom);
        f.gap();

        f.head(ui, "GIF", "");
        let fps = record::GIF_RATES;
        let cur = fps.iter().position(|s| *s == self.s.gif_fps).unwrap_or(2);
        let names = fps.map(|n| format!("{n} fps"));
        if let Some(n) = select(ui, f, "gif-fps", tr("Frame rate"), "", &names.each_ref().map(|s| s.as_str()), cur) {
            self.s.gif_fps = fps[n];
        }
        let ws = [480, 640, 800, 1080, 1280, 0];
        let cur = ws.iter().position(|s| *s == self.s.gif_width).unwrap_or(2);
        let labels = [tr("480 x auto"), tr("640 x auto"), tr("800 x auto (default)"), tr("1080 x auto"), tr("1280 x auto"), tr("Original")];
        if let Some(n) = select(ui, f, "gif-w", tr("Resolution"), "", &labels, cur) {
            self.s.gif_width = ws[n];
        }
        slider(ui, f, "gif-q", tr("Quality"), &mut self.s.gif_quality, Some((tr("Low"), tr("High"))), 9);
    }

    /// The "Options..." button at the left side of the control in the last row. It opens a small
    /// panel with more settings.
    fn options(&mut self, ui: &mut Ui, f: &Flow, name: &str, s: Sheet) {
        let q = ctl(f.last, ui.button_width(tr("Options...")), CTL).offset(-f.used - 12.0, 0.0);
        if ui.button(id(name), q, tr("Options..."), Kind::Normal).clicked {
            self.sheet = if self.sheet.is_some_and(|x| x.0 == s) { None } else { Some((s, q)) };
            self.color = None;
        }
    }

    fn sheets(&mut self, ui: &mut Ui) {
        let Some((kind, a)) = self.sheet else { return };
        let h = match kind {
            Sheet::Clicks | Sheet::Keys => 4.0 * 40.0 + 16.0,
            Sheet::Camera => 3.0 * 40.0 + 16.0,
        };
        let r = rect(a.r - 360.0, a.b + 6.0, 360.0, h);
        let r = if r.b > ui.size.b - 8.0 { r.offset(0.0, a.t - 6.0 - r.b) } else { r }.clamp_into(&ui.size.inset(8.0));
        let had_color = self.color.is_some();
        let mut open_color = false;
        ui.popover(r, |ui| {
            ui.block(r);
            panel(ui, r, PANEL_RADIUS);
            let f = &mut Flow { plain: true, ..Flow::new(r.l + 16.0, r.w() - 32.0, r.t + 8.0) };
            match kind {
                Sheet::Clicks => {
                    let q = f.row(ui, tr("Color"), "", 28.0);
                    ui.name_next(tr("Color"));
                    let c = pt(q.r - 14.0, q.center().y);
                    if ui.swatch(id("click-col"), c, 11.0, self.s.click_color, false).clicked {
                        open_color = true;
                    }
                    slider(ui, f, "click-size", tr("Size"), &mut self.s.click_size, None, 0);
                    if let Some(n) = select(ui, f, "click-fill", tr("Style"), "", &[tr("Outline"), tr("Filled")], self.s.click_filled as usize) {
                        self.s.click_filled = n == 1;
                    }
                    toggle(ui, f, "click-anim", tr("Animate clicks"), "", &mut self.s.click_animate);
                }
                Sheet::Keys => {
                    let k = [tr("Only with Ctrl, Alt or Win"), tr("All keys")];
                    if let Some(n) = select(ui, f, "keys-all", tr("Show"), "", &k, self.s.keys_all as usize) {
                        self.s.keys_all = n == 1;
                    }
                    slider(ui, f, "keys-size", tr("Size"), &mut self.s.keys_size, None, 0);
                    if let Some(n) = select(ui, f, "keys-light", tr("Appearance"), "", &[tr("Dark"), tr("Light")], self.s.keys_light as usize) {
                        self.s.keys_light = n == 1;
                    }
                    let p = [tr("Bottom center"), tr("Bottom left"), tr("Bottom right"), tr("Top center")];
                    if let Some(n) = select(ui, f, "keys-pos", tr("Position"), "", &p, self.s.keys_pos as usize % 4) {
                        self.s.keys_pos = n as u32;
                    }
                }
                Sheet::Camera => {
                    let sh = [("rounded", tr("Rounded")), ("circle", tr("Circle")), ("square", tr("Square")), ("rect", tr("Rectangle")), ("vertical", tr("Vertical"))];
                    let n = select(ui, f, "cam-shape", tr("Shape"), "", &names(&sh), pos(&sh, &self.s.cam_shape));
                    pick_str(&sh, &mut self.s.cam_shape, n);
                    slider(ui, f, "cam-size", tr("Size"), &mut self.s.cam_size, None, 0);
                    toggle(ui, f, "cam-flip", tr("Mirror the picture"), "", &mut self.s.cam_flip);
                }
            }
        });
        if open_color {
            self.color = Some(ColorPop::new(self.s.click_color));
        }
        if let Some(mut c) = self.color.take() {
            ui.layer += 1;
            let at = Rect::centered(pt(r.r - 30.0, r.t + 28.0), 26.0, 26.0);
            let p = c.ui(ui, at, self.s.click_color);
            ui.layer -= 1;
            match p {
                Pick::Color(k) => {
                    self.s.click_color = k;
                    self.color = Some(c);
                }
                Pick::Close => {}
                _ => self.color = Some(c),
            }
        }
        if ui.key(VK_ESCAPE, "") || !had_color && ui.pressed_outside(r) && !a.contains(ui.i.mouse) {
            self.sheet = None;
            self.color = None;
        }
    }

    fn annotate(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("Tools"), "");
        toggle(ui, f, "inv-arrow", tr("Inverse arrow direction"), tr("Hold Alt while you draw to turn the arrow around."), &mut self.s.inverse_arrow);
        toggle(ui, f, "smooth", tr("Smooth drawing"), "", &mut self.s.smooth_drawing);
        toggle(ui, f, "shadows", tr("Draw shadow on objects"), "", &mut self.s.object_shadow);
        toggle(ui, f, "smart-hl", tr("Highlighter follows the text"), tr("Hold Ctrl to draw freely."), &mut self.s.smart_highlight);
        toggle(ui, f, "rem-bg", tr("Remember the last background"), "", &mut self.s.remember_bg);
        toggle(ui, f, "expand", tr("Automatically expand canvas"), tr("The picture grows when a mark goes past its edge."), &mut self.s.auto_expand);
        f.gap();
        f.head(ui, tr("Window"), "");
        toggle(ui, f, "ann-top", tr("Always on top"), "", &mut self.s.annotate_top);
        f.gap();
        f.head(ui, tr("Accessibility"), "");
        toggle(ui, f, "col-names", tr("Show color names"), "", &mut self.s.color_names);
    }

    fn advanced(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, tr("File Name"), "");
        toggle(ui, f, "ask-name", tr("Ask for name after every capture"), "", &mut self.s.ask_name);
        let ex = util::expand_name(self.s.name_format(), self.s.name_utc, self.s.name_counter, tr("Window title"), tr("App"));
        let end = if self.s.name_scale { "@2x" } else { "" };
        let ex = format!("{ex}{end}.{}", self.s.format);
        if action(ui, f, "name-edit", tr("File name format"), &ex, tr("Customize...")) {
            self.naming = Some(self.s.name_format().to_string());
            self.before_naming = (self.s.name_utc, self.s.name_scale, self.s.name_counter);
            self.number = None;
            ui.m.focus = Some(id("name-field"));
            edit::select_all(ui, id("name-field"), "");
        }
        f.gap();

        f.head(ui, tr("Clipboard"), "");
        let cm = [("both", tr("File & Image (default)")), ("image", tr("Image only")), ("file", tr("File only"))];
        let n = select(ui, f, "clip", tr("Copy to clipboard"), tr("Change this if an app pastes the wrong content."), &names(&cm), pos(&cm, &self.s.clipboard));
        pick_str(&cm, &mut self.s.clipboard, n);
        f.gap();

        f.head(ui, tr("Capture History"), "");
        let days = [0, 1, 3, 7, 30, 90, 100_000];
        let cur = days.iter().position(|s| *s == self.s.history_days).unwrap_or(3);
        let labels = [tr("Off"), tr("1 day"), tr("3 days"), tr("1 week"), tr("1 month"), tr("3 months"), tr("Forever")];
        if let Some(n) = select(ui, f, "hist", tr("Keep history"), tr("Open old captures with \"Capture History\" in the tray menu."), &labels, cur) {
            self.s.history_days = days[n];
        }
        if self.history_size.is_none() {
            self.history_size = Some(folder_size(&history::root()));
        }
        let size = trf!("Size on disk: {0}", util::human_size(self.history_size.unwrap_or(0)));
        if action(ui, f, "hist-clear", &size, "", tr("Clear History...")) {
            let h = ui.win;
            ui.defer(move || {
                if util::confirm(h, tr("Clear the capture history"), tr("Delete all captures in the history?\n\nFiles that you saved in other folders stay."), tr("Delete")) {
                    // An open editor still needs its files.
                    history::list().iter().filter(|e| !crate::worker::in_editor(&e.id)).for_each(|e| {
                        crate::quick::close_id(&e.id);
                        e.delete();
                    });
                    if let Some(w) = window::get(h) {
                        w.with::<Prefs, _>(|p| p.history_size = None);
                        w.invalidate();
                    }
                }
            });
        }
        f.gap();

        f.head(ui, tr("Text Recognition"), "");
        if self.langs.is_none() {
            self.langs = Some(ocr::languages());
        }
        let mut list = vec![(String::new(), tr("Automatic (Windows languages)").to_string())];
        list.extend(self.langs.clone().unwrap_or_default());
        let labels: Vec<&str> = list.iter().map(|l| l.1.as_str()).collect();
        let cur = list.iter().position(|l| l.0 == self.s.ocr_lang).unwrap_or(0);
        if let Some(n) = select(ui, f, "ocr-lang", tr("Language"), "", &labels, cur) {
            self.s.ocr_lang = list[n].0.clone();
        }
        toggle(ui, f, "ocr-lines", tr("Keep line breaks"), "", &mut self.s.ocr_breaks);
        toggle(ui, f, "ocr-links", tr("Detect links"), "", &mut self.s.ocr_links);
        let note = tr("The recognition uses the languages that are installed in Windows.");
        if action(ui, f, "ocr-more", tr("More languages"), note, tr("Add a Language...")) {
            // The list is read again after the user comes back.
            self.langs = None;
            util::open_url("ms-settings:regionlanguage");
        }
        f.gap();

        f.head(ui, tr("All-In-One"), "");
        toggle(ui, f, "aio-rem", tr("Remember last selection"), "", &mut self.s.aio_remember);
        f.gap();

        f.head(ui, tr("Pinned Screenshots"), "");
        toggle(ui, f, "pin-round", tr("Rounded corners"), "", &mut self.s.pin_round);
        toggle(ui, f, "pin-shadow", tr("Shadow"), "", &mut self.s.pin_shadow);
        toggle(ui, f, "pin-border", tr("Border"), "", &mut self.s.pin_border);
        f.gap();

        f.head(ui, tr("API"), "");
        toggle(ui, f, "url-api", tr("Allow the glint:// URL scheme"), tr("Other apps can start captures, for example glint://capture-area."), &mut self.s.url_api);
        f.gap();

        let w = ui.button_width(tr("Reset All Settings..."));
        let b = rect(f.x + f.w - w, f.y, w, CTL);
        if ui.button(id("reset-all"), b, tr("Reset All Settings..."), Kind::Normal).clicked {
            let h = ui.win;
            ui.defer(move || {
                if util::confirm(h, tr("Reset all settings"), tr("Set all settings to their default values?"), tr("Reset")) {
                    change(h, |s| *s = Settings { welcomed: true, presets: s.presets.clone(), wallpapers: s.wallpapers.clone(), cloud_keys: s.cloud_keys.clone(), ..Settings::default() });
                    install::set_autostart(settings::get().launch_at_login);
                }
            });
        }
        f.y += CTL;
    }

    fn about(&mut self, ui: &mut Ui, f: &mut Flow) {
        let th = ui.th;
        // The name, the version and the purpose stand beside the logo.
        let r = f.table(ui, &[112.0])[0];
        if let Some(i) = &self.logo {
            ui.c.image(i, rect(r.l, r.t + 20.0, 72.0, 72.0), 1.0);
        }
        let x = r.l + 92.0;
        ui.c.text("Glint", rect(x, r.t + 17.0, 200.0, 28.0), &ts(20.0, th.text).w(600));
        let v = trf!("Version {0}", env!("CARGO_PKG_VERSION"));
        ui.c.text(&v, rect(x, r.t + 45.0, r.r - x, 17.0), &ts(12.0, th.text2));
        let t = tr("Screenshots and screen recordings for Windows. Your files stay on this computer, or go to the cloud that you connect.");
        ui.c.text(t, rect(x, r.t + 64.0, r.r - x, 34.0), &ts(12.0, th.text2).wrap().top());
        f.gap();
        if action(ui, f, "open-hist", tr("Capture history folder"), "", tr("Open Folder")) {
            let _ = std::fs::create_dir_all(history::root());
            util::open_path(&history::root());
        }
        if action(ui, f, "open-tour", tr("Welcome tour"), "", tr("Show Again")) {
            ui.defer(welcome);
        }
        if action(ui, f, "open-lic", tr("Open source components"), "", tr("Show Licenses")) {
            let p = app::data_dir().join("licenses.txt");
            if std::fs::write(&p, include_str!("../THIRD-PARTY.txt")).is_ok() {
                util::open_path(&p);
            }
        }
        let note = tr("Glint does not look for new versions. The web page lists them.");
        if action(ui, f, "open-rel", tr("New versions"), note, tr("Open Web Page")) {
            util::open_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"));
        }
    }

    /// The editor for the file name format.
    fn name_sheet(&mut self, ui: &mut Ui) {
        let Some(mut text) = self.naming.take() else { return };
        const TOKENS: [(&str, &str); 13] = [
            (en("Year"), "%y"),
            (en("Month (numeric)"), "%m"),
            (en("Month (name)"), "%n"),
            (en("Day"), "%d"),
            (en("Day of week"), "%w"),
            (en("Window title"), "%t"),
            (en("App name"), "%a"),
            (en("Hour"), "%H"),
            (en("Minutes"), "%M"),
            (en("Seconds"), "%S"),
            (en("AM/PM"), "%p"),
            (en("Random characters"), "%r"),
            (en("Auto-increment"), "%i"),
        ];
        let th = ui.th;
        let full = ui.size;
        let mut close = false;
        ui.popover(full, |ui| {
            ui.block(full);
            ui.c.fill(full, rgba(0, 0.3));
            let r = Rect::centered(full.center(), 548.0, 506.0).round();
            panel(ui, r, PANEL_RADIUS);
            // The buttons stand on a darker strip, as in the dialogs of the system.
            let foot = Rect { t: r.b - 72.0, ..r };
            ui.c.clip_round(r.inset(1.0 / ui.c.px_scale()), PANEL_RADIUS, || {
                ui.c.fill(foot, if th.dark { rgb(0x202020) } else { rgb(0xf3f3f3) });
                ui.c.fill(Rect { b: foot.t + 1.0, ..foot }, th.line);
            });
            let b = Rect { b: foot.t, ..r }.inset(24.0);
            ui.c.text(tr("File Name Format"), rect(b.l, b.t - 4.0, b.w(), 28.0), &ts(20.0, th.text).w(600));
            let fid = id("name-field");
            let (_, submit, _) = ui.text_field(fid, rect(b.l, b.t + 36.0, b.w(), CTL), &mut text, tr("Glint %y-%m-%d"), Some(ts(14.0, th.text)));
            let ex = util::expand_name(&text, self.s.name_utc, self.s.name_counter, tr("Window title"), tr("App"));
            let pw = ui.c.measure(tr("Preview:"), &ts(12.0, th.text2), 0.0).0.ceil();
            ui.c.text(tr("Preview:"), rect(b.l, b.t + 76.0, pw, 20.0), &ts(12.0, th.text2));
            let ex = if self.s.name_scale { ex + "@2x" } else { ex };
            ui.c.text(&ex, rect(b.l + pw + 6.0, b.t + 76.0, b.w() - pw - 6.0, 20.0), &ts(12.0, th.text));
            let g = rect(b.l, b.t + 108.0, b.w(), 7.0 * 28.0 + 16.0);
            ui.c.fill_round(g, RADIUS, th.card);
            ui.c.hairline_round(g, RADIUS, th.card_line);
            for (i, (name, tok)) in TOKENS.iter().enumerate() {
                let q = rect(g.l + 10.0 + (g.w() / 2.0 - 5.0) * (i / 7) as f32, g.t + 8.0 + 28.0 * (i % 7) as f32, g.w() / 2.0 - 15.0, 28.0);
                ui.c.text(tr(name), rect(q.l + 6.0, q.t, 140.0, q.h()), &ts(12.0, th.text2));
                let k = Rect::centered(pt(q.r - 30.0, q.center().y), 44.0, 22.0);
                let o = ui.interact(idn("tok", i), k);
                ui.node(o.id, k, Role::Button, tr(name));
                ui.raised(k, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0);
                ui.c.text(tok, k, &ts(12.0, th.accent_text).center());
                if o.clicked {
                    edit::insert(ui, fid, &mut text, tok);
                    ui.m.focus = Some(fid);
                }
            }
            let y = g.b + 12.0;
            ui.checkbox(id("name-utc"), rect(b.l, y, 200.0, 24.0), tr("Use UTC time zone"), &mut self.s.name_utc);
            if text.contains("%i") {
                ui.c.text(tr("Next number"), rect(b.r - 250.0, y, 160.0, 24.0), &ts(12.0, th.text2).right());
                let mut n = self.number.take().unwrap_or_else(|| self.s.name_counter.to_string());
                if ui.text_field(id("name-num"), rect(b.r - 80.0, y - 4.0, 80.0, CTL), &mut n, "1", None).0 {
                    n = n.chars().filter(char::is_ascii_digit).take(9).collect();
                    self.s.name_counter = n.parse().unwrap_or(1);
                }
                self.number = Some(n);
            }
            let label = tr("Add the scale of the screen to screenshots, such as @2x");
            ui.checkbox(id("name-scale"), rect(b.l, y + 28.0, b.w(), 24.0), label, &mut self.s.name_scale);
            let y = foot.t + 20.0;
            if ui.button(id("name-reset"), rect(b.l, y, ui.button_width(tr("Restore Default")), CTL), tr("Restore Default"), Kind::Normal).clicked {
                text = Settings::default().name_format().to_string();
            }
            let ok = ui.button(id("name-ok"), rect(b.r - 248.0, y, 120.0, CTL), tr("OK"), Kind::Primary).clicked;
            if (ok || submit) && !text.trim().is_empty() {
                self.s.set_name_format(text.trim());
                close = true;
            }
            let cancel = ui.button(id("name-cancel"), rect(b.r - 120.0, y, 120.0, CTL), tr("Cancel"), Kind::Normal).clicked;
            if cancel || ui.key(VK_ESCAPE, "") {
                (self.s.name_utc, self.s.name_scale, self.s.name_counter) = self.before_naming;
                close = true;
            }
        });
        if !close {
            self.naming = Some(text);
        }
    }
}

fn device(ui: &mut Ui, f: &mut Flow, name: &str, title: &str, list: &[(String, String)], v: &mut String) {
    let mut labels = vec![tr("Off")];
    labels.extend(list.iter().map(|m| m.1.as_str()));
    let cur = list.iter().position(|m| m.0 == *v).map_or(0, |i| i + 1);
    if let Some(n) = select(ui, f, name, title, "", &labels, cur) {
        *v = if n == 0 { String::new() } else { list[n - 1].0.clone() };
    }
}

/// Changes the settings from outside of a frame of the settings window.
fn change(h: isize, f: impl FnOnce(&mut Settings)) {
    settings::update(f);
    if let Some(w) = window::get(h) {
        w.with::<Prefs, _>(|p| p.s = (*settings::get()).clone());
        w.invalidate();
    }
    notify();
}

fn folder_size(p: &Path) -> u64 {
    let Ok(d) = std::fs::read_dir(p) else { return 0 };
    d.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

impl View for Prefs {
    fn event(&mut self, w: &Win, e: Event) -> bool {
        match e {
            Event::Deactivated | Event::Destroyed => {
                if self.rec.take().is_some() {
                    app::defer(|| {
                        ipc::to_agent("resume-keys");
                    });
                }
            }
            Event::Activated => {
                // Another window or the agent can change the settings.
                self.s = (*settings::get()).clone();
                self.print_free = install::print_screen_free();
                self.langs = None;
                w.invalidate();
            }
            _ => {}
        }
        false
    }

    fn ui(&mut self, ui: &mut Ui) {
        let th = ui.th;
        // Other parts of the app remember their own values in the same file.
        let before = (*settings::get()).clone();
        self.s = before.clone();
        ui.bar(ui.size);
        ui.caption(rect(0.0, 0.0, ui.size.w(), TOP));

        if self.rec.is_none() && ui.key_ch('W', "c") {
            ui.close = true;
        }
        self.record_keys(ui);

        // --- Side bar ---
        let side = rect(0.0, 0.0, SIDE, ui.size.h());
        if let Some(i) = &self.logo {
            ui.c.image(i, rect(16.0, 16.0, 16.0, 16.0), 1.0);
        }
        ui.c.text(tr("Glint Settings"), rect(44.0, 0.0, 300.0, TOP), &ts(12.0, th.text));
        let place = |i: usize| {
            let y = if i == PAGES.len() - 1 { side.b - 48.0 } else { TOP + 8.0 + 40.0 * i as f32 };
            rect(8.0, y, SIDE - 16.0, 36.0)
        };
        let mut next = self.next.take();
        for (i, p) in PAGES.iter().enumerate() {
            let q = place(i);
            let o = ui.interact(idn("page", i), q);
            ui.node(o.id, q, Role::Radio, tr(p.1)).on = Some(self.page == i);
            let on = ui.anim(idn("page-on", i), if self.page == i { 1.0 } else { 0.0 }, 26.0);
            ui.c.fill_round(q, RADIUS, th.subtle.alpha(o.h.max(on)).mix(th.subtle_press, o.p));
            ui.c.icon(p.2, rect(q.l + 12.0, q.t, 18.0, q.h()), 18.0, th.text);
            ui.c.text(tr(p.1), Rect { l: q.l + 44.0, ..q }, &ts(14.0, th.text.alpha(1.0 - 0.2 * o.p)));
            if o.clicked {
                next = Some(i);
            }
        }
        if let Some(i) = next.filter(|i| *i != self.page) {
            self.page = i;
            self.sheet = None;
            self.color = None;
            ui.m.scroll.insert(id("page"), 0.0);
            ui.anim_set(id("page") ^ 0x5c, 0.0);
        }
        // The mark of the current page moves from entry to entry.
        let to = place(self.page).center().y;
        let y = ui.anim(id("page-mark"), to, 24.0);
        let stretch = ((to - y).abs() * 0.3).min(14.0);
        ui.c.fill_round(Rect::centered(pt(9.5, y), 3.0, 16.0 + stretch), 1.5, th.accent);

        // --- Page ---
        let body = Rect { l: SIDE, t: TOP + HEAD, r: ui.size.r, b: ui.size.b };
        let page = self.page;
        let w = (body.w() - 48.0).min(760.0);
        let x = body.l + (body.w() - w) / 2.0;
        ui.c.text(tr(PAGES[page].1), rect(x, TOP - 8.0, w, HEAD), &ts(28.0, th.text).w(600));
        if page == 1 {
            let q = rect(x + w - 240.0, TOP, 240.0, CTL);
            let mut s = std::mem::take(&mut self.search);
            ui.text_field(id("sc-search"), q, &mut s, tr("Search shortcuts"), None);
            if s.is_empty() {
                ui.c.icon("search", rect(q.r - 30.0, q.t, 20.0, q.h()), 16.0, th.text2);
            }
            self.search = s;
        }
        let blocked = self.naming.is_some();
        ui.enabled = !blocked;
        ui.scroll_area(id("page"), body, |ui, top| {
            let mut f = Flow::new(x, w, top + 8.0);
            match page {
                0 => self.general(ui, &mut f),
                1 => self.shortcuts(ui, &mut f),
                2 => self.quick(ui, &mut f),
                3 => self.cloud(ui, &mut f),
                4 => self.wallpaper(ui, &mut f),
                5 => self.screenshots(ui, &mut f),
                6 => self.recording(ui, &mut f),
                7 => self.annotate(ui, &mut f),
                8 => self.advanced(ui, &mut f),
                _ => self.about(ui, &mut f),
            }
            f.y + 24.0 - top
        });
        ui.enabled = true;
        match page {
            4 => self.wall_color(ui),
            6 => self.sheets(ui),
            _ => {}
        }
        caption_buttons(ui, rect(SIDE, 0.0, ui.size.w() - SIDE, TOP));
        self.name_sheet(ui);

        if self.s != before {
            let s = self.s.clone();
            settings::update(|x| *x = s);
            notify();
        }
    }
}

// --- Welcome ---

struct Welcome {
    logo: Option<Image>,
    page: usize,
    print: bool,
    login: bool,
    /// Copies the app into the programs folder of the user. `None` when it is there already.
    install: Option<bool>,
}

pub fn welcome() {
    if let Some(w) = window::find::<Welcome>() {
        w.show();
        return;
    }
    let m = window::monitor_at(window::cursor_pos());
    let r = Rect::centered(m.work.center(), 640.0 * m.scale, 580.0 * m.scale);
    let v = Welcome { logo: logo(), page: 0, print: true, login: settings::get().launch_at_login, install: (!install::is_installed()).then_some(true) };
    let o = Opts { min: (600, 540), ..Opts::app(tr("Welcome to Glint"), r.round()) };
    if let Err(e) = window::open(o, Box::new(v)) {
        crate::log!("welcome window: {e}");
    }
}

impl Welcome {
    fn finish(&mut self, ui: &mut Ui) {
        let (print, login, copy) = (self.print, self.login, self.install == Some(true));
        ui.close = true;
        ui.defer(move || {
            if print {
                install::take_print_screen();
            }
            settings::update(|s| {
                s.welcomed = true;
                s.launch_at_login = login;
                if !print {
                    s.shortcuts.retain(|_, v| v != "PrintScreen");
                }
            });
            if copy && !install::sandboxed() {
                ipc::spawn(&["--install", "--quiet"]);
            } else {
                install::set_autostart(login);
                notify();
            }
            crate::toast::show("check", tr("Glint is ready"), tr("You find it in the notification area of the taskbar."));
        });
    }
}

impl View for Welcome {
    fn event(&mut self, _w: &Win, e: Event) -> bool {
        if let Event::Close = e {
            settings::update(|s| s.welcomed = true);
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let (c, th) = (ui.c, ui.th);
        let full = ui.size;
        ui.bar(full);
        ui.caption(rect(0.0, 0.0, full.w(), 60.0));
        caption_buttons(ui, rect(0.0, 0.0, full.w(), 32.0));
        let cx = full.center().x;
        let t = ui.anim_from(idn("welcome-in", self.page), 0.0, 1.0, 7.0);
        // The content moves up on a screen that is too low for the full height.
        let up = (1.0 - t) * 14.0;
        let lift = (580.0 - full.h()).clamp(0.0, 40.0);
        let (l, w) = (cx - 256.0, 512.0);
        c.opacity(t, || {
            if self.page == 0 {
                if let Some(i) = &self.logo {
                    c.image(i, rect(cx - 48.0, 52.0 - lift + up, 96.0, 96.0), 1.0);
                }
                c.text(tr("Welcome to Glint"), rect(0.0, 164.0 - lift + up, full.w(), 40.0), &ts(28.0, th.text).w(600).center());
                let s = tr("Capture, record, mark and paste. Fast, and all on your computer.");
                c.text(s, rect(0.0, 204.0 - lift + up, full.w(), 24.0), &ts(14.0, th.text2).center());
                let list = [
                    ("scan", tr("One key for all captures"), tr("Area, window, scrolling page, text or video.")),
                    ("video", tr("Record with one click"), tr("The file is in the clipboard when you stop.")),
                    ("pencil", tr("Edit at once"), tr("Arrows, blur, zooms and backgrounds are one click away.")),
                ];
                for (i, (icon, a, b)) in list.iter().enumerate() {
                    let r = rect(l, 254.0 - lift + up * (1.0 + i as f32 * 0.6) + 72.0 * i as f32, w, 68.0);
                    card(ui, r);
                    c.icon(icon, rect(r.l + 18.0, r.t, 24.0, r.h()), 24.0, th.accent_text);
                    c.text(a, rect(r.l + 60.0, r.t + 14.0, w - 76.0, 20.0), &ts(14.0, th.text));
                    c.text(b, rect(r.l + 60.0, r.t + 35.0, w - 76.0, 18.0), &ts(12.0, th.text2));
                }
            } else {
                c.text(tr("Set up Glint"), rect(l, 48.0 - lift + up, w, 40.0), &ts(28.0, th.text).w(600));
                let s = tr("You can change your answers later in Settings.");
                c.text(s, rect(l, 88.0 - lift + up, w, 24.0), &ts(14.0, th.text2));
            }
        });
        if self.page == 1 {
            let f = &mut Flow::new(l, w, 128.0 - lift + up);
            toggle(ui, f, "w-print", tr("Use the PrintScreen key"), tr("It opens Glint in place of the Snipping Tool."), &mut self.print);
            toggle(ui, f, "w-login", tr("Start with Windows"), tr("Glint waits in the tray and uses almost no memory."), &mut self.login);
            if let Some(v) = &mut self.install {
                toggle(ui, f, "w-install", tr("Install for this user"), tr("Adds Glint to the Start menu. No administrator rights are necessary."), v);
            }
            f.y += 10.0;
            let keys = settings::get().shortcuts.clone();
            let show = [("all-in-one", tr("All-In-One")), ("capture-area", tr("Capture Area")), ("record", tr("Record Screen")), ("ocr", tr("Capture Text"))];
            let r = f.table(ui, &[36.0; 4]);
            for (r, (cmd, name)) in r.iter().zip(show) {
                ui.c.text(name, *r, &ts(14.0, th.text));
                let k = keys.get(cmd).filter(|k| *k != "PrintScreen" || self.print);
                let k = k.map_or(tr("Not set").to_string(), |k| lang::keys(k).replace('+', " + "));
                ui.c.text(&k, *r, &ts(14.0, th.text2).right());
            }
        }
        // The buttons stand on a strip with another color, as in the setup of the system.
        let foot = Rect { t: full.b - 80.0, ..full };
        ui.c.fill(foot, if th.dark { rgba(0, 0.16) } else { rgba(0xffffff, 0.5) });
        ui.c.fill(Rect { b: foot.t + 1.0, ..foot }, th.line);
        let next = if self.page == 0 { tr("Continue") } else { tr("Start Using Glint") };
        let bw = ui.button_width(next).max(160.0);
        let clicked = ui.button(id("w-next"), rect(foot.r - 24.0 - bw, foot.t + 24.0, bw, CTL), next, Kind::Primary).clicked;
        for i in 0..2 {
            let on = i == self.page;
            ui.c.circle(pt(34.0 + 14.0 * i as f32, foot.center().y), if on { 3.0 } else { 2.0 }, if on { th.text } else { th.strong });
        }
        if clicked || ui.key(VK_RETURN, "") {
            if self.page == 0 {
                self.page = 1;
                ui.animating = true;
            } else {
                self.finish(ui);
            }
        }
    }
}
