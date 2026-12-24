//! User settings. They are stored as JSON and shared by the agent and the worker.

use crate::gfx::{rgb, Color, Rect};
use crate::lang::{en, tr};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct AfterCapture {
    pub overlay: bool,
    pub copy: bool,
    pub save: bool,
    /// Opens the annotation window for screenshots or the video editor for recordings.
    pub edit: bool,
    pub pin: bool,
    /// Uploads the file to the cloud of the user.
    pub upload: bool,
}
impl Default for AfterCapture {
    fn default() -> Self {
        AfterCapture { overlay: true, copy: true, save: false, edit: false, pin: false, upload: false }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    /// The code of a language, or an empty text for the language of Windows.
    pub language: String,
    pub theme: String,
    pub launch_at_login: bool,
    pub sounds: bool,
    /// The sound of a capture: "camera", "pop", "click" or "glass".
    pub shutter: String,
    pub export_dir: String,
    pub after_shot: AfterCapture,
    pub after_rec: AfterCapture,
    pub hide_icons: bool,
    pub shortcuts: BTreeMap<String, String>,
    /// Letters of the editor tools that differ from the default. An empty text removes the letter.
    pub tool_keys: BTreeMap<String, String>,

    pub qa_right: bool,
    pub qa_follow_mouse: bool,
    pub qa_size: f32,
    pub qa_auto_close: bool,
    /// The action of the auto-close timer: "close" or "save".
    pub qa_auto_action: String,
    pub qa_auto_secs: u32,
    pub qa_close_after_drag: bool,
    pub qa_ask_dest: bool,

    /// The cloud for uploads, or an empty text for the first connected one.
    pub cloud: String,
    /// An upload also makes a link that everyone can open.
    pub cloud_link: bool,
    /// The link goes to the clipboard.
    pub cloud_copy: bool,
    /// Own app ids for the sign-in, by the name of the cloud.
    pub cloud_keys: BTreeMap<String, String>,

    /// "desktop", "#RRGGBB" or a file path.
    pub wallpaper: String,

    pub format: String,
    pub jpg_quality: u32,
    pub scale_1x: bool,
    pub border: bool,
    pub auto_preset: String,
    pub timer_secs: u32,
    pub shot_cursor: bool,
    pub freeze: bool,
    pub window_wallpaper: bool,
    pub window_padding: f32,
    pub window_shadow: bool,
    /// "off", "on" or "key" (only while Ctrl is held).
    pub crosshair: String,
    pub magnifier: bool,

    pub rec_controls: bool,
    pub rec_remember: bool,
    pub rec_dim: bool,
    pub rec_countdown: bool,
    pub rec_dnd: bool,
    pub rec_cursor: bool,
    pub rec_clicks: bool,
    pub click_color: Color,
    pub click_size: f32,
    pub click_filled: bool,
    pub click_animate: bool,
    pub rec_keys: bool,
    pub keys_all: bool,
    pub keys_size: f32,
    pub keys_light: bool,
    /// 0 bottom center, 1 bottom left, 2 bottom right, 3 top center.
    pub keys_pos: u32,
    pub rec_fps: u32,
    /// Maximum video height. 0 keeps the original size.
    pub rec_max_h: u32,
    pub rec_1x: bool,
    pub rec_mono: bool,
    /// The microphone and the computer sound go to separate audio tracks.
    pub rec_split_audio: bool,
    /// New studio recordings start with zooms at the clicks.
    pub auto_zoom: bool,
    pub rec_sys_audio: bool,
    pub rec_mic: String,
    pub rec_camera: String,
    pub cam_size: f32,
    /// "circle", "square", "rounded", "rect" or "vertical".
    pub cam_shape: String,
    pub cam_flip: bool,
    pub gif_fps: u32,
    pub gif_width: u32,
    pub gif_quality: f32,
    /// The last export format of the video editor. A height of 0 keeps the original size.
    pub exp_gif: bool,
    pub exp_height: u32,
    pub exp_fps: u32,
    pub exp_quality: u32,
    pub exp_gif_height: u32,

    pub inverse_arrow: bool,
    pub smooth_drawing: bool,
    pub remember_bg: bool,
    pub object_shadow: bool,
    pub auto_expand: bool,
    pub annotate_top: bool,
    pub color_names: bool,

    pub ask_name: bool,
    pub name_format: String,
    pub name_utc: bool,
    pub name_counter: u32,
    /// The names of screenshots end with the scale of the screen, such as "@2x".
    pub name_scale: bool,
    /// "both", "image" or "file".
    pub clipboard: String,
    pub history_days: u32,
    pub ocr_lang: String,
    pub ocr_breaks: bool,
    pub ocr_links: bool,
    pub aio_remember: bool,
    pub pin_round: bool,
    pub pin_shadow: bool,
    pub pin_border: bool,
    pub url_api: bool,
    pub keep_warm: bool,

    // Values that the interface remembers.
    pub last_area: Option<Rect>,
    pub last_rec_area: Option<Rect>,
    pub colors: Vec<Color>,
    pub tool: String,
    pub color: Color,
    pub hl_color: Color,
    pub redact_color: Color,
    pub stroke: f32,
    pub arrow_style: u32,
    pub text_style: u32,
    pub text_size: f32,
    pub counter_style: u32,
    pub spot_ellipse: bool,
    pub ellipse_fill: bool,
    /// The highlighter follows the lines of text.
    pub smart_highlight: bool,
    pub crop_snap: bool,
    pub last_bg: crate::annotate::background::Background,
    pub redact_mode: u32,
    pub redact_strength: f32,
    pub spotlight_dim: f32,
    pub bg_open: bool,
    pub presets: Vec<crate::annotate::background::Preset>,
    pub wallpapers: Vec<String>,
    pub last_save_dir: String,
    pub welcomed: bool,
}

/// The default template for file names. It follows the language until the user changes it.
const NAME_FORMAT: &str = en("Glint %y-%m-%d at %H.%M.%S");

pub const ACTIONS: &[(&str, &str, &str, &str)] = &[
    // id, label, group, default shortcut
    ("all-in-one", en("All-In-One"), en("General"), "PrintScreen"),
    ("toggle-icons", en("Toggle Desktop Icons"), en("General"), ""),
    ("history", en("Open Capture History"), en("General"), ""),
    ("restore", en("Restore Last Capture"), en("General"), ""),
    ("capture-area", en("Capture Area"), en("Screenshots"), "Ctrl+Shift+4"),
    ("capture-previous", en("Capture Previous Area"), en("Screenshots"), ""),
    ("capture-fullscreen", en("Capture Fullscreen"), en("Screenshots"), "Ctrl+Shift+3"),
    ("capture-window", en("Capture Window"), en("Screenshots"), ""),
    ("self-timer", en("Self-Timer"), en("Screenshots"), ""),
    ("scrolling", en("Scrolling Capture"), en("Screenshots"), ""),
    ("capture-area?action=copy", en("Capture Area & Copy to Clipboard"), en("Screenshots"), ""),
    ("capture-area?action=save", en("Capture Area & Save"), en("Screenshots"), ""),
    ("capture-area?action=annotate", en("Capture Area & Annotate"), en("Screenshots"), ""),
    ("capture-area?action=pin", en("Capture Area & Pin to the Screen"), en("Screenshots"), ""),
    ("capture-area?action=upload", en("Capture Area & Upload"), en("Screenshots"), ""),
    ("record", en("Record Screen"), en("Screen Recording"), "Ctrl+Shift+5"),
    ("record-now", en("Record Now (last area, one click)"), en("Screen Recording"), "Ctrl+Shift+6"),
    ("record-pause", en("Pause / Resume Recording"), en("Screen Recording"), ""),
    ("record-restart", en("Restart Recording"), en("Screen Recording"), ""),
    ("ocr", en("Capture Text"), en("Text Recognition"), "Ctrl+Shift+2"),
    ("ocr?linebreaks=0", en("Capture Text without Line Breaks"), en("Text Recognition"), ""),
    ("annotate-last", en("Annotate Last Screenshot"), en("Annotate"), ""),
    ("open", en("Open File..."), en("Annotate"), ""),
    ("open-clipboard", en("Annotate from Clipboard"), en("Annotate"), ""),
    ("pin-clipboard", en("Pin from Clipboard"), en("Annotate"), ""),
    ("upload-last", en("Upload Last Capture"), en("Quick Access"), ""),
    ("overlays-save", en("Save All Overlays"), en("Quick Access"), ""),
    ("overlays-close", en("Close All Overlays"), en("Quick Access"), ""),
    ("overlays-toggle", en("Hide / Show Overlays"), en("Quick Access"), ""),
    ("pins-toggle", en("Hide / Show Pinned Screenshots"), en("Quick Access"), ""),
    ("pins-close", en("Close All Pinned Screenshots"), en("Quick Access"), ""),
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: String::new(),
            theme: "system".into(),
            launch_at_login: true,
            sounds: true,
            shutter: "camera".into(),
            export_dir: String::new(),
            after_shot: AfterCapture::default(),
            after_rec: AfterCapture::default(),
            hide_icons: false,
            tool_keys: BTreeMap::new(),
            shortcuts: ACTIONS.iter().filter(|a| !a.3.is_empty()).map(|a| (a.0.to_string(), a.3.to_string())).collect(),
            qa_right: false,
            qa_follow_mouse: true,
            qa_size: 0.5,
            qa_auto_close: false,
            qa_auto_action: "close".into(),
            qa_auto_secs: 30,
            qa_close_after_drag: true,
            qa_ask_dest: false,
            cloud: String::new(),
            cloud_link: true,
            cloud_copy: true,
            cloud_keys: BTreeMap::new(),
            wallpaper: "desktop".into(),
            format: "png".into(),
            jpg_quality: 90,
            scale_1x: false,
            border: false,
            auto_preset: String::new(),
            timer_secs: 5,
            shot_cursor: false,
            freeze: true,
            window_wallpaper: true,
            window_padding: 0.35,
            window_shadow: true,
            crosshair: "off".into(),
            magnifier: false,
            rec_controls: true,
            rec_remember: true,
            rec_dim: true,
            rec_countdown: false,
            rec_dnd: false,
            rec_cursor: true,
            rec_clicks: true,
            click_color: rgb(0x0a7aff),
            click_size: 0.5,
            click_filled: false,
            click_animate: true,
            rec_keys: false,
            keys_all: false,
            keys_size: 0.4,
            keys_light: false,
            keys_pos: 0,
            rec_fps: 60,
            rec_max_h: 0,
            rec_1x: false,
            rec_mono: false,
            rec_split_audio: false,
            auto_zoom: true,
            rec_sys_audio: true,
            rec_mic: String::new(),
            rec_camera: String::new(),
            cam_size: 0.4,
            cam_shape: "rounded".into(),
            cam_flip: true,
            gif_fps: 15,
            gif_width: 800,
            gif_quality: 0.8,
            exp_gif: false,
            exp_height: 0,
            exp_fps: 60,
            exp_quality: 72,
            exp_gif_height: 720,
            inverse_arrow: false,
            smooth_drawing: true,
            remember_bg: false,
            object_shadow: true,
            auto_expand: false,
            annotate_top: false,
            color_names: false,
            ask_name: false,
            name_format: NAME_FORMAT.into(),
            name_utc: false,
            name_counter: 1,
            name_scale: false,
            clipboard: "both".into(),
            history_days: 7,
            ocr_lang: String::new(),
            ocr_breaks: true,
            ocr_links: false,
            aio_remember: true,
            pin_round: true,
            pin_shadow: true,
            pin_border: false,
            url_api: true,
            keep_warm: true,
            last_area: None,
            last_rec_area: None,
            colors: vec![],
            tool: "arrow".into(),
            color: rgb(0xff2d55),
            hl_color: rgb(0xffcc00),
            redact_color: rgb(0x000000),
            stroke: 4.0,
            arrow_style: 0,
            text_style: 0,
            text_size: 24.0,
            counter_style: 0,
            spot_ellipse: false,
            ellipse_fill: false,
            smart_highlight: true,
            crop_snap: true,
            last_bg: Default::default(),
            redact_mode: 0,
            redact_strength: 0.5,
            spotlight_dim: 0.55,
            bg_open: false,
            presets: vec![],
            wallpapers: vec![],
            last_save_dir: String::new(),
            welcomed: false,
        }
    }
}

impl Settings {
    /// The template for file names in the current language.
    pub fn name_format(&self) -> &str {
        if self.name_format == NAME_FORMAT {
            tr(NAME_FORMAT)
        } else {
            &self.name_format
        }
    }
    pub fn set_name_format(&mut self, format: &str) {
        self.name_format = if format == tr(NAME_FORMAT) { NAME_FORMAT } else { format }.into();
    }
    pub fn export_path(&self) -> PathBuf {
        if self.export_dir.is_empty() && crate::testing::headless() {
            crate::app::data_dir().join("Pictures")
        } else if self.export_dir.is_empty() {
            let pics = crate::util::known_folder(crate::util::Folder::Pictures);
            pics.join("Glint")
        } else {
            PathBuf::from(&self.export_dir)
        }
    }
}

fn path() -> PathBuf {
    crate::app::data_dir().join("settings.json")
}

static CURRENT: RwLock<Option<Arc<Settings>>> = RwLock::new(None);

pub fn get() -> Arc<Settings> {
    if let Some(s) = &*CURRENT.read().unwrap() {
        return s.clone();
    }
    reload()
}

/// Reads the file again. The other process calls this after a change.
pub fn reload() -> Arc<Settings> {
    let s = match std::fs::read(path()) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            crate::log!("settings file is not valid, defaults are used: {e}");
            let _ = std::fs::copy(path(), path().with_extension("invalid.json"));
            Settings::default()
        }),
        Err(_) => Settings::default(),
    };
    let mut s = s;
    // The menus show only these rates, thus another number in the file changes to the nearest one.
    s.gif_fps = crate::record::GIF_RATES.into_iter().min_by_key(|r| r.abs_diff(s.gif_fps)).unwrap_or(15);
    let s = Arc::new(s);
    *CURRENT.write().unwrap() = Some(s.clone());
    crate::lang::set(&s.language);
    s
}

/// Changes the settings and writes them to disk.
pub fn update(f: impl FnOnce(&mut Settings)) {
    let mut s = (*get()).clone();
    f(&mut s);
    let s = Arc::new(s);
    if CURRENT.read().unwrap().as_ref().is_some_and(|c| **c == *s) {
        return;
    }
    *CURRENT.write().unwrap() = Some(s.clone());
    crate::lang::set(&s.language);
    let p = path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    if let Ok(b) = serde_json::to_vec_pretty(&*s) {
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            if let Err(e) = std::fs::rename(&tmp, &p) {
                crate::log!("settings could not be saved: {e}");
            }
        }
    }
}
