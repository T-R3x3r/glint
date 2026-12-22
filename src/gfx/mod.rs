//! Direct3D, Direct2D, DirectWrite and DirectComposition setup, plus the `Canvas`
//! drawing wrapper that all views use.

pub mod canvas;
pub mod geom;
mod icon_data;
pub mod icons;
pub mod image;

pub use canvas::*;
pub use geom::*;
pub use image::Image;

use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::*;

/// The device objects. Clone is cheap because all fields are COM references.
#[derive(Clone)]
pub struct Gfx {
    pub d3d: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice1,
    pub factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    pub dwrite: IDWriteFactory3,
    pub dcomp: IDCompositionDevice,
}

// The D2D factory is multithreaded and the D3D context has multithread protection.
unsafe impl Send for Gfx {}
unsafe impl Sync for Gfx {}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let mut d3d = None;
            let mut ctx = None;
            let mut last = Ok(());
            for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                last = D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    Some(&mut ctx),
                );
                if last.is_ok() {
                    break;
                }
                last = D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    Some(&mut ctx),
                );
                if last.is_ok() {
                    break;
                }
            }
            last?;
            let (d3d, ctx) = (d3d.unwrap(), ctx.unwrap());
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            let _ = dxgi.SetMaximumFrameLatency(1);
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let dwrite: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            Ok(Gfx { d3d, ctx, dxgi, factory, d2d, dwrite, dcomp })
        }
    }

    pub fn device_context(&self) -> Result<ID2D1DeviceContext5> {
        unsafe {
            let dc: ID2D1DeviceContext5 =
                self.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?.cast()?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(dc)
        }
    }

    /// True when the GPU was reset or removed. The worker must then recreate all devices.
    pub fn lost(&self) -> bool {
        unsafe { self.d3d.GetDeviceRemovedReason().is_err() }
    }
}

static SHARED: std::sync::OnceLock<Gfx> = std::sync::OnceLock::new();

/// Creates the shared device early, on any thread.
pub fn warm_up() {
    let _ = gfx();
}

/// The device that the UI thread uses.
pub fn gfx() -> &'static Gfx {
    SHARED.get_or_init(|| match Gfx::new() {
        Ok(g) => g,
        Err(e) => {
            crate::log!("graphics device creation failed: {e}");
            std::process::exit(3);
        }
    })
}

/// True when the shared device exists and is not usable any more.
pub fn device_lost() -> bool {
    SHARED.get().is_some_and(Gfx::lost)
}

/// Frees caches of the graphics libraries and of the driver. Does nothing before the first use.
pub fn trim() {
    let Some(g) = SHARED.get() else { return };
    SCRATCH.with(|c| drop(c.take()));
    unsafe {
        g.ctx.ClearState();
        g.ctx.Flush();
        g.d2d.ClearResources(0);
        if let Ok(d) = g.dxgi.cast::<IDXGIDevice3>() {
            d.Trim();
        }
    }
}

thread_local! {
    static SCRATCH: RefCell<Option<Rc<Canvas>>> = const { RefCell::new(None) };
}

fn scratch() -> Rc<Canvas> {
    let make = || Rc::new(Canvas::new(gfx()).expect("canvas"));
    SCRATCH.with(|c| c.borrow_mut().get_or_insert_with(make).clone())
}

/// Runs `f` with a canvas that draws into a new image of `w` x `h` pixels.
pub fn render_image(w: u32, h: u32, f: impl FnMut(&Canvas)) -> Result<Image> {
    scratch().render_image(w, h, f)
}

/// Gives access to a canvas for text measurement only.
pub fn render_measure<R>(f: impl FnOnce(&Canvas) -> R) -> R {
    f(&scratch())
}
