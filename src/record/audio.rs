//! Audio capture with WASAPI: the sound of the computer and the microphone.
//!
//! Each source writes into a ring that is indexed by the system time. The recorder reads
//! the same time range from all rings, thus the tracks stay aligned with the pictures even
//! when a device delivers nothing.

use crate::lang::tr;
use super::encode::{RATE, SEC};
use std::io::{Seek, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Result, HSTRING, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::*;

const KEEP: usize = RATE as usize * 8;

/// The current system time in units of 100 ns. Capture and audio use the same clock.
pub fn now() -> i64 {
    use windows::Win32::System::Performance::*;
    static FREQ: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    unsafe {
        let f = *FREQ.get_or_init(|| {
            let mut f = 0;
            let _ = QueryPerformanceFrequency(&mut f);
            f.max(1)
        });
        let mut t = 0;
        let _ = QueryPerformanceCounter(&mut t);
        (t as i128 * SEC as i128 / f as i128) as i64
    }
}
fn frame_at(t: i64) -> i64 {
    (t as i128 * RATE as i128 / SEC as i128) as i64
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
fn text(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// True when Windows mutes the microphone. The recording is then silent.
pub fn microphone_muted(id: &str) -> bool {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    if crate::testing::headless() || id.is_empty() {
        return false;
    }
    crate::util::com_thread();
    let run = || -> Result<bool> {
        unsafe {
            let v: IAudioEndpointVolume = device(&Input::Mic(id.into()))?.Activate(CLSCTX_ALL, None)?;
            Ok(v.GetMute()?.as_bool() || v.GetMasterVolumeLevelScalar()? < 0.01)
        }
    };
    run().unwrap_or(false)
}

/// The active microphones as pairs of id and name.
pub fn microphones() -> Vec<(String, String)> {
    if crate::testing::headless() {
        return vec![("test".into(), tr("Test microphone").into())];
    }
    let list = || -> Result<Vec<(String, String)>> {
        unsafe {
            let c = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut v = vec![];
            for i in 0..c.GetCount()? {
                let d = c.Item(i)?;
                let name = d.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&PKEY_Device_FriendlyName));
                let name = name.map(|n| n.to_string()).unwrap_or_default();
                v.push((text(d.GetId()?), if name.is_empty() { tr("Microphone").into() } else { name }));
            }
            Ok(v)
        }
    };
    list().unwrap_or_default()
}

#[derive(Clone, PartialEq)]
pub enum Input {
    /// Everything that the default output device plays.
    Computer,
    /// An id from `microphones()` or "default".
    Mic(String),
}

struct Ring {
    /// Interleaved stereo samples.
    data: Vec<f32>,
    /// The frame number after the newest sample.
    end: i64,
}

impl Ring {
    fn put(&mut self, at: i64, s: &[f32]) {
        let n = (s.len() / 2) as i64;
        if at > self.end {
            // The device was silent. Old content must not appear in the gap.
            let gap = ((at - self.end) as usize).min(KEEP);
            for i in 0..gap {
                let p = (at - gap as i64 + i as i64).rem_euclid(KEEP as i64) as usize * 2;
                self.data[p] = 0.0;
                self.data[p + 1] = 0.0;
            }
        }
        for i in 0..n {
            let p = (at + i).rem_euclid(KEEP as i64) as usize * 2;
            self.data[p] = s[i as usize * 2];
            self.data[p + 1] = s[i as usize * 2 + 1];
        }
        self.end = self.end.max(at + n);
    }
    fn get(&self, from: i64, out: &mut [f32]) {
        for (i, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let f = from + i as i64;
            if f < self.end && f >= self.end - KEEP as i64 {
                let p = f.rem_euclid(KEEP as i64) as usize * 2;
                o[0] = self.data[p];
                o[1] = self.data[p + 1];
            } else {
                o.fill(0.0);
            }
        }
    }
}

/// A running audio capture.
pub struct Source {
    ring: Arc<Mutex<Ring>>,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    pub muted: Arc<AtomicBool>,
}

impl Source {
    pub fn open(input: Input) -> Source {
        let ring = Arc::new(Mutex::new(Ring { data: vec![0.0; KEEP * 2], end: 0 }));
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (r, s, l) = (ring.clone(), stop.clone(), level.clone());
        std::thread::spawn(move || {
            crate::util::com_thread();
            if crate::testing::headless() {
                return tone(&input, &r, &s, &l);
            }
            let mut told = false;
            while !s.load(Ordering::Relaxed) {
                // The function returns when the device changes. Then it starts again.
                if let Err(e) = capture(&input, &r, &s, &l) {
                    if !told {
                        told = true;
                        crate::log!("audio capture: {e}");
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        });
        Source { ring, stop, level, muted: Default::default() }
    }
    /// Reads the samples from the system time `t`.
    pub fn read(&self, frame: i64, out: &mut [f32]) {
        self.ring.lock().unwrap().get(frame, out);
        if self.muted.load(Ordering::Relaxed) {
            out.fill(0.0);
        }
    }
    /// The loudness of the last moment, from 0 to 1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A quiet test signal for runs without audio devices.
fn tone(input: &Input, ring: &Mutex<Ring>, stop: &AtomicBool, level: &AtomicU32) {
    let hz = if *input == Input::Computer { 440.0 } else { 660.0 };
    let mut at = frame_at(now());
    while !stop.load(Ordering::Relaxed) {
        let end = frame_at(now());
        let s: Vec<f32> = (at..end)
            .flat_map(|f| {
                let beat = if (f / (RATE as i64 / 2)) % 2 == 0 { 0.25 } else { 0.02 };
                let v = ((f % RATE as i64) as f32 / RATE as f32 * hz * std::f32::consts::TAU).sin() * beat;
                [v, v]
            })
            .collect();
        ring.lock().unwrap().put(at, &s);
        level.store(0.5f32.to_bits(), Ordering::Relaxed);
        at = end;
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn device(input: &Input) -> Result<IMMDevice> {
    unsafe {
        let en = enumerator()?;
        match input {
            Input::Computer => en.GetDefaultAudioEndpoint(eRender, eConsole),
            Input::Mic(id) if id == "default" => en.GetDefaultAudioEndpoint(eCapture, eConsole),
            Input::Mic(id) => {
                en.GetDevice(&HSTRING::from(id)).or_else(|_| en.GetDefaultAudioEndpoint(eCapture, eConsole))
            }
        }
    }
}

pub fn stereo_float() -> WAVEFORMATEXTENSIBLE {
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: 0xFFFE,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 },
        dwChannelMask: 3,
        SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    }
}
const _: windows::core::GUID = KSDATAFORMAT_SUBTYPE_PCM;

/// Finds microphones that are on only one side of a stereo device, for example on the first
/// input of an audio interface. The silent side then gets a copy.
#[derive(Default)]
struct Sides {
    /// The highest level of the last seconds on the left and on the right.
    loud: [f32; 2],
    only: Option<usize>,
}

impl Sides {
    /// A side with sound is louder than this. The noise of an open input is much lower.
    const SOUND: f32 = 0.004;

    fn fix(&mut self, s: &mut [f32]) {
        let fade = 0.5f32.powf(s.len() as f32 / 2.0 / (RATE as f32 * 2.0));
        for (n, loud) in self.loud.iter_mut().enumerate() {
            let peak = s.iter().skip(n).step_by(2).fold(0.0f32, |a, v| a.max(v.abs()));
            *loud = peak.max(*loud * fade);
        }
        let n = (self.loud[1] > self.loud[0]) as usize;
        let (high, low) = (self.loud[n], self.loud[1 - n]);
        if high > Self::SOUND && low * 30.0 < high {
            self.only = Some(n);
        } else if low > Self::SOUND && low * 10.0 > high {
            self.only = None;
        }
        if let Some(n) = self.only {
            for f in s.as_chunks_mut::<2>().0 {
                f[1 - n] = f[n];
            }
        }
    }
}

fn capture(input: &Input, ring: &Mutex<Ring>, stop: &AtomicBool, level: &AtomicU32) -> Result<()> {
    unsafe {
        let dev = device(input)?;
        let id = text(dev.GetId()?);
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = stereo_float();
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if *input == Input::Computer {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt as *const _ as _, None)?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut next = 0i64;
        let mut sides = (*input != Input::Computer).then(Sides::default);
        let mut buf: Vec<f32> = vec![];
        let mut check = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(8));
            let mut peak = 0.0f32;
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, Some(&mut qpc))?;
                buf.clear();
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    buf.resize(n as usize * 2, 0.0);
                } else {
                    buf.extend_from_slice(std::slice::from_raw_parts(p as *const f32, n as usize * 2));
                }
                cap.ReleaseBuffer(n)?;
                if let Some(s) = &mut sides {
                    s.fix(&mut buf);
                }
                let bad = fl & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 || qpc == 0;
                let at = if bad { frame_at(now()) - n as i64 } else { frame_at(qpc as i64) };
                // Small timer errors must not cut the signal. Larger ones are real gaps.
                if (at - next).abs() > RATE as i64 / 40 {
                    next = at;
                }
                ring.lock().unwrap().put(next, &buf);
                next += n as i64;
                peak = buf.iter().fold(peak, |a, b| a.max(b.abs()));
            }
            let old = f32::from_bits(level.load(Ordering::Relaxed));
            level.store(peak.max(old * 0.9).min(1.0).to_bits(), Ordering::Relaxed);
            if check.elapsed() > Duration::from_secs(1) {
                check = Instant::now();
                let cur = device(input).and_then(|d| Ok(text(d.GetId()?)));
                if cur.is_ok_and(|c| c != id) {
                    break;
                }
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

/// Reads aligned blocks from several sources and mixes them.
pub struct Mixer {
    pub sources: Vec<Source>,
    /// The next frame number of the system time.
    pos: i64,
    /// Number of frames that were delivered.
    pub done: i64,
}

impl Mixer {
    pub fn new(sources: Vec<Source>) -> Mixer {
        Mixer { sources, pos: 0, done: 0 }
    }
    /// Sets the system time of the next sample.
    pub fn start_at(&mut self, t: i64) {
        self.pos = frame_at(t);
    }
    /// Calls `f` with the tracks of the time until `t` in blocks of 20 ms.
    pub fn pump(&mut self, t: i64, mut f: impl FnMut(&[Vec<f32>], i64) -> Result<()>) -> Result<()> {
        const N: i64 = RATE as i64 / 50;
        while self.pos + N <= frame_at(t) {
            let tracks: Vec<Vec<f32>> = self
                .sources
                .iter()
                .map(|s| {
                    let mut b = vec![0.0; N as usize * 2];
                    s.read(self.pos, &mut b);
                    b
                })
                .collect();
            f(&tracks, self.done * SEC / RATE as i64)?;
            self.pos += N;
            self.done += N;
        }
        Ok(())
    }
}

/// Keeps loud sums below full scale without a hard edge.
pub fn soft_clip(v: f32) -> f32 {
    let a = v.abs();
    if a <= 0.8 {
        v
    } else {
        v.signum() * (0.8 + 0.2 * (1.0 - (-(a - 0.8) / 0.2).exp()))
    }
}
pub fn to_i16(v: f32) -> i16 {
    (soft_clip(v) * 32767.0) as i16
}
/// Adds all tracks and converts the result to 16 bit.
pub fn mix(tracks: &[&[f32]], mono: bool) -> Vec<i16> {
    let n = tracks.first().map_or(0, |t| t.len() / 2);
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let l: f32 = tracks.iter().map(|t| t[i * 2]).sum();
        let r: f32 = tracks.iter().map(|t| t[i * 2 + 1]).sum();
        if mono {
            out.push(to_i16((l + r) * 0.5));
        } else {
            out.push(to_i16(l));
            out.push(to_i16(r));
        }
    }
    out
}

/// Writes a 16-bit stereo WAV file step by step.
pub struct Wav {
    f: std::io::BufWriter<std::fs::File>,
    bytes: u32,
}

/// Writes the correct sizes into the header of a file whose recording was interrupted.
pub fn repair_wav(p: &Path) -> std::io::Result<()> {
    let mut f = std::fs::File::options().write(true).open(p)?;
    let n = f.metadata()?.len().saturating_sub(44).min(u32::MAX as u64 - 36);
    f.write_all(&Wav::header(n as u32 / 4 * 4))
}

impl Wav {
    pub fn create(p: &Path) -> std::io::Result<Wav> {
        let mut f = std::io::BufWriter::new(std::fs::File::create(p)?);
        f.write_all(&Self::header(0))?;
        Ok(Wav { f, bytes: 0 })
    }
    fn header(bytes: u32) -> Vec<u8> {
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(bytes.saturating_add(36)).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&RATE.to_le_bytes());
        h.extend_from_slice(&(RATE * 4).to_le_bytes());
        h.extend_from_slice(&4u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&bytes.to_le_bytes());
        h
    }
    pub fn write(&mut self, stereo: &[f32]) -> std::io::Result<()> {
        for s in stereo {
            self.f.write_all(&to_i16(*s).to_le_bytes())?;
        }
        self.bytes = self.bytes.saturating_add(stereo.len() as u32 * 2);
        Ok(())
    }
    pub fn write_i16(&mut self, stereo: &[i16]) -> std::io::Result<()> {
        for s in stereo {
            self.f.write_all(&s.to_le_bytes())?;
        }
        self.bytes = self.bytes.saturating_add(stereo.len() as u32 * 2);
        Ok(())
    }
    pub fn finish(mut self) -> std::io::Result<()> {
        self.f.flush()?;
        self.f.seek(std::io::SeekFrom::Start(0))?;
        self.f.write_all(&Self::header(self.bytes))?;
        self.f.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_microphone_on_one_side_is_on_both() {
        let block = |l: f32, r: f32| [l, r, -l, -r].repeat(240);
        let mut s = Sides::default();
        for n in [0, 1] {
            let mut b = if n == 0 { block(0.2, 0.0001) } else { block(0.0001, 0.2) };
            // The other side becomes the loud one only after its old level is gone.
            (0..2000).for_each(|_| s.fix(&mut b.clone()));
            s.fix(&mut b);
            assert_eq!(b, block(0.2, 0.2));
        }
        // A break keeps the side, and a real stereo microphone stays as it is.
        (0..2000).for_each(|_| s.fix(&mut block(0.0001, 0.0001)));
        let mut b = block(0.0, 0.001);
        s.fix(&mut b);
        assert_eq!(b, block(0.001, 0.001));
        let mut b = block(0.1, 0.05);
        s.fix(&mut b);
        assert_eq!(b, block(0.1, 0.05));
    }

    #[test]
    fn ring_keeps_time() {
        let mut r = Ring { data: vec![0.0; KEEP * 2], end: 0 };
        r.put(1_000_000, &[0.5; 20]);
        r.put(1_000_050, &[0.25; 20]);
        let mut out = vec![9.0; 140];
        r.get(999_995, &mut out);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[10], 0.5);
        assert_eq!(out[30], 0.0);
        assert_eq!(out[110], 0.25);
        assert_eq!(out[139], 0.0);
    }

    /// Plays a very quiet tone on the real sound device and finds it in the computer sound.
    /// Run it with `cargo test --release computer_sound -- --ignored`.
    #[test]
    #[ignore = "uses the real sound device"]
    fn the_computer_sound_has_a_quiet_tone() {
        crate::util::com_thread();
        let src = Source::open(Input::Computer);
        std::thread::sleep(Duration::from_millis(600));
        let from = frame_at(now());
        unsafe {
            let c: IAudioClient = device(&Input::Computer).unwrap().Activate(CLSCTX_ALL, None).unwrap();
            let f = stereo_float();
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, &f as *const _ as _, None).unwrap();
            let r: IAudioRenderClient = c.GetService().unwrap();
            let n = c.GetBufferSize().unwrap() as usize;
            let b = std::slice::from_raw_parts_mut(r.GetBuffer(n as u32).unwrap() as *mut f32, n * 2);
            for (i, v) in b.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                v.fill((i as f32 / RATE as f32 * 1000.0 * std::f32::consts::TAU).sin() * 0.002);
            }
            r.ReleaseBuffer(n as u32, 0).unwrap();
            c.Start().unwrap();
            std::thread::sleep(Duration::from_millis(1300));
            let _ = c.Stop();
        }
        let mut all = vec![0.0f32; (frame_at(now()) - from) as usize * 2];
        src.read(from, &mut all);
        // The level of the tone in each step of 10 ms.
        let level = |b: &[f32]| {
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, v) in b.as_chunks::<2>().0.iter().enumerate() {
                let a = i as f32 / RATE as f32 * 1000.0 * std::f32::consts::TAU;
                re += v[0] * a.cos();
                im += v[0] * a.sin();
            }
            re.hypot(im) * 4.0 / b.len() as f32
        };
        let steps: Vec<f32> = all.as_chunks::<960>().0.iter().map(|b| level(b)).collect();
        let loud = steps.iter().filter(|l| **l > 0.001).count();
        let peak = all.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!((80..=110).contains(&loud), "the tone is in {loud} of {} steps, highest level {peak}", steps.len());
    }

    #[test]
    fn clip_is_soft() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(3.0) <= 1.0 && soft_clip(3.0) > 0.95);
        assert!(soft_clip(-3.0) >= -1.0);
    }
}
