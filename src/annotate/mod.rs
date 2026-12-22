//! The annotation editor.

pub mod background;
use crate::gfx::*;
use crate::history::Entry;

pub fn open_entry(_e: Entry, _img: Option<Image>) {}
pub fn open_image(_img: Image, _name: &str) {}
pub fn open_file(_p: &std::path::Path) {}
pub fn rotate_entry(_e: Entry, _q: u32) {}
pub fn apply_background(img: &Image, _b: &background::Background) -> Image {
    img.clone()
}
pub fn window_background(img: &Image, _scale: f32) -> Image {
    img.clone()
}
