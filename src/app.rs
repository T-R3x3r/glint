//! The message loop of a process, the work queues and process lifetime.

use crate::ui::{theme, window};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type Job = Box<dyn FnOnce()>;
type RemoteJob = Box<dyn FnOnce() + Send>;

thread_local! {
    static LOCAL: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
    static KEEP_ALIVE: Cell<u32> = const { Cell::new(0) };
}
static REMOTE: Mutex<VecDeque<RemoteJob>> = Mutex::new(VecDeque::new());
static HUB: AtomicIsize = AtomicIsize::new(0);
static UI_THREAD: AtomicU32 = AtomicU32::new(0);

pub const WM_JOBS: u32 = WM_APP + 1;
const TIMER_IDLE: usize = 7;
const TIMER_TRIM: usize = 12;

/// Runs `f` on the UI thread when no view is in use. Call this from the UI thread only.
pub fn defer(f: impl FnOnce() + 'static) {
    debug_assert_eq!(UI_THREAD.load(Ordering::Relaxed), unsafe { GetCurrentThreadId() });
    LOCAL.with(|q| q.borrow_mut().push_back(Box::new(f)));
    wake();
}
/// Runs `f` on the UI thread. Any thread can call this.
pub fn post(f: impl FnOnce() + Send + 'static) {
    REMOTE.lock().unwrap().push_back(Box::new(f));
    wake();
}
/// Runs `f` on the UI thread after a delay.
pub fn after(ms: u64, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        post(f);
    });
}

fn wake() {
    let h = HUB.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), WM_JOBS, WPARAM(0), LPARAM(0));
        }
    }
}

/// Runs the jobs that wait in the queue now instead of at the next message.
pub fn run_waiting_jobs() {
    run_jobs();
}

fn run_jobs() {
    loop {
        let job = LOCAL.with(|q| q.borrow_mut().pop_front());
        if let Some(j) = job {
            j();
            continue;
        }
        let job = REMOTE.lock().unwrap().pop_front();
        match job {
            Some(j) => j(),
            None => break,
        }
    }
}

/// Receives messages of the hidden window that this module does not use.
pub type MessageHook = fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>;
thread_local!(static HOOK: Cell<Option<MessageHook>> = const { Cell::new(None) });

pub fn set_hook(f: MessageHook) {
    HOOK.set(Some(f));
}

/// Handles a text command that arrives from another process.
pub type CommandFn = fn(&str);

struct Hub {
    on_command: CommandFn,
    idle_exit_ms: u32,
}
thread_local!(static HUB_STATE: RefCell<Option<Hub>> = const { RefCell::new(None) });

unsafe extern "system" fn hub_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = HOOK.get().and_then(|f| f(h, msg, wp, lp)) {
        return r;
    }
    match msg {
        WM_JOBS => {
            if std::panic::catch_unwind(run_jobs).is_err() {
                crate::log!("panic in a deferred job");
            }
            LRESULT(0)
        }
        crate::ipc::WM_COPYDATA_MSG => {
            if let Some(s) = crate::ipc::read(lp) {
                let f = HUB_STATE.with(|s| s.borrow().as_ref().map(|h| h.on_command));
                if let Some(f) = f {
                    // The sender waits for this message. Thus the work must run later.
                    defer(move || f(&s));
                }
            }
            LRESULT(1)
        }
        WM_TIMER if wp.0 == TIMER_TRIM => {
            let _ = KillTimer(Some(h), TIMER_TRIM);
            if idle() {
                crate::gfx::trim();
                trim_memory();
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_IDLE => {
            let _ = KillTimer(Some(h), TIMER_IDLE);
            if idle() {
                PostQuitMessage(0);
            } else {
                schedule_idle_exit();
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Creates the hidden window that receives commands and jobs.
/// A top-level window also receives broadcast messages of the system.
pub fn init(class: &str, on_command: CommandFn, idle_exit_ms: u32, top_level: bool) -> windows::core::Result<HWND> {
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let name = HSTRING::from(class);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(hub_proc),
            hInstance: inst.into(),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &name,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            if top_level { None } else { Some(HWND_MESSAGE) },
            None,
            Some(inst.into()),
            None,
        )?;
        HUB_STATE.with(|s| *s.borrow_mut() = Some(Hub { on_command, idle_exit_ms }));
        UI_THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        HUB.store(h.0 as isize, Ordering::Relaxed);
        Ok(h)
    }
}

pub fn hub_handle() -> isize {
    HUB.load(Ordering::Relaxed)
}

pub fn run() {
    unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let paint = m.message == WM_PAINT;
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            // Paint messages come before timer messages. A window with an endless animation
            // would stop all timers.
            while paint && PeekMessageW(&mut m, None, WM_TIMER, WM_TIMER, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        }
    }
}

/// No window is open and no task runs. Short jobs can still wait.
fn unused() -> bool {
    KEEP_ALIVE.with(|k| k.get()) == 0 && window::count() == 0
}
fn idle() -> bool {
    unused() && LOCAL.with(|q| q.borrow().is_empty())
}

/// Prevents the idle exit while a task without a window runs.
pub struct KeepAlive(());
impl KeepAlive {
    pub fn new() -> KeepAlive {
        KEEP_ALIVE.with(|k| k.set(k.get() + 1));
        KeepAlive(())
    }
}
impl Drop for KeepAlive {
    fn drop(&mut self) {
        KEEP_ALIVE.with(|k| k.set(k.get() - 1));
        schedule_idle_exit();
    }
}

/// Starts the idle countdown. The process frees its caches soon and ends if it still has
/// no work at the end.
pub fn schedule_idle_exit() {
    let ms = HUB_STATE.with(|s| s.borrow().as_ref().map_or(0, |h| h.idle_exit_ms));
    let h = HUB.load(Ordering::Relaxed);
    // A waiting job does not matter here: the timers test the state again.
    if h != 0 && unused() {
        unsafe {
            SetTimer(Some(HWND(h as _)), TIMER_TRIM, 1500, None);
            if ms > 0 {
                SetTimer(Some(HWND(h as _)), TIMER_IDLE, ms, None);
            }
        }
    }
}

/// Changes the idle time after which the process ends. Zero keeps the process alive.
pub fn set_idle_exit(ms: u32) {
    HUB_STATE.with(|s| {
        if let Some(h) = &mut *s.borrow_mut() {
            h.idle_exit_ms = ms;
        }
    });
    schedule_idle_exit();
}

pub fn window_closed() {
    schedule_idle_exit();
}

/// Gives unused physical memory back to the system.
pub fn trim_memory() {
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::EmptyWorkingSet(GetCurrentProcess());
    }
}

static WRITES: AtomicU32 = AtomicU32::new(0);

/// A thread writes a file of the user. The process does not end before the file is complete.
pub struct Write(());
impl Write {
    pub fn new() -> Write {
        WRITES.fetch_add(1, Ordering::AcqRel);
        Write(())
    }
}
impl Drop for Write {
    fn drop(&mut self) {
        WRITES.fetch_sub(1, Ordering::AcqRel);
    }
}
/// Waits for the threads that write files of the user.
pub fn finish_writes() {
    let t = std::time::Instant::now();
    while WRITES.load(Ordering::Acquire) > 0 && t.elapsed().as_secs() < 10 {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Ends the message loop. The jobs that wait in the queue still run.
pub fn quit() {
    finish_writes();
    unsafe { PostQuitMessage(0) }
}

/// A GPU reset or a driver update makes all graphics objects useless. A new worker
/// replaces this one and runs `cmd`.
pub fn restart_after_device_loss(cmd: &str) -> ! {
    crate::log!("graphics device lost");
    crate::annotate::editor::keep_all();
    crate::ipc::spawn(&["--worker", cmd]);
    std::process::exit(4);
}

/// True when a window of this process has the keyboard.
pub fn in_front() -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

/// Gives the keyboard to the window. Windows can refuse it.
pub fn force_foreground(h: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        // Windows permits the change only to the process that got the last input. After a
        // shortcut, this is the app that saw the release of the keys. An empty event of the
        // mouse, which moves nothing, makes this process the last one.
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            return;
        }
        // The other way is to join the input queue of the app in front for a moment.
        let fg = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        if fg != 0 && fg != me {
            let _ = AttachThreadInput(fg, me, true);
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
            let _ = AttachThreadInput(fg, me, false);
        }
    }
}

fn system_dark() -> bool {
    unsafe {
        let mut v = 0u32;
        let mut n = 4u32;
        let ok = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut n),
        );
        ok.is_ok() && v == 0
    }
}

pub fn refresh_theme() {
    let d = match crate::settings::get().theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => system_dark(),
    };
    theme::set_dark(d);
    theme::set_accent(accent());
}

/// The accent color of the user. Test runs use the standard color of Windows.
fn accent() -> Option<theme::Palette> {
    if crate::testing::headless() {
        return None;
    }
    unsafe {
        let mut v = [0u8; 32];
        let mut n = v.len() as u32;
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
        let r = RegGetValueW(HKEY_CURRENT_USER, key, w!("AccentPalette"), RRF_RT_REG_BINARY, None, Some(v.as_mut_ptr() as _), Some(&mut n));
        r.is_ok().then(|| theme::palette(&v[..n as usize])).flatten()
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GLINT_DATA_DIR") {
        return PathBuf::from(d);
    }
    // The unit tests do not use the data of the user.
    if cfg!(test) {
        return std::env::temp_dir().join("GlintUnitTests");
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Glint")
}

pub fn write_log(s: &str) {
    use std::io::Write;
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("glint.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::rename(&p, dir.join("glint.old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let t = crate::util::local_time();
        let _ = writeln!(f, "{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}] {s}", t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, std::process::id());
    }
}

#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { $crate::app::write_log(&format!($($a)*)) };
}
