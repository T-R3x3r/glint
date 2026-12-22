//! Screens in HDR mode. Windows composes them with linear light values, in which normal white
//! is brighter than 1. A copy without a conversion would look too bright.

use super::stream::{read_texture, Stream};
use crate::gfx::*;
use windows::core::{Interface, Result};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Gdi::*;

/// The brightness of normal white on a screen in HDR mode, in units of 80 nits. Other screens
/// return `None`. The variable `GLINT_HDR` sets the value for tests on all screens.
pub fn white(m: HMONITOR) -> Option<f32> {
    if let Some(v) = std::env::var("GLINT_HDR").ok().and_then(|v| v.parse().ok()) {
        return Some(v);
    }
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            return None;
        }
        let (mut np, mut nm) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).ok().ok()?;
        for p in &paths[..np as usize] {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            name.header.size = size_of_val(&name) as u32;
            name.header.adapterId = p.sourceInfo.adapterId;
            name.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut name.header) != ERROR_SUCCESS.0 as i32 || name.viewGdiDeviceName != mi.szDevice {
                continue;
            }
            let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            color.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            color.header.size = size_of_val(&color) as u32;
            color.header.adapterId = p.targetInfo.adapterId;
            color.header.id = p.targetInfo.id;
            // The second bit tells that the mode is on.
            if DisplayConfigGetDeviceInfo(&mut color.header) != ERROR_SUCCESS.0 as i32 || color.Anonymous.value & 2 == 0 {
                return None;
            }
            let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            level.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
            level.header.size = size_of_val(&level) as u32;
            level.header.adapterId = p.targetInfo.adapterId;
            level.header.id = p.targetInfo.id;
            let known = DisplayConfigGetDeviceInfo(&mut level.header) == ERROR_SUCCESS.0 as i32 && level.SDRWhiteLevel > 0;
            return Some(if known { level.SDRWhiteLevel as f32 / 1000.0 } else { 1.0 });
        }
        None
    }
}

/// The curve of sRGB for a linear value from 0 to 1.
fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts pictures with linear light values to normal pictures. Lights that are brighter than
/// normal white become white.
pub struct ToneMap {
    dc: ID2D1DeviceContext,
    scale: ID2D1Effect,
    table: ID2D1Effect,
}
unsafe impl Send for ToneMap {}

impl ToneMap {
    pub fn new(g: &Gfx, white: f32) -> Result<ToneMap> {
        unsafe {
            let dc = g.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let set = |e: &ID2D1Effect, n: i32, t: D2D1_PROPERTY_TYPE, v: &[u8]| e.SetValue(n as u32, t, v);
            let scale = dc.CreateEffect(&CLSID_D2D1ColorMatrix)?;
            let k = 1.0 / white.max(0.1);
            let mut m = [0f32; 20];
            (m[0], m[5], m[10], m[15]) = (k, k, k, 1.0);
            let bytes = std::slice::from_raw_parts(m.as_ptr() as *const u8, size_of_val(&m));
            set(&scale, D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0, D2D1_PROPERTY_TYPE_MATRIX_5X4, bytes)?;
            set(&scale, D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            // The square root spreads the dark values, thus a small table is exact for all values.
            let root = dc.CreateEffect(&CLSID_D2D1GammaTransfer)?;
            for p in [D2D1_GAMMATRANSFER_PROP_RED_EXPONENT, D2D1_GAMMATRANSFER_PROP_GREEN_EXPONENT, D2D1_GAMMATRANSFER_PROP_BLUE_EXPONENT] {
                set(&root, p.0, D2D1_PROPERTY_TYPE_FLOAT, &0.5f32.to_le_bytes())?;
            }
            root.SetInput(0, &scale.GetOutput()?, true);
            let curve: Vec<u8> = (0..=1024).flat_map(|i| srgb((i as f32 / 1024.0).powi(2)).to_le_bytes()).collect();
            let table = dc.CreateEffect(&CLSID_D2D1TableTransfer)?;
            for p in [D2D1_TABLETRANSFER_PROP_RED_TABLE, D2D1_TABLETRANSFER_PROP_GREEN_TABLE, D2D1_TABLETRANSFER_PROP_BLUE_TABLE] {
                set(&table, p.0, D2D1_PROPERTY_TYPE_BLOB, &curve)?;
            }
            set(&table, D2D1_TABLETRANSFER_PROP_CLAMP_OUTPUT.0, D2D1_PROPERTY_TYPE_BOOL, &1u32.to_le_bytes())?;
            table.SetInput(0, &root.GetOutput()?, true);
            Ok(ToneMap { dc, scale, table })
        }
    }

    /// `src` has linear light values, and `dst` gets a normal picture of the same size.
    pub fn run(&self, src: &ID3D11Texture2D, dst: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            let make = |t: &ID3D11Texture2D, format: DXGI_FORMAT, options: D2D1_BITMAP_OPTIONS| {
                let mut p = Canvas::bitmap_props(options);
                p.pixelFormat = D2D1_PIXEL_FORMAT { format, alphaMode: D2D1_ALPHA_MODE_IGNORE };
                self.dc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&p))
            };
            let from = make(src, DXGI_FORMAT_R16G16B16A16_FLOAT, D2D1_BITMAP_OPTIONS_NONE)?;
            let to = make(dst, DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)?;
            self.dc.SetTarget(&to);
            self.scale.SetInput(0, &from, true);
            self.dc.BeginDraw();
            let out = self.table.GetOutput()?;
            self.dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_COMPOSITE_MODE_SOURCE_COPY);
            let r = self.dc.EndDraw(None, None);
            self.scale.SetInput(0, None, true);
            self.dc.SetTarget(None);
            r
        }
    }
}

/// One picture of a complete screen in HDR mode.
pub fn still(m: HMONITOR) -> Option<Image> {
    let g = gfx();
    let s = Stream::of_monitor(g, m, false, None).ok()?;
    let f = s.wait_first(700)?;
    read_texture(g, &f.texture, f.w, f.h).ok()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::stream::texture;

    #[test]
    fn white_becomes_white() {
        let g = gfx();
        // Gray values as 16-bit floats: 0, 0.5, 2.5 and 8, each with an alpha value of 1.
        let px: Vec<u8> = [0u16, 0x3800, 0x4100, 0x4800].iter().flat_map(|v| [*v, *v, *v, 0x3c00]).flat_map(u16::to_le_bytes).collect();
        let d = D3D11_TEXTURE2D_DESC {
            Width: 4,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: 32, SysMemSlicePitch: 0 };
        let mut src = None;
        unsafe { g.d3d.CreateTexture2D(&d, Some(&init), Some(&mut src)).unwrap() };
        let dst = texture(g, 4, 1, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).unwrap();
        ToneMap::new(g, 2.5).unwrap().run(&src.unwrap(), &dst).unwrap();
        let i = read_texture(g, &dst, 4, 1).unwrap();
        // One fifth of the normal white is 124 in the sRGB curve.
        assert_eq!([0, 4, 8, 12].map(|n| i.px[n]), [0, 124, 255, 255]);
    }

    #[test]
    fn the_mode_question_is_fast() {
        let t = std::time::Instant::now();
        for m in crate::ui::window::monitors() {
            let _ = white(m.handle);
        }
        println!("{:?}", t.elapsed());
        assert!(t.elapsed().as_millis() < 100);
    }
}
