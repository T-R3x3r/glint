//! Still capture of the screen, of single windows and of the mouse pointer.

mod hdr;
pub mod stream;

use crate::gfx::*;
use windows::core::{Result, BOOL, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// A memory bitmap that GDI can draw into.
pub struct Dib {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Result<Dib> {
        unsafe {
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let old = SelectObject(dc, bmp.into());
            Ok(Dib { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }
    /// Gives the bitmap to the caller, who must delete it.
    pub fn take_bitmap(&mut self) -> HBITMAP {
        unsafe {
            SelectObject(self.dc, self.old);
        }
        std::mem::take(&mut self.bmp)
    }
    pub fn bytes(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize)
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            if !self.bmp.is_invalid() {
                let _ = DeleteObject(self.bmp.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Copies a part of the virtual screen. Windows that are excluded from capture do not appear.
pub fn screen(r: Rect, with_cursor: bool) -> Result<Image> {
    let r = r.round();
    if let Some(f) = crate::testing::fake() {
        return Ok(f.img.crop(r));
    }
    let (w, h) = ((r.w() as i32).max(1), (r.h() as i32).max(1));
    let mut d = Dib::new(w, h)?;
    unsafe {
        // The pointer comes first, because a slow copy gives it time to change.
        let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        let pointer = with_cursor && GetCursorInfo(&mut ci).is_ok() && ci.flags == CURSOR_SHOWING;
        let src = GetDC(None);
        let ok = BitBlt(d.dc, 0, 0, w, h, Some(src), r.l as i32, r.t as i32, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, src);
        ok?;
        for m in crate::ui::window::monitors().iter().filter(|m| m.rect.intersects(&r) && hdr::white(m.handle).is_some()) {
            if let Some(i) = hdr::still(m.handle) {
                copy_part(d.bytes(), &r, &i, &m.rect);
            }
        }
        if pointer {
            let hot = hotspot(ci.hCursor).unwrap_or((0, 0));
            let (x, y) = (ci.ptScreenPos.x - r.l as i32 - hot.0, ci.ptScreenPos.y - r.t as i32 - hot.1);
            let _ = DrawIconEx(d.dc, x, y, ci.hCursor.into(), 0, 0, 0, None, DI_NORMAL);
        }
    }
    let mut px = d.bytes().to_vec();
    for p in px.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    Ok(Image::new(w as u32, h as u32, px))
}

/// Copies the picture of a screen at `at` into the pixels of the area `r`.
fn copy_part(px: &mut [u8], r: &Rect, img: &Image, at: &Rect) {
    let part = r.intersect(at).intersect(&rect(at.l, at.t, img.w as f32, img.h as f32));
    let n = part.w().max(0.0) as usize * 4;
    for y in 0..part.h().max(0.0) as usize {
        let to = ((part.t - r.t) as usize + y) * r.w() as usize * 4 + (part.l - r.l) as usize * 4;
        let from = (part.l - at.l) as usize * 4;
        let row = img.row((part.t - at.t) as u32 + y as u32);
        px[to..to + n].copy_from_slice(&row[from..from + n]);
    }
}

fn hotspot(c: HCURSOR) -> Option<(i32, i32)> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(c.into(), &mut ii).ok()?;
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DeleteObject(ii.hbmColor.into());
        Some((ii.xHotspot as i32, ii.yHotspot as i32))
    }
}

/// The picture of a mouse pointer and its hot spot.
pub fn cursor_image(c: HCURSOR) -> Option<(Image, Pt)> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(c.into(), &mut ii).ok()?;
        let mut bm = BITMAP::default();
        let mono = ii.hbmColor.is_invalid();
        let src = if mono { ii.hbmMask } else { ii.hbmColor };
        GetObjectW(src.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
        let (w, h) = (bm.bmWidth, if mono { bm.bmHeight / 2 } else { bm.bmHeight });
        let _ = DeleteObject(ii.hbmMask.into());
        let _ = DeleteObject(ii.hbmColor.into());
        if w <= 0 || h <= 0 || w > 512 || h > 512 {
            return None;
        }
        // Drawing on black and on white gives the alpha value, also for old mask cursors.
        let render = |bg: u32| -> Option<Vec<u8>> {
            let mut d = Dib::new(w, h).ok()?;
            for p in d.bytes().as_chunks_mut::<4>().0 {
                p.copy_from_slice(&bg.to_le_bytes());
            }
            DrawIconEx(d.dc, 0, 0, c.into(), w, h, 0, None, DI_NORMAL).ok()?;
            Some(d.bytes().to_vec())
        };
        let (black, white) = (render(0)?, render(0x00ffffff)?);
        let mut px = Vec::with_capacity(black.len());
        for (b, w) in black.as_chunks::<4>().0.iter().zip(white.as_chunks::<4>().0) {
            // Inverted pixels are brighter on black than on white. They become solid black.
            if b[1] > w[1] {
                px.extend_from_slice(&[0, 0, 0, 255]);
                continue;
            }
            let a = 255 - (w[1] - b[1]);
            px.extend_from_slice(&[b[0].min(a), b[1].min(a), b[2].min(a), a]);
        }
        Some((Image::new(w as u32, h as u32, px), pt(ii.xHotspot as f32, ii.yHotspot as f32)))
    }
}

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub hwnd: isize,
    /// The visible frame in screen pixels.
    pub rect: Rect,
    pub title: String,
    pub app: String,
    /// No other window covers a part of it. A copy of the screen then has the complete window.
    pub clear: bool,
}

/// The visible frame of a window, without the invisible resize borders.
pub fn window_rect(h: HWND) -> Rect {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    Rect { l: r.left as f32, t: r.top as f32, r: r.right as f32, b: r.bottom as f32 }
}

pub fn window_title(h: HWND) -> String {
    unsafe {
        let mut b = [0u16; 256];
        let n = GetWindowTextW(h, &mut b) as usize;
        String::from_utf16_lossy(&b[..n])
    }
}

pub fn window_app(h: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 512];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        if ok.is_err() {
            return String::new();
        }
        let s = String::from_utf16_lossy(&b[..n as usize]);
        std::path::Path::new(&s).file_stem().unwrap_or_default().to_string_lossy().to_string()
    }
}

/// All visible application windows from the top to the bottom of the stack.
pub fn windows() -> Vec<WindowInfo> {
    if let Some(f) = crate::testing::fake() {
        return f.windows.clone();
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<HWND>)).push(h);
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    let own = unsafe { GetCurrentProcessId() };
    let mut above: Vec<Rect> = vec![];
    v.into_iter()
        .filter_map(|h| unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return None;
            }
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
            if ex.contains(WS_EX_TRANSPARENT) {
                return None;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 {
                return None;
            }
            let mut aff = 0u32;
            if GetWindowDisplayAffinity(h, &mut aff).is_ok() && aff != 0 {
                return None;
            }
            let rect = window_rect(h);
            // Windows that are side by side can have one common line.
            let clear = !above.iter().any(|r| r.intersects(&rect.inset(2.0)));
            // Overlays of games and graphics drivers cover the screen, but they are transparent.
            if !ex.contains(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) {
                above.push(rect);
            }
            if rect.w() < 24.0 || rect.h() < 24.0 {
                return None;
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls) as usize;
            let cls = String::from_utf16_lossy(&cls[..n]);
            if matches!(cls.as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow") {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let title = window_title(h);
            // Untitled tool windows of other processes are overlays, not useful targets.
            if title.is_empty() && ex.contains(WS_EX_TOOLWINDOW) && cls != "Shell_TrayWnd" && pid != own {
                return None;
            }
            Some(WindowInfo { hwnd: h.0 as isize, rect, title, app: window_app(h), clear })
        })
        .collect()
}

/// Captures one window with its transparent corners, also when other windows cover it.
pub fn window(hwnd: isize) -> Result<Image> {
    let g = gfx();
    let mut out = None;
    let s = stream::Stream::of_window(g, HWND(hwnd as _))?;
    let end = std::time::Instant::now() + std::time::Duration::from_millis(700);
    while std::time::Instant::now() < end {
        if let Some(f) = s.next() {
            out = Some(stream::read_texture(g, &f.texture, f.w, f.h)?);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    drop(s);
    let img = out.ok_or_else(windows::core::Error::empty)?;
    // Some windows deliver an empty first picture. Then the caller uses the screen content.
    if img.px.iter().step_by(97).all(|b| *b == 0) {
        return Err(windows::core::Error::empty());
    }
    Ok(img)
}

/// The desktop wallpaper of the monitor at the given point.
pub fn wallpaper_path(at: Pt) -> Option<std::path::PathBuf> {
    if let Some(p) = crate::testing::fake_wallpaper() {
        return Some(p);
    }
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let w: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        let n = w.GetMonitorDevicePathCount().ok()?;
        let mut found = None;
        for i in 0..n {
            let Ok(id) = w.GetMonitorDevicePathAt(i) else { continue };
            let Ok(r) = w.GetMonitorRECT(id) else { continue };
            let inside = (at.x as i32) >= r.left && (at.x as i32) < r.right && (at.y as i32) >= r.top && (at.y as i32) < r.bottom;
            if inside || found.is_none() {
                if let Ok(p) = w.GetWallpaper(id) {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    if !s.is_empty() {
                        found = Some(std::path::PathBuf::from(s));
                    }
                }
            }
            CoTaskMemFree(Some(id.0 as _));
            if inside {
                break;
            }
        }
        found.filter(|p| p.exists())
    }
}

/// The desktop background color for systems without a wallpaper picture.
pub fn desktop_color() -> Color {
    let c = unsafe { GetSysColor(COLOR_DESKTOP) };
    rgb(((c & 255) << 16) | (c & 0xff00) | ((c >> 16) & 255))
}

fn icon_list() -> Option<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = FindWindowExW(Some(h), None, windows::core::w!("SHELLDLL_DefView"), None);
        if let Ok(v) = v {
            if !v.is_invalid() {
                *(l.0 as *mut HWND) = v;
                return false.into();
            }
        }
        true.into()
    }
    unsafe {
        let mut view = HWND::default();
        let _ = EnumWindows(Some(cb), LPARAM(&mut view as *mut _ as isize));
        if view.is_invalid() {
            return None;
        }
        FindWindowExW(Some(view), None, windows::core::w!("SysListView32"), None).ok()
    }
}

pub fn desktop_icons_visible() -> bool {
    icon_list().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

/// Shows or hides the desktop icons. `None` changes the current state.
pub fn set_desktop_icons(show: Option<bool>) {
    let Some(list) = icon_list() else { return };
    unsafe {
        let now = IsWindowVisible(list).as_bool();
        let want = show.unwrap_or(!now);
        if want != now {
            let _ = ShowWindow(list, if want { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

