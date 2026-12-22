//! Small system helpers: folders, time, file names, sounds and shell actions.

use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Folder {
    Pictures,
    Desktop,
    Programs,
    LocalPrograms,
}

pub fn known_folder(f: Folder) -> PathBuf {
    let id = match f {
        Folder::Pictures => FOLDERID_Pictures,
        Folder::Desktop => FOLDERID_Desktop,
        Folder::Programs => FOLDERID_Programs,
        Folder::LocalPrograms => FOLDERID_UserProgramFiles,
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

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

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
            Some('n') => out += MONTHS[(t.wMonth as usize + 11) % 12],
            Some('d') => out += &format!("{:02}", t.wDay),
            Some('w') => out += DAYS[t.wDayOfWeek as usize % 7],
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

pub fn open_path(p: &Path) {
    shell(&HSTRING::from(p.as_os_str()), None);
}
pub fn open_url(u: &str) {
    shell(&HSTRING::from(u), None);
}
fn shell(what: &HSTRING, args: Option<&HSTRING>) {
    unsafe {
        let a = args.map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr()));
        ShellExecuteW(None, w!("open"), what, a, None, SW_SHOWNORMAL);
    }
}

/// Opens the folder of the file and selects the file.
/// Shows the system dialog that lists the apps for a file type.
pub fn open_with(p: &Path) {
    let f = HSTRING::from(p.as_os_str());
    let info = OPENASINFO { pcszFile: PCWSTR(f.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_HIDE_REGISTRATION };
    unsafe {
        let _ = SHOpenWithDialog(None, &info);
    }
}
/// Opens the print dialog of Windows for an image.
pub fn print(p: &Path) {
    unsafe {
        ShellExecuteW(None, w!("print"), &HSTRING::from(p.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}
pub fn reveal(p: &Path) {
    unsafe {
        let pidl = ILCreateFromPathW(&HSTRING::from(p.as_os_str()));
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
    }
}

pub fn recycle(p: &Path) {
    unsafe {
        let r = (|| -> windows::core::Result<()> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()
        })();
        if let Err(e) = r {
            crate::log!("recycle: {e}");
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1024.0 * 1024.0 {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1048576.0)
    } else {
        format!("{:.2} GB", b / 1073741824.0)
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
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86399 => format!("{} h ago", d / 3600),
        _ => format!("{} d ago", d / 86400),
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
        let wav = synth(s);
        unsafe {
            use windows::Win32::Media::Audio::*;
            let _ = PlaySoundW(PCWSTR(wav.as_ptr() as _), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT);
        }
    });
}

fn synth(s: Sound) -> Vec<u8> {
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
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None) {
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

pub fn pick_open(owner: isize, folder: bool, types: &[(&str, &str)]) -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    let run = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
            let strs: Vec<(HSTRING, HSTRING)> = types.iter().map(|(a, b)| (HSTRING::from(*a), HSTRING::from(*b))).collect();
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

pub const IMAGE_TYPES: (&str, &str) = ("Images", "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.glint");
pub const MEDIA_TYPES: (&str, &str) =
    ("Images and videos", "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.glint;*.mp4;*.mov;*.m4v;*.wmv;*.mkv");

pub fn is_video(p: &Path) -> bool {
    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    matches!(e.as_str(), "mp4" | "mov" | "m4v" | "wmv" | "mkv" | "avi" | "webm")
}

pub fn message(owner: isize, title: &str, text: &str) {
    unsafe {
        MessageBoxW(Some(HWND(owner as _)), &HSTRING::from(text), &HSTRING::from(title), MB_OK | MB_ICONINFORMATION);
    }
}
pub fn confirm(owner: isize, title: &str, text: &str) -> bool {
    unsafe {
        MessageBoxW(Some(HWND(owner as _)), &HSTRING::from(text), &HSTRING::from(title), MB_OKCANCEL | MB_ICONQUESTION) == IDOK
    }
}
