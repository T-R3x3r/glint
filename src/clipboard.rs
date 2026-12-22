//! Clipboard access and file drag-out.

use crate::gfx::{Color, Image};
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;

struct Open;
impl Open {
    /// Another process can hold the clipboard for a short time. Thus this tries again.
    fn new() -> Option<Open> {
        for _ in 0..25 {
            if unsafe { OpenClipboard(Some(crate::ipc::hub())) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        crate::log!("clipboard is busy");
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn global(bytes: &[u8]) -> Result<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let p = GlobalLock(h) as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}
fn put(format: u32, bytes: &[u8]) {
    unsafe {
        match global(bytes) {
            Ok(h) => {
                if let Err(e) = SetClipboardData(format, Some(HANDLE(h.0))) {
                    crate::log!("clipboard format {format}: {e}");
                    let _ = GlobalFree(Some(h));
                }
            }
            Err(e) => crate::log!("clipboard memory: {e}"),
        }
    }
}

/// A 32-bit bottom-up DIB. Transparent pixels are placed on white, because old
/// applications ignore the alpha channel.
fn dib(img: &Image) -> Vec<u8> {
    let h = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: img.w as i32,
        biHeight: img.h as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: img.px.len() as u32,
        biXPelsPerMeter: img.dpi().map_or(0, |d| (d / 0.0254).round() as i32),
        biYPelsPerMeter: img.dpi().map_or(0, |d| (d / 0.0254).round() as i32),
        ..Default::default()
    };
    let mut v = Vec::with_capacity(40 + img.px.len());
    v.extend_from_slice(unsafe { std::slice::from_raw_parts(&h as *const _ as *const u8, 40) });
    for y in (0..img.h).rev() {
        for p in img.row(y).as_chunks::<4>().0 {
            let k = 255 - p[3];
            v.extend_from_slice(&[p[0].saturating_add(k), p[1].saturating_add(k), p[2].saturating_add(k), 255]);
        }
    }
    v
}

fn hdrop(files: &[PathBuf]) -> Vec<u8> {
    let mut v = vec![0u8; 20];
    v[0..4].copy_from_slice(&20u32.to_le_bytes());
    v[16..20].copy_from_slice(&1u32.to_le_bytes());
    for f in files {
        use std::os::windows::ffi::OsStrExt;
        for u in f.as_os_str().encode_wide().chain([0]) {
            v.extend_from_slice(&u.to_le_bytes());
        }
    }
    v.extend_from_slice(&[0, 0]);
    v
}

fn put_files(files: &[PathBuf]) {
    put(CF_HDROP.0 as u32, &hdrop(files));
    let fx = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    put(fx, &1u32.to_le_bytes());
}

/// Copies an image. `file` adds the file itself, thus file managers and chat apps can
/// paste it too. The clipboard mode of the settings selects the formats.
pub fn copy_image(img: &Image, png: Option<Vec<u8>>, file: Option<&Path>) -> bool {
    if crate::testing::headless() {
        crate::log!("test clipboard: image");
        return true;
    }
    let mode = crate::settings::get().clipboard.clone();
    let png = png.or_else(|| crate::files::encode_png(img).ok());
    let dib = dib(img);
    let Some(_o) = Open::new() else { return false };
    unsafe {
        let _ = EmptyClipboard();
    }
    if mode != "file" || file.is_none() {
        if let Some(p) = png {
            put(unsafe { RegisterClipboardFormatW(w!("PNG")) }, &p);
        }
        put(CF_DIB.0 as u32, &dib);
    }
    if mode != "image" {
        if let Some(f) = file {
            put_files(&[f.to_path_buf()]);
        }
    }
    true
}

pub fn copy_files(files: &[PathBuf]) -> bool {
    if crate::testing::headless() {
        crate::log!("test clipboard: files");
        return true;
    }
    let Some(_o) = Open::new() else { return false };
    unsafe {
        let _ = EmptyClipboard();
    }
    put_files(files);
    true
}

pub fn copy_text(s: &str) -> bool {
    if crate::testing::headless() {
        crate::log!("test clipboard: text {s:?}");
        return true;
    }
    let Some(_o) = Open::new() else { return false };
    unsafe {
        let _ = EmptyClipboard();
    }
    let b: Vec<u8> = s.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    put(CF_UNICODETEXT.0 as u32, &b);
    true
}

fn read(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = GetClipboardData(format).ok()?;
        let g = HGLOBAL(h.0);
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}

pub fn read_text() -> Option<String> {
    let _o = Open::new()?;
    let b = read(CF_UNICODETEXT.0 as u32)?;
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some(String::from_utf16_lossy(&u))
}

pub enum Pasted {
    Files(Vec<PathBuf>),
    Image(Image),
}

/// A number that changes with each new clipboard content.
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Reads the colors of a 32-bit DIB and ignores its alpha channel.
fn opaque_dib(d: &[u8], start: usize, w: u32, h: u32) -> Option<Image> {
    let up = i32::from_le_bytes(d.get(8..12)?.try_into().ok()?) > 0;
    let row = w as usize * 4;
    let src = d.get(start..start + row * h as usize)?;
    let mut px = Vec::with_capacity(src.len());
    for y in 0..h as usize {
        let y = if up { h as usize - 1 - y } else { y };
        for p in src[y * row..(y + 1) * row].as_chunks::<4>().0 {
            px.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    }
    Some(Image::new(w, h, px))
}

pub fn read_media() -> Option<Pasted> {
    let _o = Open::new()?;
    unsafe {
        if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
            let v = crate::ui::drop::files_of(HDROP(h.0));
            if !v.is_empty() {
                return Some(Pasted::Files(v));
            }
        }
        if let Some(i) = read(RegisterClipboardFormatW(w!("PNG"))).and_then(|b| crate::files::decode(&b).ok()) {
            return Some(Pasted::Image(i));
        }
        // The DIB becomes a BMP file in memory. The normal image decoder then reads it.
        let d = read(CF_DIB.0 as u32)?;
        let hs = u32::from_le_bytes(d.get(0..4)?.try_into().ok()?);
        let bits = u16::from_le_bytes(d.get(14..16)?.try_into().ok()?);
        let comp = u32::from_le_bytes(d.get(16..20)?.try_into().ok()?);
        let used = u32::from_le_bytes(d.get(32..36)?.try_into().ok()?);
        let palette = if used > 0 { used * 4 } else if bits <= 8 { (1 << bits) * 4 } else { 0 };
        let masks = if comp == BI_BITFIELDS.0 && hs == 40 { 12 } else { 0 };
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&(14 + d.len() as u32).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&(14 + hs + palette + masks).to_le_bytes());
        bmp.extend_from_slice(&d);
        let img = crate::files::decode(&bmp).ok()?;
        // Many applications leave the alpha channel at zero in 32-bit DIBs. The decoder
        // multiplies the colors with alpha, thus the pixels must be read without it.
        if bits == 32 && img.px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            opaque_dib(&d, (hs + palette + masks) as usize, img.w, img.h).map(Pasted::Image)
        } else {
            Some(Pasted::Image(img))
        }
    }
}

// --- Drag-out ---

/// Creates a shell data object for the files. Explorer, browsers and chat apps accept it.
fn data_object(files: &[PathBuf]) -> Result<IDataObject> {
    unsafe {
        let pidls: Vec<_> = files.iter().map(|f| ILCreateFromPathW(&HSTRING::from(f.as_os_str()))).filter(|p| !p.is_null()).collect();
        let refs: Vec<*const Common::ITEMIDLIST> = pidls.iter().map(|p| *p as *const _).collect();
        let r = (|| {
            let arr = SHCreateShellItemArrayFromIDLists(&refs)?;
            arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)
        })();
        for p in pidls {
            ILFree(Some(p));
        }
        r
    }
}

fn hbitmap(img: &Image) -> Result<HBITMAP> {
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: img.w as i32,
                biHeight: -(img.h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let b = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(img.px.as_ptr(), bits as *mut u8, img.px.len());
        Ok(b)
    }
}

/// Starts a drag of the files. Returns true if a target accepted them. The call blocks
/// until the user releases the mouse button.
pub fn drag_files(owner: isize, files: &[PathBuf], preview: &Image) -> bool {
    let run = || -> Result<bool> {
        unsafe {
            let data = data_object(files)?;
            if let Ok(h) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_ALL) {
                let si = SHDRAGIMAGE {
                    sizeDragImage: SIZE { cx: preview.w as i32, cy: preview.h as i32 },
                    ptOffset: POINT { x: preview.w as i32 / 2, y: preview.h as i32 / 2 },
                    hbmpDragImage: hbitmap(preview)?,
                    crColorKey: COLORREF(0xffffffff),
                };
                let _ = h.InitializeFromBitmap(&si, &data);
            }
            let fx = SHDoDragDrop(Some(HWND(owner as _)), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK)?;
            Ok(fx != DROPEFFECT_NONE)
        }
    };
    run().unwrap_or_else(|e| {
        crate::log!("drag: {e}");
        false
    })
}

/// A small rounded picture that follows the pointer during a drag.
pub fn drag_preview(img: &Image) -> Image {
    let t = img.fit_within(200, 150);
    let (w, h) = (t.w, t.h);
    crate::gfx::render_image(w, h, |c| c.image_round(&t, t.rect(), 6.0, 0.9)).unwrap_or(t)
}

pub fn thumbnail_placeholder() -> Image {
    Image::solid(160, 100, Color { r: 0.2, g: 0.2, b: 0.22, a: 1.0 })
}

#[allow(dead_code)]
fn _assert_interfaces(d: &IDataObject) -> bool {
    d.cast::<IDataObject>().is_ok()
}
