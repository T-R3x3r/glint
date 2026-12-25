//! Small system helpers: folders, time, file names, sounds and shell actions.

use crate::lang::{self, en, tr};
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Folder {
    Pictures,
    Programs,
}

pub fn known_folder(f: Folder) -> PathBuf {
    let id = match f {
        Folder::Pictures => FOLDERID_Pictures,
        Folder::Programs => FOLDERID_Programs,
    };
    unsafe {
        match SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                PathBuf::from(s)
            }
            Err(_) => std::env::temp_dir(),
        }
    }
}

pub fn local_time() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

/// Prepares a background thread for COM and WinRT calls.
pub fn com_thread() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A random number for ids and file names. It is not for security purposes.
pub fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(unix_ms());
    h.finish()
}

const TEMP: &str = "glint-tmp-";

/// The path of a new temporary file. The name contains the number of the process.
pub fn temp_file(ext: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{TEMP}{:x}-{:x}.{ext}", std::process::id(), random()))
}

/// Removes the temporary files of processes that do not run any more. At the end of this
/// process, its own files are also removed. Returns `false` when a file is still in use.
pub fn clean_temp(own: bool) -> bool {
    let mut clean = true;
    for f in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let owner = name.strip_prefix(TEMP).and_then(|n| u32::from_str_radix(n.split('-').next()?, 16).ok());
        let Some(pid) = owner else { continue };
        let old = if pid == std::process::id() { own } else { !process_runs(pid) };
        if old {
            clean &= std::fs::remove_file(f.path()).is_ok();
        }
    }
    clean
}

fn process_runs(pid: u32) -> bool {
    use windows::Win32::System::Threading::*;
    unsafe {
        // A process that cannot be opened for this user can still exist.
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return GetLastError() == ERROR_ACCESS_DENIED };
        let runs = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        runs
    }
}

const MONTHS: [&str; 12] =
    [en("January"), en("February"), en("March"), en("April"), en("May"), en("June"), en("July"), en("August"), en("September"), en("October"), en("November"), en("December")];
const DAYS: [&str; 7] = [en("Sunday"), en("Monday"), en("Tuesday"), en("Wednesday"), en("Thursday"), en("Friday"), en("Saturday")];

/// Expands a file name template such as `Glint %y-%m-%d at %H.%M.%S`.
pub fn expand_name(format: &str, utc: bool, counter: u32, window: &str, app: &str) -> String {
    let t = if utc { unsafe { GetSystemTime() } } else { local_time() };
    let has_ampm = format.contains("%p");
    let hour = if has_ampm { (t.wHour + 11) % 12 + 1 } else { t.wHour };
    let mut out = String::new();
    let mut it = format.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('y') => out += &t.wYear.to_string(),
            Some('m') => out += &format!("{:02}", t.wMonth),
            Some('n') => out += tr(MONTHS[(t.wMonth as usize + 11) % 12]),
            Some('d') => out += &format!("{:02}", t.wDay),
            Some('w') => out += tr(DAYS[t.wDayOfWeek as usize % 7]),
            Some('H') => out += &format!("{hour:02}"),
            Some('M') => out += &format!("{:02}", t.wMinute),
            Some('S') => out += &format!("{:02}", t.wSecond),
            Some('p') => out += if t.wHour < 12 { "AM" } else { "PM" },
            Some('r') => out += &format!("{:06x}", random() & 0xffffff),
            Some('i') => out += &counter.to_string(),
            Some('t') => out += window,
            Some('a') => out += app,
            Some(o) => {
                out.push('%');
                out.push(o);
            }
            None => out.push('%'),
        }
    }
    let clean = clean_name(&out);
    if clean.is_empty() {
        "Glint".into()
    } else {
        clean
    }
}

/// Removes characters that Windows does not permit in file names.
pub fn clean_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '-' } else { c }).collect();
    t.trim().trim_end_matches('.').chars().take(140).collect()
}

/// Adds a number to the file name if the file already exists.
pub fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|q| !q.exists()).unwrap()
}

/// Writes a complete file or keeps the old one. A full disk must not destroy the old content.
pub fn write_file(p: &Path, data: &[u8]) -> Result<(), String> {
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{:x}-tmp", random()));
    let tmp = p.with_file_name(name);
    let r = std::fs::write(&tmp, data).and_then(|_| {
        std::fs::rename(&tmp, p).or_else(|e| {
            // Some programs permit changes of a file that they show, but no replacement. The
            // disk has enough space for the data here.
            if !p.is_file() {
                return Err(e);
            }
            std::fs::remove_file(&tmp)?;
            std::fs::write(p, data)
        })
    });
    r.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn open_path(p: &Path) {
    shell(&native(p), None);
}
/// The path with the separators of Windows. The shell refuses all others.
pub fn native(p: &Path) -> HSTRING {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let u: Vec<u16> = p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).collect();
    HSTRING::from(std::ffi::OsString::from_wide(&u))
}
pub fn open_url(u: &str) {
    shell(&HSTRING::from(u), None);
}
fn shell(what: &HSTRING, args: Option<&HSTRING>) {
    if crate::testing::headless() {
        return crate::log!("test: open {what}");
    }
    unsafe {
        let a = args.map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr()));
        ShellExecuteW(None, w!("open"), what, a, None, SW_SHOWNORMAL);
    }
}

/// Shows the system dialog that lists the apps for a file type.
pub fn open_with(p: &Path) {
    let f = native(p);
    let info = OPENASINFO { pcszFile: PCWSTR(f.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_HIDE_REGISTRATION };
    unsafe {
        let _ = SHOpenWithDialog(None, &info);
    }
}
/// The state of the Alt key at this moment, also while another app has the focus.
pub fn alt_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 }
}

/// Opens the print dialog of Windows for an image. A long picture, for example from a
/// scrolling capture, can be divided into pages.
pub fn print(p: &Path) {
    let one = || unsafe {
        ShellExecuteW(None, w!("print"), &native(p), None, None, SW_SHOWNORMAL);
    };
    let Ok(img) = crate::files::load(p) else { return one() };
    // The page has the ratio of A4 and an overlap of some lines, so that no text is lost.
    let page = (img.w as f32 * std::f32::consts::SQRT_2) as u32;
    let text = tr("This picture is longer than a page.\n\nDivide it into more than one page?");
    if img.h as f32 <= page as f32 * 1.4 || !confirm(0, tr("Print"), text, tr("Divide")) {
        return one();
    }
    let dir = crate::app::data_dir().join("Temp").join("Print");
    let _ = std::fs::remove_dir_all(&dir);
    let step = page - page / 40;
    let mut files = vec![];
    let mut y = 0;
    while y < img.h && files.len() < 200 {
        let part = img.crop(crate::gfx::rect(0.0, y as f32, img.w as f32, page.min(img.h - y) as f32));
        let f = dir.join(format!("Page {:03}.png", files.len() + 1));
        if crate::files::save(&part, &f).is_err() {
            return one();
        }
        files.push(f);
        if y + page >= img.h {
            break;
        }
        y += step;
    }
    if let Err(e) = shell_verb(&files, windows::core::s!("print")) {
        crate::log!("print: {e}");
        one();
    }
}

/// Runs a command of the Explorer context menu for a group of files in one folder.
fn shell_verb(files: &[PathBuf], verb: windows::core::PCSTR) -> windows::core::Result<()> {
    unsafe {
        let pidls: Vec<_> = files.iter().map(|f| ILCreateFromPathW(&native(f))).filter(|p| !p.is_null()).collect();
        let refs: Vec<*const Common::ITEMIDLIST> = pidls.iter().map(|p| *p as *const _).collect();
        let r = (|| {
            let list = SHCreateShellItemArrayFromIDLists(&refs)?;
            let menu: IContextMenu = list.BindToHandler(None, &BHID_SFUIObject)?;
            let m = CreatePopupMenu()?;
            let r = menu.QueryContextMenu(m, 0, 1, 0x7fff, CMF_NORMAL).ok().and_then(|_| {
                let i = CMINVOKECOMMANDINFO {
                    cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                    lpVerb: verb,
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                menu.InvokeCommand(&i)
            });
            let _ = DestroyMenu(m);
            r
        })();
        for p in pidls {
            ILFree(Some(p));
        }
        r
    }
}

/// Moves a file into the recycle bin.
pub fn recycle(p: &Path) {
    unsafe {
        let run = || -> windows::core::Result<()> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI)?;
            let item: IShellItem = SHCreateItemFromParsingName(&native(p), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()
        };
        if let Err(e) = run() {
            crate::log!("recycle bin: {e}");
        }
    }
}

/// Changes an error text of Windows into a text for the user: without codes, and with plain
/// words for frequent cases.
pub fn plain_error(m: &str) -> String {
    let code = |c: &str| m.contains(c);
    if code("0x88982F50") || code("0x88982F07") || code("0x88982F04") || code("0x88982F61") || code("0x88982F60") {
        return tr("The format is not supported or the file is damaged.").into();
    }
    if code("0x80070070") || code("(os error 112)") {
        return tr("The disk is full.").into();
    }
    if code("0x80070005") || code("(os error 5)") {
        return tr("Windows does not permit access to this file or folder.").into();
    }
    if code("0x80070020") || code("(os error 32)") {
        return tr("Another app uses this file.").into();
    }
    if code("0x80070002") || code("0x80070003") || code("(os error 2)") || code("(os error 3)") {
        return tr("The file or folder does not exist.").into();
    }
    let cut = [" (0x", " (os error"].iter().filter_map(|k| m.rfind(k)).min().unwrap_or(m.len());
    m[..cut].trim().to_string()
}
/// Opens the folder of the file and selects the file.
pub fn reveal(p: &Path) {
    unsafe {
        let pidl = ILCreateFromPathW(&native(p));
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1024.0 * 1024.0 {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{} MB", lang::number(b / 1048576.0, 1))
    } else {
        format!("{} GB", lang::number(b / 1073741824.0, 2))
    }
}
/// Writes a text to the console from which the program was started, or to its redirected output.
pub fn tell(s: &str) {
    use std::io::Write;
    use windows::Win32::System::Console::{AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
    let ready = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_ok_and(|h| !h.is_invalid());
    if ready {
        let _ = std::io::stdout().write_all(s.as_bytes());
    } else if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok() {
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            // The prompt of the console is already in the current line.
            let _ = write!(f, "\n{s}");
        }
    } else {
        message(0, "Glint", s);
    }
}

pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
pub fn ago(ms: u64) -> String {
    let d = unix_ms().saturating_sub(ms) / 1000;
    match d {
        0..=59 => tr("Just now").into(),
        60..=3599 => trf!("{0} min ago", d / 60),
        3600..=86399 => trf!("{0} h ago", d / 3600),
        _ => trf!("{0} d ago", d / 86400),
    }
}

// --- Sounds ---

#[derive(Clone, Copy)]
pub enum Sound {
    Shutter,
    Start,
    Stop,
    Done,
    Tick,
}

/// Plays a short synthesized sound. The samples are generated, thus no audio files are needed.
pub fn play(s: Sound) {
    if !crate::settings::get().sounds || crate::testing::headless() {
        return;
    }
    std::thread::spawn(move || {
        let wav = synth(s, &crate::settings::get().shutter);
        unsafe {
            use windows::Win32::Media::Audio::*;
            let _ = PlaySoundW(PCWSTR(wav.as_ptr() as _), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
        }
    });
}

fn synth(s: Sound, kind: &str) -> Vec<u8> {
    const SR: f32 = 44100.0;
    let len = (match s {
        Sound::Shutter => 0.16,
        Sound::Start | Sound::Stop => 0.24,
        Sound::Done => 0.34,
        Sound::Tick => 0.06,
    } * SR) as usize;
    let mut seed = 0x1234_5678u32;
    let mut lp = 0.0f32;
    let samples: Vec<i16> = (0..len)
        .map(|i| {
            let t = i as f32 / SR;
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let tone = |f: f32, at: f32, decay: f32| {
                let u = t - at;
                if u < 0.0 {
                    0.0
                } else {
                    (std::f32::consts::TAU * f * u).sin() * (-u * decay).exp() * (u * 900.0).min(1.0)
                }
            };
            let v = match s {
                // The other shutter sounds: a soft pop, a short click and a clear glass tone.
                Sound::Shutter if kind == "pop" => tone(320.0 + 900.0 * (-t * 60.0).exp(), 0.0, 42.0) * 0.34,
                Sound::Shutter if kind == "click" => noise * (-t * 900.0).exp() * 0.5 + tone(2400.0, 0.0, 300.0) * 0.2,
                Sound::Shutter if kind == "glass" => (tone(1568.0, 0.0, 26.0) + 0.6 * tone(2637.0, 0.0, 34.0)) * 0.13,
                Sound::Shutter => {
                    // Two short filtered clicks, like the two curtains of a camera shutter.
                    lp += (noise - lp) * 0.42;
                    let hit = |at: f32, d: f32| if t < at { 0.0 } else { (-(t - at) * d).exp() };
                    lp * (0.55 * hit(0.0, 190.0) + 0.42 * hit(0.055, 120.0)) + tone(1900.0, 0.0, 260.0) * 0.10
                }
                Sound::Start => tone(660.0, 0.0, 18.0) * 0.16 + tone(990.0, 0.07, 18.0) * 0.16,
                Sound::Stop => tone(990.0, 0.0, 18.0) * 0.16 + tone(660.0, 0.07, 18.0) * 0.16,
                Sound::Tick => tone(1320.0, 0.0, 90.0) * 0.12,
                Sound::Done => tone(784.0, 0.0, 14.0) * 0.13 + tone(1175.0, 0.06, 12.0) * 0.15,
            };
            (v.clamp(-1.0, 1.0) * 32767.0 * 0.8) as i16
        })
        .collect();
    let data: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut w = Vec::with_capacity(44 + data.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&(SR as u32).to_le_bytes());
    w.extend_from_slice(&(SR as u32 * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    w
}

// --- File dialogs ---

pub fn pick_save(owner: isize, name: &str, dir: Option<&Path>, types: &[(&str, &str)]) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        let strs: Vec<(HSTRING, HSTRING)> = types.iter().map(|(a, b)| (HSTRING::from(*a), HSTRING::from(*b))).collect();
        let spec: Vec<COMDLG_FILTERSPEC> =
            strs.iter().map(|(a, b)| COMDLG_FILTERSPEC { pszName: PCWSTR(a.as_ptr()), pszSpec: PCWSTR(b.as_ptr()) }).collect();
        d.SetFileTypes(&spec).ok()?;
        let ext = types.first().map(|t| t.1.trim_start_matches("*.").split(';').next().unwrap_or("").to_string())?;
        d.SetDefaultExtension(&HSTRING::from(ext)).ok()?;
        d.SetFileName(&HSTRING::from(name)).ok()?;
        let o = d.GetOptions().ok()?;
        d.SetOptions(o | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM).ok()?;
        if let Some(dir) = dir {
            let _ = std::fs::create_dir_all(dir);
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(&native(dir), None) {
                let _ = d.SetFolder(&i);
            }
        }
        d.Show(Some(HWND(owner as _))).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok()?;
        CoTaskMemFree(Some(p.0 as _));
        Some(PathBuf::from(s))
    }
}

pub fn pick_open(owner: isize, folder: bool, types: &[(&'static str, &str)]) -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let run = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let strs: Vec<(HSTRING, HSTRING)> = types.iter().map(|(a, b)| (HSTRING::from(tr(a)), HSTRING::from(*b))).collect();
            let spec: Vec<COMDLG_FILTERSPEC> =
                strs.iter().map(|(a, b)| COMDLG_FILTERSPEC { pszName: PCWSTR(a.as_ptr()), pszSpec: PCWSTR(b.as_ptr()) }).collect();
            let mut o = d.GetOptions()? | FOS_FORCEFILESYSTEM;
            if folder {
                o |= FOS_PICKFOLDERS;
            } else {
                o |= FOS_ALLOWMULTISELECT;
                d.SetFileTypes(&spec)?;
            }
            d.SetOptions(o)?;
            d.Show(Some(HWND(owner as _)))?;
            let r = d.GetResults()?;
            let mut v = vec![];
            for i in 0..r.GetCount()? {
                let p = r.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                if let Ok(s) = p.to_string() {
                    v.push(PathBuf::from(s));
                }
                CoTaskMemFree(Some(p.0 as _));
            }
            Ok(v)
        }
    };
    run().unwrap_or_default()
}

pub const IMAGE_TYPES: (&str, &str) = (en("Images"), "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.glint");
pub const MEDIA_TYPES: (&str, &str) =
    (en("Images and videos"), "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.glint;*.mp4;*.mov;*.m4v;*.wmv;*.mkv");

pub fn is_video(p: &Path) -> bool {
    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    matches!(e.as_str(), "mp4" | "mov" | "m4v" | "wmv" | "mkv" | "avi" | "webm")
}

/// The program file of the process that has the window.
pub fn window_file(h: HWND) -> Option<PathBuf> {
    use windows::Win32::System::Threading::*;
    use windows::core::PWSTR;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        ok.ok().map(|_| PathBuf::from(String::from_utf16_lossy(&b[..n as usize])))
    }
}

pub fn message(owner: isize, title: &str, text: &str) {
    dialog(owner, title, "", text, &[(IDOK, tr("OK"))]);
}
/// Asks a question. The first paragraph is the heading, and `yes` is the name of the action.
pub fn confirm(owner: isize, title: &str, text: &str, yes: &str) -> bool {
    let (head, more) = text.split_once("\n\n").unwrap_or((text, ""));
    dialog(owner, title, head, more, &[(IDOK, yes), (IDCANCEL, tr("Cancel"))]) == IDOK.0
}
unsafe fn app_icon(size: windows::Win32::UI::Controls::_LI_METRIC) -> windows::core::Result<HICON> {
    let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
    // The icon has the number 1 in the resources of the program.
    windows::Win32::UI::Controls::LoadIconMetric(Some(inst.into()), PCWSTR(1 as _), size)
}
/// Sets the icons for the title bar and for the taskbar when a dialog opens.
unsafe extern "system" fn title_icon(h: HWND, msg: windows::Win32::UI::Controls::TASKDIALOG_NOTIFICATIONS, _: WPARAM, _: LPARAM, _: isize) -> windows::core::HRESULT {
    use windows::Win32::UI::Controls::*;
    if msg == TDN_CREATED {
        for (kind, size) in [(ICON_SMALL, LIM_SMALL), (ICON_BIG, LIM_LARGE)] {
            if let Ok(i) = app_icon(size) {
                SendMessageW(h, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(i.0 as isize)));
            }
        }
    }
    S_OK
}
/// Shows a dialog of Windows with buttons in the language of the app.
fn dialog(owner: isize, title: &str, head: &str, text: &str, buttons: &[(MESSAGEBOX_RESULT, &str)]) -> i32 {
    use windows::Win32::UI::Controls::*;
    if let Some(yes) = crate::testing::answer(title, &format!("{head} {text}")) {
        return if yes { buttons[0].0 .0 } else { 0 };
    }
    let strs: Vec<HSTRING> = buttons.iter().map(|b| HSTRING::from(b.1)).collect();
    let list: Vec<TASKDIALOG_BUTTON> =
        buttons.iter().zip(&strs).map(|(b, s)| TASKDIALOG_BUTTON { nButtonID: b.0 .0, pszButtonText: PCWSTR(s.as_ptr()) }).collect();
    let (title, head, text) = (HSTRING::from(title), HSTRING::from(head), HSTRING::from(text));
    let mut flags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW | TDF_SIZE_TO_CONTENT;
    // A dialog without a window of the app shows the icon of the app.
    let icon = if owner == 0 { unsafe { app_icon(LIM_LARGE) }.ok() } else { None };
    if icon.is_some() {
        flags |= TDF_USE_HICON_MAIN;
    }
    let c = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: HWND(owner as _),
        dwFlags: flags,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(head.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: list.len() as u32,
        pButtons: list.as_ptr(),
        nDefaultButton: buttons[0].0 .0,
        Anonymous1: TASKDIALOGCONFIG_0 { hMainIcon: icon.unwrap_or_default() },
        pfCallback: if owner == 0 { Some(title_icon) } else { None },
        ..Default::default()
    };
    let mut pick = 0;
    let r = unsafe { TaskDialogIndirect(&c, Some(&mut pick), None, None) };
    if let Err(e) = r {
        crate::log!("dialog: {e}");
    }
    pick
}
