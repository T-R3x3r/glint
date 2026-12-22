//! Vector icons on a 24x24 grid. Stroke icons come from Lucide. Solid icons and
//! editor tools are defined here.

use super::geom::*;
use super::icon_data::LUCIDE;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

/// Filled icons. Even-odd fill rule: an inner contour makes a hole.
static SOLID: &[(&str, &[&str])] = &[
    ("f-square", &["M6.5 4h11A2.5 2.5 0 0 1 20 6.5v11a2.5 2.5 0 0 1-2.500 2.500h-11A2.5 2.5 0 0 1 4 17.500v-11A2.5 2.5 0 0 1 6.500 4z"]),
    ("f-play", &["M7 4.200v15.600a1.200 1.200 0 0 0 1.830 1.020l12.600-7.800a1.200 1.200 0 0 0 0-2.040L8.830 3.180A1.200 1.200 0 0 0 7 4.200z"]),
    ("f-pause", &["M7 4h2.500a1.200 1.200 0 0 1 1.200 1.200v13.600a1.200 1.200 0 0 1-1.200 1.200H7a1.200 1.200 0 0 1-1.200-1.200V5.200A1.200 1.200 0 0 1 7 4zM14.500 4H17a1.200 1.200 0 0 1 1.200 1.200v13.600A1.200 1.200 0 0 1 17 20h-2.500a1.200 1.200 0 0 1-1.200-1.200V5.200A1.200 1.200 0 0 1 14.500 4z"]),
    ("f-prev", &["M5 5h1.800a.7.7 0 0 1 .7.7v12.600a.7.7 0 0 1-.7.7H5a.7.7 0 0 1-.7-.7V5.700A.7.7 0 0 1 5 5zM19.700 6v12a1 1 0 0 1-1.540.840l-9.100-6a1 1 0 0 1 0-1.680l9.100-6A1 1 0 0 1 19.700 6z"]),
    ("f-next", &["M19 5h-1.800a.7.7 0 0 0-.7.7v12.600a.7.7 0 0 0 .7.7H19a.7.7 0 0 0 .7-.7V5.700A.7.7 0 0 0 19 5zM4.300 6v12a1 1 0 0 0 1.540.840l9.100-6a1 1 0 0 0 0-1.680l-9.100-6A1 1 0 0 0 4.300 6z"]),
    ("f-pin", &["M9 2.500h6a1.250 1.250 0 0 1 0 2.500v4.600c0 .9.400 1.700 1.100 2.300l1.500 1.300c.6.500.9 1.200.9 2 0 .7-.6 1.300-1.300 1.300H13v5.200a1 1 0 0 1-2 0v-5.200H6.800c-.7 0-1.300-.6-1.300-1.300 0-.8.3-1.500.9-2l1.500-1.300c.7-.6 1.100-1.400 1.100-2.300V5a1.250 1.250 0 0 1 0-2.500z"]),
    ("f-video", &["M4.500 5.500h8.500a2.500 2.500 0 0 1 2.500 2.500v8a2.500 2.500 0 0 1-2.500 2.500H4.500A2.500 2.500 0 0 1 2 16V8a2.500 2.500 0 0 1 2.500-2.500zM17 10.200l3.700-2.700A.8.8 0 0 1 22 8.150v7.700a.8.8 0 0 1-1.300.650L17 13.800z"]),
    ("f-pencil", &["M16.300 3.200a2.400 2.400 0 0 1 3.400 0l1.100 1.100a2.400 2.400 0 0 1 0 3.400l-1.700 1.700-4.500-4.500zM13.200 6.300l4.500 4.500-9.300 9.300a2 2 0 0 1-.9.500l-3.700 1a.8.8 0 0 1-1-1l1-3.700a2 2 0 0 1 .5-.9z"]),
    ("f-text", &["M10.150 3.800h3.700l5.650 16.400h-3.500l-1.250-3.900h-5.500L8 20.200H4.500zM12 7.300l-1.900 6.200h3.800z"]),
    ("f-circle", &["M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0z"]),
    ("f-counter", &["M2.500 12a9.500 9.500 0 1 0 19 0a9.500 9.500 0 1 0 -19 0zM11.100 7h1.500a.6.6 0 0 1 .6.6v9.100h-2.100V9.300l-1.700.9v-2z"]),
    ("f-spotlight", &["M4.500 4h15A2.500 2.500 0 0 1 22 6.500v11a2.500 2.500 0 0 1-2.500 2.500h-15A2.500 2.500 0 0 1 2 17.500v-11A2.500 2.500 0 0 1 4.500 4zM4.600 5.900a.7.7 0 0 0-.7.7v10.800a.7.7 0 0 0 .7.7h14.800a.7.7 0 0 0 .7-.7V6.600a.7.7 0 0 0-.7-.7zM7 8.200h10a.8.8 0 0 1 .8.8v6a.8.8 0 0 1-.8.8H7a.8.8 0 0 1-.8-.8V9a.8.8 0 0 1 .8-.8z"]),
    ("f-pixelate", &["M4 4h4v4H4zM12 4h4v4h-4zM8 8h4v4H8zM16 8h4v4h-4zM4 12h4v4H4zM12 12h4v4h-4zM8 16h4v4H8zM16 16h4v4h-4z"]),
    ("f-blackout", &["M4 6h16a1.500 1.500 0 0 1 1.500 1.500v9A1.500 1.500 0 0 1 20 18H4a1.500 1.500 0 0 1-1.500-1.500v-9A1.500 1.500 0 0 1 4 6z"]),
    ("f-highlighter", &["M12.300 2.900h5.500l1.200 5.700-1.600 6.100H6.600L5 8.600l1.200-5.700zM10.700 5.200 8.800 11.500h1.700l.4-1.400h2.200l.4 1.400h1.700l-1.900-6.300zM11.300 8.700l.7-2.300.7 2.300zM7.500 16h9v1.800a1 1 0 0 1-.55.900l-1.950.950V21.500a.8.8 0 0 1-1.150.700L8.050 19.900a1 1 0 0 1-.55-.900z"]),
    ("f-gif", &["M4.500 5h15A3 3 0 0 1 22.500 8v8a3 3 0 0 1-3 3h-15a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3zM8.100 8.800c-1.900 0-3.100 1.300-3.100 3.200s1.200 3.200 3.100 3.200c1.600 0 2.700-1 2.700-2.700v-.8H7.900v1.200h1.400c-.1.600-.5.950-1.200.950-1 0-1.600-.7-1.600-1.850s.6-1.850 1.600-1.850c.6 0 1 .3 1.200.8h1.500c-.3-1.300-1.300-2.150-2.700-2.150zM12 9v6h1.500V9zM14.900 9v6h1.500v-2.300h2.300v-1.250h-2.300v-1.200h2.500V9z"]),
    ("f-stop", &["M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2z"]),
    ("f-clapper", &["M3.200 10.500h17.600a.7.7 0 0 1 .7.700V18a2.800 2.800 0 0 1-2.800 2.800H5.300A2.800 2.800 0 0 1 2.500 18v-6.800a.7.7 0 0 1 .7-.700zM2.300 7.500a2 2 0 0 1 1.450-2.400L17.300 1.650a2 2 0 0 1 2.400 1.450l.35 1.350a.7.7 0 0 1-.5.850L3.700 9.500a.7.7 0 0 1-.850-.500zM7 5.800l1.500 1.900 2.600-.7-1.500-1.900zM12.500 4.400l1.500 1.900 2.600-.7-1.500-1.900z"]),
    ("f-cursor", &["M5.500 2.700 19.300 13.300a.7.7 0 0 1-.4 1.250l-5.500.35 3.100 6a.9.9 0 0 1-.4 1.200l-1.500.8a.9.9 0 0 1-1.200-.4l-3-6.100-4 3.800a.7.7 0 0 1-1.200-.500L4.400 3.250a.7.7 0 0 1 1.100-.550z"]),
    ("f-bg", &["M5 3.500h14A3.500 3.500 0 0 1 22.500 7v10a3.500 3.500 0 0 1-3.500 3.500H5A3.500 3.500 0 0 1 1.500 17V7A3.500 3.500 0 0 1 5 3.500zM5 5.400A1.600 1.600 0 0 0 3.400 7v10A1.600 1.600 0 0 0 5 18.600h14A1.600 1.600 0 0 0 20.600 17V7A1.600 1.600 0 0 0 19 5.400zM5.200 16V14.600L8.700 10a1 1 0 0 1 1.600 0L13 13.600L14.300 12a1 1 0 0 1 1.560 0L18.800 15.600V16a.9.9 0 0 1-.9.900H6.100a.9.9 0 0 1-.9-.900zM14.700 8.600a1.600 1.600 0 1 0 3.200 0a1.600 1.600 0 1 0 -3.200 0z"]),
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

thread_local! {
    static CACHE: RefCell<HashMap<&'static str, ID2D1PathGeometry1>> = RefCell::new(HashMap::new());
}

/// Returns the geometry for an icon and tells if it is a filled icon.
pub fn geometry(factory: &ID2D1Factory1, name: &'static str) -> Result<(ID2D1PathGeometry1, bool)> {
    let solid = name.starts_with("f-");
    if let Some(g) = CACHE.with(|c| c.borrow().get(name).cloned()) {
        return Ok((g, solid));
    }
    let table = if solid { SOLID } else { LUCIDE };
    let paths = table.iter().find(|(n, _)| *n == name).map(|(_, p)| *p).unwrap_or_else(|| {
        debug_assert!(false, "unknown icon {name}");
        &["M4 4h16v16H4z"]
    });
    let g = unsafe {
        let g = factory.CreatePathGeometry()?;
        let sink = g.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
        for d in paths {
            sink_svg(&sink, d, solid);
        }
        sink.Close()?;
        g
    };
    CACHE.with(|c| c.borrow_mut().insert(name, g.clone()));
    Ok((g, solid))
}
