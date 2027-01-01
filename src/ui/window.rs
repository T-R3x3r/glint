//! Windows that show a `View`. Each window draws into a composition swap chain, thus all
//! windows can have per-pixel transparency.

use super::access::{self, Access, Node, Role};
use super::core::*;
use super::{menu, theme};
use crate::{app, testing};
use crate::gfx::*;
use crate::lang::tr;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Event {
    /// The user asks to close the window. Return true to keep it open.
    Close,
    Activated,
    Deactivated,
    /// Files that the user dropped, with the position in drawing units.
    Drop(Vec<PathBuf>, Pt),
    /// The position of a file drag above the window. `None` when it leaves.
    DragOver(Option<Pt>),
    Destroyed,
}

pub trait View: Any {
    fn ui(&mut self, ui: &mut Ui);
    fn event(&mut self, _w: &Win, _e: Event) -> bool {
        false
    }
    /// Forces the dark (true) or light (false) appearance.
    fn dark(&self) -> Option<bool> {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// A resizable application window with custom caption buttons.
    App,
    /// A borderless window without a taskbar button.
    Popup,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Backdrop {
    None,
    Mica,
    Acrylic,
}

#[derive(Clone)]
pub struct Opts {
    pub title: String,
    /// Screen pixels.
    pub rect: Rect,
    pub kind: Kind,
    pub topmost: bool,
    pub activate: bool,
    pub click_through: bool,
    /// The window opens without the keyboard focus and gets it after a click.
    pub click_focus: bool,
    /// Keeps the window out of screenshots and recordings.
    pub exclude: bool,
    pub backdrop: Backdrop,
    pub round: bool,
    /// Without a value, only round windows have a shadow.
    pub shadow: Option<bool>,
    pub min: (i32, i32),
    pub show: bool,
    pub scale: Option<f32>,
    /// The Tab key goes through all controls of the window.
    pub nav: bool,
    /// The window stays above this window and closes together with it.
    pub owner: Option<isize>,
}

impl Opts {
    pub fn app(title: &str, r: Rect) -> Opts {
        Opts {
            title: title.into(),
            rect: r,
            kind: Kind::App,
            topmost: false,
            activate: true,
            click_through: false,
            click_focus: false,
            exclude: false,
            backdrop: Backdrop::Mica,
            round: true,
            shadow: None,
            min: (480, 320),
            show: true,
            scale: None,
            nav: true,
            owner: None,
        }
    }
    pub fn popup(r: Rect) -> Opts {
        Opts {
            title: "Glint".into(),
            rect: r,
            kind: Kind::Popup,
            topmost: true,
            activate: false,
            click_through: false,
            click_focus: false,
            exclude: false,
            backdrop: Backdrop::None,
            round: false,
            shadow: None,
            min: (1, 1),
            show: true,
            scale: None,
            nav: false,
            owner: None,
        }
    }
}

pub struct WinCore {
    pub hwnd: HWND,
    pub opts: Opts,
    title: RefCell<String>,
    view: RefCell<Box<dyn View>>,
    canvas: Canvas,
    swap: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    bitmap: RefCell<Option<ID2D1Bitmap1>>,
    size: Cell<(u32, u32)>,
    scale: Cell<f32>,
    input: RefCell<Input>,
    mem: RefCell<Mem>,
    cursor: Cell<super::core::Cursor>,
    tracking: Cell<bool>,
    closing: Cell<bool>,
    caption: RefCell<Vec<Rect>>,
    hits: RefCell<Vec<Rect>>,
    max_button: Cell<Option<Rect>>,
    alpha: Cell<u8>,
    /// Creation number. Later windows are above earlier ones.
    pub order: u32,
    hidden: Cell<bool>,
    /// A frame is already requested. Only headless tests use this.
    queued: Cell<bool>,
    /// The pointer position of the last frame.
    framed_at: Cell<Pt>,
    /// The connection to screen readers.
    access: RefCell<Option<Access>>,
    /// The controls that screen readers know, and the control with the focus.
    told: RefCell<(Vec<Node>, Option<Id>)>,
}

pub type Win = Rc<WinCore>;

thread_local! {
    static WINDOWS: RefCell<HashMap<isize, Win>> = RefCell::new(HashMap::new());
}

const CLASS: PCWSTR = w!("GlintWindow");
const TIMER_WAKE: usize = 1;

thread_local! {
    /// Hidden windows of a test run that need a new frame.
    static HEADLESS: RefCell<Vec<isize>> = const { RefCell::new(vec![]) };
}

/// Draws each waiting window one time. One common timer treats all windows equally; separate
/// timers would let busy windows stop the others.
unsafe extern "system" fn headless_frames(_: HWND, _: u32, timer: usize, _: u32) {
    let _ = KillTimer(None, timer);
    for h in HEADLESS.with(|q| std::mem::take(&mut *q.borrow_mut())) {
        if let Some(w) = get(h) {
            w.queued.set(false);
            w.frame();
        }
    }
}

pub fn count() -> usize {
    WINDOWS.with(|m| m.borrow().len())
}
pub fn all() -> Vec<Win> {
    WINDOWS.with(|m| m.borrow().values().cloned().collect())
}
pub fn get(h: isize) -> Option<Win> {
    WINDOWS.with(|m| m.borrow().get(&h).cloned())
}
/// Finds an open window whose view has the type `T`.
pub fn find<T: View>() -> Option<Win> {
    all().into_iter().find(|w| w.is::<T>())
}

fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(inst.into()), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

fn dwm_u32(h: HWND, attr: DWMWINDOWATTRIBUTE, v: u32) -> bool {
    unsafe { DwmSetWindowAttribute(h, attr, &v as *const u32 as _, 4).is_ok() }
}

thread_local!(static NO_BACKDROP: Cell<bool> = const { Cell::new(false) });

/// Closes the window as its close button does. The view can ask about changes before.
pub fn ask_to_close(h: isize) {
    if let Some(w) = get(h) {
        if !w.event(Event::Close) {
            w.close();
        }
    }
}

/// Windows 10 cannot blur the desktop behind a window. There the window must be opaque.
pub fn has_backdrop() -> bool {
    !NO_BACKDROP.get()
}

pub fn open(mut opts: Opts, view: Box<dyn View>) -> Result<Win> {
    register();
    if opts.kind == Kind::App {
        // The complete window must fit on a small screen.
        let (r, room) = (opts.rect, monitor_at(opts.rect.center()).work);
        opts.rect = rect(r.l, r.t, r.w().min(room.w()), r.h().min(room.h())).clamp_into(&room);
    }
    let r = opts.rect.round();
    let (style, mut ex) = match opts.kind {
        Kind::App => (WS_OVERLAPPEDWINDOW, WS_EX_APPWINDOW),
        Kind::Popup => (WS_POPUP, WS_EX_TOOLWINDOW),
    };
    ex |= WS_EX_NOREDIRECTIONBITMAP;
    if opts.topmost {
        ex |= WS_EX_TOPMOST;
    }
    if !opts.activate && !opts.click_focus {
        ex |= WS_EX_NOACTIVATE;
    }
    if opts.click_through {
        ex |= WS_EX_TRANSPARENT | WS_EX_LAYERED;
    }
    let g = gfx();
    unsafe {
        let hwnd = CreateWindowExW(
            ex,
            CLASS,
            &HSTRING::from(&opts.title),
            style,
            r.l as i32,
            r.t as i32,
            r.w() as i32,
            r.h() as i32,
            opts.owner.map(|h| HWND(h as _)),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?;
        if opts.exclude && std::env::var_os("GLINT_SHOW_IN_CAPTURE").is_none() {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        let dark = view.dark().unwrap_or(theme::is_dark());
        dwm_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
        // The system connects round corners with a shadow.
        if opts.round && opts.shadow != Some(false) {
            dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
            if opts.kind == Kind::Popup && opts.backdrop == Backdrop::None {
                // The system border would cover the edge lines that these windows draw.
                dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
            }
        } else if opts.kind == Kind::Popup {
            dwm_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
            if opts.shadow == Some(true) {
                dwm_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
                // A frame gives the window the standard shadow.
                dwm_u32(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_ENABLED.0 as u32);
                let m = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 1 };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            }
        }
        if opts.backdrop != Backdrop::None {
            // A frame that covers the complete window also contains the title bar buttons of the
            // system. The material is visible in the complete window with one line of frame too.
            let m = match opts.backdrop {
                Backdrop::Mica => MARGINS { cyBottomHeight: 1, ..Default::default() },
                _ => MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 },
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            let v = if opts.backdrop == Backdrop::Mica { DWMSBT_MAINWINDOW } else { DWMSBT_TRANSIENTWINDOW };
            NO_BACKDROP.set(!dwm_u32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, v.0 as u32));
        }
        if opts.click_through {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut rc = RECT::default();
        GetClientRect(hwnd, &mut rc)?;
        let size = ((rc.right.max(1)) as u32, (rc.bottom.max(1)) as u32);

        let factory: IDXGIFactory2 = g.dxgi.GetAdapter()?.GetParent()?;
        let swap = factory.CreateSwapChainForComposition(
            &g.d3d,
            &DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            },
            None,
        )?;
        let target = g.dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual = g.dcomp.CreateVisual()?;
        visual.SetContent(&swap)?;
        target.SetRoot(&visual)?;
        g.dcomp.Commit()?;
        let dpi = testing::fake().map_or(GetDpiForWindow(hwnd) as f32 / 96.0, |f| f.scale);
        let scale = opts.scale.unwrap_or(dpi);
        let win = Rc::new(WinCore {
            hwnd,
            title: RefCell::new(opts.title.clone()),
            view: RefCell::new(view),
            canvas: Canvas::new(g)?,
            swap,
            _target: target,
            _visual: visual,
            bitmap: RefCell::new(None),
            size: Cell::new(size),
            scale: Cell::new(scale),
            input: Default::default(),
            mem: Default::default(),
            cursor: Default::default(),
            tracking: Cell::new(false),
            closing: Cell::new(false),
            caption: Default::default(),
            hits: Default::default(),
            max_button: Cell::new(None),
            alpha: Cell::new(255),
            queued: Cell::new(false),
            framed_at: Cell::new(pt(-1.0, -1.0)),
            order: {
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            hidden: Cell::new(false),
            // Screen readers do not need windows that ignore the mouse.
            access: RefCell::new((!opts.click_through).then(|| Access::new(hwnd))),
            told: Default::default(),
            opts: opts.clone(),
        });
        WINDOWS.with(|m| m.borrow_mut().insert(hwnd.0 as isize, win.clone()));
        if opts.kind == Kind::App {
            // The caption area belongs to the client area. `opts.rect` is the visible area, but
            // the system keeps an invisible resize border at the left, the right and the bottom.
            let b = GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
            let (x, y, w, h) = (r.l as i32 - b, r.t as i32, r.w() as i32 + 2 * b, r.h() as i32 + b);
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        super::drop::register(hwnd);
        win.sync_mouse();
        testing::mark(&format!("window \"{}\" created", opts.title));
        win.frame();
        if opts.show {
            win.show();
        }
        testing::mark(&format!("window \"{}\" drawn", opts.title));
        Ok(win)
    }
}

impl WinCore {
    pub fn is_hidden(&self) -> bool {
        self.hidden.get()
    }
    pub fn set_title(&self, title: &str) {
        *self.title.borrow_mut() = title.into();
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(title));
        }
    }
    pub fn opacity(&self) -> f32 {
        self.alpha.get() as f32 / 255.0
    }
    pub fn show(&self) {
        self.hidden.set(false);
        if testing::headless() {
            return;
        }
        unsafe {
            if self.opts.activate {
                let _ = ShowWindow(self.hwnd, if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
                app::force_foreground(self.hwnd);
            } else {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }
    pub fn hide(&self) {
        self.hidden.set(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    pub fn visible(&self) -> bool {
        if testing::headless() {
            return !self.hidden.get();
        }
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }
    pub fn close(&self) {
        if !self.closing.replace(true) {
            let h = self.hwnd.0 as isize;
            app::defer(move || unsafe {
                let _ = DestroyWindow(HWND(h as _));
            });
        }
    }
    /// Removes the window at once. Only for the end of the process.
    pub fn destroy(&self) {
        self.closing.set(true);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
    pub fn invalidate(&self) {
        if testing::headless() {
            // Hidden windows get no paint messages.
            if !self.queued.replace(true) {
                let first = HEADLESS.with(|q| {
                    q.borrow_mut().push(self.hwnd.0 as isize);
                    q.borrow().len() == 1
                });
                if first {
                    unsafe { SetTimer(None, 0, 10, Some(headless_frames)) };
                }
            }
            return;
        }
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    pub fn is<T: View>(&self) -> bool {
        self.view.try_borrow().is_ok_and(|v| (&**v as &dyn Any).is::<T>())
    }
    /// Gives access to the view if it has the type `T` and is not in use.
    pub fn with<T: View, R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut v = self.view.try_borrow_mut().ok()?;
        let t = (&mut **v as &mut dyn Any).downcast_mut::<T>()?;
        let r = f(t);
        drop(v);
        self.invalidate();
        Some(r)
    }
    pub fn scale(&self) -> f32 {
        self.scale.get()
    }
    pub fn screen_rect(&self) -> Rect {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
        }
        Rect { l: r.left as f32, t: r.top as f32, r: r.right as f32, b: r.bottom as f32 }
    }
    pub fn set_rect(&self, r: Rect) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                r.l.round() as i32,
                r.t.round() as i32,
                r.w().round() as i32,
                r.h().round() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    pub fn set_pos(&self, p: Pt) {
        unsafe {
            let f = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE;
            let _ = SetWindowPos(self.hwnd, None, p.x.round() as i32, p.y.round() as i32, 0, 0, f);
        }
    }
    /// Sets the opacity of the complete window, including its shadow.
    pub fn set_alpha(&self, a: f32) {
        let v = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.alpha.replace(v) == v {
            return;
        }
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_LAYERED.0 == 0 {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as isize);
            }
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), v, LWA_ALPHA);
        }
    }
    /// Clears the button state. A drag-and-drop loop takes the release event of the mouse.
    pub fn release_mouse(&self) {
        self.input.borrow_mut().down = false;
        self.sync_mouse();
        self.invalidate();
    }
    pub fn set_click_through(&self, on: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let ex = if on { ex | (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 } else { ex & !WS_EX_TRANSPARENT.0 };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex as isize);
            if on {
                let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), self.alpha.get(), LWA_ALPHA);
                // The system sends no message when the pointer leaves a window of this type.
                self.input.borrow_mut().inside = false;
                self.tracking.set(false);
            }
        }
    }
    /// Limits the window to an area (drawing units). The mouse goes through all other parts.
    pub fn set_area(&self, r: Rect) {
        let r = r.scale(self.scale.get());
        unsafe {
            let area = CreateRectRgn(r.l.floor() as i32, r.t.floor() as i32, r.r.ceil() as i32, r.b.ceil() as i32);
            // The window owns the area if the call is successful.
            if SetWindowRgn(self.hwnd, Some(area), false) == 0 {
                let _ = DeleteObject(area.into());
            }
        }
    }

    fn sync_mouse(&self) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(self.hwnd, &mut p);
            let s = self.scale.get();
            let (w, h) = self.size.get();
            let mut i = self.input.borrow_mut();
            i.mouse = pt(p.x as f32 / s, p.y as f32 / s);
            i.inside = p.x >= 0 && p.y >= 0 && p.x < w as i32 && p.y < h as i32;
        }
    }

    fn target(&self) -> Result<ID2D1Bitmap1> {
        if let Some(b) = &*self.bitmap.borrow() {
            return Ok(b.clone());
        }
        let surface: IDXGISurface = unsafe { self.swap.GetBuffer(0)? };
        let b = self.canvas.surface_bitmap(&surface, true)?;
        *self.bitmap.borrow_mut() = Some(b.clone());
        Ok(b)
    }

    /// Runs the view one time and shows the result.
    pub fn frame(self: &Rc<Self>) {
        if self.closing.get() {
            return;
        }
        let Ok(mut view) = self.view.try_borrow_mut() else { return };
        let Ok(mut mem) = self.mem.try_borrow_mut() else { return };
        let target = match self.target() {
            Ok(t) => t,
            Err(e) => {
                crate::log!("window surface: {e}");
                // The editors store their changes before the restart.
                drop(mem);
                drop(view);
                if gfx().lost() {
                    app::restart_after_device_loss("warm");
                }
                return;
            }
        };
        let input = self.input.borrow().clone();
        self.input.borrow_mut().end_frame();
        self.framed_at.set(input.mouse);
        let th = match view.dark() {
            Some(true) => theme::dark(),
            Some(false) => theme::light(),
            None => theme::current(),
        };
        let s = self.scale.get();
        let (pw, ph) = self.size.get();
        let c = &self.canvas;
        c.begin(&target, s);
        c.clear(Color::CLEAR);
        let size = rect(0.0, 0.0, pw as f32 / s, ph as f32 / s);
        let mut ui = Ui::new(c, &input, &mut mem, th, size, self.hwnd.0 as isize);
        ui.nav = self.opts.nav;
        ui.mica = self.opts.backdrop == Backdrop::Mica && has_backdrop() && !testing::headless();
        view.ui(&mut ui);
        ui.finish();
        let (anim, wake, cursor, deferred, close, menu_req, caret) =
            (ui.animating, ui.wake, ui.cursor, std::mem::take(&mut ui.deferred), ui.close, ui.menu.take(), ui.caret_at);
        *self.caption.borrow_mut() = std::mem::take(&mut mem.caption_rects);
        *self.hits.borrow_mut() = std::mem::take(&mut mem.hit_rects);
        self.max_button.set(mem.max_button);
        let events = self.tell_reader(&mem);
        drop(mem);
        drop(view);
        drop(target);
        let drawn = c.end();
        unsafe {
            let hr = self.swap.Present(1, DXGI_PRESENT(0));
            if drawn.is_err() || hr.is_err() {
                crate::log!("present failed: {drawn:?} {hr:?}");
                *self.bitmap.borrow_mut() = None;
                if gfx().lost() {
                    app::restart_after_device_loss("warm");
                }
            }
        }
        if let Some(e) = events {
            e.raise();
        }
        if self.cursor.replace(cursor) != cursor && input.inside {
            set_cursor(cursor);
        }
        if anim || input.acted() {
            self.invalidate();
        }
        if let Some(w) = wake.filter(|_| !anim) {
            unsafe { SetTimer(Some(self.hwnd), TIMER_WAKE, (w * 1000.0).ceil().max(1.0) as u32, None) };
        }
        if let Some(r) = caret {
            self.place_ime(r.scale(s));
        }
        for f in deferred {
            app::defer(f);
        }
        if let Some(m) = menu_req {
            self.open_menu(m);
        }
        if close {
            self.close();
        }
    }

    /// Sends changed controls to screen readers.
    fn tell_reader(&self, mem: &Mem) -> Option<accesskit_windows::QueuedEvents> {
        let mut access = self.access.try_borrow_mut().ok()?;
        let mut told = self.told.try_borrow_mut().ok()?;
        let focus = mem.focus.or(mem.kb);
        if told.0 == mem.nodes_last && told.1 == focus {
            return None;
        }
        access.as_mut()?.update(|| {
            *told = (mem.nodes_last.clone(), focus);
            access::tree(&self.title.borrow(), &told.0, focus, self.scale.get())
        })
    }

    fn open_menu(&self, m: MenuRequest) {
        let o = self.client_origin();
        let anchor = m.anchor.scale(self.scale.get()).offset(o.x, o.y);
        let h = self.hwnd.0 as isize;
        let id = m.id;
        let done = move |pick| {
            let Some(w) = get(h) else { return };
            let mut mem = w.mem.borrow_mut();
            mem.menu_closed = Some((id, std::time::Instant::now()));
            mem.menu_open = false;
            if let Some(n) = pick {
                mem.menu_result = Some((id, n));
            }
            drop(mem);
            w.invalidate();
        };
        self.mem.borrow_mut().menu_open = true;
        app::defer(move || menu::open(anchor, m.items, m.min_w, done));
    }

    pub fn client_origin(&self) -> Pt {
        let mut p = POINT::default();
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut p);
        }
        pt(p.x as f32, p.y as f32)
    }

    fn place_ime(&self, r: Rect) {
        unsafe {
            let imc = ImmGetContext(self.hwnd);
            if !imc.is_invalid() {
                let f = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: POINT { x: r.l as i32, y: r.t as i32 },
                    ..Default::default()
                };
                let _ = ImmSetCompositionWindow(imc, &f);
                let _ = ImmReleaseContext(self.hwnd, imc);
            }
        }
    }

    pub fn event(self: &Rc<Self>, e: Event) -> bool {
        match self.view.try_borrow_mut() {
            Ok(mut v) => {
                let r = v.event(self, e);
                drop(v);
                self.invalidate();
                r
            }
            Err(_) => false,
        }
    }

    /// Finds the window part at `p` (drawing units).
    fn hit_test(&self, p: Pt) -> u32 {
        if self.max_button.get().is_some_and(|r| r.contains(p)) {
            return HTMAXBUTTON;
        }
        let on_widget = self.hits.borrow().iter().any(|r| r.contains(p));
        if !on_widget && self.caption.borrow().iter().any(|r| r.contains(p)) {
            return HTCAPTION;
        }
        HTCLIENT
    }

    /// Moves the pointer. Frames find the widget below the pointer for the next press, thus a
    /// new position needs a frame before the press.
    fn mouse_at(self: &Rc<Self>, p: Pt) {
        let old = {
            let mut i = self.input.borrow_mut();
            i.mouse = p;
            std::mem::replace(&mut i.inside, true).then_some(self.framed_at.get())
        };
        if old != Some(p) {
            self.frame();
        }
    }

    /// Feeds synthetic input. The interface tests use this function.
    pub fn inject(self: &Rc<Self>, f: impl FnOnce(&mut Input)) {
        f(&mut self.input.borrow_mut());
        self.frame();
    }

    /// The controls of the last frame, for the interface tests.
    pub fn controls(&self) -> Vec<serde_json::Value> {
        let m = self.mem.borrow();
        let focus = m.focus.or(m.kb);
        let row = |n: &Node| {
            serde_json::json!({
                "role": format!("{:?}", n.role), "name": n.name, "text": n.text, "on": n.on, "range": n.range,
                "enabled": n.enabled, "focus": focus == Some(n.id), "x": n.r.center().x, "y": n.r.center().y
            })
        };
        m.nodes_last.iter().map(row).collect()
    }

    /// Draws the view into an image with the current state.
    pub fn snapshot(&self) -> Option<Image> {
        let mut view = self.view.try_borrow_mut().ok()?;
        let s = self.scale.get();
        let (w, h) = self.size.get();
        let th = match view.dark() {
            Some(true) => theme::dark(),
            Some(false) => theme::light(),
            None => theme::current(),
        };
        let live = self.input.borrow();
        let input = Input { mouse: live.mouse, inside: live.inside, down: live.down, ..Default::default() };
        let mut mem = self.mem.borrow_mut();
        crate::gfx::render_image(w, h, |c| {
            c.set_scale(s);
            let mut ui = Ui::new(c, &input, &mut mem, th, rect(0.0, 0.0, w as f32 / s, h as f32 / s), 0);
            ui.nav = self.opts.nav;
            view.ui(&mut ui);
            ui.finish();
        })
        .ok()
    }
}

pub fn set_cursor(c: super::core::Cursor) {
    use super::core::Cursor as C;
    unsafe {
        let name = match c {
            C::Arrow => IDC_ARROW,
            C::Hand | C::Grab => IDC_HAND,
            C::IBeam => IDC_IBEAM,
            C::Cross => {
                SetCursor(Some(cross_cursor()));
                return;
            }
            C::SizeWE => IDC_SIZEWE,
            C::SizeNS => IDC_SIZENS,
            C::SizeNWSE => IDC_SIZENWSE,
            C::SizeNESW => IDC_SIZENESW,
            C::Move => IDC_SIZEALL,
        };
        SetCursor(LoadCursorW(None, name).ok());
    }
}

/// A thin crosshair with an open center, readable on light and dark content.
fn cross_cursor() -> HCURSOR {
    thread_local!(static CROSS: Cell<isize> = const { Cell::new(0) });
    if CROSS.get() != 0 {
        return HCURSOR(CROSS.get() as _);
    }
    let k = monitor_at(cursor_pos()).scale;
    let (arm, half) = ((13.0 * k).round() as i32, (16.0 * k).ceil() as i32);
    let size = half * 2 + 1;
    let (gap, ring, t) = ((3.0 * k).round() as i32, 5.5 * k, (k / 2.0).floor() as i32);
    let img = render_image(size as u32, size as u32, |c| {
        let m = pt(half as f32 + 0.5, half as f32 + 0.5);
        for (grow, col) in [(1, rgba(0, 0.45)), (0, Color::WHITE)] {
            let g = grow as f32;
            let w = (1 + 2 * t) as f32;
            for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
                let (a, b) = (gap as f32, arm as f32);
                let mid = pt(m.x + dx as f32 * (a + b) / 2.0, m.y + dy as f32 * (a + b) / 2.0);
                let (rw, rh) = if dx == 0 { (w, b - a) } else { (b - a, w) };
                c.fill(Rect::centered(mid, rw + 2.0 * g, rh + 2.0 * g).round(), col);
            }
            c.stroke_circle(m, ring, 1.0 + 2.0 * g, col.alpha(0.75));
        }
    });
    let h = img.ok().and_then(|i| image_cursor(&i, half as u32, half as u32)).unwrap_or_else(|| unsafe {
        LoadCursorW(None, IDC_CROSS).unwrap_or_default()
    });
    CROSS.set(h.0 as isize);
    h
}

/// Creates a mouse pointer from an image.
pub fn image_cursor(img: &Image, x: u32, y: u32) -> Option<HCURSOR> {
    unsafe {
        let mut d = crate::capture::Dib::new(img.w as i32, img.h as i32).ok()?;
        // Pointers use straight alpha.
        let rgba = img.to_rgba();
        for (o, s) in d.bytes().as_chunks_mut::<4>().0.iter_mut().zip(rgba.as_chunks::<4>().0) {
            o.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
        let mask = CreateBitmap(img.w as i32, img.h as i32, 1, 1, None);
        let color = d.take_bitmap();
        let ii = ICONINFO { fIcon: false.into(), xHotspot: x, yHotspot: y, hbmMask: mask, hbmColor: color };
        let h = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        h.map(|h| HCURSOR(h.0))
    }
}

fn lparam_pt(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, ((l.0 >> 16) & 0xffff) as i16 as i32)
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(win) = get(h.0 as isize) else {
        return DefWindowProcW(h, msg, wp, lp);
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&win, h, msg, wp, lp))) {
        Ok(Some(r)) => r,
        Ok(None) => DefWindowProcW(h, msg, wp, lp),
        Err(_) => {
            crate::log!("panic in window procedure, message {msg:#x}");
            LRESULT(0)
        }
    }
}

unsafe fn handle(win: &Win, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let zero = Some(LRESULT(0));
    let app_kind = win.opts.kind == Kind::App;
    let mods = |i: &mut Input| {
        i.ctrl = key_down(VK_CONTROL);
        i.shift = key_down(VK_SHIFT);
        i.alt = key_down(VK_MENU);
        i.space = key_down(VK_SPACE);
    };
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(h), None);
            win.frame();
            zero
        }
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_TIMER if wp.0 == TIMER_WAKE => {
            let _ = KillTimer(Some(h), TIMER_WAKE);
            win.frame();
            zero
        }
        WM_NCCALCSIZE if app_kind && wp.0 != 0 => {
            let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = p.rgrc[0].top;
            DefWindowProcW(h, msg, wp, lp);
            p.rgrc[0].top = top;
            if IsZoomed(h).as_bool() {
                let dpi = GetDpiForWindow(h);
                p.rgrc[0].top += GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            }
            zero
        }
        WM_NCHITTEST => {
            if app_kind {
                let r = DefWindowProcW(h, msg, wp, lp);
                if r.0 as u32 != HTCLIENT {
                    return Some(r);
                }
            }
            let (x, y) = lparam_pt(lp);
            let mut p = POINT { x, y };
            let _ = ScreenToClient(h, &mut p);
            let s = win.scale.get();
            if app_kind && !IsZoomed(h).as_bool() && p.y < (5.0 * s) as i32 {
                return Some(LRESULT(HTTOP as isize));
            }
            Some(LRESULT(win.hit_test(pt(p.x as f32 / s, p.y as f32 / s)) as isize))
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE if app_kind => {
            // The system sends non-client messages for the maximize button. The view still
            // needs the pointer position to draw the hover state.
            win.sync_mouse();
            if msg == WM_NCMOUSELEAVE {
                win.input.borrow_mut().inside = false;
            }
            win.invalidate();
            None
        }
        WM_NCLBUTTONDOWN if wp.0 as u32 == HTMAXBUTTON => zero,
        WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
            let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
            zero
        }
        WM_GETMINMAXINFO => {
            let p = &mut *(lp.0 as *mut MINMAXINFO);
            let s = win.scale.get();
            // The complete window must fit on a small screen.
            let room = monitor_at(win.screen_rect().center()).work;
            let min = |v: i32, room: f32| (v as f32 * s).min(room) as i32;
            p.ptMinTrackSize = POINT { x: min(win.opts.min.0, room.w()), y: min(win.opts.min.1, room.h()) };
            zero
        }
        WM_SIZE => {
            let (w, hh) = ((lp.0 & 0xffff) as u32, ((lp.0 >> 16) & 0xffff) as u32);
            if w > 0 && hh > 0 && (w, hh) != win.size.get() {
                win.size.set((w, hh));
                *win.bitmap.borrow_mut() = None;
                if let Err(e) = win.swap.ResizeBuffers(0, w, hh, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) {
                    crate::log!("resize failed: {e}");
                }
                win.frame();
            }
            zero
        }
        WM_DPICHANGED => {
            if win.opts.scale.is_none() {
                win.scale.set((wp.0 & 0xffff) as f32 / 96.0);
                let r = &*(lp.0 as *const RECT);
                if app_kind {
                    let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                win.invalidate();
            }
            zero
        }
        WM_MOUSEACTIVATE if !win.opts.activate && !win.opts.click_focus => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_GETOBJECT => {
            let answer = {
                let mut a = win.access.try_borrow_mut().ok()?;
                let tree = match win.mem.try_borrow() {
                    Ok(m) => access::tree(&win.title.borrow(), &m.nodes_last, m.focus.or(m.kb), win.scale.get()),
                    Err(_) => access::tree(&win.title.borrow(), &[], None, 1.0),
                };
                a.as_mut()?.answer(wp, lp, tree)
            };
            // The conversion can send messages to this window, thus no borrow is active here.
            answer.map(Into::into)
        }
        access::WM_ACCESS => {
            win.mem.borrow_mut().take_requests(h.0 as isize);
            win.frame();
            zero
        }
        WM_ACTIVATE => {
            let on = (wp.0 & 0xffff) as u32 != WA_INACTIVE;
            win.input.borrow_mut().focused = on;
            let events = win.access.try_borrow_mut().ok().and_then(|mut a| a.as_mut()?.focus(on));
            if let Some(e) = events {
                e.raise();
            }
            win.event(if on { Event::Activated } else { Event::Deactivated });
            None
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            set_cursor(win.cursor.get());
            Some(LRESULT(1))
        }
        WM_MOUSEMOVE => {
            let (x, y) = lparam_pt(lp);
            let s = win.scale.get();
            {
                let mut i = win.input.borrow_mut();
                let p = pt(x as f32 / s, y as f32 / s);
                if i.inside && i.mouse == p {
                    return zero;
                }
                i.mouse = p;
                i.inside = true;
                mods(&mut i);
            }
            if !win.tracking.replace(true) {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut t);
            }
            win.invalidate();
            zero
        }
        WM_MOUSELEAVE => {
            win.tracking.set(false);
            win.input.borrow_mut().inside = false;
            win.invalidate();
            zero
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP => {
            let (x, y) = lparam_pt(lp);
            let s = win.scale.get();
            win.mouse_at(pt(x as f32 / s, y as f32 / s));
            {
                let mut i = win.input.borrow_mut();
                mods(&mut i);
                match msg {
                    WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                        i.pressed = true;
                        i.down = true;
                        i.double = msg == WM_LBUTTONDBLCLK;
                    }
                    WM_LBUTTONUP => {
                        i.released = i.down;
                        i.down = false;
                    }
                    WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => i.rpressed = true,
                    WM_RBUTTONUP => i.rreleased = true,
                    WM_MBUTTONDOWN => {
                        i.mpressed = true;
                        i.mdown = true;
                    }
                    _ => i.mdown = false,
                }
            }
            match msg {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN => {
                    SetCapture(h);
                }
                WM_LBUTTONUP | WM_MBUTTONUP => {
                    let _ = ReleaseCapture();
                }
                _ => {}
            }
            win.frame();
            zero
        }
        WM_CAPTURECHANGED => {
            let lost = {
                let mut i = win.input.borrow_mut();
                let l = i.down;
                i.mdown = false;
                if l {
                    i.down = false;
                    i.released = true;
                }
                l
            };
            if lost {
                win.frame();
            }
            zero
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            {
                let mut i = win.input.borrow_mut();
                mods(&mut i);
                if msg == WM_MOUSEWHEEL {
                    i.wheel.y += d;
                } else {
                    i.wheel.x -= d;
                }
            }
            win.sync_mouse();
            win.frame();
            zero
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u16;
            {
                let mut i = win.input.borrow_mut();
                mods(&mut i);
                let k = Key { vk, ctrl: i.ctrl, shift: i.shift, alt: i.alt, repeat: lp.0 & (1 << 30) != 0 };
                i.keys.push(k);
            }
            win.frame();
            if msg == WM_SYSKEYDOWN && vk == VK_F4.0 {
                return None;
            }
            zero
        }
        WM_HOTKEY => {
            let (m, vk) = ((lp.0 & 0xffff) as u32, ((lp.0 >> 16) & 0xffff) as u16);
            let k = Key { vk, ctrl: m & MOD_CONTROL.0 != 0, shift: m & MOD_SHIFT.0 != 0, alt: m & MOD_ALT.0 != 0, repeat: false };
            win.input.borrow_mut().keys.push(k);
            win.frame();
            zero
        }
        WM_KEYUP | WM_SYSKEYUP => {
            {
                let mut i = win.input.borrow_mut();
                mods(&mut i);
                // Windows sends no key-down message for the PrintScreen key.
                if wp.0 as u16 == VK_SNAPSHOT.0 {
                    let k = Key { vk: VK_SNAPSHOT.0, ctrl: i.ctrl, shift: i.shift, alt: i.alt, repeat: false };
                    i.keys.push(k);
                }
            }
            win.frame();
            zero
        }
        WM_SYSCHAR => zero,
        WM_CHAR => {
            let u = wp.0 as u32;
            thread_local!(static HIGH: Cell<u32> = const { Cell::new(0) });
            let ch = match u {
                0xD800..=0xDBFF => {
                    HIGH.set(u);
                    None
                }
                0xDC00..=0xDFFF => char::from_u32(0x10000 + ((HIGH.take() & 0x3ff) << 10) + (u & 0x3ff)),
                _ => char::from_u32(u),
            };
            if let Some(c) = ch.filter(|c| !c.is_control()) {
                win.input.borrow_mut().text.push(c);
                win.frame();
            }
            zero
        }
        WM_CLOSE => {
            if !win.event(Event::Close) {
                win.close();
            }
            zero
        }
        WM_SETTINGCHANGE => {
            app::refresh_theme();
            dwm_u32(h, DWMWA_USE_IMMERSIVE_DARK_MODE, theme::is_dark() as u32);
            win.invalidate();
            None
        }
        WM_DESTROY => {
            win.closing.set(true);
            super::drop::revoke(h);
            if win.mem.try_borrow().is_ok_and(|m| m.menu_open) {
                app::defer(menu::close);
            }
            win.event(Event::Destroyed);
            None
        }
        WM_NCDESTROY => {
            WINDOWS.with(|m| m.borrow_mut().remove(&(h.0 as isize)));
            app::window_closed();
            None
        }
        _ => None,
    }
}

/// Minimize, maximize and close buttons in the Windows 11 style. Returns the used width.
pub fn caption_buttons(ui: &mut Ui, bar: Rect) -> f32 {
    let (w, h) = (46.0, bar.h().min(56.0));
    let zoomed = unsafe { ui.win != 0 && IsZoomed(HWND(ui.win as _)).as_bool() };
    let hwnd = ui.win;
    let names = [tr("Minimize"), if zoomed { tr("Restore") } else { tr("Maximize") }, tr("Close")];
    for (n, name) in ["min", "max", "close"].iter().enumerate() {
        let r = rect(bar.r - w * (3 - n) as f32, bar.t, w, h);
        let o = ui.interact(id(name) ^ 0xca, r);
        ui.node(o.id, r, Role::Button, names[n]).tab = false;
        let hot = match n {
            1 if ui.hovering(r) => 1.0,
            1 => 0.0,
            _ => o.h,
        };
        let (bg, fg) = if n == 2 {
            (rgb(0xc42b1c).alpha(hot * (1.0 - 0.1 * o.p)), ui.th.text.mix(Color::WHITE, hot))
        } else {
            (ui.th.subtle.alpha(hot).mix(ui.th.subtle_press, o.p), ui.th.text)
        };
        ui.c.fill(r, bg);
        let px = 1.0 / ui.c.px_scale();
        let c = pt((r.center().x / px).round() * px, (r.center().y / px).round() * px);
        match n {
            0 => ui.c.line_flat(pt(c.x - 5.0, c.y + px / 2.0), pt(c.x + 5.0, c.y + px / 2.0), px, fg),
            1 if zoomed => {
                ui.c.stroke_round(rect(c.x - 5.0, c.y - 3.0, 8.0, 8.0), 1.5, px, fg);
                ui.c.line_flat(pt(c.x - 2.5, c.y - 5.0), pt(c.x + 3.5, c.y - 5.0), px, fg);
                ui.c.line_flat(pt(c.x + 5.0, c.y - 3.5), pt(c.x + 5.0, c.y + 2.5), px, fg);
            }
            1 => ui.c.stroke_round(Rect::centered(c, 10.0, 10.0), 1.5, px, fg),
            _ => {
                ui.c.line(pt(c.x - 4.6, c.y - 4.6), pt(c.x + 4.6, c.y + 4.6), px * 1.1, fg);
                ui.c.line(pt(c.x + 4.6, c.y - 4.6), pt(c.x - 4.6, c.y + 4.6), px * 1.1, fg);
            }
        }
        if n == 1 {
            ui.m.max_button = Some(r);
        }
        // The system handles the mouse for the second button. A screen reader clicks it here.
        if o.clicked {
            ui.defer(move || unsafe {
                let h = HWND(hwnd as _);
                match n {
                    2 => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
                    _ if testing::headless() => {}
                    0 => _ = ShowWindow(h, SW_MINIMIZE),
                    _ => _ = ShowWindow(h, if zoomed { SW_RESTORE } else { SW_MAXIMIZE }),
                }
            });
        }
    }
    w * 3.0
}

pub struct Monitor {
    pub handle: HMONITOR,
    pub rect: Rect,
    pub work: Rect,
    pub scale: f32,
    pub primary: bool,
}

fn fake_monitor() -> Option<Monitor> {
    let f = testing::fake()?;
    let r = f.img.rect();
    Some(Monitor {
        handle: HMONITOR::default(),
        rect: r,
        work: Rect { b: r.b - 48.0 * f.scale, ..r },
        scale: f.scale,
        primary: true,
    })
}

pub fn monitors() -> Vec<Monitor> {
    if let Some(m) = fake_monitor() {
        return vec![m];
    }
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> windows::core::BOOL {
        (*(l.0 as *mut Vec<HMONITOR>)).push(m);
        true.into()
    }
    let mut v: Vec<HMONITOR> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.into_iter().filter_map(monitor_info).collect()
}

pub fn monitor_info(m: HMONITOR) -> Option<Monitor> {
    let f = |r: RECT| Rect { l: r.left as f32, t: r.top as f32, r: r.right as f32, b: r.bottom as f32 };
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            return None;
        }
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Some(Monitor {
            handle: m,
            rect: f(mi.monitorInfo.rcMonitor),
            work: f(mi.monitorInfo.rcWork),
            scale: dx as f32 / 96.0,
            primary: mi.monitorInfo.dwFlags & 1 != 0,
        })
    }
}

/// Moves the pointer by `d` screen pixels.
pub fn nudge_pointer(win: isize, d: Pt) {
    if testing::headless() {
        if let Some(w) = get(win) {
            let (p, s) = (w.input.borrow().mouse, w.scale.get());
            w.mouse_at(p + d * (1.0 / s));
        }
        return;
    }
    let p = cursor_pos() + d;
    unsafe {
        let _ = SetCursorPos(p.x.round() as i32, p.y.round() as i32);
    }
}

pub fn cursor_pos() -> Pt {
    if let Some(m) = fake_monitor() {
        return m.rect.center();
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    pt(p.x as f32, p.y as f32)
}

pub fn monitor_at(p: Pt) -> Monitor {
    if let Some(m) = fake_monitor() {
        return m;
    }
    unsafe {
        let m = MonitorFromPoint(POINT { x: p.x as i32, y: p.y as i32 }, MONITOR_DEFAULTTONEAREST);
        monitor_info(m).unwrap_or(Monitor {
            handle: m,
            rect: rect(0.0, 0.0, 1920.0, 1080.0),
            work: rect(0.0, 0.0, 1920.0, 1040.0),
            scale: 1.0,
            primary: true,
        })
    }
}

pub fn virtual_screen() -> Rect {
    if let Some(m) = fake_monitor() {
        return m.rect;
    }
    unsafe {
        rect(
            GetSystemMetrics(SM_XVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_YVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_CXVIRTUALSCREEN) as f32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN) as f32,
        )
    }
}
