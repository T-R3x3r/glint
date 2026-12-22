//! Reads pictures from a webcam with the Media Foundation source reader.

use super::encode::{attributes, pack, startup};
use crate::gfx::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{Result, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;

fn devices() -> Result<Vec<IMFActivate>> {
    startup();
    unsafe {
        let a = attributes(1)?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
        MFEnumDeviceSources(&a, &mut p, &mut n)?;
        let v = (0..n as usize).filter_map(|i| (*p.add(i)).take()).collect();
        CoTaskMemFree(Some(p as _));
        Ok(v)
    }
}

fn string(a: &IMFActivate, key: &windows::core::GUID) -> String {
    unsafe {
        let (mut p, mut n) = (PWSTR::null(), 0);
        if a.GetAllocatedString(key, &mut p, &mut n).is_err() {
            return String::new();
        }
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// The cameras of the computer as pairs of id and name.
pub fn list() -> Vec<(String, String)> {
    if crate::testing::headless() {
        return vec![("test".into(), "Test camera".into())];
    }
    devices()
        .unwrap_or_default()
        .iter()
        .map(|d| {
            let id = string(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
            (id, string(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME))
        })
        .collect()
}

/// A running camera.
pub struct Camera {
    latest: Arc<Mutex<Option<Image>>>,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl Camera {
    pub fn open(id: &str) -> Camera {
        let c = Camera { latest: Default::default(), stop: Default::default(), failed: Default::default() };
        let (l, s, f, id) = (c.latest.clone(), c.stop.clone(), c.failed.clone(), id.to_string());
        std::thread::spawn(move || {
            crate::util::com_thread();
            if crate::testing::headless() {
                return synthetic(&l, &s);
            }
            if let Err(e) = read(&id, &l, &s) {
                crate::log!("camera: {e}");
                f.store(true, Ordering::Relaxed);
                *l.lock().unwrap() = None;
            }
        });
        c
    }
    /// The newest picture.
    pub fn frame(&self) -> Option<Image> {
        self.latest.lock().unwrap().clone()
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
    /// Waits for the first picture. Cameras need some time to start.
    pub fn wait(&self, ms: u64) -> bool {
        for _ in 0..ms / 20 {
            if self.frame().is_some() || self.failed() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.frame().is_some()
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A moving test picture for runs without a camera.
fn synthetic(latest: &Mutex<Option<Image>>, stop: &AtomicBool) {
    let (w, h) = (640u32, 360u32);
    let mut n = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let t = n as f32 / 30.0;
        let (cx, cy) = (320.0 + 30.0 * (t * 2.0).sin(), 170.0 + 8.0 * (t * 3.0).cos());
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let head = dx * dx + dy * dy * 0.7 < 70.0 * 70.0;
                let body = dy > 60.0 && dx * dx * 0.3 + (dy - 190.0) * (dy - 190.0) < 110.0 * 110.0;
                let c = if head {
                    [150, 190, 235]
                } else if body {
                    [70, 130, 240]
                } else {
                    [(150 + x / 8) as u8, (120 + y / 6) as u8, 90]
                };
                px.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        *latest.lock().unwrap() = Some(Image::new(w, h, px));
        n += 1;
        std::thread::sleep(Duration::from_millis(33));
    }
}

fn read(id: &str, latest: &Mutex<Option<Image>>, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let all = devices()?;
        let dev = all
            .iter()
            .find(|d| string(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == id)
            .or(all.first())
            .ok_or_else(|| windows::core::Error::new(E_FAIL, "no camera"))?;
        let src: IMFMediaSource = dev.ActivateObject()?;
        let a = attributes(2)?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let r = MFCreateSourceReaderFromMediaSource(&src, &a)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

        // The mode that is closest to 720p with a smooth frame rate.
        let mut best: Option<(i64, IMFMediaType)> = None;
        for i in 0.. {
            let Ok(t) = r.GetNativeMediaType(stream, i) else { break };
            let (Ok(size), Ok(rate)) = (t.GetUINT64(&MF_MT_FRAME_SIZE), t.GetUINT64(&MF_MT_FRAME_RATE)) else { continue };
            let (w, h) = ((size >> 32) as i64, (size & 0xffff_ffff) as i64);
            let fps = (rate >> 32) as i64 / ((rate & 0xffff_ffff) as i64).max(1);
            let score = (w - 1280).abs() + (h - 720).abs() + if fps < 24 { 4000 } else { (fps - 30).abs() };
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, t));
            }
        }
        if let Some((_, t)) = &best {
            let _ = r.SetCurrentMediaType(stream, None, t);
        }
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        r.SetCurrentMediaType(stream, None, &t)?;
        let cur = r.GetCurrentMediaType(stream)?;
        let size = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as u32, size as u32);
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |s| s as i32);
        debug_assert_eq!(pack(w, h), size);

        while !stop.load(Ordering::Relaxed) {
            let (mut flags, mut sample) = (0u32, None);
            r.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                return Err(E_FAIL.into());
            }
            let Some(s) = sample else { continue };
            let b = s.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut p, None, Some(&mut n))?;
            let row = w as usize * 4;
            if n as usize >= row * h as usize {
                let mut px = Vec::with_capacity(row * h as usize);
                for y in 0..h as usize {
                    let y = if stride < 0 { h as usize - 1 - y } else { y };
                    px.extend_from_slice(std::slice::from_raw_parts(p.add(y * row), row));
                }
                px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
                *latest.lock().unwrap() = Some(Image::new(w, h, px));
            }
            b.Unlock()?;
        }
        let _ = src.Shutdown();
        Ok(())
    }
}
