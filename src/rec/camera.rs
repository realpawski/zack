//! The camera, read on a thread of its own so that a slow one never holds up the recording.

use super::now;
use crate::engine::Image;
use crate::text::wide;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, Result};

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
}

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

pub(super) fn attributes(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    // SAFETY: valid out pointer.
    unsafe { MFCreateAttributes(&mut a, n)? };
    a.ok_or_else(windows::core::Error::from_thread)
}

/// All cameras. This only asks for their names and does not switch one on.
pub fn list() -> Vec<Device> {
    let read = || -> Result<Vec<Device>> {
        let a = attributes(1)?;
        // SAFETY: the array and its strings are freed after copying.
        unsafe {
            a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
            let (mut all, mut n) = (std::ptr::null_mut(), 0);
            MFEnumDeviceSources(&a, &mut all, &mut n)?;
            let mut v = Vec::new();
            for i in 0..n as usize {
                let Some(d) = (*all.add(i)).take() else { continue };
                let text = |key: &GUID| {
                    let (mut p, mut len) = (PWSTR::null(), 0);
                    d.GetAllocatedString(key, &mut p, &mut len).ok()?;
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                };
                if let (Some(name), Some(id)) =
                    (text(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME), text(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK))
                {
                    v.push(Device { id, name });
                }
            }
            CoTaskMemFree(Some(all as *const _));
            Ok(v)
        }
    };
    read().unwrap_or_default()
}

#[derive(Clone, Default, PartialEq, Debug)]
pub enum Seen {
    #[default]
    Off,
    Starting,
    /// Width, height and pictures per second.
    On(u32, u32, u32),
    /// Unplugged, or another program has it.
    Gone,
}

#[derive(Default)]
struct Shared {
    /// The newest picture that nobody has fetched yet.
    picture: Mutex<Option<Image>>,
    seen: Mutex<Seen>,
    /// How old pictures are when they arrive, in units of 100 ns.
    late: Mutex<i64>,
    stop: AtomicBool,
}

pub struct Camera {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Camera {
    /// `id` comes from [`list`]; the tests pass `file:` and a video.
    pub fn start(id: &str) -> Camera {
        let shared = Arc::new(Shared::default());
        *shared.seen.lock().unwrap() = Seen::Starting;
        let (s, id) = (shared.clone(), id.to_owned());
        let thread = std::thread::spawn(move || {
            crate::sys::shell::init_mta();
            while !s.stop.load(Relaxed) {
                let _ = read(&s, &id);
                *s.seen.lock().unwrap() = Seen::Gone;
                // Perhaps it is plugged in again, or the other program lets go of it.
                for _ in 0..20 {
                    if !s.stop.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
        Camera { shared, thread: Some(thread) }
    }
    pub fn take(&self) -> Option<Image> {
        self.shared.picture.lock().unwrap().take()
    }
    pub fn seen(&self) -> Seen {
        self.shared.seen.lock().unwrap().clone()
    }
    pub fn late(&self) -> i64 {
        *self.shared.late.lock().unwrap()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        // The light of the camera should be off when the window is gone.
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What a camera can deliver.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Mode {
    w: u32,
    h: u32,
    fps: f32,
    packed: bool,
}

/// Sharp first, then smooth, then whatever needs less work. More than 1440 lines would be thrown away.
fn better(a: &Mode, b: &Mode) -> std::cmp::Ordering {
    let key = |m: &Mode| (m.fps >= 23.9, m.h.min(1440), m.fps.round().min(60.0) as u32, std::cmp::Reverse(m.w * m.h), !m.packed);
    key(a).cmp(&key(b))
}

pub(super) fn pair(t: &IMFMediaType, key: &GUID) -> Option<(u32, u32)> {
    // SAFETY: plain COM call.
    let v = unsafe { t.GetUINT64(key) }.ok()?;
    Some(((v >> 32) as u32, v as u32))
}

fn mode_of(t: &IMFMediaType) -> Option<Mode> {
    let (w, h) = pair(t, &MF_MT_FRAME_SIZE)?;
    let (n, d) = pair(t, &MF_MT_FRAME_RATE)?;
    // SAFETY: plain COM call.
    let kind = unsafe { t.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    Some(Mode { w, h, fps: n as f32 / d.max(1) as f32, packed: kind == MFVideoFormat_MJPG || kind == MFVideoFormat_H264 })
}

fn read(s: &Shared, id: &str) -> Result<()> {
    // SAFETY: plain COM calls; locked memory is only read while it is locked.
    unsafe {
        let a = attributes(4)?;
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        a.SetUINT32(&MF_LOW_LATENCY, 1)?;
        let file = id.strip_prefix("file:");
        let mut source: Option<IMFMediaSource> = None;
        let reader = match file {
            Some(f) => MFCreateSourceReaderFromURL(&HSTRING::from(f), &a)?,
            None => {
                let d = attributes(2)?;
                d.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
                let link = wide(id);
                d.SetString(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, PCWSTR(link.as_ptr()))?;
                let m = MFCreateDeviceSource(&d)?;
                let r = MFCreateSourceReaderFromMediaSource(&m, &a);
                source = Some(m);
                r?
            }
        };
        let r = frames(s, &reader, file.is_some());
        drop(reader);
        if let Some(m) = source {
            let _ = m.Shutdown(); // switches the camera off
        }
        r
    }
}

fn frames(s: &Shared, reader: &IMFSourceReader, file: bool) -> Result<()> {
    // SAFETY: as above.
    unsafe {
        let modes = (0..).map_while(|i| reader.GetNativeMediaType(STREAM, i).ok());
        let best = modes.filter_map(|t| Some((mode_of(&t)?, t))).max_by(|a, b| better(&a.0, &b.0));
        let (m, native) = best.ok_or_else(|| windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?;
        if !file {
            reader.cast::<IMFSourceReaderEx>()?.SetNativeMediaType(STREAM, &native)?;
        }
        let want = MFCreateMediaType()?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        want.SetUINT64(&MF_MT_FRAME_SIZE, (m.w as u64) << 32 | m.h as u64)?;
        reader.SetCurrentMediaType(STREAM, None, &want)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(STREAM, true)?;

        let start = now();
        let mut offset = 0;
        while !s.stop.load(Relaxed) {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if !file {
                    return Ok(());
                }
                offset = now() - start;
                reader.SetCurrentPosition(&GUID::zeroed(), &windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(0i64))?;
                continue;
            }
            let Some(sample) = sample else { continue };
            if file {
                let due = start + offset + time;
                std::thread::sleep(Duration::from_nanos((due - now()).max(0) as u64 * 100));
            }
            let Some(i) = copy(&sample.ConvertToContiguousBuffer()?, m.w, m.h) else { continue };
            *s.picture.lock().unwrap() = Some(i);
            if let Ok(taken) = sample.GetUINT64(&MFSampleExtension_DeviceTimestamp) {
                let late = (now() - taken as i64).clamp(0, 2_500_000);
                let mut l = s.late.lock().unwrap();
                *l += (late - *l) / if *l == 0 { 1 } else { 16 };
            }
            let mut seen = s.seen.lock().unwrap();
            if *seen == Seen::Starting || *seen == Seen::Gone {
                *seen = Seen::On(m.w, m.h, m.fps.round() as u32);
            }
        }
        Ok(())
    }
}

/// Copies the pixels from the upper left corner on, whichever way round the driver stores them.
pub(super) fn copy(b: &IMFMediaBuffer, w: u32, h: u32) -> Option<Image> {
    let line = w as usize * 4;
    let mut pixels = Vec::with_capacity(line * h as usize);
    // SAFETY: the buffer holds `h` lines of at least `w` pixels; its size is checked where it is known.
    unsafe {
        if let Ok(b) = b.cast::<IMF2DBuffer>() {
            let (mut first, mut pitch) = (std::ptr::null_mut(), 0);
            b.Lock2D(&mut first, &mut pitch).ok()?;
            if pitch.unsigned_abs() as usize >= line {
                for y in 0..h as isize {
                    pixels.extend_from_slice(std::slice::from_raw_parts(first.offset(y * pitch as isize), line));
                }
            }
            let _ = b.Unlock2D();
        } else {
            let (mut p, mut len) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut len)).ok()?;
            if len as usize >= line * h as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts(p, line * h as usize));
            }
            let _ = b.Unlock();
        }
    }
    (pixels.len() == line * h as usize).then_some(Image { width: w, height: h, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_the_best_picture_a_camera_has() {
        let m = |w, h, fps, packed| Mode { w, h, fps, packed };
        let best = |v: &[Mode]| *v.iter().max_by(|a, b| better(a, b)).unwrap();
        // Raw 1080p over an old USB port comes in slow motion.
        let usual = [m(640, 480, 30.0, false), m(1920, 1080, 5.0, false), m(1920, 1080, 30.0, true), m(1280, 720, 60.0, true)];
        assert_eq!(best(&usual), usual[2]);
        let good = [m(1920, 1080, 30.0, true), m(1920, 1080, 60.0, true), m(1920, 1080, 60.0, false)];
        assert_eq!(best(&good), good[2]);
        let large = [m(3840, 2160, 30.0, true), m(2560, 1440, 30.0, true), m(1920, 1080, 60.0, true)];
        assert_eq!(best(&large), large[1]);
    }
}
