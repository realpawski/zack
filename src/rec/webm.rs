//! WebM videos, above all those with transparency. Such a file carries the transparency as a second video next to the
//! colours; Windows decodes both, but does not know that they belong together.

use crate::engine::Image;
use std::collections::VecDeque;
use std::ops::Range;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, Interface, Result};

/// One picture of the film, as it is stored.
#[derive(Clone, PartialEq, Debug)]
struct Block {
    /// In units of 100 ns.
    at: i64,
    color: Range<usize>,
    alpha: Option<Range<usize>>,
}

#[derive(Default, Debug)]
struct Film {
    track: u64,
    vp9: bool,
    w: u32,
    h: u32,
    /// Nanoseconds in a tick.
    scale: u64,
    /// Nanoseconds.
    each: u64,
    blocks: Vec<Block>,
}

/// A number whose first bits say how many bytes it has. `keep` leaves those bits in, as ids want it.
fn number(b: &[u8], at: &mut usize, keep: bool) -> Option<u64> {
    let first = *b.get(*at)?;
    let n = first.leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    let bytes = b.get(*at..*at + n)?;
    *at += n;
    let mut v = if keep { first as u64 } else { first as u64 & ((1u64 << (8 - n)) - 1) };
    let mut ones = !keep && v == (1u64 << (8 - n)) - 1;
    for x in &bytes[1..] {
        v = v << 8 | *x as u64;
        ones &= *x == 0xFF;
    }
    // All ones: "the size is not known".
    Some(if ones { u64::MAX } else { v })
}

fn uint(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |v, x| v << 8 | *x as u64)
}

/// Calls `f` with the id and the place of every element in `r`.
fn each(b: &[u8], r: Range<usize>, f: &mut dyn FnMut(u64, Range<usize>)) {
    let mut at = r.start;
    while at < r.end {
        let (Some(id), Some(len)) = (number(b, &mut at, true), number(b, &mut at, false)) else { return };
        if at > r.end {
            return;
        }
        // A file that was written live does not know its sizes, and a cut one ends too early.
        let end = (at as u64).saturating_add(len).min(r.end as u64) as usize;
        f(id, at..end);
        // The content of such an element follows directly, so its neighbours are found inside of it.
        at = if len == u64::MAX { at } else { end };
    }
}

fn parse(b: &[u8]) -> Option<Film> {
    if !b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return None;
    }
    let mut film = Film { scale: 1_000_000, ..Default::default() };
    let mut found = false;
    let mut cluster = 0i64;
    let block = |film: &Film, cluster: i64, r: Range<usize>| -> Option<Block> {
        let mut at = r.start;
        let track = number(b, &mut at, false)?;
        let time = i16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]) as i64;
        let start = at + 3;
        // Several pictures in one block only exist for sound.
        (track == film.track && start < r.end && b[at + 2] & 0x06 == 0).then(|| Block {
            at: (cluster + time) * film.scale as i64 / 100,
            color: start..r.end,
            alpha: None,
        })
    };
    // Elements of unknown size are open: what comes after them is read at the same level.
    let mut inside = |id: u64, r: Range<usize>| match id {
        0x1549A966 => each(b, r, &mut |id, r| {
            if id == 0x2AD7B1 {
                film.scale = uint(&b[r]).max(1);
            }
        }),
        0x1654AE6B => each(b, r, &mut |id, r| {
            if id != 0xAE || found {
                return;
            }
            let mut t = Film { scale: film.scale, ..Default::default() };
            let (mut kind, mut codec) = (0, &b[0..0]);
            each(b, r, &mut |id, r| match id {
                0xD7 => t.track = uint(&b[r]),
                0x83 => kind = uint(&b[r]),
                0x86 => codec = &b[r],
                0x23E383 => t.each = uint(&b[r]),
                0xE0 => each(b, r, &mut |id, r| match id {
                    0xB0 => t.w = uint(&b[r]) as u32,
                    0xBA => t.h = uint(&b[r]) as u32,
                    _ => {}
                }),
                _ => {}
            });
            if kind == 1 && matches!(codec, b"V_VP9" | b"V_VP8") {
                t.vp9 = codec == b"V_VP9";
                (film, found) = (t, true);
            }
        }),
        0xE7 => cluster = uint(&b[r]) as i64,
        0xA3 => film.blocks.extend(block(&film, cluster, r)),
        0xA0 => {
            let (mut one, mut alpha) = (None, None);
            each(b, r, &mut |id, r| match id {
                0xA1 => one = block(&film, cluster, r),
                0x75A1 => each(b, r, &mut |id, r| {
                    if id == 0xA6 {
                        let (mut which, mut data) = (1, None);
                        each(b, r, &mut |id, r| match id {
                            0xEE => which = uint(&b[r]),
                            0xA5 => data = Some(r),
                            _ => {}
                        });
                        if which == 1 {
                            alpha = data;
                        }
                    }
                }),
                _ => {}
            });
            film.blocks.extend(one.map(|o| Block { alpha, ..o }));
        }
        _ => {}
    };
    // Segment and cluster only group things, so their content is read as if it lay side by side.
    let mut at = 0;
    while at < b.len() {
        let (Some(id), Some(len)) = (number(b, &mut at, true), number(b, &mut at, false)) else { break };
        if matches!(id, 0x18538067 | 0x1F43B675) {
            continue; // steps into it
        }
        let end = (at as u64).saturating_add(len).min(b.len() as u64) as usize;
        inside(id, at..end);
        at = end;
    }
    let size = 1..=8192;
    (found && size.contains(&film.w) && size.contains(&film.h) && !film.blocks.is_empty()).then_some(film)
}

/// A plane of brightness and one of colour, as decoders deliver them.
struct Planes {
    at: i64,
    w: u32,
    h: u32,
    bt709: bool,
    y: Vec<u8>,
    uv: Vec<u8>,
}

struct Decoder {
    t: IMFTransform,
    w: u32,
    h: u32,
    /// Lines in memory, which may be more than in the picture.
    lines: u32,
    bt709: Option<bool>,
    done: VecDeque<Planes>,
}

impl Decoder {
    fn new(kind: GUID, w: u32, h: u32) -> Result<Decoder> {
        // SAFETY: plain COM calls; the array is freed after use.
        unsafe {
            let info = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: kind };
            let (mut all, mut n) = (std::ptr::null_mut(), 0);
            let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER;
            MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, flags, Some(&info), None, &mut all, &mut n)?;
            let list: Vec<IMFActivate> = (0..n as usize).filter_map(|i| (*all.add(i)).take()).collect();
            CoTaskMemFree(Some(all as *const _));
            let first = list.first().ok_or_else(|| windows::core::Error::from(MF_E_TOPO_CODEC_NOT_FOUND))?;
            let t: IMFTransform = first.ActivateObject()?;
            let i = MFCreateMediaType()?;
            i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            i.SetGUID(&MF_MT_SUBTYPE, &kind)?;
            i.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            i.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetInputType(0, &i, 0)?;
            let mut d = Decoder { t, w, h, lines: h, bt709: None, done: VecDeque::new() };
            d.choose()?;
            d.t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }

    /// Asks for NV12. Happens again when the decoder finds out more about the film.
    fn choose(&mut self) -> Result<()> {
        // SAFETY: plain COM calls.
        unsafe {
            for i in 0.. {
                let t = self.t.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.t.SetOutputType(0, &t, 0)?;
                self.lines = t.GetUINT64(&MF_MT_FRAME_SIZE)? as u32;
                self.bt709 = t.GetUINT32(&MF_MT_YUV_MATRIX).ok().map(|m| m == MFVideoTransferMatrix_BT709.0 as u32);
                break;
            }
        }
        Ok(())
    }

    fn feed(&mut self, data: &[u8], at: i64) -> Result<()> {
        // SAFETY: the buffer is as large as the data copied into it.
        unsafe {
            let b = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            b.Unlock()?;
            b.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(at)?;
            self.t.ProcessInput(0, &s, 0)?;
        }
        self.fetch()
    }

    /// Takes out all pictures that are ready.
    fn fetch(&mut self) -> Result<()> {
        // SAFETY: plain COM calls; what the decoder hands over is released again.
        unsafe {
            loop {
                let info = self.t.GetOutputStreamInfo(0)?;
                let own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
                let sample = if own {
                    None
                } else {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                    Some(s)
                };
                let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: std::mem::ManuallyDrop::new(sample), ..Default::default() }];
                let mut status = 0;
                let r = self.t.ProcessOutput(0, &mut out, &mut status);
                let [mut out] = out;
                let sample = std::mem::ManuallyDrop::take(&mut out.pSample);
                drop(std::mem::ManuallyDrop::take(&mut out.pEvents));
                match r {
                    Ok(()) => {
                        if let Some(p) = sample.and_then(|s| self.planes(&s)) {
                            self.done.push_back(p);
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose()?,
                    Err(e) => return Err(e),
                }
            }
        }
    }

    fn planes(&self, s: &IMFSample) -> Option<Planes> {
        let (w, h) = (self.w as usize, self.h as usize);
        let (cw, ch) = (w.div_ceil(2) * 2, h.div_ceil(2));
        let copy = |p: *const u8, pitch: usize, len: usize| {
            let lines = self.lines as usize;
            if pitch < cw || lines < h || len < pitch * (lines + ch) {
                return None;
            }
            // SAFETY: just checked that every line lies within the buffer.
            let line = |y: usize, n: usize| unsafe { std::slice::from_raw_parts(p.add(y * pitch), n) };
            let (mut y, mut uv) = (Vec::with_capacity(w * h), Vec::with_capacity(cw * ch));
            (0..h).for_each(|i| y.extend_from_slice(line(i, w)));
            (0..ch).for_each(|i| uv.extend_from_slice(line(lines + i, cw)));
            Some((y, uv))
        };
        // SAFETY: memory is only read while it is locked.
        let (at, planes) = unsafe {
            let b = s.ConvertToContiguousBuffer().ok()?;
            let planes = if let Ok(b2) = b.cast::<IMF2DBuffer2>() {
                let (mut first, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
                b2.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut first, &mut pitch, &mut start, &mut len).ok()?;
                let r = if pitch > 0 { copy(first, pitch as usize, len as usize) } else { None };
                let _ = b2.Unlock2D();
                r
            } else {
                let (mut p, mut len) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut len)).ok()?;
                let r = copy(p, len as usize * 2 / 3 / self.lines.max(1) as usize, len as usize);
                let _ = b.Unlock();
                r
            };
            (s.GetSampleTime().ok()?, planes)
        };
        let (y, uv) = planes?;
        // Who says nothing means the newer colours for large pictures and the older ones for small.
        Some(Planes { at, w: self.w, h: self.h, bt709: self.bt709.unwrap_or(self.h >= 720), y, uv })
    }

    fn flush(&mut self) -> Result<()> {
        self.done.clear();
        // SAFETY: plain COM call.
        unsafe { self.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) }
    }
    fn drain(&mut self) -> Result<()> {
        // SAFETY: plain COM call.
        unsafe { self.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)? };
        self.fetch()
    }
}

/// Colours multiplied with their transparency, the way Direct2D wants them.
fn blend(c: &Planes, a: Option<&Planes>) -> Image {
    let (w, h) = (c.w as usize, c.h as usize);
    let (rv, gu, gv, bu) = if c.bt709 { (459, 55, 136, 541) } else { (409, 100, 208, 516) };
    let mut pixels = vec![0u8; w * h * 4];
    let pitch = w.div_ceil(2) * 2;
    for (y, line) in pixels.chunks_exact_mut(w * 4).enumerate() {
        let (ys, uv) = (&c.y[y * w..][..w], &c.uv[y / 2 * pitch..][..pitch]);
        let alpha = a.map(|a| &a.y[y * w..][..w]);
        for (x, p) in line.chunks_exact_mut(4).enumerate() {
            let a = alpha.map_or(255, |a| a[x]) as i32;
            if a == 0 {
                continue;
            }
            let l = (ys[x] as i32 - 16) * 298 + 128;
            let (u, v) = (uv[x / 2 * 2] as i32 - 128, uv[x / 2 * 2 + 1] as i32 - 128);
            let put = |v: i32| (((v >> 8).clamp(0, 255) * a + 127) / 255) as u8;
            (p[0], p[1], p[2], p[3]) = (put(l + bu * u), put(l - gu * u - gv * v), put(l + rv * v), a as u8);
        }
    }
    Image { width: c.w, height: c.h, pixels }
}

pub struct Webm {
    data: Vec<u8>,
    film: Film,
    color: Decoder,
    alpha: Option<Decoder>,
    next: usize,
    drained: bool,
}

impl Webm {
    /// `None` if this is no such file, or if it cannot be decoded.
    pub fn open(data: Vec<u8>) -> Option<Webm> {
        let film = parse(&data)?;
        let clear = film.blocks.iter().any(|b| b.alpha.is_some());
        let kind = if film.vp9 { MFVideoFormat_VP90 } else { MFVideoFormat_VP80 };
        let decoder = || Decoder::new(kind, film.w, film.h).ok();
        let (color, alpha) = (decoder()?, if clear { Some(decoder()?) } else { None });
        let mut w = Webm { data, film, color, alpha, next: 0, drained: false };
        w.next().ok()??;
        w.rewind().ok()?;
        Some(w)
    }

    /// The next picture, when it is due, and how long it stays.
    pub fn next(&mut self) -> Result<Option<(Image, i64, i64)>> {
        loop {
            if let Some(c) = self.color.done.front() {
                let at = c.at;
                let mut none = VecDeque::new();
                let alphas = self.alpha.as_mut().map_or(&mut none, |a| &mut a.done);
                while alphas.front().is_some_and(|a| a.at < at) {
                    alphas.pop_front();
                }
                let same = alphas.front().is_some_and(|a| a.at == at);
                if same || self.drained || !self.film.blocks.iter().any(|b| b.at == at && b.alpha.is_some()) {
                    let c = self.color.done.pop_front().unwrap();
                    let a = if same { alphas.pop_front() } else { None };
                    return Ok(Some((blend(&c, a.as_ref()), at, self.length(at))));
                }
            } else if self.drained {
                return Ok(None);
            }
            match self.film.blocks.get(self.next) {
                Some(b) => {
                    self.next += 1;
                    self.color.feed(&self.data[b.color.clone()], b.at)?;
                    if let (Some(a), Some(d)) = (&b.alpha, &mut self.alpha) {
                        d.feed(&self.data[a.clone()], b.at)?;
                    }
                }
                None => {
                    self.color.drain()?;
                    self.alpha.as_mut().map_or(Ok(()), Decoder::drain)?;
                    self.drained = true;
                }
            }
        }
    }

    fn length(&self, at: i64) -> i64 {
        let later = self.film.blocks.iter().map(|b| b.at).filter(|t| *t > at).min();
        later.map_or(if self.film.each > 0 { self.film.each as i64 / 100 } else { 333_333 }, |t| t - at)
    }

    pub fn rewind(&mut self) -> Result<()> {
        self.color.flush()?;
        self.alpha.as_mut().map_or(Ok(()), Decoder::flush)?;
        (self.next, self.drained) = (0, false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend([0x40 | (body.len() >> 8) as u8, body.len() as u8]);
        v.extend(body);
        v
    }
    /// A file with one cluster of two pictures; the second one has no transparency.
    fn film(live: bool) -> Vec<u8> {
        let size = [el(&[0xB0], &[2]), el(&[0xBA], &[2])].concat();
        let track = [el(&[0xD7], &[1]), el(&[0x83], &[1]), el(&[0x86], b"V_VP9"), el(&[0xE0], &size)].concat();
        let sound = [el(&[0xD7], &[2]), el(&[0x83], &[2]), el(&[0x86], b"A_OPUS")].concat();
        let more = el(&[0xA6], &[el(&[0xEE], &[1]), el(&[0xA5], b"alpha")].concat());
        let group = [el(&[0xA1], &[&[0x81, 0, 5, 0], &b"one"[..]].concat()), el(&[0x75, 0xA1], &more)].concat();
        let cluster = [
            el(&[0xE7], &[100]),
            el(&[0xA0], &group),
            el(&[0xA3], &[&[0x82, 0, 6, 0], &b"noise"[..]].concat()),
            el(&[0xA3], &[&[0x81, 0, 38, 0], &b"two"[..]].concat()),
        ]
        .concat();
        let tracks = el(&[0x16, 0x54, 0xAE, 0x6B], &[el(&[0xAE], &sound), el(&[0xAE], &track)].concat());
        let head = el(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        let open = |id: &[u8], body: &[u8]| {
            if live { [id, &[0x01, 255, 255, 255, 255, 255, 255, 255], body].concat() } else { el(id, body) }
        };
        let body = [tracks, open(&[0x1F, 0x43, 0xB6, 0x75], &cluster), open(&[0x1F, 0x43, 0xB6, 0x75], &cluster)].concat();
        [head, open(&[0x18, 0x53, 0x80, 0x67], &body)].concat()
    }

    #[test]
    fn finds_colour_and_transparency() {
        for live in [false, true] {
            let b = film(live);
            let f = parse(&b).unwrap();
            assert_eq!((f.track, f.vp9, f.w, f.h, f.blocks.len()), (1, true, 2, 2, 4), "live: {live}");
            assert_eq!((&b[f.blocks[0].color.clone()], &b[f.blocks[0].alpha.clone().unwrap()]), (&b"one"[..], &b"alpha"[..]));
            assert_eq!((f.blocks[0].at, f.blocks[1].at), (1_050_000, 1_380_000));
            assert_eq!((&b[f.blocks[1].color.clone()], &f.blocks[1].alpha), (&b"two"[..], &None));
        }
    }

    #[test]
    fn broken_files_do_no_harm() {
        let b = film(false);
        for n in 0..b.len() {
            let _ = parse(&b[..n]);
            for x in [0, 0x01, 0x7F, 0xFF] {
                let mut c = b.clone();
                c[n] = x;
                if let Some(f) = parse(&c) {
                    assert!(f.blocks.iter().all(|b| b.color.end <= c.len() && b.alpha.as_ref().is_none_or(|a| a.end <= c.len())));
                }
            }
        }
    }

    #[test]
    fn colours_and_transparency() {
        let p = |y: u8, u, v| Planes { at: 0, w: 2, h: 1, bt709: true, y: vec![y; 2], uv: vec![u, v] };
        let px = |c: &Planes, a: u8| blend(c, Some(&p(a, 0, 0))).pixels[..4].to_vec();
        assert_eq!(px(&p(235, 128, 128), 255), [255; 4]);
        assert_eq!(px(&p(235, 128, 128), 0), [0; 4]);
        assert_eq!(px(&p(235, 128, 128), 128), [128; 4]);
        let red = px(&p(63, 102, 240), 255);
        assert!(red[2] > 250 && red[0] < 5 && red[1] < 5, "{red:?}");
    }
}
