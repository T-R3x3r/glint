//! Finds the lines of a table. They separate the texts of two cells, and without them a
//! letter that is alone in its cell is the only ink near its position.

use crate::gfx::{Image, Rect};

/// The largest difference between two pixels of the same line.
const SAME: u8 = 12;
/// The smallest difference between a line and the cells beside it.
const EDGE: u8 = 20;
/// Letters and dirt can break a line for some pixels.
const HOLE: usize = 4;

const VERTICAL: u8 = 1;
const HORIZONTAL: u8 = 2;

pub struct Grid {
    w: usize,
    rows: usize,
    /// The directions of the lines that go through each pixel.
    lines: Vec<u8>,
    thick: usize,
}

impl Grid {
    /// The long thin lines of the picture. `h` is the height of a line of text.
    pub fn find(img: &Image, h: f32) -> Option<Grid> {
        let (w, rows) = (img.w as usize, img.h as usize);
        let mut g = Grid { w, rows, lines: vec![0; w * rows], thick: ((h * 0.2).round() as usize).clamp(1, 4) };
        let long = (h * 3.0) as usize;
        let a = g.mark(img, VERTICAL, long);
        let b = g.mark(img, HORIZONTAL, long);
        (a || b).then_some(g)
    }

    /// Whether a vertical line goes through the row `y` between two positions.
    pub fn divides(&self, from: f32, to: f32, y: f32) -> bool {
        let y = (y.max(0.0) as usize).min(self.rows - 1);
        let (a, b) = ((from.max(0.0) as usize).min(self.w), (to.max(0.0) as usize).min(self.w));
        (a..b).any(|x| self.lines[y * self.w + x] & VERTICAL != 0)
    }

    /// The lines in a part of the picture.
    pub fn cut(&self, r: Rect) -> Grid {
        let (x, y, w, rows) = (r.l as usize, r.t as usize, r.w() as usize, r.h() as usize);
        let lines = (y..y + rows).flat_map(|y| &self.lines[y * self.w + x..][..w]).copied().collect();
        Grid { w, rows, lines, thick: self.thick }
    }

    /// A copy of the picture without the lines.
    pub fn erase(&self, img: &Image) -> Image {
        let (w, rows) = (self.w, self.rows);
        let mut px = img.px.clone();
        for i in (0..w * rows).filter(|i| self.lines[*i] != 0) {
            let (x, y) = (i % w, i / w);
            // The nearest pixel that is not a part of a line gives the color.
            let free = |k: usize| {
                let (l, t, r, b) = (x.checked_sub(k), y.checked_sub(k), Some(x + k), Some(y + k));
                let near = [(l, Some(y)), (Some(x), t), (l, t), (r, Some(y)), (Some(x), b), (r, b)];
                let near = near.into_iter().filter_map(|(x, y)| Some((x?, y?))).filter(|(x, y)| *x < w && *y < rows);
                near.map(|(x, y)| y * w + x).find(|i| self.lines[*i] == 0)
            };
            if let Some(o) = (1..=self.thick * 2 + 1).find_map(free) {
                px[i * 4..i * 4 + 4].copy_from_slice(&img.px[o * 4..o * 4 + 4]);
            }
        }
        Image::new(img.w, img.h, px)
    }

    /// Marks the pixels of all lines in one direction.
    fn mark(&mut self, img: &Image, dir: u8, long: usize) -> bool {
        let (w, rows, thick) = (self.w, self.rows, self.thick);
        // The steps along a line and across it, its possible length, and the possible positions.
        let (along, across, len, wide) = if dir == VERTICAL { (w, 1, rows, w) } else { (1, w, w, rows) };
        let px = |i: usize| &img.px[i * 4..i * 4 + 3];
        let diff = |a: usize, b: usize| {
            let (a, b) = (px(a), px(b));
            a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2]))
        };
        // Whether a thin line goes through this pixel: another color starts on both sides.
        let thin = |i: usize, at: usize| {
            let before = (1..=thick).find(|k| *k > at || diff(i, i - k * across) > EDGE);
            before.is_some_and(|a| (1..=thick + 1 - a).any(|k| at + k >= wide || diff(i, i + k * across) > EDGE))
        };
        // Whether the same few pixels repeat along the line.
        let dotted = |at: usize, a: usize, b: usize| {
            let same = |p: usize| (a..b - p).filter(|n| diff(n * along + at * across, (n + p) * along + at * across) <= SAME).count() * 20 >= (b - a - p) * 17;
            (2..=10).any(same)
        };
        // One step of the search: the pixel `n` of the line `at`.
        let step = |at: usize, n: usize, run: &mut Run, out: &mut Vec<(usize, usize, usize)>| {
            let i = n * along + at * across;
            let end = n == len;
            match run {
                Some(r) if !end && diff(i, r.1 * along + at * across) <= SAME => {
                    r.1 = n;
                    r.2 += thin(i, at) as usize;
                    r.3 += 1;
                }
                Some(r) if !end && n - r.1 <= HOLE => {}
                _ => {
                    if let Some((a, b, good, all)) = run.take() {
                        // The rest of the line is where another line crosses it.
                        let full = good * 10 >= (b - a) * 7;
                        if b - a >= long && (full || good * 10 >= all * 7 && dotted(at, a, b)) {
                            out.push((at, a, b));
                        }
                    }
                    if !end && thin(i, at) {
                        *run = Some((n, n, 1, 1));
                    }
                }
            }
        };
        let part = |some: std::ops::Range<usize>| {
            let mut out = vec![];
            // Both orders read the picture row by row.
            if dir == VERTICAL {
                let mut runs: Vec<Run> = vec![None; some.len()];
                for n in 0..=len {
                    some.clone().zip(&mut runs).for_each(|(at, run)| step(at, n, run, &mut out));
                }
            } else {
                for at in some {
                    let mut run = None;
                    (0..=len).for_each(|n| step(at, n, &mut run, &mut out));
                }
            }
            out
        };
        let size = wide.div_ceil(4).max(1);
        let found: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = (0..wide).step_by(size).map(|a| s.spawn(move || part(a..(a + size).min(wide)))).collect();
            all.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
        });
        for (at, a, b) in &found {
            (*a..=*b).for_each(|n| self.lines[n * along + at * across] |= dir);
        }
        !found.is_empty()
    }
}

/// The first position of a line, its last position, the number of thin pixels, and the number
/// of pixels with the color of the line.
type Run = Option<(usize, usize, usize, usize)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_has_lines_and_letters_have_not() {
        let (w, h) = (120usize, 100usize);
        let mut px = vec![255u8; w * h * 4];
        let mut fill = |x: std::ops::Range<usize>, y: std::ops::Range<usize>| {
            for y in y {
                x.clone().for_each(|x| px[(y * w + x) * 4..][..3].fill(60));
            }
        };
        fill(40..41, 0..100);
        fill(0..120, 30..31);
        // The stem of a letter.
        fill(60..62, 50..64);
        let img = Image::new(w as u32, h as u32, px);
        let g = Grid::find(&img, 12.0).unwrap();
        assert!(g.divides(30.0, 50.0, 55.0) && !g.divides(50.0, 70.0, 55.0));
        let clean = g.erase(&img);
        let dark: Vec<usize> = (0..w * h).filter(|i| clean.px[i * 4] < 200).collect();
        assert_eq!(dark.len(), 28);
        assert!(dark.iter().all(|i| (60..62).contains(&(i % w))));
    }
}
