//! Text commands: a name with optional parameters, such as `capture-area?action=copy`.

use crate::gfx::{rect, Rect};
use crate::lang::tr;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub name: String,
    pub args: BTreeMap<String, String>,
}

impl Command {
    pub fn parse(s: &str) -> Command {
        let s = s.strip_prefix("glint://").unwrap_or(s);
        let (name, query) = s.split_once('?').unwrap_or((s, ""));
        let args = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(k).to_lowercase(), decode(v))
            })
            .collect();
        Command { name: name.trim_matches('/').to_lowercase(), args }
    }
    /// The command of the first program argument, which can also be only the path of a file.
    pub fn from_arg(s: &str) -> Command {
        // A path never contains a question mark.
        let file = !s.contains('?') && (s.contains('\\') || Path::new(s).is_file());
        Command::parse(&if file { format!("open?path={}", encode(s)) } else { s.to_string() })
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.args.get(k).map(|s| s.as_str())
    }
    pub fn num(&self, k: &str) -> Option<f32> {
        self.get(k)?.parse().ok()
    }
    /// The command as a text, with a full path for a file in the current folder.
    pub fn text(&self) -> String {
        let value = |k: &str, v: &str| match std::path::absolute(v) {
            Ok(p) if k == "path" && !v.is_empty() => encode(&p.to_string_lossy()),
            _ => encode(v),
        };
        let args: Vec<String> = self.args.iter().map(|(k, v)| format!("{}={}", encode(k), value(k, v))).collect();
        if args.is_empty() { self.name.clone() } else { format!("{}?{}", self.name, args.join("&")) }
    }
    /// Finds the errors that are visible before the command runs. The error is a text for the user.
    pub fn check(&self) -> Result<(), String> {
        if !NAMES.iter().any(|n| n.0 == self.name) && !INTERNAL.contains(&self.name.as_str()) {
            return Err(trf!("Glint has no command \"{0}\". \"glint.exe --help\" lists all commands.", self.name));
        }
        match self.get("path") {
            _ if self.name == "test" => return Ok(()),
            Some(p) if !Path::new(p).is_file() => return Err(trf!("The file \"{0}\" does not exist.", p)),
            None if matches!(self.name.as_str(), "add-quick-access-overlay" | "upload") => return Err(tr("The command needs the parameter path.").into()),
            _ => {}
        }
        self.area().map(|_| ())
    }
    /// The area from the parameters x, y, width and height. The error is a text for the user.
    pub fn area(&self) -> Result<Option<Rect>, String> {
        let names = ["x", "y", "width", "height"];
        if names.iter().all(|k| self.get(k).is_none()) {
            return Ok(None);
        }
        if let Some(k) = names.iter().find(|k| self.get(k).is_some() && self.num(k).is_none_or(|v| !v.is_finite())) {
            return Err(trf!("The value \"{0}\" for {1} is not a number.", self.get(k).unwrap_or_default(), k));
        }
        match (self.num("width"), self.num("height")) {
            (Some(w), Some(h)) if w >= 1.0 && h >= 1.0 => Ok(Some(rect(self.num("x").unwrap_or(0.0), self.num("y").unwrap_or(0.0), w, h))),
            (Some(_), Some(_)) => Err(tr("The width and the height must be 1 or more.").into()),
            _ => Err(tr("An area needs a width and a height.").into()),
        }
    }
}

/// The commands for other programs and what they do.
const NAMES: &[(&str, &str)] = &[
    ("all-in-one", "Open the All-In-One bar"),
    ("capture-area", "Select and capture an area"),
    ("capture-window", "Select and capture a window"),
    ("capture-fullscreen", "Capture the screen"),
    ("capture-previous", "Capture the last area again"),
    ("scrolling", "Capture content that is longer than the screen"),
    ("self-timer", "Capture an area after some seconds"),
    ("ocr", "Copy the text of an area, or of the file in path"),
    ("record", "Record an area. mode is video, gif or studio"),
    ("record-now", "Record the last area immediately"),
    ("record-pause", "Pause or continue the recording"),
    ("record-restart", "Start the recording again"),
    ("record-stop", "End the recording"),
    ("annotate-last", "Open the last screenshot in the editor"),
    ("open", "Open the file in path"),
    ("open-clipboard", "Open the picture in the clipboard"),
    ("pin", "Pin the file in path"),
    ("pin-clipboard", "Pin the picture in the clipboard"),
    ("add-quick-access-overlay", "Show the file in path as a card"),
    ("overlays-toggle", "Hide or show the cards"),
    ("overlays-save", "Save all cards"),
    ("overlays-close", "Close all cards"),
    ("pins-toggle", "Hide or show the pinned pictures"),
    ("pins-close", "Close the pinned pictures"),
    ("upload", "Upload the file in path to your cloud and copy its link"),
    ("upload-last", "Upload the last capture and copy its link"),
    ("history", "Open the capture history"),
    ("restore", "Show the last closed card again"),
    ("settings", "Open the settings"),
    ("quit", "Stop Glint"),
];

/// Commands that only the parts of Glint use.
const INTERNAL: &[&str] = &["overlays-show", "pins-unlock", "welcome", "ready", "toggle-icons", "settings-changed", "warm", "test"];

pub fn help() -> String {
    let mut s = format!("Glint {}\n\nglint.exe <command>[?name=value&name=value]\n\n", env!("CARGO_PKG_VERSION"));
    for (name, text) in NAMES {
        s += &format!("  {name:<26}{text}\n");
    }
    s += "\nx, y, width and height set the area of a capture in pixels.\n";
    s += "action sets the next step: copy, save, annotate, pin, upload or overlay.\n";
    s + "The exit code is 0, or 2 for a wrong command, parameter or file.\n"
}

/// The command that the user probably means: the one that has the most special words of `name`.
pub fn similar(name: &str) -> Option<&'static str> {
    let same = |a: &str, b: &str| a.len() > 2 && b.len() > 2 && (a.starts_with(b) || b.starts_with(a));
    let has = |n: &str, word: &str| n.split('-').any(|p| same(p, word));
    let points = |n: &str| -> usize {
        let words = name.split(['-', '_', ' ']).filter(|w| has(n, w));
        words.map(|w| 100 / NAMES.iter().filter(|n| has(n.0, w)).count()).sum()
    };
    NAMES.iter().rev().map(|n| (points(n.0), n.0)).filter(|n| n.0 > 0).max_by_key(|n| n.0).map(|n| n.1)
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%' && i + 2 < b.len()).then(|| std::str::from_utf8(&b[i + 1..i + 3]).ok()).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Makes a text safe for use as a parameter value.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b':' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_and_parameters() {
        let c = Command::parse("glint://capture-area?x=10&y=20&width=300&height=200&action=copy");
        assert_eq!(c.name, "capture-area");
        assert_eq!(c.get("action"), Some("copy"));
        assert_eq!(c.area(), Ok(Some(rect(10.0, 20.0, 300.0, 200.0))));
        assert_eq!(Command::parse("record").args.len(), 0);
    }
    #[test]
    fn wrong_names_have_a_suggestion() {
        assert_eq!(similar("scrolling-capture"), Some("scrolling"));
        assert_eq!(similar("fullscreen"), Some("capture-fullscreen"));
        assert_eq!(similar("capture"), Some("capture-area"));
        assert_eq!(similar("record-gif"), Some("record"));
        assert_eq!(similar("xyz"), None);
    }
    #[test]
    fn wrong_commands_have_an_error() {
        let check = |s: &str| Command::parse(s).check().is_ok();
        assert!(NAMES.iter().all(|n| check(n.0) || matches!(n.0, "add-quick-access-overlay" | "upload")));
        assert!(check("capture-area?x=1&y=2&width=30&height=40") && check("open?path=Cargo.toml"));
        for s in ["capture-everything", "open?path=no-such-file.png", "open?path=src", "capture-area?x=a", "add-quick-access-overlay"] {
            assert!(!check(s), "{s}");
        }
    }
    #[test]
    fn arguments_are_commands_or_files() {
        let c = Command::from_arg(r"pin?path=C:\Pictures\a.png");
        assert_eq!((c.name.as_str(), c.get("path")), ("pin", Some(r"C:\Pictures\a.png")));
        for file in [r"C:\Pictures\a & b.png", "Cargo.toml"] {
            let c = Command::from_arg(file);
            assert_eq!((c.name.as_str(), c.get("path")), ("open", Some(file)));
        }
        assert_eq!(Command::from_arg("capture-area").name, "capture-area");
    }
    #[test]
    fn a_file_in_the_current_folder_gets_its_full_path() {
        let c = Command::parse(&Command::parse("ocr?path=a%20b.png&linebreaks=0").text());
        assert_eq!(c.get("path").map(Path::new), Some(std::env::current_dir().unwrap().join("a b.png").as_path()));
        assert_eq!((c.name.as_str(), c.get("linebreaks")), ("ocr", Some("0")));
    }
    #[test]
    fn wrong_areas_give_a_message() {
        let area = |s: &str| Command::parse(&format!("capture-area?{s}")).area();
        assert_eq!(area("action=copy"), Ok(None));
        for s in ["x=abc&y=1&width=20&height=20", "x=1&y=1", "width=0&height=5", "width=nan&height=5"] {
            assert!(area(s).is_err(), "{s}");
        }
    }
    #[test]
    fn paths_survive_a_round_trip() {
        let p = r"C:\Bilder & Töne\a+b 100%.png";
        let c = Command::parse(&format!("open?path={}", encode(p)));
        assert_eq!(c.get("path"), Some(p));
    }
    #[test]
    fn broken_escapes_stay_as_text() {
        assert_eq!(decode("50%"), "50%");
        assert_eq!(decode("%zz"), "%zz");
    }
}
