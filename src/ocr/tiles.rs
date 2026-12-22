//! Divides large pictures into parts. The engine accepts only pictures of a limited size, and
//! it does not read small text. Thus it reads each part in the full size.

use crate::gfx::{Image, Rect};

/// A part of the picture. It contains text that crosses its edges, but only the words with
/// their center in `core` count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub rect: Rect,
    pub core: Rect,
}

/// Divides the picture into tiles with a side of not more than about `w` and `h` pixels.
/// `line` is the height of a large line of text.
pub fn split(img: &Image, w: f32, h: f32, line: f32) -> Vec<Tile> {
    let xs = cuts(img.w as usize, w, |x| edges(img, x, true));
    let ys = cuts(img.h as usize, h, |y| edges(img, y, false));
    let mut out = vec![];
    for y in ys.windows(2) {
        for x in xs.windows(2) {
            let core = Rect { l: x[0], t: y[0], r: x[1], b: y[1] };
            let all = Rect { l: 0.0, t: 0.0, r: img.w as f32, b: img.h as f32 };
            // A line that a horizontal cut divides must be complete in one of the tiles. For the
            // words at a vertical cut, more space is necessary.
            let rect = core.inset2(-line * 6.0, -line * 2.0).intersect(&all).round();
            out.push(Tile { rect, core });
        }
    }
    out
}

/// The positions of the cuts with the start and the end. Each cut is in an empty row near its
/// regular position, if there is one.
fn cuts(len: usize, part: f32, edges: impl Fn(usize) -> usize) -> Vec<f32> {
    // A small rest does not need its own part.
    let n = (len as f32 / part - 0.25).ceil().max(1.0) as usize;
    let step = len as f32 / n as f32;
    let mut out = vec![0.0];
    for i in 1..n {
        let at = i as f32 * step;
        let range = (at - step * 0.15) as usize..(at + step * 0.15) as usize;
        let from = range.start;
        let v: Vec<usize> = range.map(&edges).collect();
        // The middle of the largest gap is the best position.
        let (mut best, mut start) = ((0usize, step * 0.15), None);
        for (k, e) in v.iter().chain([&usize::MAX]).enumerate() {
            if *e == 0 {
                start.get_or_insert(k);
            } else if let Some(s) = start.take() {
                if k - s > best.0 {
                    best = (k - s, (k + s) as f32 / 2.0);
                }
            }
        }
        if best.0 == 0 {
            let least = v.iter().enumerate().min_by_key(|e| *e.1).map_or(0, |e| e.0);
            best.1 = least as f32;
        }
        out.push((from as f32 + best.1).round());
    }
    out.push(len as f32);
    out
}

/// The number of sharp edges along a row or a column. Text has many of them.
fn edges(img: &Image, at: usize, column: bool) -> usize {
    let (w, len) = (img.w as usize, if column { img.h } else { img.w } as usize);
    let px = |i: usize| if column { &img.px[(i * w + at) * 4..][..3] } else { &img.px[(at * w + i) * 4..][..3] };
    (2..len).filter(|i| px(*i).iter().zip(px(i - 2)).any(|(a, b)| a.abs_diff(*b) > 48)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_are_between_the_lines() {
        // Black stripes of 12 rows with gaps of 8 rows, and a larger gap at row 1000.
        let (w, h) = (60usize, 2100usize);
        let ink = |x: usize, y: usize| x % 6 < 3 && y % 20 < 12 && !(990..1010).contains(&y);
        let px = (0..w * h).flat_map(|i| if ink(i % w, i / w) { [0, 0, 0, 255] } else { [255; 4] }).collect();
        let img = Image::new(w as u32, h as u32, px);
        let v = split(&img, 500.0, 1000.0, 20.0);
        assert_eq!(v.len(), 2);
        assert!((v[0].core.b - 1000.0).abs() < 12.0, "{:?}", v[0]);
        assert_eq!((v[0].core.t, v[0].core.b, v[1].core.b), (0.0, v[1].core.t, 2100.0));
        assert!(v[0].rect.b > v[0].core.b + 30.0 && v[1].rect.t < v[1].core.t - 30.0);
        // A small picture stays in one part.
        assert_eq!(split(&img, 500.0, 1900.0, 20.0).len(), 1);
    }
}
