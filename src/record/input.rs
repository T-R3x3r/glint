//! Watches mouse buttons and keys during a recording with low-level hooks.
//!
//! Typed text is read only when the user turned the keystroke display on. Studio Mode without
//! this display stores shortcuts and the times of other keys, but not which keys they are.

use super::audio::now;
use crate::gfx::{pt, Pt};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Raw {
    Down { t: i64, at: Pt, button: u8 },
    Up { t: i64, button: u8 },
    Key { t: i64, keys: Vec<String>, shortcut: bool },
    /// The modifiers that are down after the press of another modifier. The list is empty when
    /// they are a part of the text input.
    Mods { t: i64, keys: Vec<String> },
}

static LOG: Mutex<Vec<Raw>> = Mutex::new(vec![]);
static KEYS: AtomicU8 = AtomicU8::new(0);
/// The pointer position of a run without a real pointer.
static FAKE: Mutex<Option<Pt>> = Mutex::new(None);
/// A key is down in a run without a real keyboard.
static FAKE_HOLD: AtomicBool = AtomicBool::new(false);

thread_local!(static HELD: RefCell<Vec<u16>> = const { RefCell::new(vec![]) });

/// What a recording stores about the keys.
#[derive(Clone, Copy, PartialEq)]
pub enum Watch {
    Nothing,
    /// Shortcuts, and the times of all other keys without their names.
    Times,
    Everything,
}

/// Installs the hooks. They end with this value.
pub struct Hooks(u32);

impl Hooks {
    pub fn install(watch: Watch) -> Hooks {
        LOG.lock().unwrap().clear();
        KEYS.store(watch as u8, Ordering::Relaxed);
        if crate::testing::headless() {
            return Hooks(0);
        }
        static TID: AtomicU32 = AtomicU32::new(0);
        TID.store(0, Ordering::Relaxed);
        std::thread::spawn(move || unsafe {
            let inst: HINSTANCE = GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default();
            let m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(inst), 0);
            let k = (watch != Watch::Nothing).then(|| SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(inst), 0));
            let mut msg = MSG::default();
            // The first call creates the message queue of this thread.
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            TID.store(GetCurrentThreadId(), Ordering::Release);
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            for h in [m.ok(), k.and_then(|k| k.ok())].into_iter().flatten() {
                let _ = UnhookWindowsHookEx(h);
            }
        });
        for _ in 0..200 {
            if TID.load(Ordering::Acquire) != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Hooks(TID.load(Ordering::Acquire))
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Takes all events since the last call.
pub fn drain() -> Vec<Raw> {
    std::mem::take(&mut *LOG.lock().unwrap())
}

/// Adds events in automated tests.
pub fn inject(r: Raw) {
    if let Raw::Down { at, .. } = &r {
        *FAKE.lock().unwrap() = Some(*at);
    }
    match r {
        Raw::Key { t, keys, shortcut } => log_key(t, keys, shortcut),
        r => LOG.lock().unwrap().push(r),
    }
}
pub fn inject_move(p: Pt) {
    *FAKE.lock().unwrap() = Some(p);
}
pub fn inject_hold(on: bool) {
    FAKE_HOLD.store(on, Ordering::Relaxed);
}

static BROKEN: AtomicBool = AtomicBool::new(false);

/// Lets the next picture of a recording fail in automated tests.
pub fn inject_error() {
    BROKEN.store(true, Ordering::Relaxed);
}
pub fn broken() -> bool {
    BROKEN.swap(false, Ordering::Relaxed)
}

/// A key of the keyboard is down.
pub fn key_held() -> bool {
    if crate::testing::headless() {
        return FAKE_HOLD.load(Ordering::Relaxed);
    }
    // The first codes are the buttons of the mouse.
    (VK_BACK.0..0xff).any(|v| down(VIRTUAL_KEY(v)))
}

/// The pointer position and the handle of its picture. The handle is zero while it is hidden.
pub fn pointer() -> (Pt, isize) {
    if crate::testing::headless() {
        let h = unsafe { LoadCursorW(None, IDC_ARROW) }.map_or(0, |c| c.0 as isize);
        return (FAKE.lock().unwrap().unwrap_or(pt(400.0, 400.0)), h);
    }
    unsafe {
        let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        if GetCursorInfo(&mut ci).is_err() {
            return (pt(0.0, 0.0), 0);
        }
        let h = if ci.flags == CURSOR_SHOWING { ci.hCursor.0 as isize } else { 0 };
        (pt(ci.ptScreenPos.x as f32, ci.ptScreenPos.y as f32), h)
    }
}

/// The name of a system pointer.
pub fn pointer_kind(h: isize) -> &'static str {
    let list = [
        (IDC_ARROW, "arrow"),
        (IDC_IBEAM, "ibeam"),
        (IDC_HAND, "hand"),
        (IDC_WAIT, "wait"),
        (IDC_APPSTARTING, "busy"),
        (IDC_CROSS, "cross"),
        (IDC_SIZEALL, "move"),
        (IDC_SIZENS, "size-ns"),
        (IDC_SIZEWE, "size-we"),
        (IDC_SIZENWSE, "size-nwse"),
        (IDC_SIZENESW, "size-nesw"),
        (IDC_NO, "no"),
        (IDC_HELP, "help"),
    ];
    list.iter().find(|(id, _)| unsafe { LoadCursorW(None, *id) }.is_ok_and(|c| c.0 as isize == h)).map_or("", |x| x.1)
}

fn own_window(p: POINT) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(WindowFromPoint(p), Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && wp.0 as u32 != WM_MOUSEMOVE {
        let m = &*(lp.0 as *const MSLLHOOKSTRUCT);
        let t = now();
        let at = pt(m.pt.x as f32, m.pt.y as f32);
        let r = match wp.0 as u32 {
            WM_LBUTTONDOWN => Some(Raw::Down { t, at, button: 0 }),
            WM_RBUTTONDOWN => Some(Raw::Down { t, at, button: 1 }),
            WM_MBUTTONDOWN => Some(Raw::Down { t, at, button: 2 }),
            WM_LBUTTONUP => Some(Raw::Up { t, button: 0 }),
            WM_RBUTTONUP => Some(Raw::Up { t, button: 1 }),
            WM_MBUTTONUP => Some(Raw::Up { t, button: 2 }),
            _ => None,
        };
        if let Some(r) = r {
            // Clicks on the recording controls do not belong to the recording.
            if !matches!(r, Raw::Down { .. }) || !own_window(m.pt) {
                LOG.lock().unwrap().push(r);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

/// The text that a key types in the keyboard layout of the active window.
fn typed(vk: u16, scan: u32, shift: bool, altgr: bool) -> Option<String> {
    unsafe {
        let mut st = [0u8; 256];
        if shift {
            st[VK_SHIFT.0 as usize] = 0x80;
        }
        if altgr {
            st[VK_CONTROL.0 as usize] = 0x80;
            st[VK_MENU.0 as usize] = 0x80;
        }
        st[VK_CAPITAL.0 as usize] = (GetKeyState(VK_CAPITAL.0 as i32) & 1) as u8;
        let hkl = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None));
        let mut b = [0u16; 8];
        // Bit 2 keeps the state of dead keys for the real input.
        let n = ToUnicodeEx(vk as u32, scan, &st, &mut b, 4, Some(hkl));
        let s = String::from_utf16_lossy(&b[..n.unsigned_abs().min(8) as usize]);
        (n != 0 && !s.chars().any(|c| c.is_control())).then_some(s)
    }
}

fn label(vk: u16, scan: u32) -> Option<String> {
    let v = VIRTUAL_KEY(vk);
    let s = match v {
        VK_LEFT => "←",
        VK_RIGHT => "→",
        VK_UP => "↑",
        VK_DOWN => "↓",
        VK_ESCAPE => "Esc",
        VK_DELETE => "Del",
        VK_PRIOR => "PgUp",
        VK_NEXT => "PgDn",
        VK_ADD => "+",
        VK_SUBTRACT => "-",
        VK_MULTIPLY => "*",
        VK_DIVIDE => "/",
        VK_SNAPSHOT => "PrtSc",
        _ => "",
    };
    if !s.is_empty() {
        return Some(s.into());
    }
    // The label of a character key depends on the keyboard layout.
    if (0xba..=0xe2).contains(&vk) {
        return typed(vk, scan, false, false).map(|s| s.to_uppercase());
    }
    crate::keys::name(vk)
}

fn log_key(t: i64, mut keys: Vec<String>, shortcut: bool) {
    let watch = KEYS.load(Ordering::Relaxed);
    if watch == Watch::Nothing as u8 {
        return;
    }
    if watch == Watch::Times as u8 && !shortcut {
        keys.clear();
    }
    LOG.lock().unwrap().push(Raw::Key { t, keys, shortcut });
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode as u16;
        let press = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let repeat = HELD.with(|h| {
            let mut h = h.borrow_mut();
            let had = h.contains(&vk);
            h.retain(|v| *v != vk);
            if press {
                h.push(vk);
            }
            had
        });
        if press && !repeat {
            if let Some((keys, shortcut)) = press_label(vk, k.scanCode) {
                log_key(now(), keys, shortcut);
            } else if let Some(keys) = HELD.with(|h| modifiers(&h.borrow())) {
                LOG.lock().unwrap().push(Raw::Mods { t: now(), keys });
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// The names of the modifiers when no other key is down. The list is empty for Alt Gr, which
/// types characters. Shift alone also belongs to the text input.
fn modifiers(held: &[u16]) -> Option<Vec<String>> {
    let has = |l: &[VIRTUAL_KEY]| held.iter().any(|h| l.iter().any(|v| v.0 == *h));
    let list = [
        ("Win", &[VK_LWIN, VK_RWIN][..]),
        ("Ctrl", &[VK_CONTROL, VK_LCONTROL, VK_RCONTROL]),
        ("Alt", &[VK_MENU, VK_LMENU, VK_RMENU]),
        ("Shift", &[VK_SHIFT, VK_LSHIFT, VK_RSHIFT]),
    ];
    if held.iter().any(|h| !list.iter().any(|l| l.1.iter().any(|v| v.0 == *h))) {
        return None;
    }
    let v: Vec<String> = list.iter().filter(|l| has(l.1)).map(|l| l.0.to_string()).collect();
    let text = has(&[VK_RMENU]) && has(&[VK_LCONTROL]) || v == ["Shift"];
    Some(if text { vec![] } else { v })
}

fn press_label(vk: u16, scan: u32) -> Option<(Vec<String>, bool)> {
    let mods = [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN, VK_CAPITAL];
    if mods.iter().any(|m| m.0 == vk) {
        return None;
    }
    let (shift, altgr) = (down(VK_SHIFT), down(VK_RMENU) && down(VK_CONTROL));
    let win = down(VK_LWIN) || down(VK_RWIN);
    let (ctrl, alt) = (down(VK_CONTROL) && !altgr, down(VK_MENU) && !altgr);
    if ctrl || alt || win {
        let mut v = vec![];
        for (on, n) in [(win, "Win"), (ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift")] {
            if on {
                v.push(n.to_string());
            }
        }
        v.push(label(vk, scan)?);
        return Some((v, true));
    }
    let function = (VK_F1.0..=VK_F24.0).contains(&vk) || [VK_ESCAPE, VK_SNAPSHOT].iter().any(|k| k.0 == vk);
    if function {
        let mut v = if shift { vec!["Shift".to_string()] } else { vec![] };
        v.push(label(vk, scan)?);
        return Some((v, true));
    }
    let s = match VIRTUAL_KEY(vk) {
        VK_SPACE => "\u{2009} \u{2009}".to_string(),
        VK_RETURN => " ⏎ ".into(),
        VK_BACK => " ⌫ ".into(),
        VK_TAB => " ⇥ ".into(),
        _ => typed(vk, scan, shift, altgr).or_else(|| label(vk, scan).map(|l| format!(" {l} ")))?,
    };
    Some((vec![s], false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_have_names() {
        let names = |v: &[VIRTUAL_KEY]| modifiers(&v.iter().map(|k| k.0).collect::<Vec<_>>());
        assert_eq!(names(&[VK_LCONTROL]).unwrap(), ["Ctrl"]);
        assert_eq!(names(&[VK_LSHIFT, VK_LMENU, VK_RCONTROL]).unwrap(), ["Ctrl", "Alt", "Shift"]);
        // Shift and Alt Gr are a part of the text input.
        assert!(names(&[VK_LSHIFT]).unwrap().is_empty());
        assert!(names(&[VK_LCONTROL, VK_RMENU]).unwrap().is_empty());
        assert_eq!(names(&[VK_LCONTROL, VK_S]), None);
    }
}
