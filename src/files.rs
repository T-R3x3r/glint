//! Image file encoding and decoding.

use crate::gfx::Image;
use crate::lang::tr;
use std::path::Path;
use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;

type Res<T> = Result<T, String>;
fn e2s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// PNG with a fast compression level. A 1440p screenshot takes some milliseconds.
pub fn encode_png(img: &Image) -> Res<Vec<u8>> {
    let mut out = Vec::with_capacity(img.px.len() / 4 + 1024);
    let alpha = img.has_alpha();
    {
        let mut e = png::Encoder::new(&mut out, img.w, img.h);
        e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb });
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        if let Some(d) = img.dpi() {
            let n = (d / 0.0254).round() as u32;
            e.set_pixel_dims(Some(png::PixelDimensions { xppu: n, yppu: n, unit: png::Unit::Meter }));
        }
        let mut w = e.write_header().map_err(e2s)?;
        let data = if alpha { img.to_rgba() } else { rgb_bytes(img) };
        w.write_image_data(&data).map_err(e2s)?;
        w.finish().map_err(e2s)?;
    }
    Ok(out)
}

fn rgb_bytes(img: &Image) -> Vec<u8> {
    let mut v = vec![0u8; (img.w * img.h * 3) as usize];
    for (d, s) in v.as_chunks_mut::<3>().0.iter_mut().zip(img.px.as_chunks::<4>().0) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
    }
    v
}

fn wic() -> Res<IWICImagingFactory> {
    unsafe {
        // The calling thread can be a new background thread without COM.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(e2s)
    }
}

fn encode_wic(img: &Image, container: &GUID, quality: f32) -> Res<Vec<u8>> {
    use windows::Win32::System::Variant::VARIANT;
    let run = || -> windows::core::Result<Vec<u8>> {
        unsafe {
            let f = wic().map_err(|_| windows::core::Error::empty())?;
            let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::empty)?;
            let enc = f.CreateEncoder(container, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut bag) = (None, None);
            enc.CreateNewFrame(&mut frame, &mut bag)?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            if let Some(b) = &bag {
                let mut name = HSTRING::from("ImageQuality").to_vec();
                name.push(0);
                let p = StructuredStorage::PROPBAG2 { pstrName: windows::core::PWSTR(name.as_mut_ptr()), ..Default::default() };
                let _ = b.Write(1, &p, &VARIANT::from(quality));
            }
            frame.Initialize(bag.as_ref())?;
            frame.SetSize(img.w, img.h)?;
            if let Some(d) = img.dpi() {
                let _ = frame.SetResolution(d as f64, d as f64);
            }
            // The encoder answers with the pixel format that it accepts.
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut fmt)?;
            let four = fmt == GUID_WICPixelFormat32bppBGR || fmt == GUID_WICPixelFormat32bppBGRA;
            if !four && fmt != GUID_WICPixelFormat24bppBGR {
                return Err(windows::Win32::Foundation::WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT.into());
            }
            let n = if four { 4 } else { 3 };
            // These formats have no alpha channel here. Transparent pixels are placed on white.
            let mut px = Vec::with_capacity((img.w * img.h * n) as usize);
            for p in img.px.as_chunks::<4>().0 {
                let k = 255 - p[3];
                px.extend_from_slice(&[p[0].saturating_add(k), p[1].saturating_add(k), p[2].saturating_add(k)]);
                if four {
                    px.push(255);
                }
            }
            frame.WritePixels(img.h, img.w * n, &px)?;
            frame.Commit()?;
            enc.Commit()?;
            let mut st = STATSTG::default();
            stream.Stat(&mut st, STATFLAG_NONAME)?;
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut out = vec![0u8; st.cbSize as usize];
            let mut n = 0u32;
            stream.Read(out.as_mut_ptr() as _, out.len() as u32, Some(&mut n)).ok()?;
            out.truncate(n as usize);
            Ok(out)
        }
    };
    run().map_err(e2s)
}

/// Tells if this computer can write HEIC files. Windows gets the encoder from the Store.
pub fn heic_ready() -> bool {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *READY.get_or_init(|| encode(&Image::solid(256, 256, crate::gfx::Color::WHITE), "heic").is_ok())
}
/// The file extension for new screenshots. PNG replaces a format that is not available.
pub fn ready_format(f: &str) -> &str {
    if f == "heic" && !heic_ready() {
        "png"
    } else {
        f
    }
}
/// The types for the file dialogs that save a picture.
pub fn save_types() -> Vec<(&'static str, &'static str)> {
    let mut v = vec![(tr("PNG image"), "*.png"), (tr("JPEG image"), "*.jpg"), (tr("WebP image"), "*.webp")];
    if heic_ready() {
        v.push((tr("HEIC image"), "*.heic"));
    }
    v
}

/// True when `encode` knows the type of this file.
pub fn can_write(p: &Path) -> bool {
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "" | "png" | "webp" => true,
        // Windows needs an extension from the store for this type.
        "heic" => encode(&Image::new(64, 64, vec![255; 64 * 64 * 4]), "heic").is_ok(),
        _ => false,
    }
}

/// Encodes for the given file extension. A name without an extension becomes a PNG file.
pub fn encode(img: &Image, ext: &str) -> Res<Vec<u8>> {
    match ext {
        "jpg" | "jpeg" => encode_wic(img, &GUID_ContainerFormatJpeg, crate::settings::get().jpg_quality as f32 / 100.0),
        "heic" => encode_wic(img, &GUID_ContainerFormatHeif, crate::settings::get().jpg_quality as f32 / 100.0),
        "bmp" => encode_wic(img, &GUID_ContainerFormatBmp, 1.0),
        "tif" | "tiff" => encode_wic(img, &GUID_ContainerFormatTiff, 1.0),
        "" | "png" => encode_png(img),
        "webp" => {
            let mut out = vec![];
            let alpha = img.has_alpha();
            let (data, ct) = if alpha {
                (img.to_rgba(), image_webp::ColorType::Rgba8)
            } else {
                (rgb_bytes(img), image_webp::ColorType::Rgb8)
            };
            image_webp::WebPEncoder::new(&mut out).encode(&data, img.w, img.h, ct).map_err(e2s)?;
            Ok(out)
        }
        _ => Err(trf!("Glint cannot write pictures of the type .{0}. Use PNG, JPEG or WebP.", ext)),
    }
}

pub fn save(img: &Image, path: &Path) -> Res<()> {
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let b = encode(img, &ext)?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(e2s)?;
    }
    crate::util::write_file(path, &b)
}

fn from_decoder(f: &IWICImagingFactory, d: &IWICBitmapDecoder) -> windows::core::Result<Image> {
    unsafe {
        let frame = d.GetFrame(0)?;
        // Photos can carry a rotation flag. It must apply before the pixels are used.
        let turn = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|q| {
                let mut v = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::default();
                q.GetMetadataByName(windows::core::w!("/app1/ifd/{ushort=274}"), &mut v).ok()?;
                u16::try_from(&v).ok()
            })
            .unwrap_or(1);
        let c = f.CreateFormatConverter()?;
        c.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0, 0);
        c.GetSize(&mut w, &mut h)?;
        let mut px = vec![0u8; (w as usize) * (h as usize) * 4];
        c.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        let img = Image::new(w, h, px);
        let img = match turn {
            3 => img.rotate(2),
            6 => img.rotate(1),
            8 => img.rotate(3),
            _ => img,
        };
        let (mut dx, mut dy) = (0.0, 0.0);
        let _ = frame.GetResolution(&mut dx, &mut dy);
        Ok(img.with_scale(dx as f32 / 96.0))
    }
}

pub fn decode(bytes: &[u8]) -> Res<Image> {
    let f = wic()?;
    unsafe {
        let s = SHCreateMemStream(Some(bytes)).ok_or("no memory")?;
        let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(e2s)?;
        from_decoder(&f, &d).map_err(e2s)
    }
}

pub fn load(path: &Path) -> Res<Image> {
    let f = wic()?;
    unsafe {
        let d = f
            .CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(e2s)?;
        from_decoder(&f, &d).map_err(e2s)
    }
}

#[allow(dead_code)]
fn _iface(s: &IStream) -> bool {
    s.cast::<ISequentialStream>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_of_the_file_decides() {
        let img = Image::new(4, 4, vec![200; 64]);
        let start = |ext: &str| encode(&img, ext).map(|b| b[..2].to_vec());
        assert_eq!(start("png").unwrap(), [0x89, b'P']);
        assert_eq!(start("").unwrap(), [0x89, b'P']);
        assert_eq!(start("jpg").unwrap(), [0xff, 0xd8]);
        assert_eq!(start("bmp").unwrap(), *b"BM");
        assert!([*b"II", *b"MM"].contains(&start("tiff").unwrap()[..].try_into().unwrap()));
        // PNG data in a file of another type would be a damaged file.
        assert!(start("gif").is_err() && start("ico").is_err());
        assert!(!can_write(Path::new("a.gif")) && can_write(Path::new("a.TIFF")));
    }
}
