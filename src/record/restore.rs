//! Completes recordings that ended without their last steps, for example after a crash or a
//! power failure.

use super::audio;
use super::encode::second_track;
use crate::history::{self, Entry, Media};
use crate::lang::tr;
use crate::{app, mp4, quick, studio, toast};
use std::path::Path;

/// Finds interrupted recordings and shows them as cards. Runs on a background thread.
pub fn run() {
    for mut e in history::unfinished() {
        match restore(&mut e) {
            Ok(thumb) => {
                crate::log!("recording {} restored", e.id);
                app::post(move || {
                    quick::add(&e, &thumb, true);
                    toast::show_long("check", tr("Your last recording was restored"), tr("It ended without a stop command."));
                });
            }
            Err(m) => {
                crate::log!("recording {} has no usable content: {m}", e.id);
                e.delete();
                app::post(|| {
                    let text = tr("It ended before the first picture was complete.");
                    toast::show_long("triangle-alert", tr("The last recording could not be restored"), text);
                });
            }
        }
    }
}

/// Completes the files of one recording. The result is its first picture.
pub fn restore(e: &mut Entry) -> Result<crate::gfx::Image, String> {
    let text = |e: std::io::Error| e.to_string();
    let file = e.path();
    if e.media == Media::Gif {
        close_gif(&file).map_err(text)?;
    } else {
        let extra = second_track(&file);
        let extra = if extra.exists() { vec![extra] } else { vec![] };
        mp4::finish(&file, &extra).map_err(text)?;
        let dir = e.studio_dir();
        if e.studio {
            mp4::finish(&dir.join("screen.mp4"), &[]).map_err(text)?;
            let cam = dir.join("camera.mp4");
            if cam.exists() && mp4::finish(&cam, &[]).is_err() {
                let _ = std::fs::remove_file(cam);
            }
            for n in ["computer.wav", "mic.wav"] {
                let _ = audio::repair_wav(&dir.join(n));
            }
        }
    }
    let (thumb, w, h, secs) = studio::first_picture(&file)?;
    (e.w, e.h, e.secs) = (w, h, secs);
    e.save_thumb(&thumb);
    e.save_meta();
    Ok(thumb)
}

/// Removes an incomplete picture from the end of a GIF file and writes the end mark.
fn close_gif(p: &Path) -> std::io::Result<()> {
    let mut d = std::fs::read(p)?;
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "no complete picture");
    let end = gif_end(&d).ok_or_else(bad)?;
    if d.get(end) != Some(&0x3b) {
        d.truncate(end);
        d.push(0x3b);
        std::fs::write(p, d)?;
    }
    Ok(())
}

/// The position after the last complete picture.
fn gif_end(d: &[u8]) -> Option<usize> {
    let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
    let blocks = |mut i: usize| loop {
        match *d.get(i)? {
            0 => return Some(i + 1),
            n => i += n as usize + 1,
        }
    };
    let mut i = 13 + table(*d.get(10)?);
    let mut end = None;
    let mut step = || -> Option<()> {
        loop {
            match *d.get(i)? {
                0x21 => i = blocks(i + 2)?,
                0x2c => {
                    i = blocks(i + 11 + table(*d.get(i + 9)?))?;
                    end = Some(i);
                }
                _ => return None,
            }
        }
    };
    step();
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{rgb, Image};
    use crate::record::gif::GifWriter;

    #[test]
    fn cut_gif_gets_an_end() {
        let p = std::env::temp_dir().join(format!("glint-test-{}.gif", crate::util::random()));
        let mut g = GifWriter::create(&p, 40, 30, 0.8).unwrap();
        for (i, c) in [0xff0000, 0x00ff00, 0x0000ff, 0x123456].iter().enumerate() {
            g.push(&Image::solid(40, 30, rgb(*c)), i as f64 * 0.2).unwrap();
        }
        g.finish(1.0).unwrap();
        let d = std::fs::read(&p).unwrap();
        let count = |d: &[u8]| {
            let mut r = gif::DecodeOptions::new().read_info(d).unwrap();
            let mut n = 0;
            while let Ok(Some(_)) = r.read_next_frame() {
                n += 1;
            }
            n
        };
        assert_eq!(count(&d), 4);
        std::fs::write(&p, &d[..d.len() - 20]).unwrap();
        close_gif(&p).unwrap();
        let d = std::fs::read(&p).unwrap();
        assert_eq!((count(&d), d[d.len() - 1]), (3, 0x3b));
        std::fs::write(&p, &d[..20]).unwrap();
        assert!(close_gif(&p).is_err());
        let _ = std::fs::remove_file(p);
    }
}
