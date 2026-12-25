//! Text commands between the agent, the worker and the command line.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_COPYDATA_MSG: u32 = WM_COPYDATA;
const MAGIC: usize = 0x474c_4e54;

fn suffix() -> String {
    // Test runs use their own data folder. They must not talk to the installed app.
    match std::env::var("GLINT_DATA_DIR") {
        Ok(d) => format!(".{:x}", crate::ui::id(&d)),
        Err(_) => String::new(),
    }
}
pub fn agent_class() -> String {
    format!("GlintAgent{}", suffix())
}
pub fn worker_class() -> String {
    format!("GlintWorker{}", suffix())
}

fn find(class: &str) -> Option<HWND> {
    let name = HSTRING::from(class);
    let ok = |h: windows::core::Result<HWND>| h.ok().filter(|h| !h.is_invalid());
    unsafe {
        ok(FindWindowExW(Some(HWND_MESSAGE), None, &name, PCWSTR::null())).or_else(|| ok(FindWindowW(&name, PCWSTR::null())))
    }
}

/// The hidden window of this process.
pub fn hub() -> HWND {
    HWND(crate::app::hub_handle() as _)
}

pub fn send(h: HWND, cmd: &str) -> bool {
    let c = COPYDATASTRUCT { dwData: MAGIC, cbData: cmd.len() as u32, lpData: cmd.as_ptr() as _ };
    let mut out = 0usize;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut out)).0 != 0
            && out == 1
    }
}

pub fn read(lp: LPARAM) -> Option<String> {
    unsafe {
        let c = (lp.0 as *const COPYDATASTRUCT).as_ref()?;
        if c.dwData != MAGIC || c.cbData > 1 << 20 {
            return None;
        }
        let b = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
        String::from_utf8(b.to_vec()).ok()
    }
}

pub fn agent_running() -> bool {
    find(&agent_class()).is_some()
}
/// The program file of the agent that runs.
pub fn agent_file() -> Option<PathBuf> {
    crate::util::window_file(find(&agent_class())?)
}
pub fn worker_running() -> bool {
    find(&worker_class()).is_some()
}
/// Gives a command to a worker that runs already.
pub fn to_running_worker(cmd: &str) -> bool {
    find(&worker_class()).is_some_and(|h| send(h, cmd))
}
pub fn to_agent(cmd: &str) -> bool {
    find(&agent_class()).is_some_and(|h| send(h, cmd))
}

/// Sends a command to the worker. Starts the worker if it does not run.
pub fn to_worker(cmd: &str) {
    let stamped = crate::testing::enabled().then(|| crate::testing::stamp(cmd));
    let cmd = stamped.as_deref().unwrap_or(cmd);
    if to_running_worker(cmd) {
        return;
    }
    spawn(&["--worker", cmd]);
}

/// Starts this program file.
pub fn spawn(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        start(&exe, args);
    }
}
pub fn start(exe: &Path, args: &[&str]) {
    // A script that reads the output of this process must not wait for the new one.
    for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            if let Ok(h) = GetStdHandle(h) {
                let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
            }
        }
    }
    let none = Stdio::null;
    if let Err(e) = Command::new(exe).args(args).stdin(none()).stdout(none()).stderr(none()).spawn() {
        crate::log!("process start failed: {e}");
    }
}
