//! The resident process: tray icon, global shortcuts and the tray menu. It loads no
//! graphics libraries and starts a worker process for each task.

use crate::command::Command;
use crate::lang::{self, tr};
use crate::printkey::PrintKey;
use crate::{app, install, ipc, settings};
use std::cell::{Cell, RefCell};
use windows::core::{s, w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 40;
const TRAY_ID: u32 = 1;
const TIMER_TRIM: usize = 21;

thread_local! {
    static RECORDING: Cell<bool> = const { Cell::new(false) };
    /// The process id of the worker that records.
    static WATCHED: Cell<u32> = const { Cell::new(0) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// Commands of the registered shortcuts. The position is the hotkey id.
    static KEYS: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    static PRINT: RefCell<Option<PrintKey>> = const { RefCell::new(None) };
    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub fn main(quiet: bool) {
    let name = ipc::agent_class();
    let _mutex = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\{name}"))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if !quiet {
            ipc::to_worker("settings");
        }
        return;
    }
    dark_menus();
    app::set_hook(hook);
    let hwnd = match app::init(&name, on_command, 0, true) {
        Ok(h) => h,
        Err(e) => {
            crate::log!("agent window: {e}");
            return;
        }
    };
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    tray(hwnd, NIM_ADD);
    register_keys(hwnd);
    let s = settings::get();
    // A new worker also restores a recording that a power failure interrupted.
    if s.keep_warm || !crate::history::unfinished().is_empty() {
        ipc::to_worker("warm");
    }
    if !s.welcomed {
        ipc::to_worker("welcome");
    }
    drop(s);
    unsafe {
        SetTimer(Some(hwnd), TIMER_TRIM, 3000, None);
    }
    app::run();
    tray(hwnd, NIM_DELETE);
}

fn on_command(text: &str) {
    let c = Command::parse(text);
    let hwnd = ipc::hub();
    match c.name.as_str() {
        "settings-changed" => {
            settings::reload();
            register_keys(hwnd);
        }
        "recording" => {
            RECORDING.set(c.get("on") == Some("1"));
            if let Some(pid) = c.get("pid").and_then(|p| p.parse().ok()) {
                watch(pid);
            }
            PAUSED.set(c.get("paused") == Some("1"));
            tray(hwnd, NIM_MODIFY);
        }
        // The settings window records new shortcuts. The global ones must not fire then.
        "suspend-keys" => unregister_keys(hwnd),
        "resume-keys" => register_keys(hwnd),
        // Open editors can ask about changes. The worker answers when it ends.
        "quit" if c.get("ask") != Some("0") && ipc::to_running_worker("quit") => {}
        "quit" => {
            ipc::to_running_worker("quit?ask=0");
            app::quit();
        }
        "worker-quits" => app::quit(),
        _ => {}
    }
}

/// Waits for the end of the worker that records. After a crash a new worker restores the
/// recording.
fn watch(pid: u32) {
    if WATCHED.replace(pid) == pid {
        return;
    }
    std::thread::spawn(move || {
        unsafe {
            let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return };
            WaitForSingleObject(p, INFINITE);
            let _ = CloseHandle(p);
        }
        app::post(move || {
            if WATCHED.get() == pid {
                WATCHED.set(0);
                if RECORDING.replace(false) {
                    crate::log!("the recording process ended without a message");
                    tray(ipc::hub(), NIM_MODIFY);
                    ipc::to_worker("warm");
                }
            }
        });
    });
}

fn hook(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_HOTKEY => {
            let cmd = KEYS.with(|k| k.borrow().get(wp.0).cloned());
            if let Some(c) = cmd {
                ipc::to_worker(&c);
            }
            Some(LRESULT(0))
        }
        WM_TRAY => {
            match (lp.0 & 0xffff) as u32 {
                WM_LBUTTONUP if RECORDING.get() => ipc::to_worker("record-stop"),
                WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU => menu(h),
                _ => {}
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wp.0 == TIMER_TRIM => {
            unsafe {
                let _ = KillTimer(Some(h), TIMER_TRIM);
            }
            app::trim_memory();
            Some(LRESULT(0))
        }
        WM_CLOSE => {
            // Installers and the uninstaller close the app with this message.
            ipc::to_running_worker("quit?ask=0");
            app::quit();
            Some(LRESULT(0))
        }
        _ if msg == TASKBAR_CREATED.get() && msg != 0 => {
            tray(h, NIM_ADD);
            Some(LRESULT(0))
        }
        _ => None,
    }
}

// --- Tray icon ---

fn reg_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n))
            .is_ok()
            .then_some(v)
    }
}

fn tray(h: HWND, op: NOTIFY_ICON_MESSAGE) {
    unsafe {
        // The icon of the app, or the sign of a recording.
        let res = if RECORDING.get() { 2 } else { 1 };
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let size = GetSystemMetrics(SM_CXSMICON);
        let icon = LoadImageW(Some(inst.into()), PCWSTR(res as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
        let mut n = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon.map(|i| HICON(i.0)).unwrap_or_default(),
            ..Default::default()
        };
        let tip = match (RECORDING.get(), PAUSED.get()) {
            (true, true) => tr("Glint: recording paused. Click to stop."),
            (true, false) => tr("Glint: recording. Click to stop."),
            _ => "Glint",
        };
        for (d, s) in n.szTip.iter_mut().zip(tip.encode_utf16()) {
            *d = s;
        }
        if !Shell_NotifyIconW(op, &n).as_bool() && op == NIM_ADD {
            // The taskbar can be busy directly after the logon.
            app::after(3000, || {
                let _ = PostMessageW(Some(ipc::hub()), TASKBAR_CREATED.get(), WPARAM(0), LPARAM(0));
            });
        }
        n.Anonymous.uVersion = 0;
        if !n.hIcon.is_invalid() {
            let _ = DestroyIcon(n.hIcon);
        }
    }
}

// --- Shortcuts ---

/// Splits a shortcut such as `Ctrl+Shift+4` into modifiers and a key code.
pub fn parse_shortcut(s: &str) -> Option<(HOT_KEY_MODIFIERS, u16)> {
    let mut m = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for p in s.split('+').map(|p| p.trim()) {
        match p {
            "Ctrl" => m |= MOD_CONTROL,
            "Shift" => m |= MOD_SHIFT,
            "Alt" => m |= MOD_ALT,
            "Win" => m |= MOD_WIN,
            _ => key = crate::keys::code(p),
        }
    }
    key.map(|k| (m, k))
}

/// Whether a registered key belongs only to this app. Then a second registration fails because the
/// key is in use. Some versions of Windows accept the PrintScreen key from several apps and still
/// keep it. Their answer to a second registration is different.
fn exclusive(h: HWND, m: HOT_KEY_MODIFIERS, vk: u16) -> bool {
    const SECOND: i32 = 1000;
    unsafe {
        match RegisterHotKey(Some(h), SECOND, m, vk as u32) {
            Ok(()) => {
                let _ = UnregisterHotKey(Some(h), SECOND);
                false
            }
            Err(e) => e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult(),
        }
    }
}

fn unregister_keys(h: HWND) {
    PRINT.take();
    KEYS.with(|k| {
        for i in 0..k.borrow().len() {
            unsafe {
                let _ = UnregisterHotKey(Some(h), i as i32);
            }
        }
        k.borrow_mut().clear();
    });
}

fn register_keys(h: HWND) {
    unregister_keys(h);
    if crate::testing::headless() {
        return;
    }
    let s = settings::get();
    let mut blocked = vec![];
    KEYS.with(|keys| {
        let mut keys = keys.borrow_mut();
        for (cmd, sc) in &s.shortcuts {
            let Some((m, vk)) = parse_shortcut(sc) else { continue };
            let i = keys.len() as i32;
            let done = unsafe { RegisterHotKey(Some(h), i, m | MOD_NOREPEAT, vk as u32) };
            let print = vk == VK_SNAPSHOT.0 && m.0 == 0;
            // The hook takes the key only after the user gave it to this app.
            if print && s.welcomed && install::print_screen_free() && (done.is_err() || !exclusive(h, m, vk)) {
                PRINT.replace(PrintKey::take(h, i));
            }
            let hook = print && PRINT.with_borrow(|p| p.is_some());
            if let (Err(e), false) = (done, hook) {
                crate::log!("shortcut {sc} for {cmd}: {e}");
                blocked.push(sc.clone());
            }
            keys.push(cmd.clone());
        }
    });
    // The settings window shows a warning next to these shortcuts.
    let file = app::data_dir().join("blocked.txt");
    if blocked.is_empty() {
        let _ = std::fs::remove_file(file);
    } else {
        let _ = std::fs::write(file, blocked.join("\n"));
    }
}

// --- Menu ---

/// Switches the native menus of this process to the dark appearance when the system is dark.
fn dark_menus() {
    unsafe {
        let Ok(lib) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        // Ordinal 135 is SetPreferredAppMode. The value 1 follows the system setting.
        if let Some(f) = GetProcAddress(lib, PCSTR(135 as _)) {
            let f: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            f(1);
        }
    }
}
fn flush_menu_theme() {
    unsafe {
        if let Ok(lib) = GetModuleHandleA(s!("uxtheme.dll")) {
            // Ordinal 136 is FlushMenuThemes.
            if let Some(f) = GetProcAddress(lib, PCSTR(136 as _)) {
                let f: extern "system" fn() = std::mem::transmute(f);
                f();
            }
        }
    }
}

enum Item {
    Cmd(&'static str, &'static str, u32),
    Sep,
}

/// Draws a symbol of the Windows icon font into a bitmap for a menu entry.
fn glyph(code: u32, size: i32, dark: bool) -> HBITMAP {
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return HBITMAP::default();
        };
        let old = SelectObject(dc, bmp.into());
        let font = |name| CreateFontW(-size, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, name);
        let mut used = font(w!("Segoe Fluent Icons"));
        let of = SelectObject(dc, used.into());
        // Windows 10 has an older font with the same symbols.
        let mut name = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut name)).max(1) as usize;
        if !String::from_utf16_lossy(&name[..n]).starts_with("Segoe Fluent Icons") {
            let old = std::mem::replace(&mut used, font(w!("Segoe MDL2 Assets")));
            SelectObject(dc, used.into());
            let _ = DeleteObject(old.into());
        }
        SetTextColor(dc, COLORREF(0xffffff));
        SetBkMode(dc, TRANSPARENT);
        let t = [code as u16];
        let _ = TextOutW(dc, 0, 0, &t);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for p in px {
            let a = *p & 255;
            let v = if dark { a * 235 / 255 } else { a * 30 / 255 };
            *p = a << 24 | v << 16 | v << 8 | v;
        }
        SelectObject(dc, of);
        SelectObject(dc, old);
        let _ = DeleteObject(used.into());
        let _ = DeleteDC(dc);
        bmp
    }
}

fn menu(h: HWND) {
    if MENU_OPEN.replace(true) {
        return;
    }
    use Item::*;
    let mut items: Vec<Item> = vec![];
    if RECORDING.get() {
        items.extend([
            Cmd("record-stop", tr("Stop Recording"), 0xE71A),
            Cmd("record-pause", if PAUSED.get() { tr("Resume Recording") } else { tr("Pause Recording") }, 0xE769),
            Cmd("record-restart", tr("Restart Recording"), 0xE72C),
            Sep,
        ]);
    }
    items.extend([
        Cmd("all-in-one", tr("All-In-One"), 0xE8A9),
        Sep,
        Cmd("capture-area", tr("Capture Area"), 0xEF20),
        Cmd("capture-previous", tr("Capture Previous Area"), 0xE81C),
        Cmd("capture-fullscreen", tr("Capture Fullscreen"), 0xE7F4),
        Cmd("capture-window", tr("Capture Window"), 0xE737),
        Cmd("scrolling", tr("Scrolling Capture"), 0xEC8F),
        Cmd("self-timer", tr("Self-Timer"), 0xE916),
        Sep,
        Cmd("record", tr("Record Screen"), 0xE714),
        Cmd("record-now", tr("Record Now"), 0xE7C8),
        Cmd("ocr", tr("Capture Text"), 0xE8E9),
        Sep,
        Cmd("open", tr("Open File..."), 0xE8E5),
        Cmd("open-clipboard", tr("Annotate from Clipboard"), 0xE77F),
        Cmd("pin-clipboard", tr("Pin from Clipboard"), 0xE718),
        Sep,
        Cmd("history", tr("Capture History"), 0xE81C),
        Cmd("restore", tr("Restore Last Capture"), 0xE7A7),
        Cmd("toggle-icons", tr("Hide or Show Desktop Icons"), 0xE8FC),
        Cmd("pins-unlock", tr("Unlock All Pins"), 0xE785),
        Sep,
        Cmd("settings", tr("Settings..."), 0xE713),
        Cmd("quit", tr("Quit Glint"), 0xE7E8),
    ]);
    unsafe {
        flush_menu_theme();
        let dark = reg_dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) == Some(0);
        let size = GetSystemMetrics(SM_CXSMICON);
        let shortcuts = settings::get().shortcuts.clone();
        let Ok(m) = CreatePopupMenu() else { return };
        let mut bitmaps = vec![];
        for (i, it) in items.iter().enumerate() {
            match it {
                Sep => {
                    let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
                }
                Cmd(id, label, code) => {
                    let key = shortcuts.get(*id).map(|k| format!("\t{}", lang::keys(k))).unwrap_or_default();
                    let _ = AppendMenuW(m, MF_STRING, i + 1, &HSTRING::from(format!("{label}{key}")));
                    let b = glyph(*code, size, dark);
                    let info = MENUITEMINFOW {
                        cbSize: size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_BITMAP,
                        hbmpItem: b,
                        ..Default::default()
                    };
                    let _ = SetMenuItemInfoW(m, i as u32, true, &info);
                    bitmaps.push(b);
                }
            }
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(h);
        let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, None, h, None);
        let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        for b in bitmaps {
            let _ = DeleteObject(b.into());
        }
        MENU_OPEN.set(false);
        if let Some(Cmd(id, ..)) = (pick.0 as usize).checked_sub(1).and_then(|i| items.get(i)) {
            match *id {
                "quit" => on_command("quit"),
                // The menu needs a moment to leave the screen before the capture.
                c => app::after(120, move || ipc::to_worker(c)),
            }
        }
    }
    app::after(2000, app::trim_memory);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        assert_eq!(parse_shortcut("Ctrl+Shift+4"), Some((MOD_CONTROL | MOD_SHIFT, b'4' as u16)));
        assert_eq!(parse_shortcut("PrintScreen"), Some((HOT_KEY_MODIFIERS(0), VK_SNAPSHOT.0)));
        assert_eq!(parse_shortcut("Alt+F9"), Some((MOD_ALT, VK_F9.0)));
        assert_eq!(parse_shortcut(""), None);
    }
}
