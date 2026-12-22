//! Continuous capture of a monitor or a window with Windows Graphics Capture.

use super::hdr;
use crate::gfx::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use windows::core::{factory, Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::*;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

fn item_for_window(h: HWND) -> Result<GraphicsCaptureItem> {
    let i = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { i.CreateForWindow(h) }
}
fn item_for_monitor(m: HMONITOR) -> Result<GraphicsCaptureItem> {
    let i = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe { i.CreateForMonitor(m) }
}

/// Asks Windows to capture without the yellow border. Unpackaged apps get this at once.
pub fn request_borderless() {
    std::thread::spawn(|| {
        if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
            let _ = op.join();
        }
    });
}

#[derive(Clone)]
pub struct Frame {
    pub texture: ID3D11Texture2D,
    pub w: u32,
    pub h: u32,
    /// The system time of the picture in units of 100 ns.
    pub time: i64,
}
unsafe impl Send for Frame {}

/// The WinRT device wrapper has no thread affinity, but its type is not marked as `Send`.
struct Agile(IDirect3DDevice);
unsafe impl Send for Agile {}
unsafe impl Sync for Agile {}
impl Agile {
    fn get(&self) -> &IDirect3DDevice {
        &self.0
    }
}

#[derive(Default)]
struct Shared {
    latest: Mutex<Option<Frame>>,
    signal: Condvar,
    closed: AtomicBool,
}

/// A running capture. The newest picture is always available without a wait.
pub struct Stream {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    shared: Arc<Shared>,
}
unsafe impl Send for Stream {}

impl Stream {
    pub fn of_monitor(g: &Gfx, m: HMONITOR, cursor: bool, min_interval_100ns: Option<i64>) -> Result<Stream> {
        Self::start(g, &item_for_monitor(m)?, cursor, min_interval_100ns, hdr::white(m))
    }
    pub fn of_window(g: &Gfx, h: HWND) -> Result<Stream> {
        Self::start(g, &item_for_window(h)?, false, None, None)
    }

    /// `white` is the brightness of normal white when the source has linear light values.
    fn start(g: &Gfx, item: &GraphicsCaptureItem, cursor: bool, min_interval_100ns: Option<i64>, white: Option<f32>) -> Result<Stream> {
        let tone = white.map(|w| hdr::ToneMap::new(g, w)).transpose()?;
        let dev: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&g.dxgi)? }.cast()?;
        let size = item.Size()?;
        let fmt = if tone.is_some() { DirectXPixelFormat::R16G16B16A16Float } else { DirectXPixelFormat::B8G8R8A8UIntNormalized };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&dev, fmt, 3, size)?;
        let session = pool.CreateCaptureSession(item)?;
        let _ = session.SetIsCursorCaptureEnabled(cursor);
        let _ = session.SetIsBorderRequired(false);
        if let Some(t) = min_interval_100ns {
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: t });
        }
        let shared = Arc::new(Shared::default());

        let (sh, g2) = (shared.clone(), g.clone());
        let current = Mutex::new(size);
        let dev2 = Agile(dev.clone());
        let tone = Mutex::new(tone);
        let on_frame = move |p: &Direct3D11CaptureFramePool| -> Result<()> {
            let Ok(f) = p.TryGetNextFrame() else { return Ok(()) };
            let cs: SizeInt32 = f.ContentSize()?;
            let access: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
            let src: ID3D11Texture2D = unsafe { access.GetInterface()? };
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { src.GetDesc(&mut d) };
            let (w, h) = ((cs.Width.max(1) as u32).min(d.Width), (cs.Height.max(1) as u32).min(d.Height));
            // The pool reuses its textures. A private copy stays valid for the reader.
            let tex = texture(&g2, w, h, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET)?;
            match &*tone.lock().unwrap() {
                Some(t) => t.run(&src, &tex)?,
                None => unsafe {
                    let b = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
                    g2.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, &src, 0, Some(&b));
                },
            }
            let time = f.SystemRelativeTime()?.Duration;
            *sh.latest.lock().unwrap() = Some(Frame { texture: tex, w, h, time });
            sh.signal.notify_all();
            let mut cur = current.lock().unwrap();
            if (cs.Width, cs.Height) != (cur.Width, cur.Height) && cs.Width > 0 && cs.Height > 0 {
                *cur = cs;
                let _ = p.Recreate(dev2.get(), fmt, 3, cs);
            }
            Ok(())
        };
        pool.FrameArrived(&TypedEventHandler::new(move |p: windows::core::Ref<Direct3D11CaptureFramePool>, _| match p.as_ref() {
            Some(p) => on_frame(p),
            None => Ok(()),
        }))?;
        let sh = shared.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            sh.closed.store(true, Ordering::Relaxed);
            sh.signal.notify_all();
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Stream { pool, session, shared })
    }

    /// The newest picture, or `None` before the first one arrives.
    pub fn next(&self) -> Option<Frame> {
        self.shared.latest.lock().unwrap().clone()
    }
    pub fn wait_first(&self, ms: u64) -> Option<Frame> {
        let g = self.shared.latest.lock().unwrap();
        let (g, _) = self
            .shared
            .signal
            .wait_timeout_while(g, std::time::Duration::from_millis(ms), |f| f.is_none() && !self.closed())
            .unwrap();
        g.clone()
    }
    /// True after the captured window was closed.
    pub fn closed(&self) -> bool {
        self.shared.closed.load(Ordering::Relaxed)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub fn texture(g: &Gfx, w: u32, h: u32, bind: D3D11_BIND_FLAG) -> Result<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let mut t = None;
    unsafe { g.d3d.CreateTexture2D(&d, None, Some(&mut t))? };
    Ok(t.unwrap())
}

/// Copies a texture to memory.
pub fn read_texture(g: &Gfx, tex: &ID3D11Texture2D, w: u32, h: u32) -> Result<Image> {
    unsafe {
        let d = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut t = None;
        g.d3d.CreateTexture2D(&d, None, Some(&mut t))?;
        let t = t.unwrap();
        let b = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
        g.ctx.CopySubresourceRegion(&t, 0, 0, 0, 0, tex, 0, Some(&b));
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        g.ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            let row = (m.pData as *const u8).add(y * m.RowPitch as usize);
            px.extend_from_slice(std::slice::from_raw_parts(row, w as usize * 4));
        }
        g.ctx.Unmap(&t, 0);
        Ok(Image::new(w, h, px))
    }
}
