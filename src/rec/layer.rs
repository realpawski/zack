//! Pictures, GIFs and videos that lie on top of the recording. Each one plays on a thread of its
//! own, so that a heavy file never holds up the rest.

use super::camera::{attributes, copy, pair};
use super::now;
use super::webm::Webm;
use crate::engine::Image;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Error, GUID, HSTRING, Interface, Result, w};

pub const KINDS: [&str; 12] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "webm", "mp4", "mov", "m4v", "mkv", "avi"];
/// Nothing in the video is larger than this.
const LARGEST: u32 = 1920;
/// The file as a grid, to know where it can be touched.
pub const GRID: usize = 32;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// The file was moved or deleted.
    Missing,
    /// Neither Windows nor ffmpeg can read it.
    Unknown,
}

/// What is known about a layer. The numbers stay 0 until the first picture is there.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Look {
    pub file: String,
    pub size: (u32, u32),
    /// Cells in which something is visible.
    pub grid: [u32; GRID],
    pub failed: Option<Why>,
}

/// A picture, when it is due after the start, and how long it stays. Times are in units of 100 ns.
type Shown = (Image, i64, i64);

trait Film {
    fn next(&mut self) -> Result<Option<Shown>>;
    fn rewind(&mut self) -> Result<()>;
    /// A single picture that never changes.
    fn still(&self) -> bool {
        false
    }
}

fn bad() -> Error {
    Error::from(MF_E_UNSUPPORTED_FORMAT)
}

fn open(path: &str) -> std::result::Result<Box<dyn Film>, Why> {
    let size = std::fs::metadata(path).map_err(|_| Why::Missing)?.len();
    let kind = Path::new(path).extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let whole = || std::fs::read(path).ok().filter(|_| size < 1 << 29);
    let film: Option<Box<dyn Film>> = match kind.as_str() {
        "gif" => whole().and_then(|d| Gif::open(&d).ok()).map(|g| Box::new(g) as _),
        "webp" => whole().and_then(Webp::open).map(|g| Box::new(g) as _),
        "webm" | "mkv" => whole().and_then(Webm::open).map(|g| Box::new(g) as _).or_else(|| video(path)),
        "mp4" | "mov" | "m4v" | "avi" => video(path),
        _ => whole().and_then(|d| still(&d).ok()).map(|i| Box::new(Still(Some(i))) as _),
    };
    film.or_else(|| Pipe::open(path).map(|p| Box::new(p) as _)).ok_or(Why::Unknown)
}

fn video(path: &str) -> Option<Box<dyn Film>> {
    Video::open(path).ok().map(|v| Box::new(v) as _)
}

/// How much smaller a picture has to become.
fn fit(w: u32, h: u32) -> (u32, u32) {
    let k = (LARGEST as f32 / w.max(h).max(1) as f32).min(1.0);
    (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))
}

// ---- pictures ----

struct Still(Option<Image>);
impl Film for Still {
    fn next(&mut self) -> Result<Option<Shown>> {
        Ok(self.0.take().map(|i| (i, 0, 0)))
    }
    fn rewind(&mut self) -> Result<()> {
        Ok(())
    }
    fn still(&self) -> bool {
        true
    }
}

fn wic() -> Result<IWICImagingFactory> {
    // SAFETY: plain COM call.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn decoder(wic: &IWICImagingFactory, data: &[u8]) -> Result<IWICBitmapDecoder> {
    // SAFETY: the stream copies the data.
    unsafe {
        let s = SHCreateMemStream(Some(data)).ok_or_else(bad)?;
        wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
    }
}

fn pixels(wic: &IWICImagingFactory, s: &IWICBitmapSource) -> Result<Image> {
    // SAFETY: the buffer matches the stride and size passed.
    unsafe {
        let (mut w, mut h) = (0, 0);
        s.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(bad());
        }
        let c = wic.CreateFormatConverter()?;
        c.Initialize(s, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        c.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok(Image { width: w, height: h, pixels })
    }
}

fn meta(m: &IWICMetadataQueryReader, name: windows::core::PCWSTR) -> Option<u32> {
    let mut v = PROPVARIANT::default();
    // SAFETY: valid out pointer; the value frees itself.
    unsafe { m.GetMetadataByName(name, &mut v).ok()? };
    u32::try_from(&v).ok()
}

fn still(data: &[u8]) -> Result<Image> {
    let wic = wic()?;
    // SAFETY: plain COM calls.
    unsafe {
        let frame = decoder(&wic, data)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let (w, h) = fit(w, h);
        let small = wic.CreateBitmapScaler()?;
        small.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
        // Photos from phones lie on their side and only say how to turn them.
        let turn = frame.GetMetadataQueryReader().ok().and_then(|m| meta(&m, w!("/app1/ifd/{ushort=274}")));
        let turn = match turn {
            Some(3) => WICBitmapTransformRotate180,
            Some(6) => WICBitmapTransformRotate90,
            Some(8) => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        let whole = wic.CreateBitmapFromSource(&small, WICBitmapCacheOnLoad)?;
        let turned = wic.CreateBitmapFlipRotator()?;
        turned.Initialize(&whole, turn)?;
        pixels(&wic, &turned.cast()?)
    }
}

// ---- GIF ----

struct Gif {
    wic: IWICImagingFactory,
    decoder: IWICBitmapDecoder,
    count: u32,
    next: u32,
    at: i64,
    canvas: Image,
    /// What the last picture leaves behind: its place, and whether that is cleared or put back.
    left: Option<([usize; 4], Option<Vec<u8>>)>,
}

impl Gif {
    fn open(data: &[u8]) -> Result<Gif> {
        let wic = wic()?;
        let decoder = decoder(&wic, data)?;
        // SAFETY: plain COM calls.
        unsafe {
            let count = decoder.GetFrameCount()?;
            let m = decoder.GetMetadataQueryReader()?;
            let size = (meta(&m, w!("/logscrdesc/Width")), meta(&m, w!("/logscrdesc/Height")));
            let (Some(w @ 1..=8192), Some(h @ 1..=8192)) = size else { return Err(bad()) };
            let canvas = Image { width: w, height: h, pixels: vec![0; (w * h * 4) as usize] };
            Ok(Gif { wic, decoder, count, next: 0, at: 0, canvas, left: None })
        }
    }
}

impl Film for Gif {
    fn next(&mut self) -> Result<Option<Shown>> {
        if self.next >= self.count {
            return Ok(None);
        }
        // SAFETY: plain COM calls.
        let (part, m) = unsafe {
            let f = self.decoder.GetFrame(self.next)?;
            (pixels(&self.wic, &f.cast()?)?, f.GetMetadataQueryReader()?)
        };
        self.next += 1;
        let line = self.canvas.width as usize * 4;
        if let Some(([x, y, w, h], before)) = self.left.take() {
            for i in 0..h {
                let to = &mut self.canvas.pixels[(y + i) * line + x * 4..][..w * 4];
                match &before {
                    Some(b) => to.copy_from_slice(&b[i * w * 4..][..w * 4]),
                    None => to.fill(0),
                }
            }
        }
        let get = |n| meta(&m, n).unwrap_or(0) as usize;
        let (x, y) = (get(w!("/imgdesc/Left")), get(w!("/imgdesc/Top")));
        let w = (part.width as usize).min((self.canvas.width as usize).saturating_sub(x));
        let h = (part.height as usize).min((self.canvas.height as usize).saturating_sub(y));
        if w > 0 && h > 0 {
            let old = |c: &Image| (0..h).flat_map(|i| c.pixels[(y + i) * line + x * 4..][..w * 4].to_vec()).collect();
            self.left = match get(w!("/grctlext/Disposal")) {
                2 => Some(([x, y, w, h], None)),
                3 => Some(([x, y, w, h], Some(old(&self.canvas)))),
                _ => None,
            };
            for i in 0..h {
                let from = &part.pixels[i * part.width as usize * 4..][..w * 4];
                let to = &mut self.canvas.pixels[(y + i) * line + x * 4..][..w * 4];
                for (to, from) in to.chunks_exact_mut(4).zip(from.chunks_exact(4)).filter(|p| p.1[3] > 0) {
                    to.copy_from_slice(from);
                }
            }
        }
        // Browsers show pictures without a time for a tenth of a second, so everybody expects that.
        let long = match get(w!("/grctlext/Delay")) {
            0 | 1 => 1_000_000,
            n => n as i64 * 100_000,
        };
        self.at += long;
        Ok(Some((self.canvas.clone(), self.at - long, long)))
    }
    fn rewind(&mut self) -> Result<()> {
        (self.next, self.at, self.left) = (0, 0, None);
        self.canvas.pixels.fill(0);
        Ok(())
    }
    fn still(&self) -> bool {
        self.count == 1
    }
}

// ---- WebP ----

struct Webp {
    d: image_webp::WebPDecoder<Cursor<Vec<u8>>>,
    next: u32,
    at: i64,
}

impl Webp {
    fn open(data: Vec<u8>) -> Option<Webp> {
        let d = image_webp::WebPDecoder::new(Cursor::new(data)).ok()?;
        d.output_buffer_size().filter(|n| *n < 1 << 28)?;
        Some(Webp { d, next: 0, at: 0 })
    }
}

impl Film for Webp {
    fn next(&mut self) -> Result<Option<Shown>> {
        let moving = self.d.is_animated();
        if self.next >= if moving { self.d.num_frames() } else { 1 } {
            return Ok(None);
        }
        self.next += 1;
        let mut raw = vec![0u8; self.d.output_buffer_size().ok_or_else(bad)?];
        let ms = if moving {
            self.d.read_frame(&mut raw).map_err(|_| bad())?
        } else {
            self.d.read_image(&mut raw).map(|_| 0).map_err(|_| bad())?
        };
        let (width, height) = self.d.dimensions();
        let pixels = mixed(&raw, if self.d.has_alpha() { 4 } else { 3 });
        let long = if ms <= 10 { 1_000_000 } else { ms as i64 * 10_000 };
        self.at += long;
        Ok(Some((Image { width, height, pixels }, self.at - long, long)))
    }
    fn rewind(&mut self) -> Result<()> {
        (self.next, self.at) = (0, 0);
        if self.d.is_animated() {
            self.d.reset_animation();
        }
        Ok(())
    }
    fn still(&self) -> bool {
        !self.d.is_animated()
    }
}

/// RGB or RGBA to BGRA, multiplied with the transparency.
fn mixed(raw: &[u8], bytes: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(raw.len() / bytes * 4);
    for p in raw.chunks_exact(bytes) {
        let a = if bytes == 4 { p[3] as u32 } else { 255 };
        let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        v.extend([m(p[2]), m(p[1]), m(p[0]), a as u8]);
    }
    v
}

// ---- videos ----

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// Anything Windows can play. It has no transparency.
struct Video {
    reader: IMFSourceReader,
    w: u32,
    h: u32,
    first: Option<Shown>,
    /// The time in the file at which its first picture stands.
    zero: Option<i64>,
}

impl Video {
    fn open(path: &str) -> Result<Video> {
        // SAFETY: plain COM calls.
        unsafe {
            let a = attributes(2)?;
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &a)?;
            let (w, h) = pair(&reader.GetNativeMediaType(STREAM, 0)?, &MF_MT_FRAME_SIZE).ok_or_else(bad)?;
            let (w, h) = fit(w, h);
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            want.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            reader.SetCurrentMediaType(STREAM, None, &want)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(STREAM, true)?;
            let mut v = Video { reader, w, h, first: None, zero: None };
            // Some files only turn out to be unreadable now.
            v.first = Some(v.next()?.ok_or_else(bad)?);
            Ok(v)
        }
    }
}

impl Film for Video {
    fn next(&mut self) -> Result<Option<Shown>> {
        if let Some(f) = self.first.take() {
            return Ok(Some(f));
        }
        loop {
            let (mut flags, mut at, mut sample) = (0, 0, None);
            // SAFETY: valid out pointers.
            unsafe { self.reader.ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut at), Some(&mut sample))? };
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            let Some(s) = sample else { continue };
            // SAFETY: plain COM calls.
            let (b, long) = unsafe { (s.ConvertToContiguousBuffer()?, s.GetSampleDuration().unwrap_or(333_333)) };
            let Some(mut i) = copy(&b, self.w, self.h) else { return Err(bad()) };
            i.pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            let zero = *self.zero.get_or_insert(at);
            return Ok(Some((i, at - zero, long)));
        }
    }
    fn rewind(&mut self) -> Result<()> {
        self.first = None;
        // SAFETY: plain COM call.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64)) }
    }
}

impl Film for Webm {
    fn next(&mut self) -> Result<Option<Shown>> {
        self.next()
    }
    fn rewind(&mut self) -> Result<()> {
        self.rewind()
    }
}

/// Everything else, above all ProRes with transparency, is read by ffmpeg if the user has it.
struct Pipe {
    exe: PathBuf,
    path: String,
    run: Option<Run>,
    /// It takes ffmpeg a moment to start, so the next one already waits with its first picture.
    spare: Option<Run>,
    n: i64,
}

struct Run(Child, BufReader<std::process::ChildStdout>);
impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const PIPE_FPS: i64 = 30;

pub fn ffmpeg() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let winget = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join(r"Microsoft\WinGet\Links"));
    std::env::split_paths(&path).filter(|p| p.is_absolute()).chain(winget).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file())
}

impl Pipe {
    fn open(path: &str) -> Option<Pipe> {
        let mut p = Pipe { exe: ffmpeg()?, path: path.to_owned(), run: None, spare: None, n: 0 };
        p.run = Some(p.start().ok()?);
        p.next().ok()??;
        p.rewind().ok()?;
        Some(p)
    }
    /// One picture in the PAM format: a few lines of text, then the pixels.
    fn read(from: &mut impl BufRead) -> Option<Image> {
        let (mut w, mut h) = (0u32, 0u32);
        for _ in 0..12 {
            let mut line = String::new();
            from.by_ref().take(200).read_line(&mut line).ok().filter(|n| *n > 0)?;
            match line.trim().split_once(' ') {
                Some(("WIDTH", n)) => w = n.parse().ok()?,
                Some(("HEIGHT", n)) => h = n.parse().ok()?,
                None if line.trim() == "ENDHDR" => break,
                _ => {}
            }
        }
        if w == 0 || h == 0 || w > LARGEST || h > LARGEST {
            return None;
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        from.read_exact(&mut pixels).ok()?;
        pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        Some(Image { width: w, height: h, pixels })
    }
}

impl Film for Pipe {
    fn next(&mut self) -> Result<Option<Shown>> {
        let Run(_, out) = self.run.as_mut().ok_or_else(bad)?;
        let Some(i) = Self::read(out) else { return if self.n == 0 { Err(bad()) } else { Ok(None) } };
        self.n += 1;
        let at = |n| n * 10_000_000 / PIPE_FPS;
        Ok(Some((i, at(self.n - 1), at(1))))
    }
    fn rewind(&mut self) -> Result<()> {
        self.n = 0;
        self.run = None;
        self.run = Some(self.spare.take().map_or_else(|| self.start(), Ok)?);
        self.spare = self.start().ok();
        Ok(())
    }
}
impl Pipe {
    fn start(&self) -> Result<Run> {
        use std::os::windows::process::CommandExt;
        let fit = format!(
            "fps={PIPE_FPS},format=gbrap,premultiply=inplace=1,scale='min({LARGEST},iw)':'min({LARGEST},ih)':force_original_aspect_ratio=decrease,format=rgba"
        );
        // It repeats the film itself, so there is no pause between the end and the beginning.
        let mut c = Command::new(&self.exe)
            .args(["-nostdin", "-v", "quiet", "-protocol_whitelist", "file", "-stream_loop", "-1", "-i"])
            .arg(format!("file:{}", self.path))
            .args(["-an", "-sn", "-vf", &fit, "-c:v", "pam", "-f", "image2pipe", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // no window
            .spawn()
            .map_err(|_| bad())?;
        let out = c.stdout.take().ok_or_else(bad)?;
        Ok(Run(c, BufReader::with_capacity(1 << 20, out)))
    }
}

// ---- playing ----

#[derive(Default)]
struct State {
    stop: bool,
    /// Back to the beginning, and wait there.
    again: bool,
    ready: bool,
    /// When the film begins.
    start: Option<i64>,
    still: bool,
    picture: Option<Image>,
    look: Look,
}

type Shared = (Mutex<State>, Condvar);

pub struct Layer {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn grid(i: &Image) -> [u32; GRID] {
    let mut g = [0; GRID];
    let steps = GRID * 4;
    for y in 0..steps {
        let line = y * i.height as usize / steps * i.width as usize;
        for x in 0..steps {
            if i.pixels[(line + x * i.width as usize / steps) * 4 + 3] > 24 {
                g[y / 4] |= 1 << (x / 4);
            }
        }
    }
    g
}

impl Layer {
    pub fn start(file: &str) -> Layer {
        let s = Arc::new(Shared::default());
        s.0.lock().unwrap().look.file = file.to_owned();
        let (shared, file) = (s.clone(), file.to_owned());
        let thread = std::thread::spawn(move || {
            crate::sys::shell::init_mta();
            let r = open(&file).and_then(|f| play(&s, f).map_err(|_| Why::Unknown));
            let mut state = s.0.lock().unwrap();
            state.look.failed = r.err();
            (state.ready, state.still) = (true, true); // nobody waits for it any more
            s.1.notify_all();
        });
        Layer { shared, thread: Some(thread) }
    }

    pub fn take(&self) -> Option<Image> {
        self.shared.0.lock().unwrap().picture.take()
    }
    pub fn look(&self) -> Look {
        self.shared.0.lock().unwrap().look.clone()
    }

    /// Goes back to the first picture and stops there.
    pub fn rewind(&self) {
        let mut s = self.shared.0.lock().unwrap();
        if !s.still {
            (s.again, s.ready, s.start) = (true, false, None);
            self.shared.1.notify_all();
        }
    }
    /// Waits until the first picture is there again, but not forever.
    pub fn wait(&self) {
        let s = self.shared.0.lock().unwrap();
        let _ = self.shared.1.wait_timeout_while(s, Duration::from_millis(600), |s| !s.ready && !s.still);
    }
    pub fn go(&self, start: i64) {
        self.shared.0.lock().unwrap().start = Some(start);
        self.shared.1.notify_all();
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().stop = true;
        self.shared.1.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn show(s: &mut State, i: Image) {
    s.look.size = (i.width, i.height);
    s.look.grid = grid(&i);
    s.picture = Some(i);
}

fn play(shared: &Shared, mut film: Box<dyn Film>) -> Result<()> {
    let (state, wake) = shared;
    {
        let mut s = state.lock().unwrap();
        (s.still, s.start) = (film.still(), s.start.or(Some(now())));
    }
    // The start of this round, and how far the film has come in it.
    let (mut base, mut end, mut first) = (None, 0, true);
    loop {
        let Some((i, at, long)) = film.next()? else {
            if end == 0 {
                return Err(bad());
            }
            if film.still() {
                // Nothing changes any more.
                drop(wake.wait_while(state.lock().unwrap(), |s| !s.stop).unwrap());
                return Ok(());
            }
            base = base.map(|b: i64| (b + end).max(now() - 5_000_000));
            film.rewind()?;
            continue;
        };
        end = at + long.max(1);
        let mut s = state.lock().unwrap();
        if first {
            show(&mut s, i);
            s.ready = true;
            wake.notify_all();
            s = wake.wait_while(s, |s| !s.stop && !s.again && s.start.is_none()).unwrap();
            (base, first) = (s.start, false);
        } else {
            let due = base.unwrap_or_default() + at;
            while !s.stop && !s.again && now() < due {
                let left = Duration::from_nanos((due - now()).max(0) as u64 * 100);
                s = wake.wait_timeout(s, left).unwrap().0;
            }
            if !s.stop && !s.again {
                show(&mut s, i);
            }
        }
        if s.stop {
            return Ok(());
        }
        if std::mem::take(&mut s.again) {
            drop(s);
            film.rewind()?;
            (end, first) = (0, true);
        }
    }
}

/// A picture of the file that is at most `max` pixels large, and the size it really has.
pub fn thumb(file: &str, max: u32) -> std::result::Result<(Image, (u32, u32)), Why> {
    let mut film = open(file)?;
    let mut best = film.next().ok().flatten().ok_or(Why::Unknown)?.0;
    // Many animations begin with nothing at all.
    for _ in 0..90 {
        if film.still() || grid(&best).iter().map(|g| g.count_ones()).sum::<u32>() > 40 {
            break;
        }
        match film.next() {
            Ok(Some(f)) => best = f.0,
            _ => break,
        }
    }
    let (w, h) = (best.width as usize, best.height as usize);
    let k = (max as f32 / w.max(h) as f32).min(1.0);
    let (tw, th) = (((w as f32 * k) as usize).max(1), ((h as f32 * k) as usize).max(1));
    let mut pixels = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            // The mean of all pixels that end up in this one.
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1));
            let mut sum = [0u32; 4];
            for yy in y0..y1 {
                for p in best.pixels[(yy * w + x0) * 4..(yy * w + x1) * 4].chunks_exact(4) {
                    (0..4).for_each(|c| sum[c] += p[c] as u32);
                }
            }
            pixels.extend(sum.map(|s| (s / ((x1 - x0) * (y1 - y0)) as u32) as u8));
        }
    }
    Ok((Image { width: tw as u32, height: th as u32, pixels }, (w as u32, h as u32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pictures of 100 ms each, in one colour: 10 and 20.
    struct Two(i64);
    impl Film for Two {
        fn next(&mut self) -> Result<Option<Shown>> {
            self.0 += 1;
            let i = Image { width: 1, height: 1, pixels: vec![self.0 as u8 * 10, 0, 0, 255] };
            Ok((self.0 <= 2).then_some((i, (self.0 - 1) * 1_000_000, 1_000_000)))
        }
        fn rewind(&mut self) -> Result<()> {
            self.0 = 0;
            Ok(())
        }
    }

    #[test]
    fn films_repeat_and_start_together_with_the_recording() {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let l = Layer { shared, thread: Some(std::thread::spawn(move || play(&s, Box::new(Two(0))).unwrap())) };
        let mut seen = Vec::new();
        for _ in 0..50 {
            seen.extend(l.take().map(|i| i.pixels[0]));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen.len() >= 4 && seen.chunks_exact(2).all(|p| p == [10, 20]), "{seen:?}");
        l.rewind();
        l.wait();
        assert_eq!(l.take().unwrap().pixels[0], 10);
        std::thread::sleep(Duration::from_millis(250));
        assert!(l.take().is_none(), "it waits for the recording");
        l.go(now());
        std::thread::sleep(Duration::from_millis(130));
        assert_eq!(l.take().unwrap().pixels[0], 20);
    }

    #[test]
    fn knows_where_something_is() {
        let mut i = Image { width: 64, height: 64, pixels: vec![0; 64 * 64 * 4] };
        i.pixels[(20 * 64 + 40) * 4 + 3] = 255;
        let g = grid(&i);
        assert_eq!((g[10], g.iter().filter(|x| **x != 0).count()), (1 << 20, 1));
        // Smaller than the grid.
        assert_eq!(grid(&Image { width: 1, height: 1, pixels: vec![255; 4] }), [u32::MAX; GRID]);
    }

    #[test]
    fn reads_what_ffmpeg_sends() {
        let mut b = b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
        b.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        let i = Pipe::read(&mut &b[..]).unwrap();
        assert_eq!((i.width, i.height, i.pixels), (2, 1, vec![3, 2, 1, 4, 7, 6, 5, 8]));
        assert!(Pipe::read(&mut &b[..b.len() - 1]).is_none());
    }
}
