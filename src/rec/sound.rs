//! Microphone and program sound. Every source runs on its own thread and fills a track; the tracks
//! are lined up by the clock of the PC and mixed when the file needs the next piece.

use super::now;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HSTRING, IUnknown, Interface, Ref, Result, implement};

pub const RATE: u32 = 48_000;

#[derive(Clone, PartialEq, Debug)]
pub enum From {
    /// A microphone by its id, or the one Windows uses if empty.
    Mic(String),
    /// Everything the PC plays.
    Pc,
    /// One program with all its processes.
    Program(u32),
}

/// A strip of sound that begins with the recording.
#[derive(Default)]
pub struct Track {
    /// When the recording started, in units of 100 ns. `None` while there is none.
    start: Option<i64>,
    /// Which frame `buf` begins with.
    head: i64,
    buf: VecDeque<[f32; 2]>,
    /// Where the next packet is expected.
    next: Option<i64>,
    gain: f32,
    /// The loudest moment since the last look.
    peak: f32,
}

impl Track {
    /// Adds a packet whose first frame was heard at `at`.
    fn push(&mut self, at: i64, data: &[[f32; 2]]) {
        let loud = data.iter().flatten().fold(0.0f32, |a, s| a.max(s.abs())) * self.gain;
        self.peak = self.peak.max(loud);
        let Some(start) = self.start else { return };
        let at = (at - start) * RATE as i64 / 10_000_000;
        // The clocks of sound card and PC drift apart a little. Following every tremor would crackle,
        // so packets follow each other without a gap until they are 30 ms off.
        let at = self.next.filter(|n| (n - at).abs() < RATE as i64 * 30 / 1000).unwrap_or(at);
        self.next = Some(at + data.len() as i64);
        for (i, s) in data.iter().enumerate() {
            let i = at + i as i64 - self.head;
            if i < 0 {
                continue;
            }
            let i = i as usize;
            if i > RATE as usize * 5 {
                break; // a broken time stamp must not fill the memory
            }
            if self.buf.len() <= i {
                self.buf.resize(i + 1, [0.0; 2]);
            }
            self.buf[i] = [s[0] * self.gain, s[1] * self.gain];
        }
    }
    /// Adds the next frames to `out`; what has not arrived is silence.
    fn mix(&mut self, out: &mut [[f32; 2]]) {
        for o in out.iter_mut() {
            let Some(s) = self.buf.pop_front() else { break };
            o[0] += s[0];
            o[1] += s[1];
        }
        self.head += out.len() as i64;
    }
    pub fn begin(&mut self, start: Option<i64>) {
        (self.start, self.head, self.next) = (start, 0, None);
        self.buf.clear();
    }
    /// Like `begin`, for a track that is added when `head` frames are already in the file.
    pub fn join(&mut self, start: i64, head: i64) {
        if self.start.is_none() {
            (self.start, self.head) = (Some(start), head);
        }
    }
    pub fn level(&mut self) -> f32 {
        std::mem::take(&mut self.peak)
    }
    pub fn set_gain(&mut self, g: f32) {
        self.gain = g;
    }
}

/// Mixes the next `n` frames of all tracks.
pub fn mix(tracks: &[&Arc<Mutex<Track>>], n: usize) -> Vec<i16> {
    let mut out = vec![[0.0; 2]; n];
    for t in tracks {
        t.lock().unwrap().mix(&mut out);
    }
    out.iter().flatten().map(|s| (soft(*s) * 32767.0) as i16).collect()
}

/// Leaves normal levels alone and bends loud ones, instead of cutting them off.
fn soft(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let a = x.abs();
    if a <= KNEE { x } else { (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh()).copysign(x) }
}

/// Listens while it lives.
pub struct Listener {
    pub track: Arc<Mutex<Track>>,
    /// The source could not be opened.
    pub failed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Listener {
    pub fn start(from: From, gain: f32) -> Listener {
        let track = Arc::new(Mutex::new(Track { gain, ..Default::default() }));
        let (stop, failed) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (t, s, f) = (track.clone(), stop.clone(), failed.clone());
        let thread = std::thread::spawn(move || {
            crate::sys::shell::init_mta();
            while !s.load(Relaxed) {
                // Ends with an error when a headset is unplugged; then the next one takes over.
                f.store(listen(&from, &t, &s).is_err(), Relaxed);
                for _ in 0..10 {
                    if !s.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
        Listener { track, failed, stop, thread: Some(thread) }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

fn listen(from: &From, track: &Mutex<Track>, stop: &AtomicBool) -> Result<()> {
    // SAFETY: plain COM calls; packets are only read between GetBuffer and ReleaseBuffer.
    unsafe {
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let client: IAudioClient = match from {
            From::Program(pid) => {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
                program(*pid)?
            }
            _ => {
                let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let d = match from {
                    From::Mic(id) if !id.is_empty() => {
                        all.GetDevice(&HSTRING::from(id)).or_else(|_| all.GetDefaultAudioEndpoint(eCapture, eConsole))?
                    }
                    From::Mic(_) => all.GetDefaultAudioEndpoint(eCapture, eConsole)?,
                    _ => {
                        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
                        all.GetDefaultAudioEndpoint(eRender, eConsole)?
                    }
                };
                d.Activate(CLSCTX_ALL, None)?
            }
        };
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format(), None)?;
        let ready = CreateEventW(None, false, false, None)?;
        let r = (|| {
            client.SetEventHandle(ready)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            while !stop.load(Relaxed) {
                WaitForSingleObject(ready, 20);
                while capture.GetNextPacketSize()? > 0 {
                    let (mut p, mut n, mut f, mut qpc) = (std::ptr::null_mut(), 0, 0, 0);
                    capture.GetBuffer(&mut p, &mut n, &mut f, None, Some(&mut qpc))?;
                    let length = n as i64 * 10_000_000 / RATE as i64;
                    let bad = qpc == 0 || f & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
                    let at = if bad { now() - length } else { qpc as i64 };
                    if f & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                        track.lock().unwrap().push(at, std::slice::from_raw_parts(p as *const [f32; 2], n as usize));
                    }
                    capture.ReleaseBuffer(n)?;
                }
            }
            client.Stop()
        })();
        let _ = CloseHandle(ready);
        r
    }
}

/// Says when Windows is done; the result is fetched by the thread that asked.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// Windows can hand out the sound of one program since version 2004 of Windows 10.
fn program(pid: u32) -> Result<IAudioClient> {
    let mut p = AUDIOCLIENT_ACTIVATION_PARAMS { ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, ..Default::default() };
    p.Anonymous.ProcessLoopbackParams = AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
        TargetProcessId: pid,
        ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    };
    // Points to `p`, so it must never be cleared, which would free that memory.
    let mut v = std::mem::ManuallyDrop::new(PROPVARIANT::default());
    let (tx, rx) = mpsc::channel();
    // SAFETY: `p` and `v` live until the activation has finished.
    unsafe {
        let inner = &mut v.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB { cbSize: size_of_val(&p) as u32, pBlobData: &mut p as *mut _ as *mut u8 };
        let done: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*v), &done)?;
        let _ = rx.recv();
        let (mut hr, mut client) = (Default::default(), None::<IUnknown>);
        op.GetActivateResult(&mut hr, &mut client)?;
        hr.ok()?;
        client.ok_or_else(windows::core::Error::from_thread)?.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MS: i64 = 10_000;

    fn track(start: i64) -> Track {
        let mut t = Track { gain: 1.0, ..Default::default() };
        t.begin(Some(start));
        t
    }
    fn mixed(t: &mut Track, n: usize) -> Vec<f32> {
        let mut out = vec![[0.0; 2]; n];
        t.mix(&mut out);
        out.iter().map(|s| s[0]).collect()
    }

    #[test]
    fn sound_lands_where_it_was_heard() {
        let mut t = track(1000 * MS);
        t.push(995 * MS, &[[1.0; 2]; 480]); // half of it before the recording
        t.push(1060 * MS, &[[0.5; 2]; 480]); // after a pause in which the program was silent
        let m = mixed(&mut t, 3840);
        assert!(m[..240].iter().all(|s| *s == 1.0) && m[240..2880].iter().all(|s| *s == 0.0));
        assert!(m[2880..3360].iter().all(|s| *s == 0.5) && m[3360..].iter().all(|s| *s == 0.0));
    }
    #[test]
    fn small_tremors_of_the_clock_leave_no_gaps() {
        let mut t = track(0);
        for i in 0..50 {
            t.push(i * 10 * MS + (i % 3 - 1) * 2 * MS + 5 * MS, &[[1.0; 2]; 480]);
        }
        let m = mixed(&mut t, 24_000);
        let first = m.iter().position(|s| *s > 0.0).unwrap();
        assert!(m[first..first + 23_000].iter().all(|s| *s == 1.0));
    }
    #[test]
    fn late_sound_is_dropped_and_a_wild_clock_does_no_harm() {
        let mut t = track(0);
        mixed(&mut t, 48_000);
        t.push(500 * MS, &[[1.0; 2]; 480]);
        t.push(i64::MAX / 100_000, &[[1.0; 2]; 480]);
        assert!(mixed(&mut t, 480).iter().all(|s| *s == 0.0));
    }
    #[test]
    fn loud_sound_bends_but_never_breaks() {
        assert_eq!(soft(0.5), 0.5);
        assert!(soft(3.0) <= 1.0 && soft(-3.0) >= -1.0 && soft(0.95) < 0.95 && soft(0.95) > 0.8);
        let two: Vec<_> = (0..2)
            .map(|_| {
                let mut t = track(0);
                t.push(0, &[[0.9; 2]; 10]);
                Arc::new(Mutex::new(t))
            })
            .collect();
        let m = mix(&[&two[0], &two[1]], 10);
        assert!(m.len() == 20 && m.iter().all(|s| *s > 30_000));
    }
}
