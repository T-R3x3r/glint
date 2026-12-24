//! `Canvas` wraps a Direct2D device context with the few drawing calls the app needs.

use super::geom::*;
use super::image::{Image, ImageData};
use super::{icons, Gfx};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Weak;
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub color: Color,
    pub align: Align,
    pub top: bool,
    pub wrap: bool,
    pub family: &'static str,
}

/// A text style with the default interface font.
pub fn ts(size: f32, color: Color) -> TextStyle {
    TextStyle { size, weight: 400, color, align: Align::Left, top: false, wrap: false, family: "" }
}

impl TextStyle {
    pub fn w(self, weight: u16) -> Self {
        TextStyle { weight, ..self }
    }
    pub fn center(self) -> Self {
        TextStyle { align: Align::Center, ..self }
    }
    pub fn right(self) -> Self {
        TextStyle { align: Align::Right, ..self }
    }
    /// Aligns the text to the top of the box. The default is the vertical center.
    pub fn top(self) -> Self {
        TextStyle { top: true, ..self }
    }
    pub fn wrap(self) -> Self {
        TextStyle { wrap: true, top: true, ..self }
    }
    pub fn font(self, family: &'static str) -> Self {
        TextStyle { family, ..self }
    }
}

struct GpuImage {
    owner: Weak<ImageData>,
    tiles: Vec<(ID2D1Bitmap1, Rect, Rect)>,
}

type FormatKey = (u32, u16, &'static str);

pub struct Canvas {
    pub g: Gfx,
    pub dc: ID2D1DeviceContext5,
    brush: ID2D1SolidColorBrush,
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
    images: RefCell<HashMap<u64, GpuImage>>,
    shadows: RefCell<HashMap<(u32, u32), Image>>,
    round_cap: ID2D1StrokeStyle1,
    /// Device pixels per drawing unit.
    scale: Cell<f32>,
    base: Cell<Matrix3x2>,
    current: Cell<Matrix3x2>,
}

/// The largest side of a target for `render_image`.
const TARGET: u32 = 4096;
/// The common part of two tiles of a large image. All tiles start at a multiple of this
/// number, which gives whole pixels for the usual scales 1/2, 2/3 and 4/5.
const OVERLAP: u32 = 120;

pub fn identity() -> Matrix3x2 {
    Matrix3x2::identity()
}
pub fn scale_translate(k: f32, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: dx, M32: dy }
}
pub fn rotate_about(deg: f32, c: Pt) -> Matrix3x2 {
    let (s, k) = deg.to_radians().sin_cos();
    Matrix3x2 { M11: k, M12: s, M21: -s, M22: k, M31: c.x - c.x * k + c.y * s, M32: c.y - c.x * s - c.y * k }
}

impl Canvas {
    pub fn new(g: &Gfx) -> Result<Canvas> {
        unsafe {
            let dc = g.device_context()?;
            let brush = dc.CreateSolidColorBrush(&Color::WHITE.d2d(), None)?;
            let round_cap = g.factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Canvas {
                g: g.clone(),
                dc,
                brush,
                formats: Default::default(),
                images: Default::default(),
                shadows: Default::default(),
                round_cap,
                scale: Cell::new(1.0),
                base: Cell::new(identity()),
                current: Cell::new(identity()),
            })
        }
    }

    pub fn px_scale(&self) -> f32 {
        self.scale.get()
    }
    /// Changes the device pixels per drawing unit while an image is drawn.
    pub fn set_scale(&self, s: f32) {
        let k = s / self.scale.replace(s);
        self.base.set(scale_translate(k, 0.0, 0.0) * self.base.get());
        self.set_transform(self.current.get());
    }

    /// Starts a frame on `target`. All coordinates are then multiplied by `scale`.
    pub fn begin(&self, target: &ID2D1Bitmap1, scale: f32) {
        unsafe {
            self.scale.set(scale);
            self.dc.SetTarget(target);
            self.dc.SetDpi(96.0, 96.0);
            self.dc.BeginDraw();
            self.base.set(scale_translate(scale, 0.0, 0.0));
            self.set_transform(identity());
        }
    }

    pub fn end(&self) -> Result<()> {
        unsafe {
            let r = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            self.images.borrow_mut().retain(|_, v| v.owner.strong_count() > 0);
            r
        }
    }

    pub fn clear(&self, c: Color) {
        unsafe {
            // Clear expects straight alpha input and stores premultiplied output.
            self.dc.Clear(Some(&c.d2d()));
        }
    }

    pub fn transform(&self) -> Matrix3x2 {
        self.current.get()
    }
    pub fn set_transform(&self, m: Matrix3x2) {
        self.current.set(m);
        unsafe { self.dc.SetTransform(&(m * self.base.get())) }
    }
    /// Runs `f` with `m` applied before the current transform.
    pub fn with(&self, m: Matrix3x2, f: impl FnOnce()) {
        let old = self.current.get();
        self.set_transform(m * old);
        f();
        self.set_transform(old);
    }

    pub fn solid(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2d()) };
        &self.brush
    }

    // --- Shapes ---

    pub fn fill(&self, r: Rect, c: Color) {
        unsafe { self.dc.FillRectangle(&r.d2d(), self.solid(c)) }
    }
    pub fn stroke(&self, r: Rect, w: f32, c: Color) {
        unsafe { self.dc.DrawRectangle(&r.d2d(), self.solid(c), w, None) }
    }
    fn rr(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
        let q = radius.min(r.w() / 2.0).min(r.h() / 2.0).max(0.0);
        D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: q, radiusY: q }
    }
    pub fn fill_round(&self, r: Rect, radius: f32, c: Color) {
        unsafe { self.dc.FillRoundedRectangle(&Self::rr(r, radius), self.solid(c)) }
    }
    pub fn stroke_round(&self, r: Rect, radius: f32, w: f32, c: Color) {
        unsafe { self.dc.DrawRoundedRectangle(&Self::rr(r, radius), self.solid(c), w, None) }
    }
    /// A one-pixel line just inside the edge of `r`.
    pub fn hairline_round(&self, r: Rect, radius: f32, c: Color) {
        let w = 1.0 / self.scale.get();
        self.stroke_round(r.inset(w / 2.0), radius - w / 2.0, w, c);
    }
    pub fn circle(&self, c: Pt, r: f32, col: Color) {
        self.ellipse(Rect::centered(c, r * 2.0, r * 2.0), col)
    }
    pub fn ellipse(&self, r: Rect, col: Color) {
        let e = D2D1_ELLIPSE { point: r.center().v(), radiusX: r.w() / 2.0, radiusY: r.h() / 2.0 };
        unsafe { self.dc.FillEllipse(&e, self.solid(col)) }
    }
    pub fn stroke_ellipse(&self, r: Rect, w: f32, col: Color) {
        let e = D2D1_ELLIPSE { point: r.center().v(), radiusX: r.w() / 2.0, radiusY: r.h() / 2.0 };
        unsafe { self.dc.DrawEllipse(&e, self.solid(col), w, None) }
    }
    pub fn stroke_circle(&self, c: Pt, r: f32, w: f32, col: Color) {
        self.stroke_ellipse(Rect::centered(c, r * 2.0, r * 2.0), w, col)
    }
    pub fn line(&self, a: Pt, b: Pt, w: f32, c: Color) {
        unsafe { self.dc.DrawLine(a.v(), b.v(), self.solid(c), w, &self.round_cap) }
    }
    pub fn line_flat(&self, a: Pt, b: Pt, w: f32, c: Color) {
        unsafe { self.dc.DrawLine(a.v(), b.v(), self.solid(c), w, None) }
    }
    pub fn dash_style(&self, on: f32, off: f32, phase: f32) -> Option<ID2D1StrokeStyle1> {
        let p = D2D1_STROKE_STYLE_PROPERTIES1 {
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            dashOffset: phase,
            miterLimit: 10.0,
            ..Default::default()
        };
        unsafe { self.g.factory.CreateStrokeStyle(&p, Some(&[on, off])).ok() }
    }
    pub fn dashed_round(&self, r: Rect, radius: f32, w: f32, c: Color, on: f32, off: f32) {
        let st = self.dash_style(on, off, 0.0);
        let st = st.and_then(|s| s.cast::<ID2D1StrokeStyle>().ok());
        unsafe { self.dc.DrawRoundedRectangle(&Self::rr(r, radius), self.solid(c), w, st.as_ref()) }
    }

    /// Builds a path. `f` receives the open sink.
    pub fn path(&self, winding: bool, f: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry1> {
        unsafe {
            let g = self.g.factory.CreatePathGeometry().ok()?;
            let s = g.Open().ok()?;
            s.SetFillMode(if winding { D2D1_FILL_MODE_WINDING } else { D2D1_FILL_MODE_ALTERNATE });
            f(&s);
            s.Close().ok()?;
            Some(g)
        }
    }
    pub fn poly(&self, pts: &[Pt], closed: bool) -> Option<ID2D1PathGeometry1> {
        let first = *pts.first()?;
        self.path(true, |s| unsafe {
            s.BeginFigure(first.v(), if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
            for p in &pts[1..] {
                s.AddLine(p.v());
            }
            s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        })
    }
    pub fn fill_geo(&self, g: &ID2D1Geometry, c: Color) {
        unsafe { self.dc.FillGeometry(g, self.solid(c), None) }
    }
    pub fn stroke_geo(&self, g: &ID2D1Geometry, w: f32, c: Color) {
        unsafe { self.dc.DrawGeometry(g, self.solid(c), w, &self.round_cap) }
    }

    pub fn gradient(&self, a: Pt, b: Pt, stops: &[(f32, Color)]) -> Option<ID2D1LinearGradientBrush> {
        let st: Vec<_> =
            stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: c.d2d() }).collect();
        unsafe {
            let rt: &ID2D1RenderTarget = &self.dc;
            let coll = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            rt.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a.v(), endPoint: b.v() },
                None,
                &coll,
            )
            .ok()
        }
    }
    pub fn fill_gradient(&self, r: Rect, radius: f32, vertical: bool, stops: &[(f32, Color)]) {
        let e = if vertical { pt(r.l, r.b) } else { pt(r.r, r.t) };
        if let Some(b) = self.gradient(r.tl(), e, stops) {
            unsafe { self.dc.FillRoundedRectangle(&Self::rr(r, radius), &b) }
        }
    }

    // --- Clips and layers ---

    pub fn clip(&self, r: Rect, f: impl FnOnce()) {
        unsafe {
            self.dc.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            f();
            self.dc.PopAxisAlignedClip();
        }
    }
    pub fn layer(&self, mask: Option<&ID2D1Geometry>, opacity: f32, f: impl FnOnce()) {
        let p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F { left: -1e7, top: -1e7, right: 1e7, bottom: 1e7 },
            geometricMask: std::mem::ManuallyDrop::new(mask.cloned()),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: identity(),
            opacity,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.dc.PushLayer(&p, None);
            f();
            self.dc.PopLayer();
        }
        drop(std::mem::ManuallyDrop::into_inner(p.geometricMask));
    }
    pub fn round_geo(&self, r: Rect, radius: f32) -> Option<ID2D1Geometry> {
        unsafe { self.g.factory.CreateRoundedRectangleGeometry(&Self::rr(r, radius)).ok()?.cast().ok() }
    }
    pub fn clip_round(&self, r: Rect, radius: f32, f: impl FnOnce()) {
        if radius <= 0.0 {
            return self.clip(r, f);
        }
        match self.round_geo(r, radius) {
            Some(g) => self.layer(Some(&g), 1.0, f),
            None => f(),
        }
    }
    pub fn opacity(&self, o: f32, f: impl FnOnce()) {
        if o >= 0.999 {
            f()
        } else if o > 0.001 {
            self.layer(None, o, f)
        }
    }

    // --- Images ---

    pub fn bitmap_props(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            ..Default::default()
        }
    }
    /// Copies the image to the GPU in tiles: the bitmap, its area in the image, and the part of
    /// it that the tile shows. The tiles overlap, because the scaling of a pixel at the edge
    /// needs its neighbors.
    fn upload(&self, img: &Image) -> Result<Vec<(ID2D1Bitmap1, Rect, Rect)>> {
        let mut tiles = vec![];
        let max = unsafe { self.dc.GetMaximumBitmapSize() }.max(2048);
        let step = (max / OVERLAP - 2) * OVERLAP;
        let count = |n: u32| if n <= max { 1 } else { n.div_ceil(step) };
        let (cols, rows) = (count(img.w), count(img.h));
        for ty in 0..rows {
            for tx in 0..cols {
                // The start and the length of the tile and of its shown part in one direction.
                let part = |i: u32, n: u32, size: u32| {
                    if n == 1 {
                        return (0, size, 0, size);
                    }
                    let (a, b) = (i * step, ((i + 1) * step).min(size));
                    let from = a.saturating_sub(OVERLAP);
                    (from, (b + OVERLAP).min(size) - from, a, b - a)
                };
                let (x, w, sx, sw) = part(tx, cols, img.w);
                let (y, h, sy, sh) = part(ty, rows, img.h);
                let show = rect(sx as f32, sy as f32, sw as f32, sh as f32);
                let src = &img.px[y as usize * img.stride() + x as usize * 4..];
                let b = unsafe {
                    self.dc.CreateBitmap(
                        D2D_SIZE_U { width: w, height: h },
                        Some(src.as_ptr() as _),
                        img.stride() as u32,
                        &Self::bitmap_props(D2D1_BITMAP_OPTIONS_NONE),
                    )?
                };
                tiles.push((b, rect(x as f32, y as f32, w as f32, h as f32), show));
            }
        }
        Ok(tiles)
    }
    /// Draws `img` stretched to `dst`. The GPU copy is cached as long as the image lives.
    pub fn image(&self, img: &Image, dst: Rect, opacity: f32) {
        self.image_mode(img, dst, opacity, None)
    }
    /// Draws `img` with hard pixel edges, for magnified views.
    pub fn image_pixels(&self, img: &Image, dst: Rect) {
        self.image_mode(img, dst, 1.0, Some(D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR))
    }
    pub fn image_mode(&self, img: &Image, dst: Rect, opacity: f32, mode: Option<D2D1_INTERPOLATION_MODE>) {
        let mut cache = self.images.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(img.id) {
            match self.upload(img) {
                Ok(tiles) => {
                    e.insert(GpuImage { owner: std::sync::Arc::downgrade(&img.0), tiles });
                }
                Err(e) => return crate::log!("image upload failed: {e}"),
            }
        }
        let gi = &cache[&img.id];
        let (kx, ky) = (dst.w() / img.w as f32, dst.h() / img.h as f32);
        let m = self.current.get();
        let eff = kx * (m.M11 * m.M11 + m.M12 * m.M12).sqrt() * self.scale.get();
        let mode = mode.unwrap_or(if (eff - 1.0).abs() < 1e-3 {
            D2D1_INTERPOLATION_MODE_LINEAR
        } else if eff < 0.75 {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        } else {
            D2D1_INTERPOLATION_MODE_CUBIC
        });
        let place = |r: &Rect| Rect { l: dst.l + r.l * kx, t: dst.t + r.t * ky, r: dst.l + r.r * kx, b: dst.t + r.b * ky };
        for (b, r, show) in &gi.tiles {
            let draw = || unsafe { self.dc.DrawBitmap(b, Some(&place(r).d2d()), opacity, mode, None, None) };
            if gi.tiles.len() == 1 {
                draw();
                continue;
            }
            // Each pixel comes from exactly one tile. The outer edges of the image have no limit.
            let mut s = place(show);
            let far = 1e6;
            s.l -= if show.l <= 0.0 { far } else { 0.0 };
            s.t -= if show.t <= 0.0 { far } else { 0.0 };
            s.r += if show.r >= img.w as f32 { far } else { 0.0 };
            s.b += if show.b >= img.h as f32 { far } else { 0.0 };
            unsafe {
                self.dc.PushAxisAlignedClip(&s.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
                draw();
                self.dc.PopAxisAlignedClip();
            }
        }
    }
    pub fn image_round(&self, img: &Image, dst: Rect, radius: f32, opacity: f32) {
        self.clip_round(dst, radius, || self.image(img, dst, opacity));
    }
    /// Fills `dst` with the image, cropped to keep its aspect ratio.
    pub fn image_cover(&self, img: &Image, dst: Rect, radius: f32, opacity: f32) {
        let c = dst.cover(img.w as f32, img.h as f32);
        self.clip_round(dst, radius, || self.image(img, c, opacity));
    }

    /// A soft drop shadow for a rounded rectangle.
    pub fn shadow(&self, r: Rect, radius: f32, blur: f32, dy: f32, color: Color) {
        if r.is_empty() || color.a <= 0.0 {
            return;
        }
        let m = self.current.get();
        let k = self.scale.get() * (m.M11 * m.M11 + m.M12 * m.M12).sqrt();
        let radius = radius.min(r.w() / 2.0).min(r.h() / 2.0);
        // The corner texture is limited in size. Large blurs are smooth, thus they scale well.
        let tex_k = k.min(96.0 / (blur + radius).max(1.0));
        let (pr, pb) = ((radius * tex_k).round().max(1.0), (blur * tex_k).round().max(1.0));
        let img = self
            .shadows
            .borrow_mut()
            .entry((pr as u32, pb as u32))
            .or_insert_with(|| shadow_texture(pr as usize, pb as usize))
            .clone();
        let c = (img.w as f32 - 1.0) / 2.0;
        let r = r.offset(0.0, dy);
        let ext = blur;
        let corner = (c / tex_k).min(r.w() / 2.0 + ext).min(r.h() / 2.0 + ext);
        let src_c = corner * tex_k;
        let o = Rect { l: r.l - ext, t: r.t - ext, r: r.r + ext, b: r.b + ext };
        let (w, h) = (img.w as f32, img.h as f32);
        let xs = [(o.l, o.l + corner, 0.0, src_c), (o.l + corner, o.r - corner, c, c + 1.0), (o.r - corner, o.r, w - src_c, w)];
        let ys = [(o.t, o.t + corner, 0.0, src_c), (o.t + corner, o.b - corner, c, c + 1.0), (o.b - corner, o.b, h - src_c, h)];
        let tiles = match self.upload_cached(&img) {
            Some(b) => b,
            None => return,
        };
        unsafe {
            let old = self.dc.GetAntialiasMode();
            self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            for (x0, x1, sx0, sx1) in xs {
                for (y0, y1, sy0, sy1) in ys {
                    if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
                        continue;
                    }
                    let d = Rect { l: x0, t: y0, r: x1, b: y1 }.d2d();
                    let s = Rect { l: sx0, t: sy0, r: sx1, b: sy1 }.d2d();
                    self.dc.FillOpacityMask(&tiles, self.solid(color), Some(&d), Some(&s));
                }
            }
            self.dc.SetAntialiasMode(old);
        }
    }
    fn upload_cached(&self, img: &Image) -> Option<ID2D1Bitmap1> {
        let mut cache = self.images.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(img.id) {
            let tiles = self.upload(img).ok()?;
            e.insert(GpuImage { owner: std::sync::Arc::downgrade(&img.0), tiles });
        }
        cache[&img.id].tiles.first().map(|t| t.0.clone())
    }

    /// Draws a blurred copy of `img` (placed at `dst`) inside the rounded rectangle `clip`.
    pub fn blurred(&self, img: &Image, dst: Rect, clip: Rect, radius: f32, sigma: f32) {
        let k = img.w as f32 / dst.w();
        let pad = sigma * 3.0;
        let src = Rect {
            l: (clip.l - dst.l - pad) * k,
            t: (clip.t - dst.t - pad) * k,
            r: (clip.r - dst.l + pad) * k,
            b: (clip.b - dst.t + pad) * k,
        }
        .intersect(&img.rect());
        if src.is_empty() {
            return;
        }
        let part = img.crop(src);
        let src = src.round();
        let Ok(tiles) = self.upload(&part) else { return };
        let Some((bmp, ..)) = tiles.first() else { return };
        let _ = (|| -> Result<()> {
            unsafe {
                let e = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
                e.SetInput(0, bmp, true);
                set_f32(&e, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, sigma * k)?;
                set_u32(&e, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_BORDER_MODE_HARD.0 as u32)?;
                let out = e.GetOutput()?;
                let m = scale_translate(1.0 / k, dst.l + src.l / k, dst.t + src.t / k);
                self.clip_round(clip, radius, || {
                    self.with(m, || {
                        self.dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER)
                    })
                });
            }
            Ok(())
        })();
    }

    /// Records drawing commands in device coordinates. Do not call this inside a clip or
    /// a layer, because the render target changes for a moment.
    pub fn record(&self, f: impl FnOnce()) -> Option<ID2D1CommandList> {
        unsafe {
            let list = self.dc.CreateCommandList().ok()?;
            let old = self.dc.GetTarget().ok();
            self.dc.SetTarget(&list);
            f();
            self.dc.SetTarget(old.as_ref());
            list.Close().ok()?;
            Some(list)
        }
    }
    /// Draws recorded commands. The shadow is given as blur, vertical offset and color.
    pub fn draw_list(&self, list: &ID2D1CommandList, shadow: Option<(f32, f32, Color)>) {
        let m = self.current.get();
        let k = self.scale.get() * (m.M11 * m.M11 + m.M12 * m.M12).sqrt();
        unsafe {
            self.dc.SetTransform(&identity());
            if let Some((blur, dy, color)) = shadow {
                let _ = (|| -> Result<()> {
                    let e = self.dc.CreateEffect(&CLSID_D2D1Shadow)?;
                    e.SetInput(0, list, true);
                    set_f32(&e, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, (blur * k).min(80.0))?;
                    let mut b = [0u8; 16];
                    for (i, v) in [color.r, color.g, color.b, color.a].iter().enumerate() {
                        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
                    }
                    e.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &b)?;
                    let o = Vector2 { X: 0.0, Y: dy * k };
                    let i = e.GetOutput()?;
                    self.dc.DrawImage(&i, Some(&o), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                    Ok(())
                })();
            }
            self.dc.DrawImage(list, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        }
        self.set_transform(m);
    }
    /// Runs `f` with a blend mode that keeps the darker color of each channel.
    pub fn darken(&self, f: impl FnOnce()) {
        unsafe {
            self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_MIN);
            f();
            self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    // --- Icons and text ---

    /// Draws an icon centered in `r`. The icon is `size` units wide.
    pub fn icon(&self, name: &'static str, r: Rect, size: f32, c: Color) {
        self.icon_with(name, r, size, c, 0.0)
    }
    /// An icon with heavier lines, for small sizes and for icons on pictures.
    pub fn icon_bold(&self, name: &'static str, r: Rect, size: f32, c: Color) {
        self.icon_with(name, r, size, c, 0.55)
    }
    fn icon_with(&self, name: &'static str, r: Rect, size: f32, c: Color, extra: f32) {
        let Ok((g, grid)) = icons::geometry(&self.g.factory, name) else { return };
        let s = self.scale.get();
        let snap = |v: f32| (v * s).round() / s;
        let o = pt(snap(r.center().x - size / 2.0), snap(r.center().y - size / 2.0));
        self.with(scale_translate(size / grid, o.x, o.y), || {
            self.fill_geo(&g, c);
            if extra > 0.0 {
                self.stroke_geo(&g, extra, c);
            }
        });
    }

    fn format(&self, st: &TextStyle) -> Result<IDWriteTextFormat> {
        let family = if !st.family.is_empty() {
            st.family
        } else if st.size >= 20.0 {
            "Segoe UI Variable Display"
        } else if st.size < 11.0 {
            "Segoe UI Variable Small"
        } else {
            "Segoe UI Variable Text"
        };
        let key = ((st.size * 64.0) as u32, st.weight, family);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let f = unsafe {
            let f = self.g.dwrite.CreateTextFormat(
                &HSTRING::from(font_or_fallback(&self.g, family)),
                None,
                DWRITE_FONT_WEIGHT(st.weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                st.size,
                &HSTRING::from("en-us"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Ok(f)
    }

    pub fn layout(&self, s: &str, st: &TextStyle, w: f32, h: f32) -> Option<IDWriteTextLayout> {
        let f = self.format(st).ok()?;
        let u: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.g.dwrite.CreateTextLayout(&u, &f, w.max(0.0), h.max(0.0)).ok()?;
            let _ = l.SetTextAlignment(match st.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = l.SetParagraphAlignment(if st.top { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
            if st.wrap {
                let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                if let Ok(sign) = self.g.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let _ = l.SetTrimming(&trim, &sign);
                }
            }
            Some(l)
        }
    }
    pub fn draw_layout(&self, l: &IDWriteTextLayout, at: Pt, c: Color) {
        unsafe {
            let rt: &ID2D1RenderTarget = &self.dc;
            rt.DrawTextLayout(at.v(), l, self.solid(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT)
        }
    }
    pub fn text(&self, s: &str, r: Rect, st: &TextStyle) {
        if crate::testing::checks_texts() {
            let (w, h) = self.measure(s, st, r.w());
            crate::testing::text_fits(s, if st.wrap { h - r.h() } else { w - r.w() });
        }
        if let Some(l) = self.layout(s, st, r.w(), r.h()) {
            self.draw_layout(&l, r.tl(), st.color);
        }
    }
    /// Text size in drawing units. `max_w` applies only to wrapped styles.
    pub fn measure(&self, s: &str, st: &TextStyle, max_w: f32) -> (f32, f32) {
        let w = if st.wrap { max_w } else { 1e5 };
        let Some(l) = self.layout(s, &TextStyle { top: true, align: Align::Left, ..*st }, w, 1e5) else {
            return (0.0, 0.0);
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        (m.widthIncludingTrailingWhitespace.ceil(), m.height.ceil())
    }

    // --- Render to image ---

    pub fn target_bitmap(&self, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                None,
                0,
                &Self::bitmap_props(D2D1_BITMAP_OPTIONS_TARGET),
            )
        }
    }
    pub fn surface_bitmap(&self, surface: &IDXGISurface, target: bool) -> Result<ID2D1Bitmap1> {
        let mut p = Self::bitmap_props(if target {
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW
        } else {
            D2D1_BITMAP_OPTIONS_NONE
        });
        if !target {
            p.pixelFormat.alphaMode = D2D1_ALPHA_MODE_IGNORE;
        }
        unsafe { self.dc.CreateBitmapFromDxgiSurface(surface, Some(&p)) }
    }

    /// Copies the pixels of a GPU bitmap to memory.
    pub fn read_back(&self, b: &ID2D1Bitmap1, w: u32, h: u32, out: &mut Vec<u8>) -> Result<()> {
        unsafe {
            let cpu = self.dc.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                None,
                0,
                &Self::bitmap_props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            cpu.CopyFromBitmap(None, b, Some(&D2D_RECT_U { left: 0, top: 0, right: w, bottom: h }))?;
            let m = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            for y in 0..h as usize {
                out.extend_from_slice(std::slice::from_raw_parts(m.bits.add(y * m.pitch as usize), w as usize * 4));
            }
            cpu.Unmap()
        }
    }

    /// Draws with `f` into a new image. Large images are drawn in strips, thus `f` can run
    /// more than one time.
    pub fn render_image(&self, w: u32, h: u32, mut f: impl FnMut(&Canvas)) -> Result<Image> {
        let (w, h) = (w.max(1), h.max(1));
        let saved = (self.scale.get(), self.base.get(), self.current.get());
        let strips: Vec<(u32, u32, u32, u32)> = (0..h.div_ceil(TARGET))
            .flat_map(|ty| {
                (0..w.div_ceil(TARGET)).map(move |tx| {
                    let (x, y) = (tx * TARGET, ty * TARGET);
                    (x, y, TARGET.min(w - x), TARGET.min(h - y))
                })
            })
            .collect();
        let mut px = if strips.len() > 1 { vec![0u8; (w * h * 4) as usize] } else { Vec::with_capacity((w * h * 4) as usize) };
        for &(x, y, tw, th) in &strips {
            let b = self.target_bitmap(tw, th)?;
            unsafe {
                self.scale.set(1.0);
                self.dc.SetTarget(&b);
                self.dc.SetDpi(96.0, 96.0);
                self.dc.BeginDraw();
                self.base.set(scale_translate(1.0, -(x as f32), -(y as f32)));
                self.set_transform(identity());
                self.dc.Clear(Some(&Color::CLEAR.d2d()));
                f(self);
                let r = self.dc.EndDraw(None, None);
                self.dc.SetTarget(None);
                r?;
            }
            if strips.len() == 1 {
                self.read_back(&b, tw, th, &mut px)?;
            } else {
                let mut part = Vec::with_capacity((tw * th * 4) as usize);
                self.read_back(&b, tw, th, &mut part)?;
                for (i, row) in part.chunks_exact(tw as usize * 4).enumerate() {
                    let o = ((y as usize + i) * w as usize + x as usize) * 4;
                    px[o..o + row.len()].copy_from_slice(row);
                }
            }
        }
        self.scale.set(saved.0);
        self.base.set(saved.1);
        self.current.set(saved.2);
        self.images.borrow_mut().retain(|_, v| v.owner.strong_count() > 0);
        Ok(Image::new(w, h, px))
    }
}

pub fn set_f32(e: &ID2D1Effect, prop: u32, v: f32) -> Result<()> {
    unsafe { e.SetValue(prop, D2D1_PROPERTY_TYPE_FLOAT, &v.to_ne_bytes()) }
}
pub fn set_u32(e: &ID2D1Effect, prop: u32, v: u32) -> Result<()> {
    unsafe { e.SetValue(prop, D2D1_PROPERTY_TYPE_ENUM, &v.to_ne_bytes()) }
}

/// Windows 10 does not have the variable Segoe font. Then the classic one is used.
fn font_or_fallback(g: &Gfx, family: &str) -> String {
    if family.starts_with("Segoe UI Variable") {
        let found = unsafe {
            let mut coll = None;
            let _ = g.dwrite.cast::<IDWriteFactory>().map(|f| f.GetSystemFontCollection(&mut coll, false));
            let (mut idx, mut ok) = (0u32, windows::core::BOOL(0));
            coll.map(|c| {
                let _ = c.FindFamilyName(&HSTRING::from(family), &mut idx, &mut ok);
                ok.as_bool()
            })
            .unwrap_or(false)
        };
        if !found {
            return "Segoe UI".into();
        }
    }
    family.into()
}

/// A blurred rounded square. Only the alpha channel is used, as an opacity mask.
fn shadow_texture(radius: usize, blur: usize) -> Image {
    let half = radius + blur * 2;
    let n = half * 2 + 1;
    let mut a = vec![0f32; n * n];
    let (lo, hi, r) = (blur as f32, (n - blur) as f32, radius as f32);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let qx = (lo + r - fx).max(fx - (hi - r)).max(0.0);
            let qy = (lo + r - fy).max(fy - (hi - r)).max(0.0);
            a[y * n + x] = (r + 0.5 - (qx * qx + qy * qy).sqrt()).clamp(0.0, 1.0);
        }
    }
    // Three box passes are close to a Gaussian blur with a sigma of about blur / 2.6.
    let bw = ((blur as f32 / 3.0).round() as usize).max(1);
    let mut tmp = vec![0f32; n * n];
    for _ in 0..3 {
        for (src_is_a, stride, step) in [(true, 1usize, n), (false, n, 1usize)] {
            let (src, dst) = if src_is_a { (&a, &mut tmp) } else { (&tmp, &mut a) };
            for line in 0..n {
                let base = line * step;
                let get = |i: isize| if i < 0 || i >= n as isize { 0.0 } else { src[base + i as usize * stride] };
                let mut sum: f32 = (-(bw as isize)..=bw as isize).map(get).sum();
                for i in 0..n {
                    dst[base + i * stride] = sum / (2 * bw + 1) as f32;
                    sum += get(i as isize + bw as isize + 1) - get(i as isize - bw as isize);
                }
            }
        }
    }
    let px = a
        .iter()
        .flat_map(|v| {
            let q = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            [q, q, q, q]
        })
        .collect();
    Image::new(n as u32, n as u32, px)
}
