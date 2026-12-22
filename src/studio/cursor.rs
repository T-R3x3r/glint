//! Pointer pictures for the studio. They are drawn as shapes and stay sharp at any size.

use crate::gfx::*;
use crate::gfx::icons::sink_svg;
use std::path::Path;
use windows::Win32::Graphics::Direct2D::ID2D1Geometry;
use windows::core::Interface;

/// A pointer picture. All values are in drawing units, not in pixels of the picture.
#[derive(Clone)]
pub struct Art {
    pub img: Image,
    pub hot: Pt,
    pub w: f32,
    pub h: f32,
}

/// Pixels for each drawing unit of the prepared pictures.
const K: f32 = 7.0;
const PAD: f32 = 5.0;

struct Shape {
    path: &'static str,
    /// Lines on top of the filled shape.
    lines: &'static str,
    hot: (f32, f32),
    size: (f32, f32),
    outline: f32,
    /// Double arrows are drawn one time and then rotated.
    turn: f32,
}

const ARROW: &str = "M1.2 1 L1.2 17.6 L5.2 14 L8 20.3 A1.1 1.1 0 0 0 9.4 20.8 L11.2 20 A1.1 1.1 0 0 0 11.8 18.6 L9 12.5 L14.2 12.1 Z";
const HAND: &str = "M6.2 13.6 V3.6 a1.9 1.9 0 0 1 3.8 0 V9.2 a1.85 1.85 0 0 1 3.7 .35 a1.8 1.8 0 0 1 3.5 .75 a1.75 1.75 0 0 1 3.4 .7 V15 a7.2 7.2 0 0 1 -7.2 7.2 h-1.6 c-2.7 0 -4.3 -.9 -5.7 -2.4 l-3.7 -4.2 a1.85 1.85 0 0 1 2.7 -2.5 Z";
const HAND_LINES: &str = "M10 9.2 V12.4 M13.7 9.6 V12.6 M17.2 10.4 V13";
const DOUBLE: &str = "M4.2 0.8 L8 5.2 H5.5 V15 H8 L4.2 19.4 L0.4 15 H2.9 V5.2 H0.4 Z";
const MOVE: &str = "M11 1 L14.4 5 H12.2 V9.8 H17 V7.6 L21 11 L17 14.4 V12.2 H12.2 V17 H14.4 L11 21 L7.6 17 H9.8 V12.2 H5 V14.4 L1 11 L5 7.6 V9.8 H9.8 V5 H7.6 Z";
const CROSS: &str = "M10.1 1 H11.9 V9.1 H20 V10.9 H11.9 V19 H10.1 V10.9 H2 V9.1 H10.1 Z";
const IBEAM: &str = "M1 1.2 H3.2 Q4.6 1.2 5.2 2.1 Q5.8 1.2 7.2 1.2 H9.4 V2.8 H7.4 Q6 2.8 6 4.2 V16.8 Q6 18.2 7.4 18.2 H9.4 V19.8 H7.2 Q5.8 19.8 5.2 18.9 Q4.6 19.8 3.2 19.8 H1 V18.2 H3 Q4.4 18.2 4.4 16.8 V4.2 Q4.4 2.8 3 2.8 H1 Z";
const NO: &str = "M10 1 A9 9 0 1 0 10 19 A9 9 0 1 0 10 1 Z";
const NO_LINES: &str = "M4.2 4.2 L15.8 15.8";

fn shape(kind: &str) -> Option<Shape> {
    let s = |path, lines, hot, size, outline, turn| Some(Shape { path, lines, hot, size, outline, turn });
    match kind {
        "arrow" | "help" | "busy" => s(ARROW, "", (1.2, 1.0), (15.0, 21.0), 1.5, 0.0),
        "hand" => s(HAND, HAND_LINES, (8.1, 1.8), (22.0, 23.0), 1.5, 0.0),
        "ibeam" => s(IBEAM, "", (5.2, 10.5), (10.4, 21.0), 1.2, 0.0),
        "move" => s(MOVE, "", (11.0, 11.0), (22.0, 22.0), 1.4, 0.0),
        "cross" => s(CROSS, "", (11.0, 10.0), (22.0, 20.0), 1.2, 0.0),
        "size-ns" => s(DOUBLE, "", (4.2, 10.1), (8.4, 20.2), 1.4, 0.0),
        "size-we" => s(DOUBLE, "", (4.2, 10.1), (8.4, 20.2), 1.4, 90.0),
        "size-nwse" => s(DOUBLE, "", (4.2, 10.1), (8.4, 20.2), 1.4, -45.0),
        "size-nesw" => s(DOUBLE, "", (4.2, 10.1), (8.4, 20.2), 1.4, 45.0),
        "no" => s(NO, NO_LINES, (10.0, 10.0), (20.0, 20.0), 1.6, 0.0),
        _ => None,
    }
}

fn geometry(c: &Canvas, d: &str, filled: bool) -> Option<ID2D1Geometry> {
    c.path(true, |s| sink_svg(s, d, filled))?.cast().ok()
}

/// Draws a system pointer. `dark` selects a black pointer with a white edge.
fn draw(kind: &str, dark: bool) -> Option<Art> {
    let s = shape(kind)?;
    // A rotated shape needs a square around its hot spot.
    let (w, h, hot) = if s.turn != 0.0 {
        let q = s.size.1;
        (q, q, pt(q / 2.0, q / 2.0))
    } else {
        (s.size.0, s.size.1, pt(s.hot.0, s.hot.1))
    };
    let (w, h, hot) = (w + PAD * 2.0, h + PAD * 2.0, pt(hot.x + PAD, hot.y + PAD));
    let (fill, edge) = if dark { (rgb(0x101010), Color::WHITE) } else { (Color::WHITE, rgb(0x101010)) };
    let img = render_image((w * K) as u32, (h * K) as u32, |c| {
        c.with(scale_translate(K, 0.0, 0.0), || {
            let m = scale_translate(1.0, hot.x - s.hot.0, hot.y - s.hot.1);
            c.with(rotate_about(s.turn, pt(s.hot.0, s.hot.1)) * m, || {
                let Some(g) = geometry(c, s.path, true) else { return };
                // Several faint copies make a soft shadow.
                for i in 0..5 {
                    let d = 0.5 + i as f32 * 0.35;
                    c.with(scale_translate(1.0, 0.0, 0.7), || c.stroke_geo(&g, s.outline * 2.0 + d * 2.0, rgba(0, 0.055)));
                }
                c.stroke_geo(&g, s.outline * 2.0, edge);
                c.fill_geo(&g, fill);
                if !s.lines.is_empty() {
                    if let Some(l) = geometry(c, s.lines, false) {
                        c.stroke_geo(&l, s.outline, edge);
                    }
                }
            });
        });
    })
    .ok()?;
    Some(Art { img, hot, w, h })
}

fn circle() -> Option<Art> {
    let q = 30.0;
    let img = render_image((q * K) as u32, (q * K) as u32, |c| {
        let m = pt(q * K / 2.0, q * K / 2.0);
        for i in 0..6 {
            c.circle(m + pt(0.0, 0.6 * K), (12.0 + i as f32 * 0.4) * K, rgba(0, 0.05));
        }
        c.circle(m, 12.0 * K, rgba(0x8e8e93, 0.62));
        c.stroke_circle(m, 11.6 * K, 0.8 * K, rgba(0xffffff, 0.75));
    })
    .ok()?;
    Some(Art { img, hot: pt(q / 2.0, q / 2.0), w: q, h: q })
}

/// The pictures of one pointer shape for all styles.
#[derive(Clone)]
pub struct Set {
    styles: [Option<Art>; 3],
}

impl Set {
    /// Prepares the pictures. Call this outside of a frame.
    pub fn new(s: &crate::record::events::Shape, dir: &Path, scale: f32) -> Set {
        let own = || {
            // Pointers of other apps keep their recorded picture.
            let img = crate::files::load(&dir.join(&s.file)).ok()?;
            let k = 1.0 / scale.max(0.5);
            Some(Art { hot: pt(s.hot.0, s.hot.1) * k, w: img.w as f32 * k, h: img.h as f32 * k, img })
        };
        let light = draw(&s.kind, false).or_else(own);
        let dark = draw(&s.kind, true).or_else(|| light.clone());
        Set { styles: [light, dark, circle()] }
    }
    pub fn art(&self, style: u32) -> Option<&Art> {
        self.styles[style.min(2) as usize].as_ref()
    }
    /// Pictures of the arrow for the buttons that select the style.
    pub fn samples() -> [Option<Art>; 3] {
        [draw("arrow", false), draw("arrow", true), circle()]
    }
}
