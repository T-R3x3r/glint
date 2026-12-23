//! Reads pictures and sound from video files.

use crate::capture::stream::texture;
use crate::gfx::*;
use crate::record::audio::Wav;
use crate::record::encode::{attributes, device_manager, pack, pcm_type, startup, Converter, RATE, SEC};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::core::{Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Memory::*;
use windows_numerics::Matrix3x2;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// A decoded picture on the GPU.
#[derive(Clone)]
pub struct Frame {
    pub tex: Arc<ID3D11Texture2D>,
    /// The start time in seconds.
    pub time: f64,
    pub w: u32,
    pub h: u32,
}
unsafe impl Send for Frame {}

fn open_reader(path: &Path, a: &IMFAttributes) -> Result<IMFSourceReader> {
    startup();
    unsafe { MFCreateSourceReaderFromURL(&HSTRING::from(path), a) }
}
fn seek(r: &IMFSourceReader, t: f64) -> Result<()> {
    let v = PROPVARIANT::from((t.max(0.0) * SEC as f64) as i64);
    unsafe { r.SetCurrentPosition(&GUID::zeroed(), &v) }
}

/// The frame rates that are usual for videos.
const RATES: [f64; 18] = [10.0, 12.0, 15.0, 20.0, 24.0, 25.0, 30.0, 48.0, 50.0, 60.0, 72.0, 75.0, 90.0, 100.0, 120.0, 144.0, 165.0, 240.0];

/// The highest frame rate in a list of start times. The header of a file can have a wrong
/// value, and it has only the mean of a rate that changes.
fn highest_rate(times: &mut [f64]) -> Option<f64> {
    times.sort_by(f64::total_cmp);
    // Files can round each time to a millisecond. A longer part gives an exact result.
    let n = (times.len().checked_sub(1)?).min(15);
    let least = times.windows(n + 1).map(|w| w[n] - w[0]).fold(f64::MAX, f64::min);
    let rate = n as f64 / least;
    if n == 0 || !(1.0..=250.0).contains(&rate) {
        return None;
    }
    let near = RATES.iter().copied().min_by(|a, b| (a - rate).abs().total_cmp(&(b - rate).abs()))?;
    Some(if (near / rate - 1.0).abs() < 0.03 { near } else { rate })
}

/// Measures the frame rate of a video with the times of its pictures. It does not decode them.
pub fn frame_rate(path: &Path) -> Option<f64> {
    let r = open_reader(path, &attributes(1).ok()?).ok()?;
    unsafe {
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).ok()?;
        r.SetStreamSelection(VIDEO, true).ok()?;
        let secs = duration(&r);
        let mut best: Option<f64> = None;
        for part in [0.0, 0.3, 0.6] {
            if part > 0.0 && (secs < 20.0 || seek(&r, secs * part).is_err()) {
                break;
            }
            let mut times = vec![];
            while times.len() < 600 {
                let (mut flags, mut time, mut s) = (0u32, 0i64, None);
                r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut s)).ok()?;
                if s.is_some() {
                    times.push(time as f64 / SEC as f64);
                }
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                    break;
                }
            }
            best = best.into_iter().chain(highest_rate(&mut times)).reduce(f64::max);
        }
        best
    }
}

/// The length of a file in seconds.
fn duration(r: &IMFSourceReader) -> f64 {
    let v = unsafe { r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) };
    v.ok().and_then(|v| u64::try_from(&v).ok()).map_or(0.0, |d| d as f64 / SEC as f64)
}

/// Decodes one video stream. Any time can be requested; reading forward is fast.
pub struct Reader {
    g: Gfx,
    lock: ID2D1Multithread,
    r: IMFSourceReader,
    conv: Converter,
    /// The visible size before the rotation.
    size: (u32, u32),
    turn: Option<Turn>,
    /// The seconds from the time in the file to the time in the movie.
    shift: f64,
    pub w: u32,
    pub h: u32,
    pub secs: f64,
    pub fps: f64,
    /// The picture for the last request.
    cur: Option<(f64, IMFSample)>,
    out: Option<Frame>,
    /// The picture after it, which is already decoded.
    next: Option<(f64, IMFSample)>,
    end: bool,
    pool: Vec<Arc<ID3D11Texture2D>>,
}
unsafe impl Send for Reader {}

/// Selects the color matrix of a video. Small videos without this information use the old standard.
fn set_colors(conv: &Converter, t: &IMFMediaType, w: u32, h: u32) {
    unsafe {
        let old = match t.GetUINT32(&MF_MT_YUV_MATRIX) {
            Ok(m) if m != MFVideoTransferMatrix_Unknown.0 as u32 => m == MFVideoTransferMatrix_BT601.0 as u32,
            _ => h < 720 && w < 1280,
        };
        let full = t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|n| n == MFNominalRange_0_255.0 as u32);
        conv.source_colors(old, full);
    }
}

/// Turns the pictures of a camera that was not upright.
struct Turn {
    c: Canvas,
    tex: ID3D11Texture2D,
    bmp: ID2D1Bitmap1,
    /// The rotation to the right in steps of 90 degrees.
    steps: u32,
}
impl Turn {
    fn new(g: &Gfx, w: u32, h: u32, steps: u32) -> Result<Turn> {
        let c = Canvas::new(g)?;
        let tex = texture(g, w, h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)?;
        let bmp = c.surface_bitmap(&tex.cast()?, false)?;
        Ok(Turn { c, tex, bmp, steps })
    }
    /// Draws the picture in `tex` to `dst`.
    fn run(&self, dst: &ID3D11Texture2D) -> Result<()> {
        let c = &self.c;
        let s = unsafe { self.bmp.GetSize() };
        let (w, h) = (s.width, s.height);
        let (m11, m12, m31, m32) = match self.steps {
            1 => (0.0, 1.0, h, 0.0),
            2 => (-1.0, 0.0, w, h),
            _ => (0.0, -1.0, 0.0, w),
        };
        let m = Matrix3x2 { M11: m11, M12: m12, M21: -m12, M22: m11, M31: m31, M32: m32 };
        c.begin(&c.surface_bitmap(&dst.cast()?, true)?, 1.0);
        c.with(m, || unsafe { c.dc.DrawBitmap(&self.bmp, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) });
        c.end()
    }
}

impl Reader {
    pub fn open(g: &Gfx, path: &Path) -> Result<Reader> {
        let mgr = device_manager(g)?;
        let make = |process: bool| -> Result<IMFSourceReader> {
            unsafe {
                let a = attributes(4)?;
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                if process {
                    a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
                }
                let r = open_reader(path, &a)?;
                r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                r.SetStreamSelection(VIDEO, true)?;
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                r.SetCurrentMediaType(VIDEO, None, &t)?;
                Ok(r)
            }
        };
        // Files with other pixel formats need an additional conversion step.
        let r = make(false).or_else(|_| make(true))?;
        unsafe {
            let t = r.GetCurrentMediaType(VIDEO)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (bw, bh) = ((size >> 32) as u32, size as u32);
            // Codecs store complete blocks. The visible part can be smaller.
            let (mut w, mut h) = (bw, bh);
            let mut area = MFVideoArea::default();
            let bytes = std::slice::from_raw_parts_mut(&mut area as *mut _ as *mut u8, size_of::<MFVideoArea>());
            if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok() && area.Area.cx > 0 && area.Area.cy > 0 {
                (w, h) = ((area.Area.cx as u32).min(bw), (area.Area.cy as u32).min(bh));
            }
            let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(pack(30, 1));
            let fps = (rate >> 32) as f64 / ((rate & 0xffff_ffff) as f64).max(1.0);
            let conv = Converter::new(g, (bw, bh), (w, h), false)?;
            conv.source_rect(w, h);
            set_colors(&conv, &t, w, h);
            let secs = duration(&r);
            let steps = r.GetNativeMediaType(VIDEO, 0)?.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90 % 4;
            let size = (w, h);
            let turn = if steps > 0 { Some(Turn::new(g, w, h, steps)?) } else { None };
            if steps % 2 == 1 {
                (w, h) = (h, w);
            }
            Ok(Reader {
                g: g.clone(),
                lock: g.factory.cast()?,
                r,
                conv,
                size,
                turn,
                shift: crate::mp4::shifts(path, b"vide").first().copied().unwrap_or(0.0),
                w,
                h,
                secs,
                fps: fps.clamp(1.0, 240.0),
                cur: None,
                out: None,
                next: None,
                end: false,
                pool: vec![],
            })
        }
    }

    fn read(&mut self) -> Result<Option<(f64, IMFSample)>> {
        unsafe {
            for _ in 0..200 {
                let (mut flags, mut time, mut s) = (0u32, 0i64, None);
                self.r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut s))?;
                // The decoder finds the color information in the first picture.
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    let t = self.r.GetCurrentMediaType(VIDEO)?;
                    self.lock.Enter();
                    set_colors(&self.conv, &t, self.size.0, self.size.1);
                    self.lock.Leave();
                }
                if let Some(s) = s {
                    return Ok(Some((time as f64 / SEC as f64 + self.shift, s)));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.end = true;
                    return Ok(None);
                }
            }
            Ok(None)
        }
    }

    /// The picture that is visible at the time `t`.
    pub fn at(&mut self, t: f64) -> Result<Option<Frame>> {
        // A jump behind the last picture is an error for the source reader.
        let last = if self.secs > 0.0 { (self.secs - 0.5 / self.fps).max(0.0) } else { f64::MAX };
        // Some files round the start of each picture to a millisecond.
        let t = t.clamp(0.0, last) + 6e-4;
        let restart = match &self.cur {
            Some((c, _)) => t < *c || (t > *c + 1.6 && !self.end),
            None => true,
        };
        if restart {
            self.cur = None;
            self.next = None;
            self.out = None;
            self.end = false;
            seek(&self.r, t - self.shift)?;
        }
        let mut moved = restart;
        loop {
            if self.next.is_none() && !self.end {
                self.next = self.read()?;
            }
            match &self.next {
                // The first picture of a file can start later than zero.
                Some((n, _)) if *n <= t || self.cur.is_none() => {
                    self.cur = self.next.take();
                    moved = true;
                }
                _ => break,
            }
        }
        if moved || self.out.is_none() {
            let Some((time, s)) = self.cur.clone() else { return Ok(self.out.clone()) };
            self.out = Some(self.convert(time, &s)?);
        }
        Ok(self.out.clone())
    }

    fn convert(&mut self, time: f64, s: &IMFSample) -> Result<Frame> {
        unsafe {
            let tex = match self.pool.iter().find(|t| Arc::strong_count(t) == 1) {
                Some(t) => t.clone(),
                None => {
                    let t = Arc::new(texture(&self.g, self.w, self.h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE)?);
                    self.pool.push(t.clone());
                    t
                }
            };
            let dst = self.turn.as_ref().map_or(&*tex, |t| &t.tex);
            let buf = s.GetBufferByIndex(0)?;
            // Direct2D uses the same device on the UI thread.
            self.lock.Enter();
            let r = match buf.cast::<IMFDXGIBuffer>() {
                Ok(b) => (|| {
                    let mut p = std::ptr::null_mut();
                    b.GetResource(&ID3D11Texture2D::IID, &mut p)?;
                    let src = ID3D11Texture2D::from_raw(p);
                    self.conv.run(&src, b.GetSubresourceIndex()?, dst, 0)
                })(),
                Err(_) => self.upload(s, dst),
            };
            self.lock.Leave();
            r?;
            if let Some(t) = &self.turn {
                t.run(&tex)?;
            }
            Ok(Frame { tex, time, w: self.w, h: self.h })
        }
    }

    /// Copies a picture of a software decoder to the GPU.
    fn upload(&self, s: &IMFSample, dst: &ID3D11Texture2D) -> Result<()> {
        unsafe {
            let t = self.r.GetCurrentMediaType(VIDEO)?;
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w);
            let b = s.ConvertToContiguousBuffer()?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            let d = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let init = D3D11_SUBRESOURCE_DATA { pSysMem: p as _, SysMemPitch: stride, SysMemSlicePitch: 0 };
            let mut tex = None;
            let r = self.g.d3d.CreateTexture2D(&d, Some(&init), Some(&mut tex));
            b.Unlock()?;
            r?;
            self.conv.run(tex.as_ref().unwrap(), 0, dst, 0)
        }
    }
}

/// 16-bit stereo sound that is read from a mapped file. The system loads only the parts
/// that are in use.
pub struct Pcm {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    map: HANDLE,
    file: HANDLE,
    frames: usize,
    /// The file is a temporary one and must be removed.
    remove: Option<PathBuf>,
}
unsafe impl Send for Pcm {}
unsafe impl Sync for Pcm {}

const HEADER: usize = 44;

impl Pcm {
    /// Opens a WAV file that this app wrote.
    pub fn open(p: &Path) -> Result<Pcm> {
        unsafe {
            let file = CreateFileW(
                &HSTRING::from(p),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )?;
            let mut size = 0i64;
            let _ = GetFileSizeEx(file, &mut size);
            let map = match CreateFileMappingW(file, None, PAGE_READONLY, 0, 0, PCWSTR::null()) {
                Ok(m) => m,
                Err(e) => {
                    let _ = CloseHandle(file);
                    return Err(e);
                }
            };
            let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
            if view.Value.is_null() {
                let e = windows::core::Error::from_thread();
                let _ = CloseHandle(map);
                let _ = CloseHandle(file);
                return Err(e);
            }
            Ok(Pcm { view, map, file, frames: (size as usize).saturating_sub(HEADER) / 4, remove: None })
        }
    }

    /// One audio track of a video, if the file has it.
    pub fn track(path: &Path, track: usize) -> Result<Option<Arc<Pcm>>> {
        let r = Pcm::decode(path, track);
        if let Err(e) = &r {
            crate::log!("sound track {track}: {e}");
        }
        Ok(r?.map(Arc::new))
    }

    /// Decodes one audio track of a video. Returns `None` when the file does not have the track.
    fn decode(path: &Path, track: usize) -> Result<Option<Pcm>> {
        unsafe {
            let r = open_reader(path, &attributes(1)?)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            let kinds = (0..64).map_while(|n| r.GetNativeMediaType(n, 0).ok().map(|t| (n, t)));
            let mut sound = kinds.filter(|(_, t)| t.GetGUID(&MF_MT_MAJOR_TYPE).is_ok_and(|k| k == MFMediaType_Audio));
            let Some((stream, _)) = sound.nth(track) else { return Ok(None) };
            r.SetStreamSelection(stream, true)?;
            r.SetCurrentMediaType(stream, None, &pcm_type(2)?)?;
            let tmp = crate::util::temp_file("wav");
            let io = |e: std::io::Error| windows::core::Error::new(E_FAIL, e.to_string());
            let mut w = Wav::create(&tmp).map_err(io)?;
            let shift = crate::mp4::shifts(path, b"soun").get(track).copied().unwrap_or(0.0);
            let shift = (shift * RATE as f64).round() as i64;
            let mut at = 0i64;
            loop {
                let (mut flags, mut time, mut s) = (0u32, 0i64, None);
                r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut s))?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                    break;
                }
                let Some(s) = s else { continue };
                // Sound that starts late or has a gap must keep its time.
                let gap = time * RATE as i64 / SEC + shift - at;
                // The samples before the start of the movie are not a part of it.
                let skip = if at == 0 { (-gap).max(0) as usize * 2 } else { 0 };
                if gap > RATE as i64 / 20 || (at == 0 && gap > 0) {
                    w.write_i16(&vec![0; gap as usize * 2]).map_err(io)?;
                    at += gap;
                }
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut n))?;
                let pcm = std::slice::from_raw_parts(p as *const i16, n as usize / 2);
                let pcm = &pcm[skip.min(pcm.len())..];
                let r = w.write_i16(pcm).map_err(io);
                b.Unlock()?;
                r?;
                at += pcm.len() as i64 / 2;
            }
            w.finish().map_err(io)?;
            let mut p = Pcm::open(&tmp)?;
            p.remove = Some(tmp);
            Ok(Some(p))
        }
    }

    fn data(&self) -> &[i16] {
        unsafe { std::slice::from_raw_parts((self.view.Value as *const u8).add(HEADER) as *const i16, self.frames * 2) }
    }
    /// Adds samples to `out`, starting at the given frame number.
    pub fn add(&self, from: i64, out: &mut [f32], gain: f32) {
        let d = self.data();
        for (i, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let f = from + i as i64;
            if f >= 0 && (f as usize) < self.frames {
                let p = f as usize * 2;
                o[0] += d[p] as f32 / 32768.0 * gain;
                o[1] += d[p + 1] as f32 / 32768.0 * gain;
            }
        }
    }
    /// The loudest value of each step, for the picture of the sound wave.
    pub fn peaks(&self, per_sec: u32) -> Vec<f32> {
        let step = (RATE / per_sec) as usize * 2;
        self.data().chunks(step).map(|c| c.iter().step_by(4).fold(0, |a: i32, b| a.max((*b as i32).abs())) as f32 / 32768.0).collect()
    }
}
impl Drop for Pcm {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.map);
            let _ = CloseHandle(self.file);
        }
        if let Some(p) = &self.remove {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rates_from_times() {
        let at = |fps: f64, n: usize| (0..n).map(|i| (i as f64 / fps * 1000.0).round() / 1000.0).collect::<Vec<_>>();
        for fps in [24.0, 25.0, 30.0, 50.0, 60.0, 120.0] {
            assert_eq!(highest_rate(&mut at(fps, 90)), Some(fps));
        }
        // A part with fewer pictures does not lower the rate.
        let mut mixed = at(10.0, 20);
        mixed.extend(at(60.0, 40).iter().map(|t| t + 2.0));
        assert_eq!(highest_rate(&mut mixed), Some(60.0));
        assert_eq!(highest_rate(&mut [0.0]), None);
        assert_eq!(highest_rate(&mut []), None);
    }
}
