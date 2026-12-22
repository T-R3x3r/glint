//! Screen recording.
pub mod audio;
pub mod camera;
use crate::gfx::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Video,
    Gif,
    Studio,
}
impl Kind {
    pub fn parse(s: &str) -> Kind {
        match s {
            "gif" => Kind::Gif,
            "studio" => Kind::Studio,
            _ => Kind::Video,
        }
    }
}
pub fn start(_r: Rect, _k: Kind) {}
pub fn active() -> bool { false }
pub fn stop() {}
pub fn toggle_pause() {}
pub fn restart() {}
