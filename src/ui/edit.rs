//! Text editing that is shared by text fields and the text objects of the editor.
//! Positions are UTF-16 offsets, the same unit that DirectWrite uses.

use super::core::*;
use crate::gfx::*;
use windows::core::BOOL;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}
fn byte_at(s: &str, pos: usize) -> usize {
    let mut u = 0;
    for (b, c) in s.char_indices() {
        if u >= pos {
            return b;
        }
        u += c.len_utf16();
    }
    s.len()
}
fn prev(s: &str, pos: usize) -> usize {
    let b = byte_at(s, pos);
    s[..b].chars().next_back().map_or(0, |c| pos - c.len_utf16())
}
fn next(s: &str, pos: usize) -> usize {
    let b = byte_at(s, pos);
    s[b..].chars().next().map_or(pos, |c| pos + c.len_utf16())
}
fn word(s: &str, mut pos: usize, back: bool) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let peek = |p: usize| {
        let b = byte_at(s, p);
        if back {
            s[..b].chars().next_back()
        } else {
            s[b..].chars().next()
        }
    };
    let step = |p: usize| if back { prev(s, p) } else { next(s, p) };
    while peek(pos).is_some_and(|c| !is_word(c)) {
        pos = step(pos);
    }
    while peek(pos).is_some_and(is_word) {
        pos = step(pos);
    }
    pos
}

pub fn hit_index(l: &IDWriteTextLayout, p: Pt) -> usize {
    let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = l.HitTestPoint(p.x, p.y, &mut trailing, &mut inside, &mut m);
    }
    (m.textPosition + if trailing.as_bool() { m.length } else { 0 }) as usize
}
pub fn caret_rect(l: &IDWriteTextLayout, pos: usize) -> Rect {
    let (mut x, mut y) = (0.0, 0.0);
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = l.HitTestTextPosition(pos as u32, false, &mut x, &mut y, &mut m);
    }
    rect(x, y, 1.5, m.height)
}
pub fn selection_rects(l: &IDWriteTextLayout, a: usize, b: usize) -> Vec<Rect> {
    let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); 64];
    let mut n = 0;
    unsafe {
        let _ = l.HitTestTextRange(a as u32, (b - a) as u32, 0.0, 0.0, Some(&mut buf), &mut n);
    }
    buf.iter().take(n.min(64) as usize).map(|m| rect(m.left, m.top, m.width, m.height)).collect()
}

pub fn select_all(ui: &mut Ui, id: Id, s: &str) {
    let now = ui.now;
    ui.m.edits.insert(id, EditState { caret: len16(s), blink_at: now, ..Default::default() });
}

/// Replaces the selection and adds an undo step. Letters that follow each other are one step.
fn replace(s: &mut String, e: &mut EditState, with: &str) {
    let letter = |c: char| !c.is_whitespace() && c.len_utf16() == 1;
    let one = with.chars().count() == 1 && with.chars().all(letter) && e.caret == e.anchor;
    if !(one && e.typed == Some(e.caret)) {
        if e.undo.len() >= 100 {
            e.undo.remove(0);
        }
        e.undo.push((s.clone(), e.caret, e.anchor));
    }
    e.redo.clear();
    let (a, b) = (e.caret.min(e.anchor), e.caret.max(e.anchor));
    let (ba, bb) = (byte_at(s, a), byte_at(s, b));
    s.replace_range(ba..bb, with);
    e.caret = a + len16(with);
    e.anchor = e.caret;
    e.typed = one.then_some(e.caret);
}

/// Applies the keyboard input of this frame to `s`. Returns true if the text changed.
pub fn handle_keys(ui: &mut Ui, id: Id, s: &mut String, layout: Option<&IDWriteTextLayout>, multiline: bool) -> bool {
    let mut e = ui.m.edits.get(&id).cloned().unwrap_or_default();
    let n = len16(s);
    e.caret = e.caret.min(n);
    e.anchor = e.anchor.min(n);
    let before = (e.caret, e.anchor);
    let mut changed = false;

    fn step(s: &mut String, e: &mut EditState, back: bool) -> bool {
        let (from, to) = if back { (&mut e.undo, &mut e.redo) } else { (&mut e.redo, &mut e.undo) };
        let Some((t, caret, anchor)) = from.pop() else { return false };
        to.push((std::mem::replace(s, t), e.caret, e.anchor));
        (e.caret, e.anchor, e.typed) = (caret, anchor, None);
        true
    }

    for k in &ui.i.keys {
        let vk = VIRTUAL_KEY(k.vk);
        let sel = e.caret != e.anchor;
        let mv = |e: &mut EditState, p: usize| {
            e.caret = p;
            if !k.shift {
                e.anchor = p;
            }
        };
        match vk {
            VK_LEFT if sel && !k.shift && !k.ctrl => {
                let p = e.caret.min(e.anchor);
                mv(&mut e, p)
            }
            VK_RIGHT if sel && !k.shift && !k.ctrl => {
                let p = e.caret.max(e.anchor);
                mv(&mut e, p)
            }
            VK_LEFT => {
                let p = if k.ctrl { word(s, e.caret, true) } else { prev(s, e.caret) };
                mv(&mut e, p)
            }
            VK_RIGHT => {
                let p = if k.ctrl { word(s, e.caret, false) } else { next(s, e.caret) };
                mv(&mut e, p)
            }
            VK_HOME | VK_END => {
                let b = byte_at(s, e.caret);
                let p = if vk == VK_HOME {
                    if k.ctrl { 0 } else { s[..b].rfind('\n').map_or(0, |i| len16(&s[..=i])) }
                } else if k.ctrl {
                    len16(s)
                } else {
                    s[b..].find('\n').map_or(len16(s), |i| len16(&s[..b + i]))
                };
                mv(&mut e, p)
            }
            VK_UP | VK_DOWN if multiline => {
                if let Some(l) = layout {
                    let r = caret_rect(l, e.caret);
                    let y = if vk == VK_UP { r.t - r.h() * 0.5 } else { r.b + r.h() * 0.5 };
                    let p = if y < 0.0 { 0 } else { hit_index(l, pt(r.l, y)).min(len16(s)) };
                    mv(&mut e, p)
                }
            }
            VK_BACK | VK_DELETE => {
                if !sel {
                    e.anchor = match (vk == VK_BACK, k.ctrl) {
                        (true, false) => prev(s, e.caret),
                        (true, true) => word(s, e.caret, true),
                        (false, false) => next(s, e.caret),
                        (false, true) => word(s, e.caret, false),
                    };
                }
                if e.caret != e.anchor {
                    replace(s, &mut e, "");
                    changed = true;
                }
            }
            VK_RETURN if multiline && !k.ctrl => {
                replace(s, &mut e, "\n");
                changed = true;
            }
            VK_Z if k.ctrl => changed |= step(s, &mut e, !k.shift),
            VK_Y if k.ctrl => changed |= step(s, &mut e, false),
            VK_A if k.ctrl => {
                e.anchor = 0;
                e.caret = len16(s);
            }
            VK_C | VK_X if k.ctrl && sel => {
                let (a, b) = (byte_at(s, e.caret.min(e.anchor)), byte_at(s, e.caret.max(e.anchor)));
                crate::clipboard::copy_text(&s[a..b]);
                if vk == VK_X {
                    replace(s, &mut e, "");
                    changed = true;
                }
            }
            VK_V if k.ctrl => {
                if let Some(t) = crate::clipboard::read_text() {
                    let t = t.replace("\r\n", "\n");
                    let t = if multiline { t } else { t.replace('\n', " ") };
                    replace(s, &mut e, &t);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if !ui.i.text.is_empty() {
        let t = ui.i.text.clone();
        replace(s, &mut e, &t);
        changed = true;
    }
    if changed || before != (e.caret, e.anchor) {
        e.blink_at = ui.now;
    }
    ui.m.edits.insert(id, e);
    changed
}

/// Replaces the selection with `with`. This is always a separate undo step.
pub fn insert(ui: &mut Ui, id: Id, s: &mut String, with: &str) {
    let mut e = ui.m.edits.get(&id).cloned().unwrap_or_default();
    let n = len16(s);
    (e.caret, e.anchor, e.typed) = (e.caret.min(n), e.anchor.min(n), None);
    replace(s, &mut e, with);
    e.typed = None;
    e.blink_at = ui.now;
    ui.m.edits.insert(id, e);
}

/// Applies mouse input. `p` is the mouse position relative to the layout.
pub fn handle_mouse(ui: &mut Ui, id: Id, r: &Resp, s: &str, l: &IDWriteTextLayout, p: Pt) {
    if !(r.pressed || r.held) {
        return;
    }
    let pos = hit_index(l, p).min(len16(s));
    let (now, shift) = (ui.now, ui.i.shift);
    let e = ui.m.edits.entry(id).or_default();
    if r.double {
        e.anchor = word(s, next(s, pos), true);
        e.caret = word(s, e.anchor, false);
    } else if r.pressed {
        e.caret = pos;
        if !shift {
            e.anchor = pos;
        }
    } else if r.drag != Pt::default() {
        e.caret = pos;
    }
    e.blink_at = now;
}

/// Draws the selection below the text. Call this before the text itself.
pub fn draw_selection(ui: &mut Ui, id: Id, l: &IDWriteTextLayout, o: Pt, color: Color) {
    let e = ui.m.edits.get(&id).cloned().unwrap_or_default();
    if e.caret != e.anchor {
        for r in selection_rects(l, e.caret.min(e.anchor), e.caret.max(e.anchor)) {
            ui.c.fill(r.offset(o.x, o.y), color);
        }
    }
}
pub fn draw_caret(ui: &mut Ui, id: Id, l: &IDWriteTextLayout, o: Pt, color: Color, width: f32) {
    let e = ui.m.edits.get(&id).cloned().unwrap_or_default();
    let phase = (ui.now - e.blink_at) % 1.06;
    let r = caret_rect(l, e.caret).offset(o.x, o.y);
    ui.caret_at = Some(r);
    if phase < 0.53 {
        ui.c.fill(Rect { r: r.l + width, ..r }, color);
        ui.wake_in(0.53 - phase);
    } else {
        ui.wake_in(1.06 - phase);
    }
}
