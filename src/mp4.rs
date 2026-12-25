//! Turns a fragmented MP4 file into a regular one.
//!
//! The recorder writes fragments, because such a file stays readable when the program or the
//! computer stops without a warning. A regular file with its index at the start opens in more
//! programs and starts faster. The pictures and the sound are copied without a change.

use std::fs::File;
use std::io::{BufReader, BufWriter, Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Larger files get their index at the end, because a copy of all data takes too long.
const COPY_MAX: u64 = 400 << 20;

struct Sample {
    dur: u32,
    size: u32,
    shift: i32,
    sync: bool,
}

/// Samples that follow each other in one file.
struct Chunk {
    /// The start time in units of the track.
    start: u64,
    offset: u64,
    samples: Vec<Sample>,
}

impl Chunk {
    fn bytes(&self) -> u64 {
        self.samples.iter().map(|s| s.size as u64).sum()
    }
}

struct Track {
    id: u32,
    /// The complete `trak` box of the source.
    trak: Vec<u8>,
    scale: u32,
    /// The defaults of the `trex` box: duration, size and flags.
    defaults: (u32, u32, u32),
    /// The position in the list of source files.
    file: usize,
    chunks: Vec<Chunk>,
    dur: u64,
}

struct Source {
    path: PathBuf,
    len: u64,
    moov: (u64, u64),
    /// The `mvhd` box.
    mvhd: Vec<u8>,
    tracks: Vec<Track>,
}

fn bad(s: &str) -> Error {
    Error::new(ErrorKind::InvalidData, s)
}
fn u32_at(b: &[u8], i: usize) -> Result<u32> {
    b.get(i..i + 4).map(|v| u32::from_be_bytes(v.try_into().unwrap())).ok_or_else(|| bad("a box is too short"))
}
fn u64_at(b: &[u8], i: usize) -> Result<u64> {
    Ok((u32_at(b, i)? as u64) << 32 | u32_at(b, i + 4)? as u64)
}

/// The boxes inside `b` as type and complete bytes with the header.
fn boxes(mut b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut v = vec![];
    while b.len() >= 8 {
        let n = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
        if n < 8 || n > b.len() {
            break;
        }
        v.push((&b[4..8], &b[..n]));
        b = &b[n..];
    }
    v
}
/// The first box with a type inside the content of the box `b`.
fn child<'a>(b: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    boxes(b.get(8..)?).into_iter().find(|x| x.0 == kind).map(|x| x.1)
}

fn make(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let n = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut v = Vec::with_capacity(n);
    v.extend_from_slice(&(n as u32).to_be_bytes());
    v.extend_from_slice(kind);
    parts.iter().for_each(|p| v.extend_from_slice(p));
    v
}
/// A box with a version and flags of zero and a counted list of 32-bit numbers.
fn table(kind: &[u8; 4], count: usize, words: &[u32]) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend_from_slice(&(count as u32).to_be_bytes());
    words.iter().for_each(|w| b.extend_from_slice(&w.to_be_bytes()));
    make(kind, &[&b])
}

/// The type and the size of the box at the position.
fn head(f: &mut (impl Read + Seek), at: u64, len: u64) -> Result<([u8; 4], u64)> {
    f.seek(SeekFrom::Start(at))?;
    let mut h = [0u8; 16];
    f.read_exact(&mut h[..8])?;
    let size = match u32::from_be_bytes(h[..4].try_into().unwrap()) as u64 {
        0 => len - at,
        1 => {
            f.read_exact(&mut h[8..])?;
            u64::from_be_bytes(h[8..].try_into().unwrap())
        }
        n => n,
    };
    Ok((h[4..8].try_into().unwrap(), size))
}

/// The complete `moov` box of a file. Files of other types have none.
fn index(path: &Path) -> Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut at = 0;
    while at + 8 <= len {
        let (kind, size) = head(&mut f, at, len)?;
        if at == 0 && !matches!(&kind, b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip") {
            break;
        }
        if &kind == b"moov" && at + size <= len {
            let mut b = vec![0; size as usize];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut b)?;
            return Ok(b);
        }
        at += size.max(8);
    }
    Err(bad("the file has no index"))
}

/// The type of a track, such as `vide` or `soun`.
fn handler(trak: &[u8]) -> Option<&[u8]> {
    child(child(trak, b"mdia")?, b"hdlr")?.get(16..20)
}

/// Tells if the video has a sound track.
pub fn has_sound(path: &Path) -> bool {
    let sound = |b: Vec<u8>| boxes(&b[8..]).iter().any(|(k, t)| *k == b"trak" && handler(t) == Some(b"soun"));
    index(path).is_ok_and(sound)
}

/// The seconds from the time of a sample in the file to its time in the movie, for each
/// track of the type `kind`. The edit list of a track can hide its first samples or delay
/// all samples.
pub fn shifts(path: &Path, kind: &[u8; 4]) -> Vec<f64> {
    let Ok(moov) = index(path) else { return vec![] };
    let movie = child(&moov, b"mvhd").and_then(scale).unwrap_or(1.0);
    let tracks = boxes(&moov[8..]).into_iter().filter(|(k, t)| *k == b"trak" && handler(t) == Some(kind));
    tracks.map(|(_, t)| shift(t, movie, kind == b"vide").unwrap_or(0.0)).collect()
}
/// The time units for each second from a `mvhd` or `mdhd` box.
fn scale(b: &[u8]) -> Option<f64> {
    let v = u32_at(b, if *b.get(8)? == 1 { 28 } else { 20 }).ok()?;
    (v > 0).then_some(v as f64)
}
fn shift(trak: &[u8], movie: f64, video: bool) -> Option<f64> {
    let list = child(child(trak, b"edts")?, b"elst")?;
    let units = scale(child(child(trak, b"mdia")?, b"mdhd")?)?;
    let long = *list.get(8)? == 1;
    let mut delay = 0.0;
    for n in 0..u32_at(list, 12).ok()?.min(64) as usize {
        let (dur, from) = if long {
            (u64_at(list, 16 + n * 20).ok()?, u64_at(list, 24 + n * 20).ok()? as i64)
        } else {
            (u32_at(list, 16 + n * 12).ok()? as u64, u32_at(list, 20 + n * 12).ok()? as i32 as i64)
        };
        // An entry without a position in the track is a pause.
        if from >= 0 {
            // After a pause, the system already subtracts the position from the times of the pictures.
            let done = video && delay > 0.0;
            return Some(delay - if done { 0.0 } else { from as f64 / units });
        }
        delay += dur as f64 / movie;
    }
    None
}

/// The sizes of all pictures of a video that consists of fragments.
pub fn picture_sizes(path: &Path) -> Result<Vec<u32>> {
    let s = Source::read(path, 0)?.ok_or_else(|| bad("the file has no fragments"))?;
    let t = s.tracks.iter().find(|t| handler(&t.trak) == Some(b"vide"));
    Ok(t.ok_or_else(|| bad("no video track"))?.chunks.iter().flat_map(|c| &c.samples).map(|s| s.size).collect())
}

impl Source {
    /// Reads the index and all fragments. The result is `None` for a file without fragments.
    fn read(path: &Path, file: usize) -> Result<Option<Source>> {
        let mut f = BufReader::new(File::open(path)?);
        let len = f.get_ref().metadata()?.len();
        let mut s = Source { path: path.into(), len, moov: (0, 0), mvhd: vec![], tracks: vec![] };
        let (mut at, mut found) = (0u64, false);
        while at + 8 <= len {
            let (kind, size) = head(&mut f, at, len)?;
            if size < 8 {
                break;
            }
            if (&kind == b"moov" || &kind == b"moof") && at + size <= len {
                let mut b = vec![0; size as usize];
                f.seek(SeekFrom::Start(at))?;
                f.read_exact(&mut b)?;
                if &kind == b"moov" {
                    if child(&b, b"mvex").is_none() {
                        return Ok(None);
                    }
                    s.moov = (at, size);
                    s.header(&b, file)?;
                } else {
                    found = true;
                    s.fragment(&b, at)?;
                }
            }
            at += size;
        }
        if s.tracks.is_empty() {
            return Err(bad("the file has no index"));
        }
        if !found {
            return Err(bad("the file has no content"));
        }
        Ok(Some(s))
    }

    fn header(&mut self, moov: &[u8], file: usize) -> Result<()> {
        self.mvhd = child(moov, b"mvhd").ok_or_else(|| bad("no mvhd box"))?.to_vec();
        let mvex = child(moov, b"mvex").unwrap_or_default();
        for (kind, b) in boxes(&moov[8..]) {
            if kind != b"trak" {
                continue;
            }
            let tkhd = child(b, b"tkhd").ok_or_else(|| bad("no tkhd box"))?;
            let id = u32_at(tkhd, if tkhd[8] == 1 { 28 } else { 20 })?;
            let mdhd = child(b, b"mdia").and_then(|m| child(m, b"mdhd")).ok_or_else(|| bad("no mdhd box"))?;
            let scale = u32_at(mdhd, if mdhd[8] == 1 { 28 } else { 20 })?.max(1);
            let mut defaults = (0, 0, 0);
            for (k, t) in boxes(mvex.get(8..).unwrap_or_default()) {
                if k == b"trex" && u32_at(t, 12)? == id {
                    defaults = (u32_at(t, 20)?, u32_at(t, 24)?, u32_at(t, 28)?);
                }
            }
            self.tracks.push(Track { id, trak: b.to_vec(), scale, defaults, file, chunks: vec![], dur: 0 });
        }
        Ok(())
    }

    fn fragment(&mut self, moof: &[u8], at: u64) -> Result<()> {
        for (kind, traf) in boxes(&moof[8..]) {
            if kind != b"traf" {
                continue;
            }
            let h = child(traf, b"tfhd").ok_or_else(|| bad("no tfhd box"))?;
            let flags = u32_at(h, 8)? & 0xffffff;
            let id = u32_at(h, 12)?;
            let Some(tr) = self.tracks.iter_mut().find(|t| t.id == id) else { continue };
            let (mut i, mut base, mut def) = (16, at, tr.defaults);
            if flags & 1 != 0 {
                base = u64_at(h, i)?;
                i += 8;
            }
            if flags & 2 != 0 {
                i += 4;
            }
            for (bit, v) in [(8, &mut def.0), (16, &mut def.1), (32, &mut def.2)] {
                if flags & bit != 0 {
                    *v = u32_at(h, i)?;
                    i += 4;
                }
            }
            if let Some(t) = child(traf, b"tfdt") {
                let start = if t[8] == 1 { u64_at(t, 12)? } else { u32_at(t, 12)? as u64 };
                // A regular file has no start times. The last sample stays until the next fragment.
                if let Some(s) = tr.chunks.last_mut().and_then(|c| c.samples.last_mut()) {
                    s.dur = (s.dur as i64 + start as i64 - tr.dur as i64).clamp(0, u32::MAX as i64) as u32;
                }
                tr.dur = start;
            }
            let mut next = base;
            for (kind, b) in boxes(&traf[8..]) {
                if kind != b"trun" {
                    continue;
                }
                let (flags, count) = (u32_at(b, 8)? & 0xffffff, u32_at(b, 12)?);
                let mut i = 16;
                let mut word = || -> Result<u32> {
                    i += 4;
                    u32_at(b, i - 4)
                };
                if flags & 1 != 0 {
                    next = base.wrapping_add_signed(word()? as i32 as i64);
                }
                let first = if flags & 4 != 0 { Some(word()?) } else { None };
                let mut c = Chunk { start: tr.dur, offset: next, samples: vec![] };
                for n in 0..count {
                    let dur = if flags & 0x100 != 0 { word()? } else { def.0 };
                    let size = if flags & 0x200 != 0 { word()? } else { def.1 };
                    let mut fl = if flags & 0x400 != 0 { word()? } else { def.2 };
                    if let (0, Some(f)) = (n, first) {
                        fl = f;
                    }
                    let shift = if flags & 0x800 != 0 { word()? as i32 } else { 0 };
                    // An interrupted recording can end inside a fragment.
                    if next + size as u64 > self.len {
                        break;
                    }
                    next += size as u64;
                    tr.dur += dur as u64;
                    c.samples.push(Sample { dur, size, shift, sync: fl & 0x10000 == 0 });
                }
                if !c.samples.is_empty() {
                    tr.chunks.push(c);
                }
            }
        }
        Ok(())
    }
}

/// Writes a new duration into a `mvhd`, `tkhd` or `mdhd` box. `at` is the position of the
/// field for the versions 0 and 1.
fn set_duration(b: &mut [u8], at: (usize, usize), dur: u64) {
    if b[8] == 1 {
        b[at.1..at.1 + 8].copy_from_slice(&dur.to_be_bytes());
    } else {
        b[at.0..at.0 + 4].copy_from_slice(&(dur.min(u32::MAX as u64) as u32).to_be_bytes());
    }
}

/// Makes the `trak` box of a regular file. `offsets` holds the new position of each chunk.
fn trak(t: &Track, id: u32, movie_scale: u32, offsets: &[u64]) -> Result<Vec<u8>> {
    let mut stts: Vec<u32> = vec![];
    let mut ctts: Vec<u32> = vec![];
    let mut stss = vec![];
    let mut stsz = vec![];
    let mut stsc: Vec<u32> = vec![];
    for (n, c) in t.chunks.iter().enumerate() {
        if stsc.len() < 3 || stsc[stsc.len() - 2] != c.samples.len() as u32 {
            stsc.extend([n as u32 + 1, c.samples.len() as u32, 1]);
        }
        for s in &c.samples {
            stsz.push(s.size);
            if s.sync {
                stss.push(stsz.len() as u32);
            }
            for (list, v) in [(&mut stts, s.dur), (&mut ctts, s.shift as u32)] {
                let k = list.len();
                if k > 0 && list[k - 1] == v {
                    list[k - 2] += 1;
                } else {
                    list.extend([1, v]);
                }
            }
        }
    }
    let count = stsz.len();
    let mdia = child(&t.trak, b"mdia").ok_or_else(|| bad("no mdia box"))?;
    let minf = child(mdia, b"minf").ok_or_else(|| bad("no minf box"))?;
    let stbl = child(minf, b"stbl").ok_or_else(|| bad("no stbl box"))?;
    let mut new = child(stbl, b"stsd").ok_or_else(|| bad("no stsd box"))?.to_vec();
    new.extend(table(b"stts", stts.len() / 2, &stts));
    if ctts.chunks(2).any(|c| c[1] != 0) {
        let mut b = table(b"ctts", ctts.len() / 2, &ctts);
        // Version 1 permits negative values.
        b[8] = 1;
        new.extend(b);
    }
    if stss.len() < count {
        new.extend(table(b"stss", stss.len(), &stss));
    }
    new.extend(table(b"stsc", stsc.len() / 3, &stsc));
    let mut sizes = vec![0u32, count as u32];
    sizes.extend(&stsz);
    // The first word of the list is the common size. Zero means that each sample has its own.
    let mut b = vec![0u8; 4];
    sizes.iter().for_each(|w| b.extend_from_slice(&w.to_be_bytes()));
    new.extend(make(b"stsz", &[&b]));
    if offsets.iter().any(|o| *o > u32::MAX as u64) {
        let w: Vec<u32> = offsets.iter().flat_map(|o| [(*o >> 32) as u32, *o as u32]).collect();
        new.extend(table(b"co64", offsets.len(), &w));
    } else {
        let w: Vec<u32> = offsets.iter().map(|o| *o as u32).collect();
        new.extend(table(b"stco", offsets.len(), &w));
    }
    let stbl = make(b"stbl", &[&new]);

    let dur = t.dur - t.chunks.first().map_or(0, |c| c.start);
    let rebuild = |b: &[u8], kind: &[u8; 4], f: &dyn Fn(&[u8], &mut Vec<u8>) -> bool| {
        let mut out = vec![];
        for (k, x) in boxes(&b[8..]) {
            if !f(k, &mut out) {
                out.extend_from_slice(x);
            }
        }
        make(kind, &[&out])
    };
    let minf = rebuild(minf, b"minf", &|k, out| {
        let hit = k == b"stbl";
        if hit {
            out.extend_from_slice(&stbl);
        }
        hit
    });
    let mut mdhd = child(mdia, b"mdhd").ok_or_else(|| bad("no mdhd box"))?.to_vec();
    set_duration(&mut mdhd, (24, 32), dur);
    let mdia = rebuild(mdia, b"mdia", &|k, out| {
        match k {
            b"minf" => out.extend_from_slice(&minf),
            b"mdhd" => out.extend_from_slice(&mdhd),
            _ => return false,
        }
        true
    });
    let mut tkhd = child(&t.trak, b"tkhd").ok_or_else(|| bad("no tkhd box"))?.to_vec();
    set_duration(&mut tkhd, (28, 36), (dur as u128 * movie_scale as u128 / t.scale as u128) as u64);
    let at = if tkhd[8] == 1 { 28 } else { 20 };
    tkhd[at..at + 4].copy_from_slice(&id.to_be_bytes());
    Ok(rebuild(&t.trak, b"trak", &|k, out| {
        match k {
            b"mdia" => out.extend_from_slice(&mdia),
            b"tkhd" => out.extend_from_slice(&tkhd),
            b"edts" => {}
            _ => return false,
        }
        true
    }))
}

/// Makes the index. `place` gives the new position of a chunk.
fn moov(mvhd: &[u8], tracks: &[Track], place: &[Vec<u64>]) -> Result<Vec<u8>> {
    let mut h = mvhd.to_vec();
    let v1 = h[8] == 1;
    let scale = u32_at(&h, if v1 { 28 } else { 20 })?.max(1);
    let secs = tracks.iter().map(seconds).fold(0.0, f64::max);
    set_duration(&mut h, (24, 32), (secs * scale as f64).round() as u64);
    let n = h.len();
    h[n - 4..].copy_from_slice(&(tracks.len() as u32 + 1).to_be_bytes());
    let mut parts = h;
    for (i, t) in tracks.iter().enumerate() {
        parts.extend(trak(t, i as u32 + 1, scale, &place[i])?);
    }
    Ok(make(b"moov", &[&parts]))
}

fn seconds(t: &Track) -> f64 {
    (t.dur - t.chunks.first().map_or(0, |c| c.start)) as f64 / t.scale as f64
}

/// Makes a regular file from a recording. The tracks of the files in `extra` are added, and
/// these files are deleted. Returns the length in seconds, or `None` when `path` was a
/// regular file before.
pub fn finish(path: &Path, extra: &[PathBuf]) -> Result<Option<f64>> {
    finish_with(path, extra, COPY_MAX)
}

fn finish_with(path: &Path, extra: &[PathBuf], copy_max: u64) -> Result<Option<f64>> {
    let Some(main) = Source::read(path, 0)? else { return Ok(None) };
    let mut files = vec![main];
    for p in extra {
        match Source::read(p, files.len()) {
            Ok(Some(s)) => files.push(s),
            Ok(None) => {}
            Err(e) => crate::log!("track {}: {e}", p.display()),
        }
    }
    let mut tracks: Vec<Track> = vec![];
    for f in &mut files {
        tracks.extend(std::mem::take(&mut f.tracks).into_iter().filter(|t| !t.chunks.is_empty()));
    }
    if tracks.is_empty() {
        return Err(bad("the file has no content"));
    }
    let secs = tracks.iter().map(seconds).fold(0.0, f64::max);
    let total: u64 = tracks.iter().flat_map(|t| &t.chunks).map(|c| c.bytes()).sum();
    let mut done = false;
    if total <= copy_max {
        let tmp = path.with_extension("part");
        match copy(&tmp, &files, &tracks, total).and_then(|_| std::fs::rename(&tmp, path)) {
            Ok(()) => done = true,
            Err(e) => {
                crate::log!("the index stays at the end of the file: {e}");
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    if !done {
        in_place(&files, &tracks)?;
    }
    for p in extra {
        let _ = std::fs::remove_file(p);
    }
    Ok(Some(secs))
}

/// Writes a new file with the index at the start.
fn copy(to: &Path, files: &[Source], tracks: &[Track], total: u64) -> Result<()> {
    let ftyp = make(b"ftyp", &[b"mp42\0\0\0\0mp42isomavc1"]);
    // The chunks are stored in the order of their time.
    let mut order: Vec<(f64, usize, usize)> = vec![];
    for (i, t) in tracks.iter().enumerate() {
        order.extend(t.chunks.iter().enumerate().map(|(n, c)| (c.start as f64 / t.scale as f64, i, n)));
    }
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut place: Vec<Vec<u64>> = tracks.iter().map(|t| vec![0; t.chunks.len()]).collect();
    let set = |place: &mut Vec<Vec<u64>>, start: u64| {
        let mut at = start;
        for (_, i, n) in &order {
            place[*i][*n] = at;
            at += tracks[*i].chunks[*n].bytes();
        }
    };
    // The size of the index does not depend on the positions while they need 32 bits.
    let head = moov(&files[0].mvhd, tracks, &place)?.len() as u64 + ftyp.len() as u64 + 8;
    set(&mut place, head);
    let mut out = BufWriter::with_capacity(1 << 20, File::create(to)?);
    out.write_all(&ftyp)?;
    out.write_all(&moov(&files[0].mvhd, tracks, &place)?)?;
    out.write_all(&(total as u32 + 8).to_be_bytes())?;
    out.write_all(b"mdat")?;
    let mut inputs = files.iter().map(|f| File::open(&f.path)).collect::<Result<Vec<_>>>()?;
    let mut buf = vec![];
    for (_, i, n) in &order {
        let (t, c) = (&tracks[*i], &tracks[*i].chunks[*n]);
        buf.resize(c.bytes() as usize, 0);
        inputs[t.file].seek(SeekFrom::Start(c.offset))?;
        inputs[t.file].read_exact(&mut buf)?;
        out.write_all(&buf)?;
    }
    out.flush()
}

/// Adds the index at the end and hides the fragments inside one large `mdat` box.
fn in_place(files: &[Source], tracks: &[Track]) -> Result<()> {
    let main = &files[0];
    let (at, size) = main.moov;
    let mut f = File::options().read(true).write(true).open(&main.path)?;
    let mut end = f.seek(SeekFrom::End(0))?;
    let mut place: Vec<Vec<u64>> = vec![];
    for t in tracks {
        if t.file == 0 {
            place.push(t.chunks.iter().map(|c| c.offset).collect());
            continue;
        }
        let mut from = File::open(&files[t.file].path)?;
        let mut v = vec![];
        for c in &t.chunks {
            let mut buf = vec![0; c.bytes() as usize];
            from.seek(SeekFrom::Start(c.offset))?;
            from.read_exact(&mut buf)?;
            f.write_all(&buf)?;
            v.push(end);
            end += buf.len() as u64;
        }
        place.push(v);
    }
    f.write_all(&moov(&main.mvhd, tracks, &place)?)?;
    f.sync_data()?;
    // The old index becomes free space. Its last 16 bytes are the header of the data box.
    let mut head = vec![0u8; size as usize];
    let free = size - 16;
    head[..4].copy_from_slice(&(free as u32).to_be_bytes());
    head[4..8].copy_from_slice(b"free");
    let h = free as usize;
    head[h..h + 4].copy_from_slice(&1u32.to_be_bytes());
    head[h + 4..h + 8].copy_from_slice(b"mdat");
    head[h + 8..].copy_from_slice(&(end - at - free).to_be_bytes());
    f.seek(SeekFrom::Start(at))?;
    f.write_all(&head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(kind: &[u8; 4], words: &[u32]) -> Vec<u8> {
        let b: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        make(kind, &[&b])
    }

    #[test]
    fn edit_lists_move_the_samples() {
        let track = |list: &[u32]| {
            let mdhd = full(b"mdhd", &[0, 0, 0, 1000, 0, 0]);
            make(b"trak", &[&make(b"edts", &[&full(b"elst", list)]), &make(b"mdia", &[&mdhd])])
        };
        // The first 2.5 seconds of the track are hidden.
        assert_eq!(shift(&track(&[0, 1, 6000, 2500, 0x10000]), 600.0, true), Some(-2.5));
        // A pause of one second comes before the samples.
        assert_eq!(shift(&track(&[0, 2, 600, u32::MAX, 0x10000, 6000, 0, 0x10000]), 600.0, true), Some(1.0));
        // Positions with 64 bits.
        assert_eq!(shift(&track(&[1 << 24, 1, 0, 6000, 0, 500, 0x10000]), 600.0, true), Some(-0.5));
        assert_eq!(shift(&track(&[0, 0]), 600.0, true), None);
        let late = track(&[0, 2, 600, u32::MAX, 0x10000, 6000, 500, 0x10000]);
        assert_eq!((shift(&late, 600.0, true), shift(&late, 600.0, false)), (Some(1.0), Some(0.5)));
    }

    /// A file with one track and two fragments with three samples each. `gap` is the time between
    /// the fragments.
    fn sample_file(p: &Path, cut: usize, gap: u32) {
        let mvhd = full(b"mvhd", &[0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
        let tkhd = full(b"tkhd", &[1, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mdhd = full(b"mdhd", &[0, 0, 0, 1000, 0, 0]);
        let stbl = make(b"stbl", &[&full(b"stsd", &[0, 0]), &full(b"stts", &[0, 0])]);
        let mdia = make(b"mdia", &[&mdhd, &make(b"minf", &[&stbl])]);
        let trak = make(b"trak", &[&tkhd, &mdia]);
        let mvex = make(b"mvex", &[&full(b"trex", &[0, 7, 1, 40, 5, 0x10000])]);
        let mut d = make(b"ftyp", &[b"mp42\0\0\0\0"]);
        d.extend(make(b"moov", &[&mvhd, &trak, &mvex]));
        for part in 0..2u8 {
            // The first sample of each fragment is complete. The others use the defaults.
            let run = |off: u32| full(b"trun", &[0x5, 3, off, 0]);
            let moof = |off: u32| {
                let traf = make(b"traf", &[&full(b"tfhd", &[0, 7]), &full(b"tfdt", &[0, part as u32 * (120 + gap)]), &run(off)]);
                make(b"moof", &[&full(b"mfhd", &[0, part as u32 + 1]), &traf])
            };
            let n = moof(0).len() as u32;
            d.extend(moof(n + 8));
            d.extend(make(b"mdat", &[&(0..15).map(|i| i + part * 100).collect::<Vec<u8>>()]));
        }
        d.truncate(d.len() - cut);
        std::fs::write(p, d).unwrap();
    }

    fn check(p: &Path, samples: usize) {
        let d = std::fs::read(p).unwrap();
        let moov = boxes(&d).into_iter().find(|b| b.0 == b"moov");
        // The large data box has a 64-bit size, which `boxes` does not read.
        let moov = moov.map(|b| b.1.to_vec()).unwrap_or_else(|| {
            let i = d.windows(4).rposition(|w| w == b"moov").unwrap();
            d[i - 4..].to_vec()
        });
        assert!(child(&moov, b"mvex").is_none());
        let mdia = child(child(&moov, b"trak").unwrap(), b"mdia").unwrap();
        assert_eq!(u32_at(child(mdia, b"mdhd").unwrap(), 24).unwrap() as usize, samples * 40);
        let stbl = child(child(mdia, b"minf").unwrap(), b"stbl").unwrap();
        assert_eq!(u32_at(child(stbl, b"stsz").unwrap(), 16).unwrap() as usize, samples);
        assert_eq!(&child(stbl, b"stss").unwrap()[12..], [0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 4]);
        let stco = child(stbl, b"stco").unwrap();
        for (i, first) in [(0, 0u8), (1, 100)] {
            assert_eq!(d[u32_at(stco, 16 + i * 4).unwrap() as usize], first);
        }
    }

    #[test]
    fn a_gap_between_fragments_stays() {
        for copy_max in [1000, 0] {
            let p = std::env::temp_dir().join(format!("glint-test-{}.mp4", crate::util::random()));
            sample_file(&p, 0, 500);
            let secs = finish_with(&p, &[], copy_max).unwrap().unwrap();
            assert!((secs - 0.74).abs() < 1e-6);
            let d = std::fs::read(&p).unwrap();
            let at = d.windows(4).rposition(|w| w == b"stts").unwrap();
            // Two samples with 40, one with 540, and three with 40.
            let want: Vec<u8> = [3u32, 2, 40, 1, 540, 3, 40].iter().flat_map(|v| v.to_be_bytes()).collect();
            assert_eq!(d[at + 8..at + 8 + want.len()], want);
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn fragments_become_one_index() {
        for (cut, copy_max, samples) in [(0, 1000, 6), (0, 0, 6), (3, 1000, 5), (3, 0, 5)] {
            let p = std::env::temp_dir().join(format!("glint-test-{}.mp4", crate::util::random()));
            sample_file(&p, cut, 0);
            let secs = finish_with(&p, &[], copy_max).unwrap().unwrap();
            assert!((secs - samples as f64 * 0.04).abs() < 1e-6);
            check(&p, samples);
            // A second pass finds nothing to do.
            assert!(!matches!(finish_with(&p, &[], copy_max), Ok(Some(_))));
            let _ = std::fs::remove_file(p);
        }
    }
}
