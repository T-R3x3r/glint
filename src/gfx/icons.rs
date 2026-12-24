//! Vector icons. Most of them are Fluent System Icons, the icon family of Windows 11. A few
//! editor tools have no icon there, thus they are defined here.

use super::geom::*;
use super::icon_data::FLUENT;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

/// Filled icons on a 24x24 grid. Even-odd fill rule: an inner contour makes a hole.
static OWN: &[(&str, &[&str])] = &[
    ("f-spotlight", &["M4.500 4h15A2.500 2.500 0 0 1 22 6.500v11a2.500 2.500 0 0 1-2.500 2.500h-15A2.500 2.500 0 0 1 2 17.500v-11A2.500 2.500 0 0 1 4.500 4zM4.600 5.900a.7.7 0 0 0-.7.7v10.800a.7.7 0 0 0 .7.7h14.800a.7.7 0 0 0 .7-.7V6.600a.7.7 0 0 0-.7-.7zM7 8.200h10a.8.8 0 0 1 .8.8v6a.8.8 0 0 1-.8.8H7a.8.8 0 0 1-.8-.8V9a.8.8 0 0 1 .8-.8z"]),
    ("f-pixelate", &["M4 4h4v4H4zM12 4h4v4h-4zM8 8h4v4H8zM16 8h4v4h-4zM4 12h4v4H4zM12 12h4v4h-4zM8 16h4v4H8zM16 16h4v4h-4z"]),
    ("f-blackout", &["M4 6h16a1.500 1.500 0 0 1 1.500 1.500v9A1.500 1.500 0 0 1 20 18H4a1.500 1.500 0 0 1-1.500-1.500v-9A1.500 1.500 0 0 1 4 6z"]),
];

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',' | b'\n' | b'\t') {
            self.i += 1;
        }
    }
    fn cmd(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }
    fn more(&mut self) -> bool {
        self.skip();
        self.i < self.s.len() && !self.s[self.i].is_ascii_alphabetic()
    }
    fn num(&mut self) -> f32 {
        self.skip();
        let st = self.i;
        let mut dot = false;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while let Some(&c) = self.s.get(self.i) {
            match c {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[st..self.i]).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
    fn flag(&mut self) -> bool {
        self.skip();
        let v = self.s.get(self.i) == Some(&b'1');
        self.i += 1;
        v
    }
}

/// Adds an SVG path string to an open geometry sink.
pub fn sink_svg(sink: &ID2D1GeometrySink, d: &str, filled: bool) {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let (mut p, mut start) = (pt(0.0, 0.0), pt(0.0, 0.0));
    let mut ctrl: Option<Pt> = None;
    let mut open = false;
    let begin = if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
    unsafe {
        let mut cmd = 0u8;
        loop {
            if let Some(c) = lx.cmd() {
                cmd = c;
                if c == b'z' || c == b'Z' {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    p = start;
                    continue;
                }
            } else if !lx.more() {
                break;
            }
            let rel = cmd.is_ascii_lowercase();
            let o = if rel { p } else { pt(0.0, 0.0) };
            let up = cmd.to_ascii_uppercase();
            if up != b'M' && !open {
                sink.BeginFigure(p.v(), begin);
                open = true;
                start = p;
            }
            let mut next_ctrl = None;
            match up {
                b'M' => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    p = o + pt(lx.num(), lx.num());
                    start = p;
                    sink.BeginFigure(p.v(), begin);
                    open = true;
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'L' => {
                    p = o + pt(lx.num(), lx.num());
                    sink.AddLine(p.v());
                }
                b'H' => {
                    p.x = o.x + lx.num();
                    sink.AddLine(p.v());
                }
                b'V' => {
                    p.y = o.y + lx.num();
                    sink.AddLine(p.v());
                }
                b'C' | b'S' => {
                    let c1 = if up == b'C' {
                        o + pt(lx.num(), lx.num())
                    } else {
                        ctrl.map_or(p, |c| p * 2.0 - c)
                    };
                    let c2 = o + pt(lx.num(), lx.num());
                    let e = o + pt(lx.num(), lx.num());
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: c1.v(), point2: c2.v(), point3: e.v() });
                    next_ctrl = Some(c2);
                    p = e;
                }
                b'Q' | b'T' => {
                    let c1 = if up == b'Q' {
                        o + pt(lx.num(), lx.num())
                    } else {
                        ctrl.map_or(p, |c| p * 2.0 - c)
                    };
                    let e = o + pt(lx.num(), lx.num());
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: c1.v(), point2: e.v() });
                    next_ctrl = Some(c1);
                    p = e;
                }
                b'A' => {
                    let (rx, ry, rot) = (lx.num(), lx.num(), lx.num());
                    let (large, sweep) = (lx.flag(), lx.flag());
                    let e = o + pt(lx.num(), lx.num());
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: e.v(),
                        size: D2D_SIZE_F { width: rx, height: ry },
                        rotationAngle: rot,
                        sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    p = e;
                }
                _ => break,
            }
            ctrl = next_ctrl;
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
    }
}

type Cached = (ID2D1PathGeometry1, f32);
thread_local! {
    static CACHE: RefCell<HashMap<&'static str, Cached>> = RefCell::new(HashMap::new());
}

/// Returns the geometry for an icon and the size of its grid.
pub fn geometry(factory: &ID2D1Factory1, name: &'static str) -> Result<Cached> {
    if let Some(g) = CACHE.with(|c| c.borrow().get(name).cloned()) {
        return Ok(g);
    }
    let find = |t: &[(&str, &'static [&'static str])]| t.iter().find(|(n, _)| *n == name).map(|(_, p)| *p);
    let (paths, rule, grid) = match (find(OWN), find(FLUENT)) {
        (Some(p), _) => (p, D2D1_FILL_MODE_ALTERNATE, 24.0),
        (_, Some(p)) => (p, D2D1_FILL_MODE_WINDING, 20.0),
        _ => {
            debug_assert!(false, "unknown icon {name}");
            (&["M4 4h12v12H4z"][..], D2D1_FILL_MODE_WINDING, 20.0)
        }
    };
    let g = unsafe {
        let g = factory.CreatePathGeometry()?;
        let sink = g.Open()?;
        sink.SetFillMode(rule);
        for d in paths {
            sink_svg(&sink, d, true);
        }
        sink.Close()?;
        (g, grid)
    };
    CACHE.with(|c| c.borrow_mut().insert(name, g.clone()));
    Ok(g)
}
