//! The settings window and the welcome window.

use crate::annotate::editor::{tool_key, TOOL_KEYS};
use crate::annotate::picker::{panel, ColorPop, Pick};
use crate::gfx::*;
use crate::settings::{self, Settings, ACTIONS};
use crate::ui::window::{self, caption_buttons, Event, Opts, View, Win};
use crate::ui::*;
use crate::{annotate::background, app, files, history, install, ipc, keys, ocr, record, toast, util};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const SIDE: f32 = 214.0;
const TOP: f32 = 48.0;

/// id, label, icon and the two colors of the icon tile.
const PAGES: [(&str, &str, &str, u32, u32); 9] = [
    ("general", "General", "settings", 0x8e8e93, 0x6d6d72),
    ("shortcuts", "Shortcuts", "keyboard", 0x8e8e93, 0x6d6d72),
    ("quick", "Quick Access", "gallery-horizontal-end", 0x34c759, 0x1fa447),
    ("wallpaper", "Wallpaper", "image", 0x5ac8fa, 0x2ba3dd),
    ("screenshots", "Screenshots", "camera", 0x3a8dff, 0x0a6cf0),
    ("recording", "Screen Recording", "video", 0xff5a6e, 0xe02c48),
    ("annotate", "Annotate", "pencil", 0xffa033, 0xf07c0a),
    ("advanced", "Advanced", "sliders-horizontal", 0x9b6bff, 0x7440e8),
    ("about", "About", "info", 0x8e8e93, 0x6d6d72),
];

pub fn logo() -> Option<Image> {
    files::decode(include_bytes!("../assets/icon/app.png")).ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Clicks,
    Keys,
    Camera,
}

struct Prefs {
    page: usize,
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
}

pub fn open(page: &str) {
    let page = PAGES.iter().position(|p| p.0 == page).unwrap_or(0);
    if let Some(w) = window::find::<Prefs>() {
        w.with::<Prefs, _>(|p| p.page = page);
        w.show();
        w.invalidate();
        return;
    }
    let m = window::monitor_at(window::cursor_pos());
    let (w, h) = (820.0f32, 660.0f32);
    let r = Rect::centered(m.work.center(), w * m.scale, h.min(m.work.h() / m.scale - 40.0) * m.scale);
    let p = Prefs {
        page,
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
    };
    let o = Opts { min: (720, 480), ..Opts::app("Glint Settings", r.round()) };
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

struct Flow {
    x: f32,
    w: f32,
    y: f32,
}

impl Flow {
    fn head(&mut self, ui: &Ui, title: &str, note: &str) {
        ui.c.text(title, rect(self.x + 2.0, self.y, self.w, 20.0), &ts(13.0, ui.th.text).w(600));
        self.y += 20.0;
        if !note.is_empty() {
            ui.c.text(note, rect(self.x + 2.0, self.y, self.w, 18.0), &ts(12.0, ui.th.text2));
            self.y += 18.0;
        }
        self.y += 7.0;
    }
    /// Draws a card for rows with the given heights and returns the rows.
    fn card(&mut self, ui: &Ui, rows: &[f32]) -> Vec<Rect> {
        let h: f32 = rows.iter().sum();
        let r = rect(self.x, self.y, self.w, h);
        ui.c.fill_round(r, 9.0, ui.th.card);
        if !ui.th.dark {
            ui.c.hairline_round(r, 9.0, rgba(0, 0.05));
        }
        let mut v = vec![];
        let mut y = self.y;
        for (i, h) in rows.iter().enumerate() {
            if i > 0 {
                ui.c.fill(rect(r.l + 14.0, y, r.w() - 28.0, 1.0 / ui.c.px_scale()), ui.th.line);
            }
            v.push(rect(r.l + 14.0, y, r.w() - 28.0, *h));
            y += h;
        }
        self.y = y + 8.0;
        v
    }
    fn gap(&mut self) {
        self.y += 14.0;
    }
}

const ROW: f32 = 40.0;
const NOTE: f32 = 56.0;
const NOTE2: f32 = 72.0;

/// The label of a row with an optional explanation below.
fn label(ui: &Ui, r: Rect, title: &str, note: &str) {
    let a = if ui.enabled { 1.0 } else { 0.4 };
    let col = |c: Color| c.alpha(a);
    if note.is_empty() {
        ui.c.text(title, r, &ts(13.0, col(ui.th.text)));
    } else {
        ui.c.text(title, rect(r.l, r.t + 9.0, r.w(), 18.0), &ts(13.0, col(ui.th.text)));
        let n = rect(r.l, r.t + 28.0, r.w() - 130.0, r.h() - 34.0);
        ui.c.text(note, n, &ts(12.0, col(ui.th.text2)).wrap().top());
    }
}
/// The place for a control at the right side of a row.
fn ctl(r: Rect, w: f32, h: f32) -> Rect {
    let c = if r.h() > ROW + 6.0 { r.t + 26.0 } else { r.center().y };
    rect(r.r - w, c - h / 2.0, w, h)
}
fn toggle(ui: &mut Ui, name: &str, r: Rect, title: &str, note: &str, v: &mut bool) -> bool {
    label(ui, r, title, note);
    ui.name_next(title);
    ui.toggle(id(name), ctl(r, 38.0, 22.0), v)
}
/// A value with a menu at the right side of a row.
fn select(ui: &mut Ui, name: &str, r: Rect, title: &str, note: &str, items: &[&str], sel: usize) -> Option<usize> {
    label(ui, r, title, note);
    let th = ui.th;
    let text = items.get(sel).copied().unwrap_or("");
    let st = ts(13.0, th.text);
    let w = ui.c.measure(text, &st, 0.0).0.min(260.0) + 42.0;
    let b = ctl(r, w, 28.0).offset(6.0, 0.0);
    let o = ui.interact(id(name), b);
    ui.node(o.id, b, Role::Menu, title).text = text.to_string();
    let a = if ui.enabled { 1.0 } else { 0.4 };
    ui.c.fill_round(b, 7.0, th.ctl_hover.alpha(o.h.max(o.p) * a));
    ui.c.text(text, Rect { l: b.l + 9.0, r: b.r - 28.0, ..b }, &TextStyle { color: th.text.alpha(a), ..st });
    let q = Rect::centered(pt(b.r - 16.0, b.center().y), 18.0, 18.0);
    ui.c.fill_round(q, 5.0, th.ctl.alpha(a));
    ui.c.icon_w("chevron-down", q.offset(0.0, 0.5), 12.0, th.text.alpha(0.8 * a), 2.4);
    if o.pressed && ui.enabled {
        let list = items
            .iter()
            .enumerate()
            .map(|(i, s)| if s.is_empty() { MenuItem::sep() } else { MenuItem::new(s).check(i == sel) })
            .collect();
        ui.open_menu(id(name), b, list, b.w().max(150.0));
    }
    ui.menu_pick(id(name))
}
fn slider(ui: &mut Ui, name: &str, r: Rect, title: &str, v: &mut f32, ends: Option<(&str, &str)>, ticks: usize) {
    label(ui, r, title, "");
    let w = 170.0;
    let mut b = ctl(r, w, 24.0);
    if let Some((lo, hi)) = ends {
        let st = ts(11.5, ui.th.text2);
        let hw = ui.c.measure(hi, &st, 0.0).0;
        ui.c.text(hi, Rect { l: b.r - hw - 1.0, ..b }, &st);
        b = b.offset(-hw - 8.0, 0.0);
        ui.c.text(lo, Rect { l: b.l - 60.0, r: b.l - 8.0, ..b }, &st.right());
    }
    ui.name_next(title);
    ui.slider_ticks(id(name), b, v, 0.0, 1.0, 0.01, ticks);
}
/// A small button at the right side of a row.
fn button(ui: &mut Ui, name: &str, r: Rect, text: &str, right: f32) -> Resp {
    let w = ui.c.measure(text, &ts(13.0, ui.th.text).w(500), 0.0).0.ceil() + 26.0;
    let b = ctl(r, w, 28.0).offset(-right, 0.0);
    ui.button(id(name), b, text, Kind::Normal)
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
        f.head(ui, "App", "");
        let r = f.card(ui, &[ROW, ROW, NOTE]);
        if toggle(ui, "login", r[0], "Launch at login", "", &mut self.s.launch_at_login) {
            install::set_autostart(self.s.launch_at_login);
        }
        let th = [("system", "Match Windows"), ("light", "Light"), ("dark", "Dark")];
        let n = select(ui, "theme", r[1], "Appearance", "", &names(&th), pos(&th, &self.s.theme));
        if n.is_some() {
            pick_str(&th, &mut self.s.theme, n);
            ui.defer(|| {
                app::refresh_theme();
                window::all().iter().for_each(|w| w.invalidate());
            });
        }
        toggle(ui, "warm", r[2], "Keep Glint ready", "Captures open at once. The waiting process does not use the CPU.", &mut self.s.keep_warm);
        f.gap();

        f.head(ui, "Capture", "");
        let r = f.card(ui, &[NOTE]);
        toggle(ui, "hide-icons", r[0], "Hide desktop icons while capturing", "The icons come back after the capture.", &mut self.s.hide_icons);
        f.gap();

        f.head(ui, "Sounds", "");
        let r = f.card(ui, &[ROW, ROW]);
        toggle(ui, "sounds", r[0], "Play sounds", "", &mut self.s.sounds);
        let kinds = [("camera", "Camera"), ("pop", "Pop"), ("click", "Click"), ("glass", "Glass")];
        ui.enabled = self.s.sounds;
        let n = select(ui, "shutter", r[1], "Capture sound", "", &names(&kinds), pos(&kinds, &self.s.shutter));
        if n.is_some() {
            pick_str(&kinds, &mut self.s.shutter, n);
            // The new sound plays after the settings are stored.
            app::after(60, || util::play(util::Sound::Shutter));
        }
        ui.enabled = true;
        f.gap();

        f.head(ui, "Export", "");
        let r = f.card(ui, &[NOTE]);
        label(ui, r[0], "Export location", "The folder for all Save actions of the app.");
        let b = button(ui, "export-dir", r[0], "Choose...", 0.0);
        let p = self.s.export_path();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(p.display().to_string());
        let st = ts(13.0, ui.th.text2);
        let w = ui.c.measure(&name, &st, 0.0).0.min(200.0) + 24.0;
        let q = ctl(r[0], w, 28.0).offset(-96.0, 0.0);
        let o = ui.interact(id("export-open"), q);
        ui.c.icon("folder", rect(q.l, q.t, 16.0, q.h()), 15.0, ui.th.accent);
        ui.c.text(&name, Rect { l: q.l + 21.0, r: q.r + 2.0, ..q }, &TextStyle { color: ui.th.text2.mix(ui.th.text, o.h), ..st });
        ui.tooltip(&o, q, &p.display().to_string());
        if o.clicked {
            let _ = std::fs::create_dir_all(&p);
            util::open_path(&p);
        }
        if b.clicked {
            let h = ui.win;
            ui.defer(move || {
                if let Some(d) = util::pick_open(h, true, &[]).into_iter().next() {
                    change(h, move |s| s.export_dir = d.to_string_lossy().to_string());
                }
            });
        }
        f.gap();

        f.head(ui, "After Capture", "What happens after a screenshot or a recording.");
        let list = [
            ("Show Quick Access Overlay", true, true),
            ("Copy to clipboard", true, true),
            ("Save to the export location", true, true),
            ("Open Annotate", true, false),
            ("Open Video Editor", false, true),
            ("Pin to the screen", true, false),
        ];
        let mut hs = vec![32.0];
        hs.extend([34.0; 6]);
        let r = f.card(ui, &hs);
        let st = ts(12.0, ui.th.text2).w(500);
        let col = |r: Rect, n: usize| rect(r.r - 180.0 + 96.0 * n as f32, r.t, 84.0, r.h());
        ui.c.text("Action", r[0], &st);
        ui.c.text("Screenshot", col(r[0], 0), &st.center());
        ui.c.text("Recording", col(r[0], 1), &st.center());
        for (i, (name, shot, rec)) in list.iter().enumerate() {
            let row = r[i + 1];
            ui.c.text(name, row, &ts(13.0, ui.th.text));
            for (k, on) in [shot, rec].iter().enumerate() {
                let c = col(row, k).center();
                if !**on {
                    ui.c.fill(Rect::centered(c, 8.0, 1.0), ui.th.text3);
                    continue;
                }
                let a = if k == 0 { &mut self.s.after_shot } else { &mut self.s.after_rec };
                let v = [&mut a.overlay, &mut a.copy, &mut a.save, &mut a.edit, &mut a.pin];
                let v = v.into_iter().nth([0, 1, 2, 3, 3, 4][i]).unwrap();
                ui.name_next(&format!("{name}, {}", ["screenshot", "recording"][k]));
                ui.checkbox(idn("after", i * 2 + k), Rect::centered(c, 16.0, 26.0), "", v);
            }
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui, f: &mut Flow) {
        let q = self.search.trim().to_lowercase();
        let mut group = "";
        let hit = |a: &(&str, &str, &str, &str)| q.is_empty() || a.1.to_lowercase().contains(&q) || a.2.to_lowercase().contains(&q);
        let mut any = false;
        if !self.print_free && self.s.shortcuts.values().any(|v| v == "PrintScreen") {
            let r = f.card(ui, &[NOTE]);
            ui.c.icon("triangle-alert", rect(r[0].l, r[0].t, 18.0, r[0].h()), 17.0, rgb(0xffb020));
            let t = Rect { l: r[0].l + 28.0, ..r[0] };
            label(ui, t, "Windows uses the PrintScreen key for the Snipping Tool", "Glint can take over the key.");
            if button(ui, "take-print", r[0], "Use for Glint", 0.0).clicked {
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
            f.head(ui, group, "");
            let r = f.card(ui, &vec![ROW; list.len()]);
            for (k, a) in list.iter().enumerate() {
                self.shortcut_row(ui, r[k], *a);
            }
            f.gap();
        }
        let list: Vec<usize> = (0..TOOL_KEYS.len()).filter(|k| q.is_empty() || TOOL_KEYS[*k].1.to_lowercase().contains(&q)).collect();
        if !list.is_empty() {
            any = true;
            f.head(ui, "Annotate Tools", "One letter for each tool. The letters work in the image editor.");
            let r = f.card(ui, &vec![ROW; list.len()]);
            for (k, n) in list.into_iter().enumerate() {
                let (name, label, _) = TOOL_KEYS[n];
                let cur = tool_key(&self.s, name).map(String::from);
                if self.key_field(ui, r[k], 1000 + n, label, &format!("tool:{name}"), cur) {
                    self.s.tool_keys.insert(name.into(), String::new());
                }
            }
            f.gap();
        }
        if !any {
            ui.c.text("No shortcut has this name.", rect(f.x, f.y + 40.0, f.w, 24.0), &ts(13.0, ui.th.text2).center());
            f.y += 80.0;
            return;
        }
        let b = rect(f.x + f.w - 130.0, f.y, 130.0, 28.0);
        if ui.button(id("keys-reset"), b, "Reset Defaults", Kind::Normal).clicked {
            self.s.shortcuts = Settings::default().shortcuts;
            self.s.tool_keys.clear();
        }
        f.y += 36.0;
    }

    fn shortcut_row(&mut self, ui: &mut Ui, r: Rect, n: usize) {
        let (cmd, name, ..) = ACTIONS[n];
        let cur = self.s.shortcuts.get(cmd).cloned();
        if self.key_field(ui, r, n, name, cmd, cur) {
            self.s.shortcuts.remove(cmd);
        }
    }

    /// A row with a field that records a shortcut. Returns true when the user removes the shortcut.
    fn key_field(&mut self, ui: &mut Ui, r: Rect, n: usize, name: &str, cmd: &str, cur: Option<String>) -> bool {
        let th = ui.th;
        let mut remove = false;
        label(ui, r, name, "");
        let b = ctl(r, 168.0, 28.0);
        let on = self.rec.as_deref() == Some(cmd);
        let tool = cmd.starts_with("tool:");
        // The small button that removes the shortcut lies on top of the field.
        let x = rect(b.r - 26.0, b.t + 3.0, 22.0, 22.0);
        let ox = (cur.is_some() && !on && ui.hovering(b)).then(|| ui.interact(idn("sc-x", n), x));
        let o = ui.interact_below(idn("sc", n), b);
        ui.node(o.id, b, Role::Button, name).text = cur.clone().unwrap_or("Not set".into());
        let t = ui.anim(idn("sc-on", n), if on { 1.0 } else { 0.0 }, 24.0);
        let filled = cur.is_some() && !on;
        let base = if filled { if th.dark { rgba(0xffffff, 0.16) } else { Color::WHITE } } else { th.ctl };
        ui.c.fill_round(b, 7.0, base.mix(th.ctl_hover, o.h * 0.6));
        ui.c.hairline_round(b, 7.0, th.line);
        if t > 0.01 {
            ui.c.stroke_round(b.inset(0.75), 6.5, 1.6, th.accent.alpha(t));
        }
        if on {
            ui.c.text(if tool { "Press a letter..." } else { "Press the keys..." }, b, &ts(12.5, th.accent).w(500).center());
        } else if let Some(k) = &cur {
            ui.c.text(&k.replace('+', " + "), b, &ts(12.5, th.text).w(600).center());
            if self.blocked.contains(k) {
                let w = rect(b.l - 26.0, b.t, 18.0, b.h());
                ui.c.icon("triangle-alert", w, 15.0, rgb(0xffb020));
                let ow = ui.interact(idn("sc-warn", n), w);
                ui.tooltip(&ow, w, "Another app uses this shortcut");
            }
            if let Some(ox) = ox {
                ui.c.icon("x", x, 13.0, th.text2.mix(th.text, ox.h));
                remove = ox.clicked;
            }
        } else {
            ui.c.text(if tool { "Record letter" } else { "Record shortcut" }, b, &ts(12.5, th.text2).center());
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
            ui.defer(move || toast::show_long("keyboard", &format!("{key} moved"), &format!("\"{before}\" has no letter now.")));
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
                let (keys, before) = (s.replace('+', " + "), a.1);
                ui.defer(move || toast::show_long("keyboard", &format!("{keys} moved"), &format!("\"{before}\" has no shortcut now.")));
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
        f.head(ui, "Appearance", "");
        let r = f.card(ui, &[ROW, NOTE, ROW]);
        if let Some(n) = select(ui, "qa-side", r[0], "Position on screen", "", &["Left", "Right"], self.s.qa_right as usize) {
            self.s.qa_right = n == 1;
        }
        toggle(ui, "qa-follow", r[1], "Move to active screen", "The active screen is the screen with the cursor.", &mut self.s.qa_follow_mouse);
        slider(ui, "qa-size", r[2], "Overlay size", &mut self.s.qa_size, None, 5);
        f.gap();
        f.head(ui, "Behavior", "");
        let r = f.card(ui, &[ROW, ROW, ROW]);
        toggle(ui, "qa-auto", r[0], "Auto-close", "", &mut self.s.qa_auto_close);
        ui.enabled = self.s.qa_auto_close;
        let acts = [("close", "Close"), ("save", "Save and Close")];
        let n = select(ui, "qa-act", r[1], "Action", "", &names(&acts), pos(&acts, &self.s.qa_auto_action));
        pick_str(&acts, &mut self.s.qa_auto_action, n);
        let secs = [5, 10, 15, 30, 60, 120, 300, 600];
        let labels = ["5 seconds", "10 seconds", "15 seconds", "30 seconds", "1 minute", "2 minutes", "5 minutes", "10 minutes"];
        let cur = secs.iter().position(|s| *s == self.s.qa_auto_secs).unwrap_or(3);
        if let Some(n) = select(ui, "qa-secs", r[2], "Interval", "", &labels, cur) {
            self.s.qa_auto_secs = secs[n];
        }
        ui.enabled = true;
        let r = f.card(ui, &[NOTE, NOTE]);
        toggle(ui, "qa-drag", r[0], "Close after dragging", "Hold Alt to keep the item on the overlay after a drag.", &mut self.s.qa_close_after_drag);
        let n = select(
            ui,
            "qa-save",
            r[1],
            "Save button behavior",
            "Hold Alt to use the other behavior.",
            &["Save to export location", "Ask for destination"],
            self.s.qa_ask_dest as usize,
        );
        if let Some(n) = n {
            self.s.qa_ask_dest = n == 1;
        }
    }

    fn wallpaper(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, "Desktop", "");
        let r = f.card(ui, &[NOTE2]);
        let kind = if self.s.wallpaper == "desktop" { 0 } else if self.s.wallpaper.starts_with('#') { 1 } else { 2 };
        let own = Path::new(&self.s.wallpaper).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let list = ["Desktop wallpaper".to_string(), "Plain color".into(), if kind == 2 { own } else { "Image...".into() }];
        let list: Vec<&str> = list.iter().map(|s| s.as_str()).collect();
        let note = "Glint shows this picture behind window screenshots. Your real desktop does not change.";
        match select(ui, "wall", r[0], "Wallpaper", note, &list, kind) {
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
        let p = rect(f.x, f.y, 300.0, 180.0);
        ui.c.clip_round(p, 10.0, || self.draw_wall(ui.c, p));
        ui.c.hairline_round(p, 10.0, ui.th.line);
        if kind == 1 {
            let cur = Color::parse_hex(&self.s.wallpaper).unwrap_or(rgb(0x3a6ea5));
            let at = pt(p.r + 34.0, p.t + 18.0);
            if ui.wheel_swatch(id("wall-color"), at, 14.0, false).clicked {
                self.color = Some(ColorPop::full(cur));
                self.sheet = None;
            }
            ui.c.text("Change the color", rect(at.x + 24.0, at.y - 12.0, 200.0, 24.0), &ts(13.0, ui.th.text2));
            self.color_at = Rect::centered(at, 28.0, 28.0);
        }
        f.y += 196.0;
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
        f.head(ui, "Output", "");
        let heic = crate::files::heic_ready();
        let mut fm = vec![("png", "PNG"), ("jpg", "JPEG"), ("webp", "WebP")];
        if heic {
            fm.push(("heic", "HEIC"));
        }
        let lossy = matches!(crate::files::ready_format(&self.s.format), "jpg" | "heic");
        let first = if heic { ROW } else { NOTE };
        let rows = [first, ROW];
        let r = f.card(ui, &rows[..1 + lossy as usize]);
        let note = if heic { "" } else { "HEIC needs the HEVC extension from the Microsoft Store." };
        let n = select(ui, "format", r[0], "File format", note, &names(&fm), pos(&fm, &self.s.format));
        pick_str(&fm, &mut self.s.format, n);
        if lossy && r.len() > 1 {
            let mut q = (self.s.jpg_quality as f32 - 40.0) / 60.0;
            slider(ui, "jpg-q", r[1], "Quality", &mut q, Some(("Low", "High")), 0);
            self.s.jpg_quality = (40.0 + q * 60.0).round() as u32;
        }
        let r = f.card(ui, &[NOTE, ROW]);
        toggle(ui, "scale-1x", r[0], "Scale screenshots to 1x", "Screens with a scale above 100 % give smaller files.", &mut self.s.scale_1x);
        toggle(ui, "border", r[1], "Add a 1 px border to all screenshots", "", &mut self.s.border);
        let r = f.card(ui, &[NOTE2]);
        let presets: Vec<String> = self.s.presets.iter().map(|p| p.name.clone()).collect();
        let mut items = vec!["None"];
        items.extend(presets.iter().map(|p| p.as_str()));
        let cur = presets.iter().position(|p| *p == self.s.auto_preset).map_or(0, |i| i + 1);
        let note = "Adds a background to each screenshot. You make presets in Annotate. Hold Shift during a capture to skip it.";
        if let Some(n) = select(ui, "preset", r[0], "Background preset", note, &items, cur) {
            self.s.auto_preset = if n == 0 { String::new() } else { presets[n - 1].clone() };
        }
        f.gap();

        f.head(ui, "Capture", "");
        let r = f.card(ui, &[ROW, NOTE, NOTE]);
        let secs = [3, 5, 10, 15];
        let cur = secs.iter().position(|s| *s == self.s.timer_secs).unwrap_or(1);
        if let Some(n) = select(ui, "timer", r[0], "Self-Timer interval", "", &["3 seconds", "5 seconds", "10 seconds", "15 seconds"], cur) {
            self.s.timer_secs = secs[n];
        }
        toggle(ui, "shot-cursor", r[1], "Show cursor on screenshots", "For Fullscreen and Self-Timer captures.", &mut self.s.shot_cursor);
        toggle(ui, "freeze", r[2], "Freeze the screen", "Menus and videos stay still while you select an area.", &mut self.s.freeze);
        f.gap();

        f.head(ui, "Window Screenshots", "");
        let r = f.card(ui, &[118.0, ROW, ROW]);
        ui.c.text("Background", rect(r[0].l, r[0].t + 12.0, 200.0, 18.0), &ts(13.0, ui.th.text));
        let t = "Hold Shift during the capture to get a transparent background.";
        ui.c.text(t, rect(r[0].l, r[0].t + 32.0, 250.0, 60.0), &ts(12.0, ui.th.text2).wrap().top());
        for (i, name) in ["With wallpaper", "Transparent"].iter().enumerate() {
            let q = rect(r[0].r - 210.0 + 110.0 * i as f32, r[0].t + 14.0, 100.0, 66.0);
            let on = self.s.window_wallpaper == (i == 0);
            let o = ui.interact(idn("win-bg", i), q);
            ui.node(o.id, q, Role::Radio, name).on = Some(on);
            let c = ui.c;
            c.clip_round(q, 8.0, || {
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
            ui.c.hairline_round(q, 8.0, ui.th.line);
            if on {
                ui.c.stroke_round(q.inset(-1.5), 9.5, 2.2, ui.th.accent);
            }
            let st = ts(12.0, if on { ui.th.text } else { ui.th.text2 }).w(if on { 600 } else { 400 }).center();
            ui.c.text(name, rect(q.l - 6.0, q.b + 6.0, q.w() + 12.0, 18.0), &st);
            if o.clicked {
                self.s.window_wallpaper = i == 0;
            }
        }
        slider(ui, "win-pad", r[1], "Padding", &mut self.s.window_padding, None, 6);
        toggle(ui, "win-shadow", r[2], "Capture window shadow", "", &mut self.s.window_shadow);
        f.gap();

        f.head(ui, "Crosshair", "");
        let r = f.card(ui, &[ROW, NOTE]);
        let cm = [("off", "Disabled"), ("on", "Always enabled"), ("key", "While Ctrl is held")];
        let n = select(ui, "cross", r[0], "Crosshair mode", "", &names(&cm), pos(&cm, &self.s.crosshair));
        pick_str(&cm, &mut self.s.crosshair, n);
        toggle(ui, "magnifier", r[1], "Show magnifier", "Shows the pixels and the color below the cursor.", &mut self.s.magnifier);
    }

    fn recording(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, "General", "");
        let r = f.card(ui, &[ROW, NOTE, ROW, ROW, NOTE]);
        toggle(ui, "rec-ctl", r[0], "Show controls while recording", "", &mut self.s.rec_controls);
        toggle(ui, "rec-rem", r[1], "Remember last selection", "Record Now uses this area with one click.", &mut self.s.rec_remember);
        toggle(ui, "rec-dim", r[2], "Dim screen while recording", "", &mut self.s.rec_dim);
        toggle(ui, "rec-count", r[3], "Show countdown", "", &mut self.s.rec_countdown);
        toggle(ui, "rec-dnd", r[4], "\"Do Not Disturb\" while recording", "Windows shows no notifications during a recording.", &mut self.s.rec_dnd);
        f.gap();

        f.head(ui, "Cursor", "");
        let r = f.card(ui, &[ROW, ROW]);
        toggle(ui, "rec-cursor", r[0], "Show cursor", "", &mut self.s.rec_cursor);
        toggle(ui, "rec-clicks", r[1], "Highlight clicks", "", &mut self.s.rec_clicks);
        self.options(ui, "clicks-opt", r[1], Sheet::Clicks);
        f.gap();

        f.head(ui, "Keystrokes", "");
        let r = f.card(ui, &[NOTE]);
        let note = "Without it, Studio Mode stores shortcuts but no typed text.";
        toggle(ui, "rec-keys", r[0], "Show keystrokes", note, &mut self.s.rec_keys);
        self.options(ui, "keys-opt", r[0], Sheet::Keys);
        f.gap();

        f.head(ui, "Video", "");
        let r = f.card(ui, &[ROW, NOTE, ROW]);
        let fps = record::FRAME_RATES;
        let cur = fps.iter().position(|s| *s == self.s.rec_fps).unwrap_or(3);
        let names = fps.map(|n| format!("{n} fps"));
        if let Some(n) = select(ui, "fps", r[0], "Frame rate", "", &names.each_ref().map(|s| s.as_str()), cur) {
            self.s.rec_fps = fps[n];
        }
        let hs = [0, 2160, 1440, 1080, 720];
        let cur = hs.iter().position(|s| *s == self.s.rec_max_h).unwrap_or(0);
        let note = "A lower resolution makes smaller files.";
        if let Some(n) = select(ui, "max-h", r[1], "Max resolution", note, &["Original", "4K", "1440p", "1080p", "720p"], cur) {
            self.s.rec_max_h = hs[n];
        }
        toggle(ui, "rec-1x", r[2], "Scale videos to 1x", "", &mut self.s.rec_1x);
        f.gap();

        f.head(ui, "Audio", "");
        let r = f.card(ui, &[ROW, NOTE, NOTE, ROW]);
        if self.mics.is_none() {
            self.mics = Some(record::audio::microphones());
        }
        let list = self.mics.clone().unwrap_or_default();
        device(ui, "mic", r[0], "Microphone", &list, &mut self.s.rec_mic);
        let note = "Studio Mode always records it and mutes it when this is off.";
        toggle(ui, "sys-audio", r[1], "Record system audio", note, &mut self.s.rec_sys_audio);
        let note = "Most players play only the first track, the microphone.";
        if let Some(n) = select(ui, "tracks", r[2], "Audio tracks", note, &["Single track", "Separate tracks"], self.s.rec_split_audio as usize) {
            self.s.rec_split_audio = n == 1;
        }
        toggle(ui, "mono", r[3], "Record audio in mono", "", &mut self.s.rec_mono);
        f.gap();

        f.head(ui, "Camera", "");
        if self.cams.is_none() {
            self.cams = Some(record::camera::list());
        }
        let r = f.card(ui, &[ROW]);
        let list = self.cams.clone().unwrap_or_default();
        let cam = &mut self.s.rec_camera;
        device(ui, "cam", Rect { r: r[0].r - 92.0, ..r[0] }, "Camera", &list, cam);
        self.options(ui, "cam-opt", Rect { r: r[0].r + 46.0, ..r[0] }, Sheet::Camera);
        f.gap();

        f.head(ui, "Studio Mode", "");
        let r = f.card(ui, &[NOTE]);
        toggle(ui, "auto-zoom", r[0], "Zoom automatically", "New recordings open with a zoom at each click.", &mut self.s.auto_zoom);
        f.gap();

        f.head(ui, "GIF", "");
        let r = f.card(ui, &[ROW, ROW, ROW]);
        let fps = [8, 10, 15, 20, 25, 30];
        let cur = fps.iter().position(|s| *s == self.s.gif_fps).unwrap_or(2);
        if let Some(n) = select(ui, "gif-fps", r[0], "Frame rate", "", &["8 fps", "10 fps", "15 fps", "20 fps", "25 fps", "30 fps"], cur) {
            self.s.gif_fps = fps[n];
        }
        let ws = [480, 640, 800, 1080, 1280, 0];
        let cur = ws.iter().position(|s| *s == self.s.gif_width).unwrap_or(2);
        let labels = ["480 x auto", "640 x auto", "800 x auto (default)", "1080 x auto", "1280 x auto", "Original"];
        if let Some(n) = select(ui, "gif-w", r[1], "Resolution", "", &labels, cur) {
            self.s.gif_width = ws[n];
        }
        slider(ui, "gif-q", r[2], "Quality", &mut self.s.gif_quality, Some(("Low", "High")), 9);
    }

    /// The "Options..." button of a row. It opens a small panel with more settings.
    fn options(&mut self, ui: &mut Ui, name: &str, r: Rect, s: Sheet) {
        let b = button(ui, name, r, "Options...", 50.0);
        if b.clicked {
            let q = ctl(r, 90.0, 28.0).offset(-50.0, 0.0);
            self.sheet = if self.sheet.is_some_and(|x| x.0 == s) { None } else { Some((s, q)) };
            self.color = None;
        }
    }

    fn sheets(&mut self, ui: &mut Ui) {
        let Some((kind, a)) = self.sheet else { return };
        let h = match kind {
            Sheet::Clicks => 4.0 * 38.0 + 20.0,
            Sheet::Keys => 4.0 * 38.0 + 20.0,
            Sheet::Camera => 3.0 * 38.0 + 20.0,
        };
        let r = rect(a.r - 330.0, a.b + 6.0, 330.0, h);
        let r = if r.b > ui.size.b - 8.0 { r.offset(0.0, a.t - 6.0 - r.b) } else { r }.clamp_into(&ui.size.inset(8.0));
        let had_color = self.color.is_some();
        let mut open_color = false;
        ui.popover(r, |ui| {
            ui.block(r);
            panel(ui, r, 12.0);
            let row = |i: usize| rect(r.l + 16.0, r.t + 10.0 + 38.0 * i as f32, r.w() - 32.0, 38.0);
            match kind {
                Sheet::Clicks => {
                    label(ui, row(0), "Color", "");
                    ui.name_next("Color");
                    let c = pt(row(0).r - 14.0, row(0).center().y);
                    if ui.swatch(id("click-col"), c, 11.0, self.s.click_color, false).clicked {
                        open_color = true;
                    }
                    slider(ui, "click-size", row(1), "Size", &mut self.s.click_size, None, 0);
                    if let Some(n) = select(ui, "click-fill", row(2), "Style", "", &["Outline", "Filled"], self.s.click_filled as usize) {
                        self.s.click_filled = n == 1;
                    }
                    toggle(ui, "click-anim", row(3), "Animate clicks", "", &mut self.s.click_animate);
                }
                Sheet::Keys => {
                    let k = ["Only with Ctrl, Alt or Win", "All keys"];
                    if let Some(n) = select(ui, "keys-all", row(0), "Show", "", &k, self.s.keys_all as usize) {
                        self.s.keys_all = n == 1;
                    }
                    slider(ui, "keys-size", row(1), "Size", &mut self.s.keys_size, None, 0);
                    if let Some(n) = select(ui, "keys-light", row(2), "Appearance", "", &["Dark", "Light"], self.s.keys_light as usize) {
                        self.s.keys_light = n == 1;
                    }
                    let p = ["Bottom center", "Bottom left", "Bottom right", "Top center"];
                    if let Some(n) = select(ui, "keys-pos", row(3), "Position", "", &p, self.s.keys_pos as usize % 4) {
                        self.s.keys_pos = n as u32;
                    }
                }
                Sheet::Camera => {
                    let sh = [("rounded", "Rounded"), ("circle", "Circle"), ("square", "Square"), ("rect", "Rectangle"), ("vertical", "Vertical")];
                    let n = select(ui, "cam-shape", row(0), "Shape", "", &names(&sh), pos(&sh, &self.s.cam_shape));
                    pick_str(&sh, &mut self.s.cam_shape, n);
                    slider(ui, "cam-size", row(1), "Size", &mut self.s.cam_size, None, 0);
                    toggle(ui, "cam-flip", row(2), "Mirror the picture", "", &mut self.s.cam_flip);
                }
            }
        });
        if open_color {
            self.color = Some(ColorPop::new(self.s.click_color));
        }
        if let Some(mut c) = self.color.take() {
            ui.layer += 1;
            let at = Rect::centered(pt(r.r - 30.0, r.t + 29.0), 26.0, 26.0);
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
        f.head(ui, "Tools", "");
        let r = f.card(ui, &[NOTE, ROW, ROW, NOTE, ROW, NOTE]);
        toggle(ui, "inv-arrow", r[0], "Inverse arrow direction", "Hold Alt while you draw to turn the arrow around.", &mut self.s.inverse_arrow);
        toggle(ui, "smooth", r[1], "Smooth drawing", "", &mut self.s.smooth_drawing);
        toggle(ui, "shadows", r[2], "Draw shadow on objects", "", &mut self.s.object_shadow);
        toggle(ui, "smart-hl", r[3], "Highlighter follows the text", "Hold Ctrl to draw freely.", &mut self.s.smart_highlight);
        toggle(ui, "rem-bg", r[4], "Remember the last background", "", &mut self.s.remember_bg);
        toggle(ui, "expand", r[5], "Automatically expand canvas", "The picture grows when a mark goes past its edge.", &mut self.s.auto_expand);
        f.gap();
        f.head(ui, "Window", "");
        let r = f.card(ui, &[ROW]);
        toggle(ui, "ann-top", r[0], "Always on top", "", &mut self.s.annotate_top);
        f.gap();
        f.head(ui, "Accessibility", "");
        let r = f.card(ui, &[ROW]);
        toggle(ui, "col-names", r[0], "Show color names", "", &mut self.s.color_names);
    }

    fn advanced(&mut self, ui: &mut Ui, f: &mut Flow) {
        f.head(ui, "File Name", "");
        let r = f.card(ui, &[ROW, NOTE]);
        toggle(ui, "ask-name", r[0], "Ask for name after every capture", "", &mut self.s.ask_name);
        let ex = util::expand_name(&self.s.name_format, self.s.name_utc, self.s.name_counter, "Window title", "App");
        let end = if self.s.name_scale { "@2x" } else { "" };
        label(ui, r[1], "File name format", &format!("{ex}{end}.{}", self.s.format));
        if button(ui, "name-edit", r[1], "Customize...", 0.0).clicked {
            self.naming = Some(self.s.name_format.clone());
            self.before_naming = (self.s.name_utc, self.s.name_scale, self.s.name_counter);
            self.number = None;
            ui.m.focus = Some(id("name-field"));
            edit::select_all(ui, id("name-field"), "");
        }
        f.gap();

        f.head(ui, "Clipboard", "");
        let r = f.card(ui, &[NOTE]);
        let cm = [("both", "File & Image (default)"), ("image", "Image only"), ("file", "File only")];
        let n = select(ui, "clip", r[0], "Copy to clipboard", "Change this if an app pastes the wrong content.", &names(&cm), pos(&cm, &self.s.clipboard));
        pick_str(&cm, &mut self.s.clipboard, n);
        f.gap();

        f.head(ui, "Capture History", "");
        let r = f.card(ui, &[NOTE, ROW]);
        let days = [0, 1, 3, 7, 30, 90, 100_000];
        let cur = days.iter().position(|s| *s == self.s.history_days).unwrap_or(3);
        let labels = ["Off", "1 day", "3 days", "1 week", "1 month", "3 months", "Forever"];
        if let Some(n) = select(ui, "hist", r[0], "Keep history", "Open old captures with \"Capture History\" in the tray menu.", &labels, cur) {
            self.s.history_days = days[n];
        }
        if self.history_size.is_none() {
            self.history_size = Some(folder_size(&history::root()));
        }
        label(ui, r[1], &format!("Size on disk: {}", util::human_size(self.history_size.unwrap_or(0))), "");
        if button(ui, "hist-clear", r[1], "Clear History...", 0.0).clicked {
            let h = ui.win;
            ui.defer(move || {
                if util::confirm(h, "Clear the capture history", "Delete all captures in the history?\n\nFiles that you saved in other folders stay.") {
                    history::list().iter().for_each(|e| e.delete());
                    if let Some(w) = window::get(h) {
                        w.with::<Prefs, _>(|p| p.history_size = None);
                        w.invalidate();
                    }
                }
            });
        }
        f.gap();

        f.head(ui, "Text Recognition", "");
        if self.langs.is_none() {
            self.langs = Some(ocr::languages());
        }
        let r = f.card(ui, &[ROW, ROW, ROW, NOTE]);
        let mut list = vec![(String::new(), "Automatic (Windows languages)".to_string())];
        list.extend(self.langs.clone().unwrap_or_default());
        let labels: Vec<&str> = list.iter().map(|l| l.1.as_str()).collect();
        let cur = list.iter().position(|l| l.0 == self.s.ocr_lang).unwrap_or(0);
        if let Some(n) = select(ui, "ocr-lang", r[0], "Language", "", &labels, cur) {
            self.s.ocr_lang = list[n].0.clone();
        }
        toggle(ui, "ocr-lines", r[1], "Keep line breaks", "", &mut self.s.ocr_breaks);
        toggle(ui, "ocr-links", r[2], "Detect links", "", &mut self.s.ocr_links);
        label(ui, r[3], "More languages", "The recognition uses the languages that are installed in Windows.");
        if button(ui, "ocr-more", r[3], "Add a Language...", 0.0).clicked {
            // The list is read again after the user comes back.
            self.langs = None;
            util::open_url("ms-settings:regionlanguage");
        }
        f.gap();

        f.head(ui, "All-In-One", "");
        let r = f.card(ui, &[ROW]);
        toggle(ui, "aio-rem", r[0], "Remember last selection", "", &mut self.s.aio_remember);
        f.gap();

        f.head(ui, "Pinned Screenshots", "");
        let r = f.card(ui, &[ROW, ROW, ROW]);
        toggle(ui, "pin-round", r[0], "Rounded corners", "", &mut self.s.pin_round);
        toggle(ui, "pin-shadow", r[1], "Shadow", "", &mut self.s.pin_shadow);
        toggle(ui, "pin-border", r[2], "Border", "", &mut self.s.pin_border);
        f.gap();

        f.head(ui, "API", "");
        let r = f.card(ui, &[NOTE]);
        toggle(ui, "url-api", r[0], "Allow the glint:// URL scheme", "Other apps can start captures, for example glint://capture-area.", &mut self.s.url_api);
        f.gap();

        let b = rect(f.x + f.w - 150.0, f.y, 150.0, 28.0);
        if ui.button(id("reset-all"), b, "Reset All Settings...", Kind::Normal).clicked {
            let h = ui.win;
            ui.defer(move || {
                if util::confirm(h, "Reset all settings", "Set all settings to their default values?") {
                    change(h, |s| *s = Settings { welcomed: true, presets: s.presets.clone(), wallpapers: s.wallpapers.clone(), ..Settings::default() });
                    install::set_autostart(settings::get().launch_at_login);
                }
            });
        }
        f.y += 36.0;
    }

    fn about(&mut self, ui: &mut Ui, f: &mut Flow) {
        let th = ui.th;
        f.y += 34.0;
        let c = f.x + f.w / 2.0;
        if let Some(i) = &self.logo {
            ui.c.image(i, rect(c - 52.0, f.y, 104.0, 104.0), 1.0);
        }
        f.y += 118.0;
        ui.c.text("Glint", rect(f.x, f.y, f.w, 34.0), &ts(26.0, th.text).w(700).center());
        f.y += 36.0;
        let v = format!("Version {}", env!("CARGO_PKG_VERSION"));
        ui.c.text(&v, rect(f.x, f.y, f.w, 20.0), &ts(13.0, th.text2).center());
        f.y += 26.0;
        let t = "Screenshots and screen recordings for Windows. All files stay on this computer.";
        ui.c.text(t, rect(f.x, f.y, f.w, 20.0), &ts(13.0, th.text2).center());
        f.y += 44.0;
        let r = f.card(ui, &[ROW, ROW, ROW, NOTE]);
        label(ui, r[0], "Capture history folder", "");
        if button(ui, "open-hist", r[0], "Open Folder", 0.0).clicked {
            let _ = std::fs::create_dir_all(history::root());
            util::open_path(&history::root());
        }
        label(ui, r[1], "Welcome tour", "");
        if button(ui, "open-tour", r[1], "Show Again", 0.0).clicked {
            ui.defer(welcome);
        }
        label(ui, r[2], "Open source components", "");
        if button(ui, "open-lic", r[2], "Show Licenses", 0.0).clicked {
            let p = app::data_dir().join("licenses.txt");
            if std::fs::write(&p, include_str!("../THIRD-PARTY.txt")).is_ok() {
                util::open_path(&p);
            }
        }
        label(ui, r[3], "New versions", "Glint never connects to the internet. The web page lists all versions.");
        if button(ui, "open-rel", r[3], "Open Web Page", 0.0).clicked {
            util::open_url(concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"));
        }
    }

    /// The editor for the file name format.
    fn name_sheet(&mut self, ui: &mut Ui) {
        let Some(mut text) = self.naming.take() else { return };
        const TOKENS: [(&str, &str); 13] = [
            ("Year", "%y"),
            ("Month (numeric)", "%m"),
            ("Month (name)", "%n"),
            ("Day", "%d"),
            ("Day of week", "%w"),
            ("Window title", "%t"),
            ("App name", "%a"),
            ("Hour", "%H"),
            ("Minutes", "%M"),
            ("Seconds", "%S"),
            ("AM/PM", "%p"),
            ("Random characters", "%r"),
            ("Auto-increment", "%i"),
        ];
        let th = ui.th;
        let full = ui.size;
        let mut close = false;
        ui.popover(full, |ui| {
            ui.block(full);
            ui.c.fill(full, rgba(0, 0.4));
            let r = Rect::centered(full.center(), 500.0, 474.0).round();
            panel(ui, r, 14.0);
            let b = r.inset(22.0);
            ui.c.text("File Name Format", rect(b.l, b.t - 2.0, b.w(), 22.0), &ts(15.0, th.text).w(600));
            let fid = id("name-field");
            let (_, submit, _) = ui.text_field(fid, rect(b.l, b.t + 32.0, b.w(), 34.0), &mut text, "Glint %y-%m-%d", Some(ts(14.0, th.text)));
            let ex = util::expand_name(&text, self.s.name_utc, self.s.name_counter, "Window title", "App");
            ui.c.text("Preview:", rect(b.l, b.t + 76.0, 60.0, 20.0), &ts(12.5, th.text2).w(500));
            let ex = if self.s.name_scale { ex + "@2x" } else { ex };
            ui.c.text(&ex, rect(b.l + 62.0, b.t + 76.0, b.w() - 62.0, 20.0), &ts(12.5, th.text));
            let g = rect(b.l, b.t + 108.0, b.w(), 7.0 * 28.0 + 16.0);
            ui.c.fill_round(g, 9.0, th.card);
            for (i, (name, tok)) in TOKENS.iter().enumerate() {
                let q = rect(g.l + 10.0 + (g.w() / 2.0 - 5.0) * (i / 7) as f32, g.t + 8.0 + 28.0 * (i % 7) as f32, g.w() / 2.0 - 15.0, 28.0);
                ui.c.text(name, rect(q.l + 6.0, q.t, 140.0, q.h()), &ts(12.5, th.text2));
                let k = Rect::centered(pt(q.r - 30.0, q.center().y), 44.0, 22.0);
                let o = ui.interact(idn("tok", i), k);
                ui.node(o.id, k, Role::Button, name);
                ui.c.fill_round(k, 5.0, th.accent.alpha(0.22 + 0.2 * o.h));
                ui.c.text(tok, k, &ts(12.5, th.accent.mix(th.text, if th.dark { 0.45 } else { 0.0 })).w(600).center());
                if o.clicked {
                    edit::insert(ui, fid, &mut text, tok);
                    ui.m.focus = Some(fid);
                }
            }
            let y = g.b + 12.0;
            ui.checkbox(id("name-utc"), rect(b.l, y, 200.0, 24.0), "Use UTC time zone", &mut self.s.name_utc);
            if text.contains("%i") {
                ui.c.text("Next number", rect(b.r - 180.0, y, 90.0, 24.0), &ts(12.5, th.text2).right());
                let mut n = self.number.take().unwrap_or_else(|| self.s.name_counter.to_string());
                if ui.text_field(id("name-num"), rect(b.r - 80.0, y - 2.0, 80.0, 28.0), &mut n, "1", None).0 {
                    n = n.chars().filter(char::is_ascii_digit).take(9).collect();
                    self.s.name_counter = n.parse().unwrap_or(1);
                }
                self.number = Some(n);
            }
            let label = "Add the scale of the screen to screenshots, such as @2x";
            ui.checkbox(id("name-scale"), rect(b.l, y + 28.0, b.w(), 24.0), label, &mut self.s.name_scale);
            let y = b.b - 30.0;
            if ui.button(id("name-reset"), rect(b.l, y, 130.0, 30.0), "Restore Default", Kind::Normal).clicked {
                text = Settings::default().name_format;
            }
            let ok = ui.button(id("name-ok"), rect(b.r - 80.0, y, 80.0, 30.0), "OK", Kind::Primary).clicked;
            if (ok || submit) && !text.trim().is_empty() {
                self.s.name_format = text.trim().to_string();
                close = true;
            }
            let cancel = ui.button(id("name-cancel"), rect(b.r - 172.0, y, 84.0, 30.0), "Cancel", Kind::Normal).clicked;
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

fn device(ui: &mut Ui, name: &str, r: Rect, title: &str, list: &[(String, String)], v: &mut String) {
    let mut labels = vec!["Off"];
    labels.extend(list.iter().map(|m| m.1.as_str()));
    let cur = list.iter().position(|m| m.0 == *v).map_or(0, |i| i + 1);
    if let Some(n) = select(ui, name, r, title, "", &labels, cur) {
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
        ui.c.clear(th.bg);
        ui.caption(rect(0.0, 0.0, ui.size.w(), TOP));

        if self.rec.is_none() && ui.key_ch('W', "c") {
            ui.close = true;
        }
        self.record_keys(ui);

        // --- Side bar ---
        let side = rect(0.0, 0.0, SIDE, ui.size.h());
        ui.c.fill(side, th.bar);
        ui.c.fill(rect(side.r - 1.0, 0.0, 1.0, side.h()), th.line);
        if let Some(i) = &self.logo {
            ui.c.image(i, rect(16.0, 16.0, 34.0, 34.0), 1.0);
        }
        ui.c.text("Glint", rect(60.0, 14.0, 120.0, 20.0), &ts(14.0, th.text).w(600));
        ui.c.text("Settings", rect(60.0, 32.0, 120.0, 18.0), &ts(12.0, th.text2));
        for (i, p) in PAGES.iter().enumerate() {
            let last = i == PAGES.len() - 1;
            let y = if last { side.b - 46.0 } else { 70.0 + 36.0 * i as f32 };
            let q = rect(10.0, y, SIDE - 21.0, 34.0);
            let o = ui.interact(idn("page", i), q);
            ui.node(o.id, q, Role::Radio, p.1).on = Some(self.page == i);
            let on = ui.anim(idn("page-on", i), if self.page == i { 1.0 } else { 0.0 }, 26.0);
            ui.c.fill_round(q, 8.0, th.ctl_hover.alpha((0.45 * o.h).max(on)));
            let k = rect(q.l + 9.0, q.center().y - 11.0, 22.0, 22.0);
            ui.c.fill_gradient(k, 6.0, true, &[(0.0, rgb(p.3)), (1.0, rgb(p.4))]);
            ui.c.icon_w(p.2, k, 14.0, Color::WHITE, 2.2);
            ui.c.text(p.1, Rect { l: k.r + 10.0, ..q }, &ts(13.0, th.text).w(if self.page == i { 600 } else { 400 }));
            if o.clicked && self.page != i {
                self.page = i;
                self.sheet = None;
                self.color = None;
                ui.m.scroll.insert(id("page"), 0.0);
                ui.anim_set(id("page") ^ 0x5c, 0.0);
            }
        }

        // --- Page ---
        let body = Rect { l: SIDE, t: TOP, r: ui.size.r, b: ui.size.b };
        ui.c.text(PAGES[self.page].1, rect(SIDE + 26.0, 0.0, 300.0, TOP + 4.0), &ts(15.0, th.text).w(600));
        let page = self.page;
        if page == 1 {
            let q = rect(ui.size.r - 132.0 - 230.0, 11.0, 210.0, 28.0);
            let mut s = std::mem::take(&mut self.search);
            ui.text_field(id("sc-search"), q, &mut s, "Search shortcuts", None);
            self.search = s;
        }
        let blocked = self.naming.is_some();
        ui.enabled = !blocked;
        ui.scroll_area(id("page"), body, |ui, top| {
            let w = (body.w() - 48.0).min(640.0);
            let mut f = Flow { x: body.l + (body.w() - w) / 2.0, w, y: top + 8.0 };
            match page {
                0 => self.general(ui, &mut f),
                1 => self.shortcuts(ui, &mut f),
                2 => self.quick(ui, &mut f),
                3 => self.wallpaper(ui, &mut f),
                4 => self.screenshots(ui, &mut f),
                5 => self.recording(ui, &mut f),
                6 => self.annotate(ui, &mut f),
                7 => self.advanced(ui, &mut f),
                _ => self.about(ui, &mut f),
            }
            f.y + 16.0 - top
        });
        ui.enabled = true;
        match page {
            3 => self.wall_color(ui),
            5 => self.sheets(ui),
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
    let r = Rect::centered(m.work.center(), 640.0 * m.scale, 560.0 * m.scale);
    let v = Welcome { logo: logo(), page: 0, print: true, login: settings::get().launch_at_login, install: (!install::is_installed()).then_some(true) };
    let o = Opts { min: (640, 560), ..Opts::app("Welcome to Glint", r.round()) };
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
            crate::toast::show("check", "Glint is ready", "You find it in the notification area of the taskbar.");
        });
    }
}

impl View for Welcome {
    fn dark(&self) -> Option<bool> {
        Some(true)
    }
    fn event(&mut self, _w: &Win, e: Event) -> bool {
        if let Event::Close = e {
            settings::update(|s| s.welcomed = true);
        }
        false
    }
    fn ui(&mut self, ui: &mut Ui) {
        let c = ui.c;
        let full = ui.size;
        background::draw_gradient(c, 5, full);
        c.fill(full, rgba(0x0b0c14, 0.55));
        ui.caption(rect(0.0, 0.0, full.w(), 60.0));
        caption_buttons(ui, rect(0.0, 0.0, full.w(), 40.0));
        let white = |a: f32| rgba(0xffffff, a);
        let cx = full.center().x;
        let t = ui.anim_from(idn("welcome-in", self.page), 0.0, 1.0, 7.0);
        // The content moves up on a screen that is too low for the full height.
        let up = (1.0 - t) * 14.0;
        let lift = (560.0 - full.h()).clamp(0.0, 60.0);
        c.opacity(t, || {
            if self.page == 0 {
                if let Some(i) = &self.logo {
                    c.image(i, rect(cx - 58.0, 64.0 - lift + up, 116.0, 116.0), 1.0);
                }
                c.text("Welcome to Glint", rect(0.0, 194.0 - lift + up, full.w(), 40.0), &ts(30.0, white(1.0)).w(700).center());
                let s = "Capture, record, mark and paste. Fast, and all on your computer.";
                c.text(s, rect(0.0, 236.0 - lift + up, full.w(), 24.0), &ts(14.5, white(0.72)).center());
                let list = [
                    ("scan", "One key for all captures", "Area, window, scrolling page, text or video."),
                    ("f-video", "Record with one click", "The file is in the clipboard when you stop."),
                    ("pencil", "Edit at once", "Arrows, blur, zooms and backgrounds are one click away."),
                ];
                for (i, (icon, a, b)) in list.iter().enumerate() {
                    let r = rect(cx - 200.0, 290.0 - lift + up * (1.0 + i as f32 * 0.6) + 58.0 * i as f32, 400.0, 48.0);
                    c.fill_round(rect(r.l, r.t + 3.0, 42.0, 42.0), 12.0, white(0.12));
                    c.icon(icon, rect(r.l, r.t + 3.0, 42.0, 42.0), 21.0, white(0.95));
                    c.text(a, rect(r.l + 58.0, r.t + 4.0, 340.0, 20.0), &ts(14.0, white(0.96)).w(600));
                    c.text(b, rect(r.l + 58.0, r.t + 24.0, 340.0, 20.0), &ts(13.0, white(0.62)));
                }
            } else {
                c.text("Set up Glint", rect(0.0, 84.0 - lift + up, full.w(), 40.0), &ts(26.0, white(1.0)).w(700).center());
                let s = "You can change your answers later in Settings.";
                c.text(s, rect(0.0, 122.0 - lift + up, full.w(), 24.0), &ts(14.0, white(0.7)).center());
            }
        });
        let mut next = false;
        if self.page == 1 {
            let card = |ui: &mut Ui, y: f32, name: &str, title: &str, note: &str, v: &mut bool| {
                let r = rect(cx - 240.0, y + up, 480.0, 62.0);
                let o = ui.interact(id(name) ^ 9, r);
                ui.node(o.id, r, Role::Check, title).on = Some(*v);
                ui.c.fill_round(r, 14.0, white(0.09 + 0.03 * o.h));
                ui.c.hairline_round(r, 14.0, white(0.12));
                ui.c.text(title, rect(r.l + 20.0, r.t + 11.0, 380.0, 20.0), &ts(14.5, white(0.97)).w(600));
                ui.c.text(note, rect(r.l + 20.0, r.t + 32.0, 400.0, 20.0), &ts(12.5, white(0.62)));
                let q = rect(r.r - 58.0, r.t, 38.0, r.h());
                let k = ui.anim(id(name) ^ 10, if *v { 1.0 } else { 0.0 }, 20.0);
                let tr = Rect::centered(q.center(), 38.0, 22.0);
                ui.c.fill_round(tr, 11.0, white(0.2).mix(ui.th.accent, k));
                ui.c.circle(pt(tr.l + 11.0 + 16.0 * k, tr.center().y), 9.0, Color::WHITE);
                if o.clicked {
                    *v = !*v;
                }
            };
            let y = if self.install.is_some() { 160.0 } else { 186.0 } - lift;
            card(ui, y, "w-print", "Use the PrintScreen key", "It opens Glint in place of the Snipping Tool.", &mut self.print);
            card(ui, y + 70.0, "w-login", "Start with Windows", "Glint waits in the tray and uses almost no memory.", &mut self.login);
            if let Some(v) = &mut self.install {
                card(ui, y + 140.0, "w-install", "Install for this user", "Adds Glint to the Start menu. No administrator rights are necessary.", v);
            }
            let keys = settings::get().shortcuts.clone();
            let show = [("all-in-one", "All-In-One"), ("capture-area", "Capture Area"), ("record", "Record Screen"), ("ocr", "Capture Text")];
            for (i, (cmd, name)) in show.iter().enumerate() {
                let x = cx - 240.0 + 244.0 * (i % 2) as f32;
                let y = 392.0 - lift + 34.0 * (i / 2) as f32 + up;
                ui.c.text(name, rect(x + 4.0, y, 130.0, 26.0), &ts(13.0, white(0.72)));
                let mut k = keys.get(*cmd).cloned().unwrap_or_default();
                if k == "PrintScreen" && !self.print {
                    k = "Not set".into();
                }
                let w = ui.c.measure(&k, &ts(12.0, Color::WHITE).w(600), 0.0).0 + 18.0;
                let q = rect(x + 232.0 - w, y + 1.0, w, 24.0);
                ui.c.fill_round(q, 6.0, white(0.13));
                ui.c.text(&k, q, &ts(12.0, white(0.9)).w(600).center());
            }
        }
        let b = Rect::centered(pt(cx, full.b - 54.0), 220.0, 42.0);
        let o = ui.interact(id("w-next"), b);
        ui.node(o.id, b, Role::Button, if self.page == 0 { "Continue" } else { "Start Using Glint" });
        ui.c.fill_round(b, 21.0, ui.th.accent.mix(ui.th.accent_hover, o.h));
        ui.c.text(if self.page == 0 { "Continue" } else { "Start Using Glint" }, b, &ts(14.5, Color::WHITE).w(600).center());
        next |= o.clicked || ui.key(VK_RETURN, "");
        for i in 0..2 {
            ui.c.circle(pt(cx - 7.0 + 14.0 * i as f32, full.b - 18.0), 3.0, white(if i == self.page { 0.9 } else { 0.3 }));
        }
        if next {
            if self.page == 0 {
                self.page = 1;
                ui.animating = true;
            } else {
                self.finish(ui);
            }
        }
    }
}
