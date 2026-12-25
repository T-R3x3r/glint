//! Writes MP4 files with H.264 video and AAC audio through Media Foundation.
//!
//! Pictures stay on the GPU: the video processor converts BGRA to NV12 with BT.709 colors
//! and the hardware encoder reads the same texture. When that path is not available, the
//! CPU converts the pictures for the software encoder.
//!
//! The files are written in fragments. `finish` turns them into regular files.

use crate::capture::stream::read_texture;
use crate::gfx::*;
use crate::lang::tr;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::{Interface, Result, GUID, HSTRING};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;

pub const RATE: u32 = 48_000;
/// The bytes of one second of stereo sound in a file.
pub const AAC_RATE: u32 = 24_000;
/// One second in units of 100 ns.
pub const SEC: i64 = 10_000_000;

pub fn startup() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| unsafe {
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
            crate::log!("media foundation: {e}");
        }
    });
}

pub fn pack(hi: u32, lo: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

pub fn attributes(n: u32) -> Result<IMFAttributes> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, n)?;
        a.ok_or_else(|| E_FAIL.into())
    }
}

/// A device manager that shares the device of `g` with the codecs.
pub fn device_manager(g: &Gfx) -> Result<IMFDXGIDeviceManager> {
    unsafe {
        let (mut token, mut m) = (0u32, None);
        MFCreateDXGIDeviceManager(&mut token, &mut m)?;
        let m = m.unwrap();
        m.ResetDevice(&g.d3d, token)?;
        Ok(m)
    }
}

/// Converts and scales textures on the GPU.
pub struct Converter {
    dev: ID3D11VideoDevice,
    ctx: ID3D11VideoContext1,
    en: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
}

impl Converter {
    pub fn new(g: &Gfx, src: (u32, u32), dst: (u32, u32), to_nv12: bool) -> Result<Converter> {
        unsafe {
            let dev: ID3D11VideoDevice = g.d3d.cast()?;
            let ctx: ID3D11VideoContext1 = g.ctx.cast()?;
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let d = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: src.0,
                InputHeight: src.1,
                OutputFrameRate: rate,
                OutputWidth: dst.0,
                OutputHeight: dst.1,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let en = dev.CreateVideoProcessorEnumerator(&d)?;
            let vp = dev.CreateVideoProcessor(&en, 0)?;
            let (rgb, yuv) = (DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            let (i, o) = if to_nv12 { (rgb, yuv) } else { (yuv, rgb) };
            ctx.VideoProcessorSetStreamColorSpace1(&vp, 0, i);
            ctx.VideoProcessorSetOutputColorSpace1(&vp, o);
            ctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            // Automatic image enhancements of the driver would change the colors.
            ctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            Ok(Converter { dev, ctx, en, vp })
        }
    }

    pub fn run(&self, src: &ID3D11Texture2D, src_index: u32, dst: &ID3D11Texture2D, dst_index: u32) -> Result<()> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            dst.GetDesc(&mut d);
            let mut od = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC::default();
            if d.ArraySize > 1 {
                od.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2DARRAY;
                od.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_VPOV { MipSlice: 0, FirstArraySlice: dst_index, ArraySize: 1 };
            } else {
                od.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
            }
            let mut ov = None;
            self.dev.CreateVideoProcessorOutputView(dst, &self.en, &od, Some(&mut ov))?;
            let mut id = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            id.Anonymous.Texture2D = D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: src_index };
            let mut iv = None;
            self.dev.CreateVideoProcessorInputView(src, &self.en, &id, Some(&mut iv))?;
            let mut s = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(iv), ..Default::default() }];
            let r = self.ctx.VideoProcessorBlt(&self.vp, ov.as_ref(), 0, &s);
            ManuallyDrop::drop(&mut s[0].pInputSurface);
            r
        }
    }

    /// Sets the color matrix of the source: BT.601 or BT.709, with limited or full range.
    pub fn source_colors(&self, bt601: bool, full: bool) {
        let c = match (bt601, full) {
            (true, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
            (true, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
            (false, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            (false, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
        };
        unsafe { self.ctx.VideoProcessorSetStreamColorSpace1(&self.vp, 0, c) }
    }

    /// Limits the part of the source that is used. Decoders pad their pictures.
    pub fn source_rect(&self, w: u32, h: u32) {
        let r = windows::Win32::Foundation::RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        unsafe { self.ctx.VideoProcessorSetStreamSourceRect(&self.vp, 0, true, Some(&r)) }
    }
}

enum Input {
    Gpu { conv: Converter, alloc: IMFVideoSampleAllocatorEx },
    Cpu,
}

#[derive(Clone, Copy)]
pub struct Spec {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    /// Number of audio channels. Zero makes a silent file.
    pub channels: u32,
    /// Number of audio tracks, 1 or 2.
    pub tracks: u32,
    /// 0 to 100.
    pub quality: u32,
    /// The caller delivers pictures at the speed of the real time and must never wait.
    pub live: bool,
}

/// An audio stream of a writer.
struct Sound {
    writer: IMFSinkWriter,
    stream: u32,
    channels: u32,
}

impl Sound {
    fn add(writer: &IMFSinkWriter, channels: u32) -> Result<Sound> {
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, if channels == 1 { 16_000 } else { AAC_RATE })?;
            let stream = writer.AddStream(&t)?;
            writer.SetInputMediaType(stream, &pcm_type(channels)?, None)?;
            Ok(Sound { writer: writer.clone(), stream, channels })
        }
    }

    /// Adds interleaved 16-bit samples.
    fn write(&self, pcm: &[i16], time: i64) -> Result<()> {
        unsafe {
            let bytes = std::mem::size_of_val(pcm) as u32;
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(time)?;
            s.SetSampleDuration(pcm.len() as i64 / self.channels as i64 * SEC / RATE as i64)?;
            self.writer.WriteSample(self.stream, &s)
        }
    }
}

/// The file that holds the second audio track until the end of the recording. The system
/// writes only one audio track into a video file.
pub fn second_track(video: &Path) -> PathBuf {
    video.with_extension("track2")
}

pub struct Mp4 {
    g: Gfx,
    path: PathBuf,
    writer: IMFSinkWriter,
    video: u32,
    sounds: Vec<Sound>,
    input: Input,
    spec: Spec,
    pictures: u64,
    /// The newest picture with its time and its shortest duration. It stays here until the next
    /// one comes, because only then its duration is known. A busy computer can skip pictures.
    last: Option<(IMFSample, i64, i64)>,
}

impl Mp4 {
    pub fn create(g: &Gfx, path: &Path, spec: Spec) -> Result<Mp4> {
        startup();
        // Graphics cards do not encode very small pictures.
        if spec.w.min(spec.h) < 160 {
            return Self::open(g, path, spec, false);
        }
        match Self::open(g, path, spec, true) {
            Ok(m) => Ok(m),
            Err(e) => {
                crate::log!("hardware encoder not available ({e}), the software encoder is used");
                Self::open(g, path, spec, false)
            }
        }
    }

    fn open(g: &Gfx, path: &Path, spec: Spec, hw: bool) -> Result<Mp4> {
        unsafe {
            let a = attributes(6)?;
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hw as u32)?;
            a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, spec.live as u32)?;
            a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_FMPEG4)?;
            let mgr = if hw { Some(device_manager(g)?) } else { None };
            if let Some(m) = &mgr {
                a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, m)?;
            }
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &a)?;

            let base = |sub: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pack(spec.w, spec.h))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pack(spec.fps, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(t)
            };
            let pixels = spec.w as f64 * spec.h as f64;
            let rate = (pixels * spec.fps as f64 * 0.075).clamp(1.5e6, 80e6) as u32;
            let out = base(&MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            let video = writer.AddStream(&out)?;

            let nv12 = base(&MFVideoFormat_NV12)?;
            if !hw {
                nv12.SetUINT32(&MF_MT_DEFAULT_STRIDE, spec.w)?;
            }
            let p = attributes(8)?;
            p.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_Quality.0 as u32)?;
            p.SetUINT32(&CODECAPI_AVEncCommonQuality, spec.quality)?;
            p.SetUINT32(&CODECAPI_AVEncMPVGOPSize, spec.fps)?;
            p.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            if writer.SetInputMediaType(video, &nv12, &p).is_err() {
                writer.SetInputMediaType(video, &nv12, None)?;
            }

            let mut sounds = vec![];
            if spec.channels > 0 {
                sounds.push(Sound::add(&writer, spec.channels)?);
                if spec.tracks > 1 {
                    let a = attributes(1)?;
                    a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_FMPEG4)?;
                    let w = MFCreateSinkWriterFromURL(&HSTRING::from(second_track(path).as_path()), None, &a)?;
                    sounds.push(Sound::add(&w, spec.channels)?);
                    w.BeginWriting()?;
                }
            }

            let input = match &mgr {
                Some(m) => {
                    let conv = Converter::new(g, (spec.w, spec.h), (spec.w, spec.h), true)?;
                    let mut p = std::ptr::null_mut();
                    MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut p)?;
                    let alloc = IMFVideoSampleAllocatorEx::from_raw(p);
                    alloc.SetDirectXManager(m)?;
                    let a = attributes(2)?;
                    a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
                    a.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
                    alloc.InitializeSampleAllocatorEx(4, 16, &a, &nv12)?;
                    Input::Gpu { conv, alloc }
                }
                None => Input::Cpu,
            };
            writer.BeginWriting()?;
            Ok(Mp4 { g: g.clone(), path: path.into(), writer, video, sounds, input, spec, pictures: 0, last: None })
        }
    }

    /// Adds one picture. Returns false when the encoder is busy and `live` is set.
    pub fn video(&mut self, tex: &ID3D11Texture2D, time: i64, dur: i64) -> Result<bool> {
        unsafe {
            let sample = match &self.input {
                Input::Gpu { conv, alloc } => {
                    let sample = loop {
                        match alloc.AllocateSample() {
                            Ok(s) => break s,
                            Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => {
                                if self.spec.live {
                                    return Ok(false);
                                }
                                std::thread::sleep(std::time::Duration::from_millis(1));
                            }
                            Err(e) => return Err(e),
                        }
                    };
                    let buf = sample.GetBufferByIndex(0)?;
                    let db: IMFDXGIBuffer = buf.cast()?;
                    let mut p = std::ptr::null_mut();
                    db.GetResource(&ID3D11Texture2D::IID, &mut p)?;
                    let dst = ID3D11Texture2D::from_raw(p);
                    conv.run(tex, 0, &dst, db.GetSubresourceIndex()?)?;
                    let _ = buf.SetCurrentLength(buf.GetMaxLength()?);
                    sample
                }
                Input::Cpu => {
                    let img = read_texture(&self.g, tex, self.spec.w, self.spec.h)?;
                    let size = self.spec.w * self.spec.h * 3 / 2;
                    let buf = MFCreateMemoryBuffer(size)?;
                    let mut p = std::ptr::null_mut();
                    buf.Lock(&mut p, None, None)?;
                    to_nv12(&img, std::slice::from_raw_parts_mut(p, size as usize));
                    buf.Unlock()?;
                    buf.SetCurrentLength(size)?;
                    let s = MFCreateSample()?;
                    s.AddBuffer(&buf)?;
                    s
                }
            };
            sample.SetSampleTime(time)?;
            self.write_last(time)?;
            self.last = Some((sample, time, dur));
            self.pictures += 1;
            Ok(true)
        }
    }
    /// Writes the picture that waits. The next one comes at the time `next`.
    fn write_last(&mut self, next: i64) -> Result<()> {
        let Some((s, time, _)) = self.last.take() else { return Ok(()) };
        unsafe {
            s.SetSampleDuration((next - time).max(1))?;
            self.writer.WriteSample(self.video, &s)
        }
    }
    /// The last picture stays until this time.
    pub fn until(&mut self, end: i64) {
        if let Some((_, time, dur)) = &mut self.last {
            *dur = (*dur).max(end - *time);
        }
    }
    fn write_end(&mut self) -> Result<()> {
        self.write_last(self.last.as_ref().map_or(0, |l| l.1 + l.2))
    }

    /// Adds interleaved 16-bit samples to an audio track.
    pub fn audio(&mut self, track: usize, pcm: &[i16], time: i64) -> Result<()> {
        match self.sounds.get(track) {
            Some(s) if !pcm.is_empty() => s.write(pcm, time),
            _ => Ok(()),
        }
    }

    /// Ends a test file without sound and deletes it. Returns the size of each picture.
    pub fn sizes(mut self) -> std::result::Result<Vec<u32>, String> {
        let end = self.write_end();
        let Mp4 { path, writer, input, .. } = self;
        let end = end.and(unsafe { writer.Finalize() });
        drop((writer, input));
        let v = crate::mp4::picture_sizes(&path);
        let _ = std::fs::remove_file(&path);
        end.map_err(|e| e.message().to_string())?;
        v.map_err(|e| e.to_string())
    }

    /// Writes the rest of the data and makes a regular file.
    pub fn finish(mut self) -> std::result::Result<(), String> {
        let e = |e: windows::core::Error| e.message().to_string();
        if self.pictures == 0 {
            return Err(tr("No picture was recorded.").into());
        }
        self.write_end().map_err(e)?;
        let Mp4 { path, writer, sounds, input, .. } = self;
        unsafe {
            for s in sounds.iter().skip(1) {
                s.writer.Finalize().map_err(e)?;
            }
            writer.Finalize().map_err(e)?;
        }
        let extra = if sounds.len() > 1 { vec![second_track(&path)] } else { vec![] };
        // The writers keep the files open until they are released.
        drop((sounds, writer, input));
        crate::mp4::finish(&path, &extra).map(|_| ()).map_err(|e| e.to_string())
    }
}

pub fn pcm_type(channels: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, channels * 2)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * channels * 2)?;
        t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        Ok(t)
    }
}

/// Converts BGRA pixels to NV12 with the BT.709 matrix and the limited range.
fn to_nv12(img: &Image, out: &mut [u8]) {
    let (w, h) = (img.w as usize, img.h as usize);
    let (ys, uvs) = out.split_at_mut(w * h);
    for y in 0..h {
        let row = &img.px[y * w * 4..(y + 1) * w * 4];
        for (p, o) in row.as_chunks::<4>().0.iter().zip(&mut ys[y * w..(y + 1) * w]) {
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            *o = (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)) as u8;
        }
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let mut s = [0i32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((y * 2 + dy) * w + x * 2 + dx) * 4;
                (0..3).for_each(|c| s[c] += img.px[i + c] as i32);
            }
            let (b, g, r) = (s[0], s[1], s[2]);
            let o = y * w + x * 2;
            uvs[o] = (128 + ((-26 * r - 86 * g + 112 * b + 512) >> 10)).clamp(16, 240) as u8;
            uvs[o + 1] = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)).clamp(16, 240) as u8;
        }
    }
}

/// The closest size that the encoder accepts at this number of pictures in a second.
pub fn fit_size(w: f32, h: f32, max_h: u32, fps: u32) -> (u32, u32) {
    let mut k = 1.0f32;
    if max_h > 0 {
        k = k.min(max_h as f32 / h.min(w).max(1.0)).min(1.0);
    }
    // H.264 encoders accept at most 4096 pixels for each side.
    k = k.min(4096.0 / w).min(4096.0 / h).min(1.0);
    // Level 5.2 limits the number of blocks with 16 x 16 pixels in a picture and in a second.
    let limit = 36_864.min(2_073_600 / fps.max(1));
    loop {
        let even = |v: f32| ((v * k / 2.0).round() as u32 * 2).clamp(64, 4096);
        let (w, h) = (even(w), even(h));
        let blocks = w.div_ceil(16) * h.div_ceil(16);
        if blocks <= limit {
            return (w, h);
        }
        k *= (limit as f32 / blocks as f32).sqrt().min(0.999);
    }
}

/// The size and the frame rate that the encoder accepts. A large picture keeps its size, and
/// rates above 60 decrease to 60.
pub fn fit(w: f32, h: f32, max_h: u32, fps: u32) -> (u32, u32, u32) {
    let (fast, slow) = (fit_size(w, h, max_h, fps), fit_size(w, h, max_h, fps.min(60)));
    let fps = if fast == slow { fps } else { fps.min(60) };
    (slow.0, slow.1, fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_that_h264_permits() {
        assert_eq!(fit(1920.0, 1080.0, 0, 120), (1920, 1080, 120));
        assert_eq!(fit(2560.0, 1600.0, 0, 120), (2560, 1600, 120));
        assert_eq!(fit(3840.0, 2160.0, 0, 60), (3840, 2160, 60));
        assert_eq!(fit(3840.0, 2160.0, 0, 120), (3840, 2160, 60));
        assert_eq!(fit(3840.0, 2160.0, 1080, 120), (1920, 1080, 120));
        assert_eq!(fit(3840.0, 2400.0, 0, 30), (3840, 2400, 30));
        for (w, h) in [(3840.0, 2400.0), (5120.0, 2880.0), (7680.0, 4320.0), (4096.0, 2304.0), (2160.0, 5120.0), (4096.0, 4096.0), (9000.0, 100.0)] {
            for fps in [15, 30, 50, 60, 120] {
                let (a, b, f) = fit(w, h, 0, fps);
                let blocks = a.div_ceil(16) * b.div_ceil(16);
                assert!(blocks <= 36_864 && blocks * f <= 2_073_600, "{w} x {h}: {a} x {b} at {f}");
                assert!(b == 64 || (a as f32 / b as f32 - w / h).abs() < 0.01 * w / h, "{w} x {h}: {a} x {b}");
            }
        }
    }
}
