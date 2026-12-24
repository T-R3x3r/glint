//! The color popover: a list of standard colors and a complete color picker.

use crate::gfx::*;
use crate::{app, select, settings};
use crate::lang::{en, tr};
use crate::ui::*;

pub const PALETTE: [u32; 10] = [0x000000, 0xff3b3f, 0xff8c00, 0xffdd00, 0x34d14a, 0x2ac8b8, 0x0a7aff, 0x8447ff, 0xff2d55, 0xffffff];
const NAMES: [&str; 10] = [en("Black"), en("Red"), en("Orange"), en("Yellow"), en("Green"), en("Teal"), en("Blue"), en("Purple"), en("Pink"), en("White")];

pub enum Pick {
    None,
    Color(Color),
    Close,
}

pub struct ColorPop {
    full: bool,
    hsv: (f32, f32, f32),
    alpha: f32,
    last: Color,
    hex: String,
    parts: [String; 4],
    from_screen: FromScreen,
}

/// The steps while the user takes a color from the screen. The popover must not cover the
/// screen, thus it is invisible from the button press until the end.
#[derive(PartialEq)]
enum FromScreen {
    No,
    Hidden,
    Open,
}

/// Draws the frame of a popover.
pub fn panel(ui: &mut Ui, r: Rect, radius: f32) {
    let th = ui.th;
    let px = 1.0 / ui.c.px_scale();
    ui.c.shadow(r, radius, 24.0, 8.0, rgba(0, if th.dark { 0.42 } else { 0.18 }));
    ui.c.shadow(r, radius, 3.0, 1.0, rgba(0, 0.12));
    ui.c.fill_round(r, radius, th.popover);
    ui.c.hairline_round(r.inset(-px), radius + px, rgba(0, if th.dark { 0.36 } else { 0.07 }));
    ui.c.hairline_round(r, radius, if th.dark { th.popover_line } else { rgba(0xffffff, 0.6) });
}

/// A checkerboard that shows through transparent colors.
pub fn checker(c: &Canvas, r: Rect, cell: f32, dark: bool) {
    let (a, b) = if dark { (rgb(0x2e2e30), rgb(0x3a3a3d)) } else { (rgb(0xffffff), rgb(0xdcdce0)) };
    c.fill(r, a);
    let (nx, ny) = ((r.w() / cell).ceil() as i32, (r.h() / cell).ceil() as i32);
    if nx * ny > 60_000 {
        return;
    }
    for y in 0..ny {
        for x in (y % 2..nx).step_by(2) {
            c.fill(rect(r.l + x as f32 * cell, r.t + y as f32 * cell, cell, cell).intersect(&r), b);
        }
    }
}

impl ColorPop {
    pub fn new(cur: Color) -> ColorPop {
        let mut p = ColorPop {
            full: false,
            hsv: (0.0, 0.0, 0.0),
            alpha: 1.0,
            last: Color::CLEAR,
            hex: String::new(),
            parts: Default::default(),
            from_screen: FromScreen::No,
        };
        p.sync(cur);
        p
    }
    /// Opens with the complete picker visible.
    pub fn full(cur: Color) -> ColorPop {
        ColorPop { full: true, ..ColorPop::new(cur) }
    }

    fn sync(&mut self, c: Color) {
        if c != self.last {
            let k = c.to_hsv();
            // Gray has no hue. The old hue stays, so that the slider does not jump.
            self.hsv = (if k.1 > 0.001 && k.2 > 0.001 { k.0 } else { self.hsv.0 }, k.1, k.2);
            self.alpha = c.a;
            self.set_text(c);
            self.last = c;
        }
    }
    fn set_text(&mut self, c: Color) {
        self.hex = c.alpha(1.0).hex().trim_start_matches('#')[..6].to_uppercase();
        let n = |v: f32| ((v * 255.0).round() as u32).to_string();
        self.parts = [n(c.r), n(c.g), n(c.b), ((c.a * 100.0).round() as u32).to_string()];
    }

    /// Draws the popover below `anchor`.
    pub fn ui(&mut self, ui: &mut Ui, anchor: Rect, cur: Color) -> Pick {
        self.sync(cur);
        let (w, h) = if self.full { (356.0, 446.0) } else { (52.0, 398.0) };
        let x = if self.full { anchor.center().x - 60.0 } else { anchor.center().x - w / 2.0 };
        let r = rect(x, anchor.b + 7.0, w, h).clamp_into(&ui.size.inset(8.0)).round();
        let mut out = Pick::None;
        if ui.pressed_outside(r) && !anchor.contains(ui.i.mouse) {
            return Pick::Close;
        }
        let win = ui.win;
        match self.from_screen {
            FromScreen::No => {}
            FromScreen::Hidden => {
                self.from_screen = FromScreen::Open;
                // The window needs a moment to show the frame without the popover.
                ui.defer(move || app::after(60, move || select::pick_color(win)));
                return Pick::None;
            }
            FromScreen::Open => {
                let Some(got) = select::picked_color(win) else { return Pick::None };
                self.from_screen = FromScreen::No;
                ui.animating = true;
                return got.map_or(Pick::None, Pick::Color);
            }
        }
        ui.popover(r, |ui| {
            ui.block(r);
            panel(ui, r, PANEL_RADIUS);
            let step = 34.5;
            let same = |a: Color, b: Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() < 0.012 && (a.a - b.a).abs() < 0.01;
            for (i, k) in PALETTE.iter().enumerate() {
                let c = rgb(*k);
                let at = pt(r.l + 26.0, r.t + 27.0 + step * i as f32);
                ui.name_next(tr(NAMES[i]));
                let o = ui.swatch(idn("pal", i), at, 11.5, c, same(c, cur));
                if settings::get().color_names {
                    ui.tooltip(&o, Rect::centered(at, 26.0, 26.0), tr(NAMES[i]));
                }
                if o.clicked {
                    out = Pick::Color(c);
                }
            }
            let y = r.t + 27.0 + step * 10.0 + 4.0;
            ui.c.fill(rect(r.l + 21.0, y - 20.5, 10.0, 1.0), ui.th.line);
            let o = ui.wheel_swatch(id("pal-wheel"), pt(r.l + 26.0, y), 11.5, self.full);
            ui.tooltip(&o, Rect::centered(pt(r.l + 26.0, y), 26.0, 26.0), tr("Color Picker"));
            if o.clicked {
                self.full = !self.full;
            }
            if self.full {
                self.complete(ui, Rect { l: r.l + 52.0, ..r }, cur, &mut out);
            }
        });
        out
    }

    fn complete(&mut self, ui: &mut Ui, r: Rect, cur: Color, out: &mut Pick) {
        let th = ui.th;
        // The colors that the user saved.
        let mine = settings::get().colors.clone();
        for i in 0..10usize {
            let at = pt(r.l + 14.0, r.t + 27.0 + 34.5 * i as f32);
            match mine.get(i) {
                Some(c) => {
                    let o = ui.swatch(idn("mine", i), at, 11.5, *c, *c == cur);
                    ui.tooltip(&o, Rect::centered(at, 26.0, 26.0), tr("Right-click to remove"));
                    if o.clicked {
                        *out = Pick::Color(*c);
                    }
                    if o.rclicked {
                        settings::update(|s| {
                            s.colors.remove(i);
                        });
                    }
                }
                None => ui.c.dashed_round(Rect::centered(at, 22.0, 22.0), 11.0, 1.0, th.text3.alpha(0.5), 3.0, 3.0),
            }
        }
        let b = Rect { l: r.l + 40.0, t: r.t + 14.0, r: r.r - 14.0, b: r.b - 14.0 };
        let mut hit = false;

        let sv = rect(b.l, b.t, b.w(), 168.0);
        ui.c.fill_round(sv, RADIUS, Color::from_hsv(self.hsv.0, 1.0, 1.0));
        ui.c.fill_gradient(sv, RADIUS, false, &[(0.0, Color::WHITE), (1.0, Color::WHITE.alpha(0.0))]);
        ui.c.fill_gradient(sv, RADIUS, true, &[(0.0, rgba(0, 0.0)), (1.0, rgba(0, 1.0))]);
        let o = ui.interact(id("sv"), sv);
        if o.held {
            let p = sv.clamp_pt(ui.i.mouse);
            self.hsv.1 = (p.x - sv.l) / sv.w();
            self.hsv.2 = 1.0 - (p.y - sv.t) / sv.h();
            hit = true;
        }
        let full = Color::from_hsv(self.hsv.0, self.hsv.1, self.hsv.2);
        let knob = |ui: &Ui, p: Pt, c: Color| {
            ui.c.shadow(Rect::centered(p, 16.0, 16.0), 8.0, 5.0, 1.0, rgba(0, 0.4));
            ui.c.circle(p, 8.0, Color::WHITE);
            ui.c.circle(p, 5.6, c);
        };
        knob(ui, pt(sv.l + sv.w() * self.hsv.1, sv.t + sv.h() * (1.0 - self.hsv.2)), full);

        let hue = rect(b.l, sv.b + 16.0, b.w() - 44.0, 12.0);
        let rainbow: Vec<(f32, Color)> = (0..=6).map(|i| (i as f32 / 6.0, Color::from_hsv(i as f32 / 6.0, 1.0, 1.0))).collect();
        ui.c.fill_gradient(hue, 6.0, false, &rainbow);
        let o = ui.interact(id("hue"), hue.inset2(0.0, -4.0));
        if o.held {
            self.hsv.0 = ((ui.i.mouse.x - hue.l - 6.0) / (hue.w() - 12.0)).clamp(0.0, 0.9999);
            hit = true;
        }
        hit |= ui.slider_keys(o.id, hue, tr("Hue"), &mut self.hsv.0, 0.0, 0.9999);
        knob(ui, pt(hue.l + 6.0 + (hue.w() - 12.0) * self.hsv.0, hue.center().y), Color::from_hsv(self.hsv.0, 1.0, 1.0));

        let al = hue.offset(0.0, 24.0);
        let c = ui.c;
        c.clip_round(al, 6.0, || checker(c, al, 6.0, th.dark));
        ui.c.fill_gradient(al, 6.0, false, &[(0.0, full.alpha(0.0)), (1.0, full)]);
        let o = ui.interact(id("alpha"), al.inset2(0.0, -4.0));
        if o.held {
            self.alpha = (((ui.i.mouse.x - al.l - 6.0) / (al.w() - 12.0)).clamp(0.0, 1.0) * 100.0).round() / 100.0;
            hit = true;
        }
        hit |= ui.slider_keys(o.id, al, tr("Alpha"), &mut self.alpha, 0.0, 1.0);
        knob(ui, pt(al.l + 6.0 + (al.w() - 12.0) * self.alpha, al.center().y), full);
        let big = pt(b.r - 16.0, (hue.t + al.b) / 2.0);
        ui.c.circle(big, 15.0, full.alpha(self.alpha));
        ui.c.stroke_circle(big, 14.5, 1.0, th.line);
        if hit {
            let c = Color::from_hsv(self.hsv.0, self.hsv.1, self.hsv.2).alpha(self.alpha);
            self.last = c;
            self.set_text(c);
            *out = Pick::Color(c);
        }

        let st = ts(14.0, th.text).center();
        let y = al.b + 15.0;
        let hx = rect(b.l, y, b.w() - 44.0, 28.0);
        ui.name_next("Hex");
        let (changed, _, _) = ui.text_field(id("hex"), hx, &mut self.hex, "", Some(st));
        if changed {
            if let Some(c) = Color::parse_hex(&self.hex) {
                let c = c.alpha(self.alpha);
                self.last = c;
                let k = c.to_hsv();
                self.hsv = k;
                *out = Pick::Color(c);
            }
        }
        let small = ts(12.0, th.text2).center();
        ui.c.text("Hex", rect(hx.l, hx.b + 2.0, hx.w(), 15.0), &small);
        if ui.icon_button(id("dropper"), rect(b.r - 32.0, y - 2.0, 32.0, 32.0), ib("pipette", tr("Pick a color from the screen")).size(17.0)).clicked {
            self.from_screen = FromScreen::Hidden;
            ui.animating = true;
        }
        let y = hx.b + 23.0;
        let w = (b.w() - 24.0) / 4.0;
        for (i, name) in ["R", "G", "B", tr("Alpha")].iter().enumerate() {
            let f = rect(b.l + (w + 8.0) * i as f32, y, w, 28.0);
            ui.name_next([tr("Red"), tr("Green"), tr("Blue"), tr("Alpha")][i]);
            let (changed, _, _) = ui.text_field(idn("part", i), f, &mut self.parts[i], "", Some(st));
            ui.c.text(name, rect(f.l - 4.0, f.b + 2.0, f.w() + 8.0, 15.0), &small);
            if changed {
                let v = |s: &str, max: f32| s.trim().parse::<f32>().ok().map(|v| (v / max).clamp(0.0, 1.0));
                if let (Some(r), Some(g), Some(b), Some(a)) =
                    (v(&self.parts[0], 255.0), v(&self.parts[1], 255.0), v(&self.parts[2], 255.0), v(&self.parts[3], 100.0))
                {
                    let c = Color { r, g, b, a };
                    self.last = c;
                    self.hsv = c.to_hsv();
                    self.alpha = a;
                    self.hex = c.alpha(1.0).hex().trim_start_matches('#')[..6].to_uppercase();
                    *out = Pick::Color(c);
                }
            }
        }
        let add = rect(b.l, b.b - 32.0, b.w(), 32.0);
        if ui.button_icon(id("add-color"), add, tr("Add to My Colors"), Some("plus"), Kind::Primary).clicked {
            let c = self.last;
            settings::update(|s| {
                s.colors.retain(|x| *x != c);
                s.colors.insert(0, c);
                s.colors.truncate(10);
            });
        }
    }
}
