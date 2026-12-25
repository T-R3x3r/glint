//! Installation for the current user. The program file installs itself, thus no separate
//! installer and no administrator rights are necessary.

use crate::lang::tr;
use crate::{app, ipc, settings, util};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::*;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glint";
const CLASSES: &str = r"Software\Classes";

pub fn target() -> PathBuf {
    if sandboxed() {
        return app::data_dir().join("Programs").join("Glint").join("glint.exe");
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("Programs").join("Glint").join("glint.exe")
}
fn shortcut() -> PathBuf {
    util::known_folder(util::Folder::Programs).join("Glint.lnk")
}
pub fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|e| e == target())
}

/// True when the app uses its own data folder. It must not change the system then.
pub fn sandboxed() -> bool {
    std::env::var_os("GLINT_DATA_DIR").is_some()
}

fn set(key: &str, name: &str, value: &str) {
    let data: Vec<u8> = value.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect();
    write(key, name, REG_SZ, &data);
}
fn set_num(key: &str, name: &str, value: u32) {
    write(key, name, REG_DWORD, &value.to_le_bytes());
}
fn write(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    if sandboxed() {
        return;
    }
    unsafe {
        let r = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr() as _),
            data.len() as u32,
        );
        if r.is_err() {
            crate::log!("registry {key}\\{name}: {r:?}");
        }
    }
}
fn read(key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n))
    };
    r.is_ok().then(|| String::from_utf16_lossy(&b[..n as usize / 2]).trim_end_matches('\0').to_string())
}
fn remove_tree(key: &str) {
    if sandboxed() {
        return;
    }
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

/// Adds or removes the start at logon.
pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().unwrap_or_else(|_| target());
            set(RUN, "Glint", &format!("\"{}\" --agent", exe.display()));
        } else if !sandboxed() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN), w!("Glint"));
        }
    }
}

/// The program file that starts at logon.
fn autostart_file() -> Option<PathBuf> {
    let command = read(RUN, "Glint").filter(|_| !sandboxed())?;
    command.strip_prefix('"')?.split_once('"').map(|(file, _)| PathBuf::from(file))
}

/// Lets the PrintScreen key reach this app. Windows normally opens its own tool.
pub fn take_print_screen() {
    set_num(r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled", 0);
}
fn return_print_screen() {
    set_num(r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled", 1);
}
pub fn print_screen_free() -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Keyboard"),
            w!("PrintScreenKeyForSnippingEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut n),
        );
        r.is_ok() && v == 0
    }
}

fn register(exe: &Path) {
    let e = exe.display().to_string();
    let open = format!("\"{e}\" \"%1\"");
    // The URL scheme glint://
    set(&format!(r"{CLASSES}\glint"), "", "URL:Glint");
    set(&format!(r"{CLASSES}\glint"), "URL Protocol", "");
    set(&format!(r"{CLASSES}\glint\shell\open\command"), "", &open);
    // Editable projects.
    set(&format!(r"{CLASSES}\.glint"), "", "Glint.Project");
    set(&format!(r"{CLASSES}\Glint.Project"), "", "Glint Project");
    set(&format!(r"{CLASSES}\Glint.Project\DefaultIcon"), "", &format!("{e},0"));
    set(&format!(r"{CLASSES}\Glint.Project\shell\open\command"), "", &open);
    // The entry in the "Open with" list of images and videos.
    let apps = format!(r"{CLASSES}\Applications\glint.exe");
    set(&apps, "FriendlyAppName", "Glint");
    set(&format!(r"{apps}\shell\open\command"), "", &open);
    for t in [".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".heic", ".mp4", ".mov"] {
        set(&format!(r"{apps}\SupportedTypes"), t, "");
    }
    // The entry in the list of installed apps.
    set(UNINSTALL, "DisplayName", "Glint");
    set(UNINSTALL, "DisplayIcon", &e);
    set(UNINSTALL, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    set(UNINSTALL, "Publisher", "Glint");
    set(UNINSTALL, "InstallLocation", &exe.parent().unwrap_or(exe).display().to_string());
    set(UNINSTALL, "UninstallString", &format!("\"{e}\" --uninstall"));
    set(UNINSTALL, "QuietUninstallString", &format!("\"{e}\" --uninstall --quiet"));
    set_num(UNINSTALL, "NoModify", 1);
    set_num(UNINSTALL, "NoRepair", 1);
    let kb = std::fs::metadata(exe).map_or(0, |m| m.len() / 1024) as u32;
    set_num(UNINSTALL, "EstimatedSize", kb);
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

fn create_shortcut(exe: &Path) -> Result<()> {
    if sandboxed() {
        return Ok(());
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL)?;
        l.SetPath(&HSTRING::from(exe.as_os_str()))?;
        l.SetDescription(&HSTRING::from(tr("Screenshots and screen recording")))?;
        let f: IPersistFile = l.cast()?;
        f.Save(&HSTRING::from(shortcut().as_os_str()), true)
    }
}

/// Stops the running app and waits until its files are free.
fn stop_running() {
    // The changes in open editors go to the history without a question.
    ipc::to_running_worker("quit?ask=0");
    ipc::to_agent("quit?ask=0");
    for _ in 0..40 {
        if !ipc::agent_running() && !ipc::worker_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(150));
}

/// Copies the program file. The graphics driver can need many seconds to end the old program, and
/// Windows does not replace the file of a running program. But the file can get another name.
fn replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst.parent().unwrap())?;
    let old = old_file(dst);
    let mut last = Ok(());
    for _ in 0..20 {
        last = std::fs::copy(src, dst).map(|_| ());
        if last.is_ok() {
            break;
        }
        let _ = std::fs::remove_file(&old);
        if std::fs::rename(dst, &old).is_err() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if last.is_err() && !dst.exists() {
        let _ = std::fs::rename(&old, dst);
    }
    last
}
fn old_file(dst: &Path) -> PathBuf {
    dst.with_file_name("glint-old.exe")
}

type Version = (u16, u16, u16);

fn own_version() -> Version {
    let mut n = env!("CARGO_PKG_VERSION").split('.').map(|p| p.parse().unwrap_or(0));
    let mut next = || n.next().unwrap_or(0);
    (next(), next(), next())
}
/// The version in the properties of a program file.
fn version_of(file: &Path) -> Option<Version> {
    let name = HSTRING::from(file.as_os_str());
    unsafe {
        let mut data = vec![0u8; GetFileVersionInfoSizeW(&name, None) as usize];
        GetFileVersionInfoW(&name, None, data.len() as u32, data.as_mut_ptr() as _).ok()?;
        let (mut info, mut n) = (std::ptr::null_mut(), 0);
        if !VerQueryValueW(data.as_ptr() as _, w!("\\"), &mut info, &mut n).as_bool() || (n as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let v = (info as *const VS_FIXEDFILEINFO).read_unaligned();
        Some(((v.dwFileVersionMS >> 16) as u16, v.dwFileVersionMS as u16, (v.dwFileVersionLS >> 16) as u16))
    }
}

/// Another program file of Glint: the installed one, the one that runs, or the one that starts at
/// logon.
fn other_copy() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?.canonicalize().ok()?;
    let other = Some(target()).filter(|f| f.is_file()).or_else(ipc::agent_file).or_else(autostart_file)?;
    // The same file can have more than one path.
    (other.canonicalize().ok()? != own).then_some(other)
}

/// Decides what occurs when the user opens this program file and there is another copy of Glint.
/// A newer file offers to replace the copy. For all other files, the copy opens.
/// Returns false if there is no other copy, and this process must become the agent.
pub fn use_other_copy() -> bool {
    let Some(other) = other_copy() else { return false };
    let old = version_of(&other);
    if old.is_some_and(|v| v >= own_version()) {
        ipc::start(&other, &[if ipc::agent_running() { "settings" } else { "--agent" }]);
        return true;
    }
    // A second start of the file does not show a second question.
    let _mutex = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\{}.Update", ipc::agent_class()))) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return true;
    }
    let old = old.map_or("?".into(), |(a, b, c)| format!("{a}.{b}.{c}"));
    let text = trf!("Update Glint to version {0}?\n\nYou have version {1} now. Your settings and your capture history stay.", env!("CARGO_PKG_VERSION"), old);
    if !util::confirm(0, tr("Update Glint"), &text, tr("Update")) {
        return true;
    }
    if !ask_to_quit() {
        util::message(0, tr("Glint could not be updated"), tr("Glint is still running. Finish your work and quit Glint. Then open this file again."));
    } else if other == target() {
        set_up(false);
    } else if let Ok(own) = std::env::current_exe() {
        if autostart_file().is_some() {
            set_autostart(true);
        }
        ipc::start(&own, &["--agent"]);
        ipc::start(&own, &["ready"]);
    }
    true
}
/// Ends the running app in the same way as its menu. Open editors ask about their changes, and an
/// export or an upload continues. Returns false if the app still runs after two minutes.
fn ask_to_quit() -> bool {
    if !ipc::to_agent("quit") {
        ipc::to_running_worker("quit");
    }
    (0..1200).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        !ipc::agent_running() && !ipc::worker_running()
    })
}

pub fn install(quiet: bool) {
    stop_running();
    set_up(quiet);
}
/// Copies this program file to its folder, registers it and starts it.
fn set_up(quiet: bool) {
    let Ok(src) = std::env::current_exe() else { return };
    let dst = target();
    if src != dst {
        if let Err(e) = replace(&src, &dst) {
            crate::log!("installation: {e}");
            if !quiet {
                util::message(0, tr("Glint could not be installed"), &e.to_string());
            }
            std::process::exit(1);
        }
    }
    register(&dst);
    if let Err(e) = create_shortcut(&dst) {
        crate::log!("shortcut: {e}");
    }
    if settings::get().launch_at_login {
        set(RUN, "Glint", &format!("\"{}\" --agent", dst.display()));
    }
    ipc::start(&dst, &["--agent"]);
    if !quiet {
        ipc::start(&dst, &["ready"]);
    }
    let old = old_file(&dst);
    for _ in 0..150 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn uninstall(quiet: bool) {
    if !quiet && !util::confirm(
        0,
        tr("Uninstall Glint"),
        tr("Remove Glint from this computer?\n\nYour capture history and settings are also deleted. Files that you saved in other folders stay."),
        tr("Uninstall"),
    ) {
        return;
    }
    stop_running();
    set_autostart(false);
    if print_screen_free() {
        return_print_screen();
    }
    remove_tree(&format!(r"{CLASSES}\glint"));
    remove_tree(&format!(r"{CLASSES}\.glint"));
    remove_tree(&format!(r"{CLASSES}\Glint.Project"));
    remove_tree(&format!(r"{CLASSES}\Applications\glint.exe"));
    remove_tree(UNINSTALL);
    if !sandboxed() {
        let _ = std::fs::remove_file(shortcut());
    }
    let _ = std::fs::remove_dir_all(app::data_dir());
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    let _ = remove_later(target().parent().unwrap()).spawn();
}
/// A running program cannot delete its own file, and the worker can need some seconds to end. The
/// command shell deletes the folder as soon as this is possible, and stops after a minute.
fn remove_later(dir: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let d = dir.display();
    let mut c = std::process::Command::new("cmd");
    c.raw_arg(format!("/d /c for /l %i in (1,1,60) do (ping -n 2 127.0.0.1 >nul & rmdir /s /q \"{d}\" 2>nul & if not exist \"{d}\" exit)"));
    c.creation_flags(0x0800_0000).current_dir(std::env::temp_dir());
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_of_a_program_file_is_known() {
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(version_of(&windows.join("System32\\sort.exe")).is_some_and(|v| v.0 >= 10));
        assert_eq!(version_of(Path::new("Cargo.toml")), None);
        assert_eq!(version_of(Path::new("no-such-file.exe")), None);
        assert!((2, 10, 0) > (2, 9, 9) && own_version() > (2, 2, 0));
    }

    #[test]
    fn the_file_of_a_running_program_is_replaced() {
        let dir = std::env::temp_dir().join(format!("glint-install-{}", std::process::id()));
        let (src, dst) = (dir.join("new.exe"), dir.join("app").join("glint.exe"));
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::write(&src, "new").unwrap();
        // A program of Windows that runs until its input ends.
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        std::fs::copy(windows.join("System32\\sort.exe"), &dst).unwrap();
        let mut run = std::process::Command::new(&dst).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        assert!(std::fs::copy(&src, &dst).is_err());
        replace(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"new");
        assert!(run.try_wait().unwrap().is_none());
        drop(run.stdin.take());
        run.wait().unwrap();
        std::fs::remove_file(old_file(&dst)).unwrap();
        // The folder goes away after the end of the program.
        std::fs::copy(windows.join("System32\\sort.exe"), &dst).unwrap();
        let mut run = std::process::Command::new(&dst).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut shell = remove_later(dst.parent().unwrap()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(2500));
        assert!(dst.exists() && shell.try_wait().unwrap().is_none());
        drop(run.stdin.take());
        run.wait().unwrap();
        shell.wait().unwrap();
        assert!(!dst.parent().unwrap().exists());
        // Without a running program, no second file stays.
        replace(&src, &dst).unwrap();
        assert!(!old_file(&dst).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
