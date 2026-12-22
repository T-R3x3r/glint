//! Text commands: a name with optional parameters, such as `capture-area?action=copy`.

use crate::gfx::{rect, Rect};
use std::collections::BTreeMap;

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
    pub fn get(&self, k: &str) -> Option<&str> {
        self.args.get(k).map(|s| s.as_str())
    }
    pub fn num(&self, k: &str) -> Option<f32> {
        self.get(k)?.parse().ok()
    }
    /// The area from the parameters x, y, width and height.
    pub fn area(&self) -> Option<Rect> {
        let (w, h) = (self.num("width")?, self.num("height")?);
        if w < 1.0 || h < 1.0 {
            return None;
        }
        Some(rect(self.num("x").unwrap_or(0.0), self.num("y").unwrap_or(0.0), w, h))
    }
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
        assert_eq!(c.area(), Some(rect(10.0, 20.0, 300.0, 200.0)));
        assert_eq!(Command::parse("record").args.len(), 0);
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
