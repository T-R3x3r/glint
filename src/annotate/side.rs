//! The side bar with the background settings. The image editor and the video editor use it.

use super::background::*;
use super::picker::{checker, ColorPop, Pick};
use crate::gfx::*;
use crate::lang::{en, tr};
use crate::ui::*;
use crate::{settings, util};

pub const WIDTH: f32 = 268.0;
const COLS: usize = 5;

/// The numbers of a ratio with at most two decimals.
fn side_texts(r: (f32, f32)) -> [String; 2] {
    [r.0, r.1].map(|v| format!("{}", (v * 100.0).round() / 100.0))
}

pub struct Side {
    more: bool,
    /// Pictures of all gradients, drawn one time.
    thumbs: Vec<Image>,
    wall: Option<Image>,
    wall_blur: Option<Image>,
    soft: Option<(u64, Image)>,
    pop: Option<(ColorPop, Rect)>,
    /// The name of a new preset while the user types it.
    naming: Option<String>,
    /// The fields for a free ratio are visible.
    free: bool,
    /// The texts in these fields.
    sides: [String; 2],
    /// The user changed one of these texts.
    typed: bool,
    /// The color popover asked for a color from the image.
    pub video: bool,
    /// The video has no pointer that its visible part can follow. The alignment selects this part.
    pub still: bool,
}

impl Side {
    /// Call this outside of a frame, because it draws the preview pictures.
    pub fn new(video: bool) -> Side {
        const S: f32 = 84.0;
        let n = GRADIENT_COUNT;
        let all = render_image(S as u32 * n, S as u32, |c| {
            for i in 0..n {
                let r = rect(i as f32 * S, 0.0, S, S);
                c.clip(r, || draw_gradient(c, i, r));
            }
        });
        let thumbs = all.map(|a| (0..n).map(|i| a.crop(rect(i as f32 * S, 0.0, S, S))).collect()).unwrap_or_default();
        let wall = desktop().map(|i| i.fit_within(240, 240));
        let wall_blur = wall.as_ref().map(|w| soft_blur(w, 48));
        Side { more: false, thumbs, wall, wall_blur, soft: None, pop: None, naming: None, free: false, sides: Default::default(), typed: false, video, still: false }
    }

    fn tile(&self, ui: &mut Ui, tid: Id, r: Rect, on: bool, name: &str, draw: impl FnOnce(&Canvas, Rect)) -> Resp {
        let o = ui.interact(tid, r);
        ui.node(tid, r, Role::Radio, name).on = Some(on);
        let t = ui.anim(tid ^ 0x91, if on { 1.0 } else { 0.0 }, 24.0);
        let q = r.inset(2.0 * t - 0.8 * o.h * (1.0 - t));
        let c = ui.c;
        c.clip_round(q, 5.0, || draw(c, q));
        c.hairline_round(q, 5.0, if ui.th.dark { rgba(0xffffff, 0.14) } else { rgba(0, 0.12) });
        if t > 0.01 {
            c.stroke_round(r.inset(-0.6), 6.5, 2.0, ui.th.accent.alpha(t));
        }
        o
    }

    pub fn ui(&mut self, ui: &mut Ui, r: Rect, bg: &mut Background, content: Option<&Image>) {
        let th = ui.th;
        ui.bar(r);
        ui.c.fill(rect(r.r - 1.0, r.t, 1.0, r.h()), th.line);
        if let Some(i) = content {
            if self.soft.as_ref().is_none_or(|s| s.0 != i.id) {
                self.soft = Some((i.id, soft_blur(i, 48)));
            }
        }
        let fallback = Background { fill: Fill::Gradient(0), ..Default::default() };
        ui.scroll_area(id("side"), Rect { r: r.r - 1.0, ..r }, |ui, top| {
            let (l, w) = (r.l + 16.0, r.w() - 33.0);
            let mut y = top + 14.0;
            let head = |ui: &mut Ui, y: f32, s: &str| ui.c.text(s, rect(l, y, w, 18.0), &ts(12.0, th.text2));

            // Presets
            if let Some(name) = &mut self.naming {
                let bw = ui.button_width(tr("Save")).max(56.0);
                let f = rect(l, y, w - bw - 6.0, 28.0);
                let nid = id("preset-name");
                let (_, submit, focus) = ui.text_field(nid, f, name, tr("Preset name"), None);
                let ok = ui.button(id("preset-ok"), rect(f.r + 6.0, y, bw, 28.0), tr("Save"), Kind::Primary).clicked;
                let name = name.trim().to_string();
                if (ok || submit) && !name.is_empty() {
                    let p = Preset { name: name.clone(), bg: bg.clone() };
                    settings::update(|s| {
                        s.presets.retain(|x| x.name != name);
                        s.presets.push(p);
                    });
                    self.naming = None;
                } else if !focus && !ok {
                    self.naming = None;
                }
            } else {
                let list = settings::get().presets.clone();
                let sel = list.iter().position(|p| p.bg == *bg);
                let label = sel.map_or(tr("Presets...").to_string(), |i| list[i].name.clone());
                let f = rect(l, y, w - 34.0, 28.0);
                let o = ui.interact(id("presets"), f);
                ui.node(o.id, f, Role::Menu, tr("Presets")).text = label.clone();
                ui.raised(f, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0);
                ui.c.text(&label, Rect { l: f.l + 11.0, r: f.r - 26.0, ..f }, &ts(14.0, th.text));
                ui.c.icon("chevron-down", Rect { l: f.r - 26.0, r: f.r - 8.0, ..f }, 14.0, th.text2);
                if o.pressed {
                    let mut items: Vec<MenuItem> = list.iter().enumerate().map(|(i, p)| MenuItem::new(&p.name).pick(sel == Some(i))).collect();
                    if items.is_empty() {
                        items.push(MenuItem::new(tr("No presets yet")).enable(false));
                    } else {
                        items.push(MenuItem::sep());
                        items.push(MenuItem::new(&trf!("Delete \"{0}\"", label)).icon("trash-2").enable(sel.is_some()));
                    }
                    ui.open_menu(id("presets"), f, items, f.w());
                }
                if let Some(n) = ui.menu_pick(id("presets")) {
                    if let Some(p) = list.get(n) {
                        *bg = p.bg.clone();
                    } else if let Some(i) = sel {
                        settings::update(|s| {
                            s.presets.remove(i);
                        });
                    }
                }
                let plus = rect(l + w - 28.0, y, 28.0, 28.0);
                if ui.icon_button(id("preset-add"), plus, ib("plus", tr("Save as Preset"))).clicked {
                    self.naming = Some(trf!("Preset {0}", list.len() + 1));
                    ui.m.focus = Some(id("preset-name"));
                    let n = self.naming.clone().unwrap_or_default();
                    crate::ui::edit::select_all(ui, id("preset-name"), &n);
                }
            }
            y += 38.0;

            // None
            let none = rect(l, y, w, 30.0);
            let o = ui.interact(id("bg-none"), none);
            let on = !bg.active();
            ui.node(o.id, none, Role::Radio, tr("None")).on = Some(on);
            let t = ui.anim(id("bg-none") ^ 0x91, if on { 1.0 } else { 0.0 }, 24.0);
            ui.raised(none, RADIUS, th.ctl.mix(th.ctl_hover, o.h).mix(th.ctl_press, o.p), 1.0 - t);
            if t > 0.01 {
                ui.c.stroke_round(none.inset(1.0), RADIUS - 1.0, 2.0, th.accent.alpha(t));
            }
            ui.c.text(tr("None"), none, &ts(14.0, th.text).center());
            if o.clicked {
                bg.fill = Fill::None;
            }
            y += 42.0;

            // Gradients
            head(ui, y, tr("Gradients"));
            let more = rect(l + w - 92.0, y - 3.0, 92.0, 24.0);
            let o = ui.interact(id("grad-more"), more);
            ui.node(o.id, more, Role::Button, if self.more { tr("Show less gradients") } else { tr("Show more gradients") });
            let col = th.text2.mix(th.text, o.h);
            ui.c.text(if self.more { tr("Show less") } else { tr("Show more") }, Rect { r: more.r - 15.0, ..more }, &ts(12.0, col).right());
            ui.c.icon(if self.more { "chevron-up" } else { "chevron-down" }, Rect { l: more.r - 13.0, ..more }, 12.0, col);
            if o.clicked {
                self.more = !self.more;
            }
            y += 26.0;
            let s = 38.0;
            let gap = (w - s * COLS as f32) / (COLS - 1) as f32;
            let cell = |i: usize, y: f32| rect(l + (s + gap) * (i % COLS) as f32, y + (s + 10.0) * (i / COLS) as f32, s, s);
            let shown = if self.more { self.thumbs.len() } else { COLS * 2 };
            for i in 0..shown.min(self.thumbs.len()) {
                let on = bg.fill == Fill::Gradient(i as u32);
                let q = cell(i, y);
                if self.tile(ui, idn("grad", i), q, on, &trf!("Gradient {0}", i + 1), |c, q| c.image(&self.thumbs[i], q, 1.0)).clicked {
                    pick(bg, Fill::Gradient(i as u32), &fallback);
                }
            }
            y += (s + 10.0) * shown.div_ceil(COLS) as f32 + 4.0;

            // Wallpapers
            head(ui, y, tr("Wallpapers"));
            y += 25.0;
            let own = settings::get().wallpapers.clone();
            let mut i = 0;
            if let Some(img) = &self.wall {
                if self.tile(ui, id("wall-desk"), cell(0, y), bg.fill == Fill::Desktop, tr("Desktop wallpaper"), |c, q| c.image_cover(img, q, 0.0, 1.0)).clicked {
                    pick(bg, Fill::Desktop, &fallback);
                }
                i = 1;
            }
            for (k, path) in own.iter().enumerate() {
                let f = Fill::Image(path.clone());
                let on = bg.fill == f;
                let name = std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy();
                let o = self.tile(ui, idn("wall", k), cell(i, y), on, &name, |c, q| {
                    if let Some(p) = picture(path) {
                        c.image_cover(&p, q, 0.0, 1.0)
                    }
                });
                ui.tooltip(&o, cell(i, y), tr("Right-click to remove"));
                if o.clicked {
                    pick(bg, f, &fallback);
                }
                if o.rclicked {
                    settings::update(|s| {
                        s.wallpapers.remove(k);
                    });
                }
                i += 1;
            }
            let plus = cell(i, y);
            let o = ui.interact(id("wall-add"), plus);
            ui.c.dashed_round(plus.inset(0.5), 8.0, 1.0, th.text3.mix(th.text, o.h), 3.5, 3.0);
            ui.c.icon("plus", plus, 16.0, th.text.alpha(0.8));
            ui.tooltip(&o, plus, tr("Add your own background"));
            if o.clicked {
                let h = ui.win;
                ui.defer(move || {
                    let v = util::pick_open(h, false, &[util::IMAGE_TYPES]);
                    settings::update(|s| {
                        for p in v {
                            let p = p.to_string_lossy().to_string();
                            if !s.wallpapers.contains(&p) {
                                s.wallpapers.push(p);
                            }
                        }
                    });
                    if let Some(w) = crate::ui::window::get(h) {
                        w.invalidate();
                    }
                });
            }
            y += (s + 10.0) * (i / COLS + 1) as f32 + 4.0;

            // Blurred
            head(ui, y, tr("Blurred"));
            y += 25.0;
            let mut i = 0;
            for (k, (f, img)) in [(Fill::BlurredDesktop, self.wall_blur.as_ref()), (Fill::Blurred, self.soft.as_ref().map(|s| &s.1))].into_iter().enumerate() {
                let Some(img) = img else { continue };
                if self.tile(ui, idn("blur", k), cell(i, y), bg.fill == f, [tr("Blurred wallpaper"), tr("Blurred picture")][k], |c, q| c.image_cover(img, q, 0.0, 1.0)).clicked {
                    pick(bg, f, &fallback);
                }
                i += 1;
            }
            y += s + 14.0;

            // Plain colors: 16 colors, transparent, and a free color.
            head(ui, y, tr("Plain color"));
            y += 32.0;
            let dx = (w - 18.0) / 8.0;
            let cur = if let Fill::Color(c) = bg.fill { Some(c) } else { None };
            for i in 0..18 {
                let at = pt(l + 9.0 + dx * (i % 9) as f32, y + 26.0 * (i / 9) as f32);
                match i {
                    8 => {
                        let on = cur == Some(Color::CLEAR);
                        let o = ui.interact(id("clear"), Rect::centered(at, 24.0, 24.0));
                        let q = Rect::centered(at, 18.0, 18.0);
                        let c = ui.c;
                        c.clip_round(q, 9.0, || checker(c, q, 6.0, false));
                        c.stroke_circle(at, 9.0, if on { 2.0 } else { 1.0 }, if on { th.accent } else { th.line });
                        ui.tooltip(&o, q, tr("Transparent"));
                        if o.clicked {
                            pick(bg, Fill::Color(Color::CLEAR), &fallback);
                        }
                    }
                    17 => {
                        let on = cur.is_some_and(|c| c.a > 0.0 && !PLAIN_COLORS.iter().any(|k| rgb(*k) == c));
                        if ui.wheel_swatch(id("plain-wheel"), at, 9.0, on).clicked {
                            self.pop = Some((ColorPop::full(cur.unwrap_or(rgb(0x0078d4))), Rect::centered(at, 18.0, 18.0)));
                        }
                    }
                    _ => {
                        let k = if i < 8 { i } else { i - 1 };
                        let c = rgb(PLAIN_COLORS[k]);
                        if ui.swatch(idn("plain", k), at, 9.0, c, cur == Some(c)).clicked {
                            pick(bg, Fill::Color(c), &fallback);
                        }
                    }
                }
            }
            y += 48.0;
            ui.c.fill(rect(l, y, w, 1.0), th.line);
            y += 13.0;

            // Spacing
            ui.enabled = bg.active();
            let half = (w - 18.0) / 2.0;
            slider(ui, tr("Padding"), rect(l, y, w, 40.0), &mut bg.padding, 100.0);
            y += 48.0;
            slider(ui, tr("Inset"), rect(l, y, half, 40.0), &mut bg.inset, 100.0);
            if !self.video {
                ui.checkbox(id("balance"), rect(l + half + 14.0, y + 19.0, half + 12.0, 22.0), tr("Auto-balance"), &mut bg.balance);
            } else {
                slider(ui, tr("Shadow"), rect(l + half + 18.0, y, half, 40.0), &mut bg.shadow, 100.0);
            }
            y += 48.0;
            if !self.video {
                slider(ui, tr("Shadow"), rect(l, y, half, 40.0), &mut bg.shadow, 100.0);
                slider(ui, tr("Corners"), rect(l + half + 18.0, y, half, 40.0), &mut bg.corners, 60.0);
            } else {
                slider(ui, tr("Corners"), rect(l, y, w, 40.0), &mut bg.corners, 100.0);
            }
            y += 50.0;
            ui.c.fill(rect(l, y, w, 1.0), th.line);
            y += 12.0;

            // Alignment and ratio
            // A video without a background can also have a ratio.
            let open = ui.enabled || self.video;
            ui.enabled |= self.still && bg.ratio.is_some();
            let a = if ui.enabled { 1.0 } else { 0.45 };
            let st = |a: f32| ts(12.0, th.text2.alpha(a));
            ui.c.text(tr("Alignment"), rect(l, y, half, 18.0), &st(a));
            let ra = if open { 1.0 } else { 0.45 };
            ui.c.text(tr("Ratio / Size"), rect(l + half + 18.0, y, half, 18.0), &st(ra));
            y += 25.0;
            let g = rect(l, y, 87.0, 63.0);
            ui.c.fill_round(g, RADIUS, th.subtle);
            ui.c.hairline_round(g, RADIUS, th.ctl_line);
            for i in 0..9u32 {
                let (cx, cy) = (i % 3, i / 3);
                let q = rect(g.l + 3.0 + 27.0 * cx as f32, g.t + 3.0 + 19.0 * cy as f32, 27.0, 19.0);
                let o = ui.interact(idn("align", i as usize), q);
                let on = bg.align == (cx, cy);
                ui.node(o.id, q, Role::Radio, tr(PLACES[i as usize])).on = Some(on);
                if on {
                    ui.c.fill_round(q.inset(1.0), RADIUS - 1.0, th.accent.alpha(a));
                }
                let k = Rect::centered(q.center(), 9.0, 6.0);
                ui.c.fill_round(k, 1.5, if on { th.on_accent } else { th.text3.mix(th.text, o.h) });
                if o.clicked && ui.enabled {
                    bg.align = (cx, cy);
                }
            }
            ui.enabled = open;
            let mut names: Vec<&str> = RATIOS.iter().map(|r| tr(r.0)).collect();
            names.push(tr("Custom..."));
            let sel = RATIOS.iter().position(|r| r.1 == bg.ratio).filter(|_| !self.free);
            let label = sel.map_or(tr("Custom"), |i| names[i]);
            let x = l + half + 18.0;
            ui.name_next(tr("Ratio or size"));
            if let Some(n) = ui.dropdown(id("ratio"), rect(x, y, half, 28.0), label, &names, sel.or(Some(RATIOS.len()))) {
                self.free = n == RATIOS.len();
                if self.free {
                    let r = bg.ratio.unwrap_or((16.0, 9.0));
                    bg.ratio = Some(r);
                    self.sides = side_texts(r);
                    ui.m.focus_next = Some(idn("side", 0));
                } else {
                    bg.ratio = RATIOS[n].1;
                }
            }
            if let (None, Some(r)) = (sel, bg.ratio) {
                // The numbers can be a ratio, such as 21 and 9, or a size in pixels.
                let fw = (half - 14.0) / 2.0;
                let ids = [idn("side", 0), idn("side", 1)];
                let writes = ids.iter().any(|i| ui.m.focus == Some(*i));
                if !writes && !self.typed {
                    self.sides = side_texts(r);
                }
                for (i, wid) in ids.into_iter().enumerate() {
                    let f = rect(x + (fw + 14.0) * i as f32, y + 35.0, fw, 28.0);
                    ui.name_next([tr("Width"), tr("Height")][i]);
                    self.typed |= ui.text_field(wid, f, &mut self.sides[i], "", Some(ts(12.0, th.text).center())).0;
                }
                let both = rect(x, y + 35.0, half, 28.0);
                if !self.video && ui.hovering(both) {
                    let o = Resp { hover: true, ..Default::default() };
                    ui.tooltip(&o, both, tr("A ratio such as 21 × 9, or a size in pixels such as 1200 × 630"));
                }
                ui.c.text("\u{d7}", rect(x + fw, y + 35.0, 14.0, 28.0), &ts(12.0, th.text2.alpha(ra)).center());
                let v = self.sides.each_ref().map(|s| s.trim().replace(',', ".").parse::<f32>().unwrap_or(0.0));
                // An unusual ratio is often only half of the input. It waits for the end of the input.
                let usual = (0.25..=4.0).contains(&(v[0] / v[1].max(0.01)));
                if self.typed && (usual || !writes || ui.key(windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN, "")) {
                    if v.iter().all(|v| *v > 0.0 && *v < 100_000.0) {
                        bg.ratio = Some((v[0], v[1]));
                    }
                    self.typed = writes;
                }
            }
            ui.enabled = true;
            y += 63.0 + 18.0;
            if self.video && bg.ratio.is_some() && bg.active() {
                ui.checkbox(id("crop-fill"), rect(l, y - 4.0, w, 22.0), tr("Crop the video to fill the ratio"), &mut bg.crop);
                y += 30.0;
            }
            y - top
        });
        if let Some((p, at)) = &mut self.pop {
            let cur = if let Fill::Color(c) = bg.fill { c } else { Color::WHITE };
            match p.ui(ui, *at, cur) {
                Pick::Color(c) => pick(bg, Fill::Color(c), &fallback),
                Pick::Close => self.pop = None,
                Pick::None => {}
            }
            if ui.key(windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE, "") && ui.m.focus.is_none() {
                self.pop = None;
            }
        }
    }
}

/// The names of the nine places in a 3 × 3 grid.
pub const PLACES: [&str; 9] =
    [en("Top left"), en("Top center"), en("Top right"), en("Left"), en("Center"), en("Right"), en("Bottom left"), en("Bottom center"), en("Bottom right")];

/// Changes the fill. A background without space around the content gets the defaults.
fn pick(bg: &mut Background, f: Fill, fallback: &Background) {
    if !bg.active() && bg.padding == 0.0 {
        *bg = fallback.clone();
    }
    bg.fill = f;
}

thread_local!(static NUMBER: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

/// A slider with its name above and the value at the right. A click on the value lets the user
/// type a number.
fn slider(ui: &mut Ui, label: &str, r: Rect, v: &mut f32, max: f32) {
    let th = ui.th;
    let a = if ui.enabled { 1.0 } else { 0.45 };
    ui.c.text(label, rect(r.l, r.t, r.w(), 18.0), &ts(12.0, th.text2.alpha(a)));
    let sid = id(label) ^ id("side-slider");
    let mut n = (*v * max).round();
    ui.name_next(label);
    if ui.slider(sid, rect(r.l, r.t + 20.0, r.w(), 20.0), &mut n, 0.0, max, 1.0) {
        *v = n / max;
    }
    let held = ui.m.active == Some(sid);
    let fid = sid ^ 0x71;
    let b = rect(r.r - 38.0, r.t - 1.0, 38.0, 20.0);
    if ui.m.focus == Some(fid) {
        let mut s = NUMBER.take();
        let (changed, done, _) = ui.text_field(fid, b, &mut s, "", Some(ts(12.0, th.text).center()));
        if let (true, Ok(k)) = (changed, s.trim().parse::<f32>()) {
            *v = k.clamp(0.0, max) / max;
        }
        if done {
            ui.m.focus = None;
        }
        return NUMBER.set(s);
    }
    let o = ui.interact(fid, b);
    let t = ui.anim(sid ^ 0x99, if held { 1.0 } else { 0.0 }, 16.0).max(o.h);
    ui.c.fill_round(b, RADIUS, th.subtle.alpha(t * a));
    let st = ts(12.0, th.text3.mix(th.text, t).alpha(a));
    ui.c.text(&format!("{n:.0}"), Rect { r: b.r - 7.0, ..b }, &st.right());
    if o.hover && ui.enabled {
        ui.cursor = Cursor::IBeam;
    }
    if o.clicked && ui.enabled {
        let s = format!("{n:.0}");
        crate::ui::edit::select_all(ui, fid, &s);
        NUMBER.set(s);
        ui.m.focus = Some(fid);
    }
}
