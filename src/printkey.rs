//! The PrintScreen key without other keys. Windows has its own use for this key, thus the usual
//! registration of a shortcut is not always sufficient: it can fail until the next logon, and some
//! versions of Windows accept it from several apps but still keep the key. A low-level hook gets
//! the key before Windows uses it. It ignores all other keys.

use crate::install;
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The window that gets `WM_HOTKEY`, and the number of the shortcut in this message.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static ID: AtomicUsize = AtomicUsize::new(0);
/// Windows removes a hook without a message if the computer was too busy to answer in time.
/// Thus the hook starts again after this time in milliseconds.
const RENEW: u32 = 60_000;

thread_local! {
    /// The key is down, and Windows does not know it.
    static HELD: Cell<bool> = const { Cell::new(false) };
}

/// Takes the key until the end of this value.
pub struct PrintKey(u32);

impl PrintKey {
    /// Each press sends `WM_HOTKEY` with the number `id` to the window.
    pub fn take(h: HWND, id: i32) -> Option<PrintKey> {
        WINDOW.store(h.0 as isize, Relaxed);
        ID.store(id as usize, Relaxed);
        let (send, get) = mpsc::channel();
        let run = move || unsafe {
            // A busy computer must not delay the keyboard.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let mut hook = install_hook();
            let mut m = MSG::default();
            // The first call creates the message queue of this thread.
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
            let _ = send.send(hook.is_some().then(|| GetCurrentThreadId()));
            SetTimer(None, 0, RENEW, None);
            while hook.is_some() && GetMessageW(&mut m, None, 0, 0).0 > 0 {
                if m.message == WM_TIMER {
                    remove_hook(hook);
                    hook = install_hook();
                }
            }
            remove_hook(hook);
        };
        std::thread::Builder::new().stack_size(64 << 10).spawn(run).ok()?;
        get.recv().ok().flatten().map(PrintKey)
    }
}
impl Drop for PrintKey {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

unsafe fn install_hook() -> Option<HHOOK> {
    let inst: HINSTANCE = GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default();
    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(inst), 0) {
        Ok(h) => Some(h),
        Err(e) => {
            crate::log!("PrintScreen hook: {e}");
            None
        }
    }
}
unsafe fn remove_hook(h: Option<HHOOK>) {
    if let Some(h) = h {
        let _ = UnhookWindowsHookEx(h);
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && (*(lp.0 as *const KBDLLHOOKSTRUCT)).vkCode == VK_SNAPSHOT.0 as u32 {
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        // The key belongs to Windows again after the user changed its setting.
        let ours = || {
            let other = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0);
            !other && install::print_screen_free()
        };
        let (held, step) = step(HELD.get(), down, ours);
        HELD.set(held);
        if step == Step::Press {
            let _ = PostMessageW(Some(HWND(WINDOW.load(Relaxed) as _)), WM_HOTKEY, WPARAM(ID.load(Relaxed)), LPARAM(0));
        }
        if step != Step::Pass {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// The event is not for this app.
    Pass,
    Press,
    /// A repetition or the end of a press.
    Hide,
}
/// The new state of the key and the use of an event.
fn step(held: bool, down: bool, ours: impl Fn() -> bool) -> (bool, Step) {
    match (held, down) {
        (true, true) => (true, Step::Hide),
        (true, false) => (false, Step::Hide),
        (false, true) if ours() => (true, Step::Press),
        _ => (false, Step::Pass),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_press_for_a_held_key() {
        let mut held = false;
        let mut run = |down: bool, ours: bool| {
            let (h, s) = step(held, down, || ours);
            held = h;
            s
        };
        assert_eq!([true, true, true, false].map(|d| run(d, true)), [Step::Press, Step::Hide, Step::Hide, Step::Hide]);
        assert_eq!([true, false].map(|d| run(d, false)), [Step::Pass, Step::Pass]);
        // Windows never sees only one half of a press.
        assert_eq!([run(true, true), run(false, false)], [Step::Press, Step::Hide]);
        assert_eq!([run(true, false), run(false, true)], [Step::Pass, Step::Pass]);
    }
}
