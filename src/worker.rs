//! The worker process: it shows all windows and runs all captures.

use crate::command::Command;
use crate::history::Media;
use crate::lang::tr;
use crate::select::{self, Frozen, Mode, Request};
use crate::ui::window;
use crate::{annotate, app, capture, clipboard, cloud, dnd, gfx, history, ipc, pin, prefs, quick, record, scroll, settings, strip, studio, testing, toast, util};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::WM_ENDSESSION;

/// The idle time before the process ends when the settings do not keep it ready.
const IDLE_MS: u32 = 60_000;

thread_local! {
    /// The screen content that was captured during the start of the process.
    static EARLY: RefCell<Option<Frozen>> = const { RefCell::new(None) };
}

fn needs_screen(name: &str) -> bool {
    matches!(
        name,
        "all-in-one" | "capture-area" | "capture-window" | "capture-fullscreen" | "ocr" | "record" | "scrolling" | "self-timer"
    )
}

pub fn main(first: &str) {
    let cmd = Command::parse(first);
    testing::start_clock(&cmd);
    testing::mark("process runs");
    // Drag and drop needs a single-threaded apartment. This comes before all other COM calls of
    // the main thread, because the first call selects the apartment type.
    unsafe {
        if let Err(e) = OleInitialize(None) {
            crate::log!("OLE: {e}");
        }
    }
    // The screen content is read first. Menus and tooltips are then still visible.
    if needs_screen(&cmd.name) && cmd.area() == Ok(None) && !settings::get().hide_icons {
        EARLY.with(|e| *e.borrow_mut() = Some(select::freeze()));
    }
    std::thread::spawn(|| {
        gfx::warm_up();
        testing::mark("graphics ready");
    });

    // Another worker can start or stop at this moment. It gets the command, or this process
    // takes its place.
    let name = HSTRING::from(format!("Local\\{}", ipc::worker_class()));
    let mut only = None;
    for _ in 0..200 {
        unsafe {
            let mutex = CreateMutexW(None, false, &name);
            if GetLastError() != ERROR_ALREADY_EXISTS {
                only = mutex.ok();
                break;
            }
            if ipc::to_running_worker(first) {
                return;
            }
            let _ = mutex.map(|m| CloseHandle(m));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let idle = if settings::get().keep_warm { 0 } else { IDLE_MS };
    // Only a top-level window hears about the end of the Windows session.
    app::set_hook(|_, msg, wp, _| {
        if msg == WM_ENDSESSION && wp.0 != 0 {
            record::stop_for_shutdown();
            annotate::editor::keep_all();
            app::finish_writes();
        }
        None
    });
    if let Err(e) = app::init(&ipc::worker_class(), run, idle, true) {
        crate::log!("worker window: {e}");
        return;
    }
    app::refresh_theme();
    capture::stream::request_borderless();
    let first = first.to_string();
    app::defer(move || {
        run(&first);
        app::schedule_idle_exit();
    });
    std::thread::spawn(|| {
        // Only a recording that ended without its last steps leaves something to restore here.
        util::com_thread();
        dnd::off();
        record::restore::run();
        std::thread::sleep(Duration::from_secs(4));
        history::clean();
        util::clean_temp(false);
        loop {
            let old = history::old();
            if !old.is_empty() {
                app::post(move || old.iter().filter(|e| !in_use(e)).for_each(|e| e.delete()));
            }
            std::thread::sleep(testing::tidy_time().unwrap_or(Duration::from_secs(3600)));
        }
    });
    app::run();
    // The views use thread data. They must end before the system removes that data.
    for w in window::all() {
        w.destroy();
    }
    app::run_waiting_jobs();
    // A background thread can still have a temporary file open for a moment.
    for _ in 0..20 {
        if util::clean_temp(true) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The drivers of the graphics card can need seconds to end. A new worker does not wait.
    if let Some(m) = only {
        let _ = unsafe { CloseHandle(m) };
    }
}

/// Whether an editor has this entry of the history open.
pub fn in_editor(id: &str) -> bool {
    annotate::editor::find_open(id).is_some() || studio::editor::find_open(id).is_some()
}
/// Whether a window shows this entry of the history.
fn in_use(e: &history::Entry) -> bool {
    in_editor(&e.id) || quick::shows(&e.id) || pin::shows(&e.dir()) || cloud::progress(&e.id).is_some() || strip::is_open()
}

/// Runs one command.
pub fn run(text: &str) {
    let c = Command::parse(text);
    testing::start_clock(&c);
    if gfx::device_lost() {
        app::restart_after_device_loss(text);
    }
    // The hidden window gets no message when the system theme changes.
    app::refresh_theme();
    let action = c.get("action").map(String::from);
    if record::active() && matches!(c.name.as_str(), "record" | "record-now" | "all-in-one" | "record-stop") {
        // A recording that already stops cannot stop again. The command is then for the next one.
        if c.name == "record-stop" || !record::wait_for_end(text) {
            record::stop();
        }
        return;
    }
    if needs_screen(&c.name) && select::is_open() {
        return;
    }
    // Only commands for the screen use an area.
    let area = if needs_screen(&c.name) || c.name == "scrolling" { c.area() } else { Ok(None) };
    let outside = |r: &crate::gfx::Rect| !r.intersects(&window::virtual_screen());
    let area = match area {
        Ok(Some(r)) if outside(&r) => Err(tr("The area is outside the screen.").to_string()),
        a => a,
    };
    let area = match area {
        Ok(a) => a,
        Err(m) => return toast::error(tr("The area is not correct"), &m),
    };
    let req = Request { action: action.clone(), breaks: c.get("linebreaks").map(|v| v != "0"), area, ..Default::default() };
    let frozen = EARLY.with(|e| e.borrow_mut().take());
    if needs_screen(&c.name) && settings::get().hide_icons {
        hide_icons_for_capture();
    }
    match c.name.as_str() {
        "all-in-one" => select::open(Mode::AllInOne, req, frozen),
        "capture-area" => match req.area {
            Some(r) => capture_rect(r, action),
            None => select::open(Mode::Area, req, frozen),
        },
        "capture-window" => select::open(Mode::Window, req, frozen),
        "self-timer" => select::open(Mode::Timer, req, frozen),
        "ocr" => match c.get("path") {
            Some(p) => match crate::files::load(Path::new(p)) {
                Ok(i) => crate::ocr::capture(i, 1.0, req.breaks),
                Err(e) => toast::error(tr("The image could not be read"), &e),
            },
            None => select::open(Mode::Ocr, req, frozen),
        },
        "scrolling" => match req.area {
            Some(r) => scroll::start(r, action),
            None => select::open(Mode::Scrolling, req, frozen),
        },
        "capture-fullscreen" => select::capture_fullscreen(window::cursor_pos(), frozen, action),
        "capture-previous" => match settings::get().last_area {
            Some(r) => capture_rect(r, action),
            None => select::open(Mode::Area, req, None),
        },
        "record" => match (req.area, c.get("mode")) {
            (Some(r), m) => record::start(r, record::Kind::parse(m.unwrap_or("video"))),
            _ => select::open(Mode::Record, req, frozen),
        },
        "record-now" => {
            // One click: the last area, or the complete monitor below the pointer.
            let all = window::virtual_screen();
            let r = settings::get().last_rec_area.filter(|r| r.intersects(&all));
            let r = r.unwrap_or_else(|| window::monitor_at(window::cursor_pos()).rect);
            record::start(r, record::Kind::parse(c.get("mode").unwrap_or("video")));
        }
        "record-pause" => record::toggle_pause(),
        "record-restart" => record::restart(),
        "record-stop" => toast::show("video", tr("No recording is running"), ""),
        "annotate-last" => match history::last(|m| m == Media::Image) {
            Some(e) => annotate::open_entry(e, None),
            None => toast::show("history", tr("No screenshot in the history"), ""),
        },
        "open" => match c.get("path") {
            Some(p) => open_file(PathBuf::from(p)),
            None => util::pick_open(0, false, &[util::MEDIA_TYPES]).into_iter().for_each(open_file),
        },
        "open-clipboard" => match clipboard::read_media() {
            Some(clipboard::Pasted::Files(v)) => v.into_iter().for_each(open_file),
            Some(clipboard::Pasted::Image(i)) => annotate::open_image(i, tr("Clipboard")),
            None => toast::show("clipboard", tr("The clipboard contains no image"), ""),
        },
        "pin" | "pin-clipboard" => {
            let img = match c.get("path") {
                Some(p) => match crate::files::load(Path::new(p)) {
                    Ok(i) => Some((i, Some(PathBuf::from(p)))),
                    Err(e) => return toast::error(tr("The image could not be read"), &e),
                },
                None => match clipboard::read_media() {
                    Some(clipboard::Pasted::Files(v)) => {
                        v.first().and_then(|p| crate::files::load(p).ok().map(|i| (i, Some(p.clone()))))
                    }
                    Some(clipboard::Pasted::Image(i)) => Some((i, None)),
                    None => None,
                },
            };
            match img {
                Some((i, p)) => pin::open(i, p, None),
                None => toast::show("clipboard", tr("The clipboard contains no image"), ""),
            }
        }
        "add-quick-access-overlay" => {
            match c.get("path") {
                Some(p) => add_to_overlay(Path::new(p), false),
                None => toast::error(tr("The file could not be opened"), tr("The command needs the parameter path.")),
            }
        }
        "upload" => match c.get("path") {
            Some(p) => add_to_overlay(Path::new(p), true),
            None => toast::error(tr("The file could not be opened"), tr("The command needs the parameter path.")),
        },
        "upload-last" => match history::last(|_| true) {
            Some(e) => cloud::upload(&e, None),
            None => toast::show("history", tr("No captures yet"), ""),
        },
        "overlays-save" => quick::save_all(),
        "overlays-close" => quick::close_all(),
        "overlays-show" => quick::restore(),
        "overlays-toggle" => quick::toggle_hidden(),
        "pins-toggle" => pin::toggle_all(),
        "pins-close" => pin::close_all(),
        "pins-unlock" => pin::unlock_all(),
        "history" => strip::toggle(),
        "restore" => quick::restore_last(),
        "settings" => prefs::open(c.get("page").unwrap_or("general")),
        "welcome" => prefs::welcome(),
        "ready" => {
            let text = tr("You find it in the notification area of the taskbar.");
            toast::show_long("check", &trf!("Glint {0} is ready", env!("CARGO_PKG_VERSION")), text);
        }
        "toggle-icons" => {
            capture::set_desktop_icons(None);
        }
        "settings-changed" => {
            let s = settings::reload();
            app::refresh_theme();
            app::set_idle_exit(if s.keep_warm { 0 } else { IDLE_MS });
            window::all().iter().for_each(|w| w.invalidate());
        }
        "warm" => {}
        "test" => crate::testing::run(&c),
        "quit" => quit(c.get("ask") != Some("0")),
        other => {
            crate::log!("unknown command: {other}");
            let text = match crate::command::similar(other) {
                Some(n) => trf!("A similar command is \"{0}\"", n),
                None => tr("\"glint.exe --help\" lists all commands").into(),
            };
            toast::show_long("circle-help", &trf!("Glint has no command \"{0}\"", other), &text);
        }
    }
}

thread_local! {
    /// The program ends when no editor has changes.
    static LEAVING: Cell<bool> = const { Cell::new(false) };
}

/// Ends the program. With `ask`, open editors show their question about changes first.
/// Otherwise the changes go to the history without a question.
pub fn quit(ask: bool) {
    if record::active() {
        return record::stop_and_quit(ask);
    }
    if ask {
        if let Some(w) = studio::exporting() {
            w.show();
            return toast::show_long("clock", tr("An export is still running"), tr("Wait for its end or cancel it, and then quit Glint."));
        }
        if cloud::active() {
            return toast::show_long("cloud-up", tr("An upload is still running"), tr("Wait for its end or cancel it on the card, and then quit Glint."));
        }
        LEAVING.set(true);
        if annotate::editor::ask_next() {
            return;
        }
    } else {
        annotate::editor::keep_all();
    }
    ipc::to_agent("worker-quits");
    app::quit();
}
/// Continues to quit after the user answered the question of an editor.
pub fn editor_closed() {
    if LEAVING.get() {
        app::defer(|| quit(true));
    }
}
/// The user does not want to quit now.
pub fn stay() {
    LEAVING.set(false);
}

fn capture_rect(r: crate::gfx::Rect, action: Option<String>) {
    // Parts outside the screen have no picture.
    let r = r.intersect(&window::virtual_screen());
    if r.is_empty() {
        return toast::error(tr("The area could not be captured"), tr("It is outside the screen."));
    }
    match capture::screen(r, settings::get().shot_cursor) {
        Ok(img) => {
            let scale = window::monitor_at(r.center()).scale;
            let s = crate::shot::Shot { img, app: String::new(), title: "Area".into(), scale, rect: Some(r), bg: Default::default(), held: Default::default() };
            crate::shot::deliver(s, action.as_deref());
        }
        Err(e) => toast::error(tr("The area could not be captured"), &e.to_string()),
    }
}

/// Opens a file in the editor that fits to its type.
pub fn open_file(p: PathBuf) {
    if util::is_video(&p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
        studio::open_file(&p);
    } else {
        annotate::open_file(&p);
    }
}

/// Shows a file as a card, and can upload it.
fn add_to_overlay(p: &Path, upload: bool) {
    if util::is_video(p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
        return studio::add_to_overlay(p, upload);
    }
    let r = (|| -> Result<(), String> {
        let img = crate::files::load(p)?;
        let mut e = history::create(Media::Image);
        e.file = p.file_name().ok_or("no file name")?.to_string_lossy().to_string();
        (e.w, e.h) = (img.w, img.h);
        if crate::files::can_write(p) {
            std::fs::copy(p, e.path()).map_err(|x| x.to_string())?;
        } else {
            // The editor must be able to store the picture again under this name.
            e.file = Path::new(&e.file).with_extension("png").to_string_lossy().to_string();
            crate::files::save(&img, &e.path())?;
        }
        e.save_thumb(&img);
        e.save_meta();
        quick::add(&e, &img, true);
        if upload {
            cloud::upload(&e, None);
        }
        Ok(())
    })();
    if let Err(m) = r {
        toast::error(tr("The file could not be opened"), &m);
    }
}

/// Hides the desktop icons during a capture and shows them again later.
fn hide_icons_for_capture() {
    if !capture::desktop_icons_visible() {
        return;
    }
    capture::set_desktop_icons(Some(false));
    std::thread::sleep(Duration::from_millis(60));
    fn check() {
        if select::is_open() || record::active() || scroll::active() {
            app::after(400, check);
        } else {
            capture::set_desktop_icons(Some(true));
        }
    }
    app::after(700, check);
}
