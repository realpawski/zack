//! A window made of glass: Direct2D draws into a bitmap, Windows blends it over the desktop.
//!
//! Drawing runs on the CPU on purpose. The windows are small and only repaint when something
//! changes, and skipping the graphics driver keeps the program tiny in memory.

use crate::engine::Image;
use crate::text::wide;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{BOOL, HSTRING, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Rect {
        rect(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
    fn round(&self, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: self.d2d(), radiusX: r, radiusY: r }
    }
}

pub type Color = D2D1_COLOR_F;
pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    Color { r, g, b, a }
}
pub const fn white(a: f32) -> Color {
    rgba(1.0, 1.0, 1.0, a)
}
pub const INK: Color = rgba(0.05, 0.06, 0.08, 1.0);

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Font {
    Text,
    Icon,
    /// Text over several lines, starting at the top.
    Block,
}

pub struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    text_font: HSTRING,
    icon_font: HSTRING,
    formats: RefCell<HashMap<(Font, u32, i32), IDWriteTextFormat>>,
    round: ID2D1StrokeStyle,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        // SAFETY: standard factory creation; the font collection outlives its use here.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            dw.GetSystemFontCollection(&mut fonts, false)?;
            let has = |name: &str| {
                let (n, mut i, mut yes) = (wide(name), 0, BOOL(0));
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(PCWSTR(n.as_ptr()), &mut i, &mut yes).is_ok() && yes.as_bool())
            };
            let pick = |list: [&str; 2]| HSTRING::from(if has(list[0]) { list[0] } else { list[1] });
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Gfx {
                round,
                text_font: pick(["Segoe UI Variable Display", "Segoe UI"]),
                icon_font: pick(["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
                d2d,
                dw,
                formats: RefCell::default(),
            })
        }
    }

    fn format(&self, font: Font, size: f32, weight: i32) -> Result<IDWriteTextFormat> {
        let key = (font, (size * 4.0) as u32, weight);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let family = if font == Font::Icon { &self.icon_font } else { &self.text_font };
        // SAFETY: valid strings; plain COM calls.
        let f = unsafe {
            let f = self.dw.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            if font == Font::Block {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            } else {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            let dots = self.dw.CreateEllipsisTrimmingSign(&f)?;
            f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &dots)?;
            f
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Ok(f)
    }

    /// Width of a text including trailing blanks.
    pub fn measure(&self, s: &str, size: f32, weight: i32) -> f32 {
        let text: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: plain COM calls with a valid out pointer.
        unsafe {
            if let Ok(l) = self.format(Font::Text, size, weight).and_then(|f| self.dw.CreateTextLayout(&text, &f, 1e5, 100.0)) {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.widthIncludingTrailingWhitespace
    }

    /// Height of a text that wraps at `width`.
    pub fn block_height(&self, s: &str, size: f32, weight: i32, width: f32) -> f32 {
        let text: Vec<u16> = s.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: as above.
        unsafe {
            if let Ok(l) = self.format(Font::Block, size, weight).and_then(|f| self.dw.CreateTextLayout(&text, &f, width, 1e4)) {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.height
    }
}

/// The blurred, dimmed picture of what lies behind a window.
pub struct Glass {
    w: u32,
    h: u32,
    px: Vec<u8>,
    pub accent: Color,
}

impl Glass {
    /// Takes a tiny snapshot of a screen area. It never leaves this function's caller.
    pub fn capture(x: i32, y: i32, w: i32, h: i32) -> Glass {
        const STEP: i32 = 14;
        let (sw, sh) = ((w / STEP).max(4), (h / STEP).max(4));
        let mut px = vec![40u8; (sw * sh * 4) as usize];
        // SAFETY: GDI objects are created, used and released in here; the DIB holds sw*sh*4 bytes.
        unsafe {
            let screen = GetDC(None);
            if let Some((dc, bmp, old, bits)) = dib(screen, sw, sh) {
                SetStretchBltMode(dc, HALFTONE);
                let _ = SetBrushOrgEx(dc, 0, 0, None);
                if StretchBlt(dc, 0, 0, sw, sh, Some(screen), x, y, w, h, SRCCOPY).as_bool() {
                    let _ = GdiFlush();
                    let n = px.len();
                    px.copy_from_slice(std::slice::from_raw_parts(bits, n));
                }
                SelectObject(dc, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
            }
            ReleaseDC(None, screen);
        }
        Glass::from_pixels(sw as u32, sh as u32, px)
    }

    /// Makes glass from a small BGRA picture.
    pub fn from_pixels(sw: u32, sh: u32, mut px: Vec<u8>) -> Glass {
        let (w, h) = (sw as usize, sh as usize);
        for _ in 0..3 {
            blur(&mut px, w, h, 3, true);
            blur(&mut px, w, h, 3, false);
        }
        let accent = accent_of(&px);
        tint(&mut px);
        Glass { w: sw, h: sh, px, accent }
    }
}

fn blur(px: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len, step, jump) = if horizontal { (h, w, 4, w * 4) } else { (w, h, w * 4, 4) };
    let mut line = vec![0u32; len];
    for l in 0..lines {
        for c in 0..3 {
            let at = |i: usize| l * jump + i * step + c;
            (0..len).for_each(|i| line[i] = px[at(i)] as u32);
            for i in 0..len {
                let sum: u32 = (0..=2 * r).map(|k| line[(i + k).saturating_sub(r).min(len - 1)]).sum();
                px[at(i)] = (sum / (2 * r as u32 + 1)) as u8;
            }
        }
    }
}

/// Darkens until white text is readable on any wallpaper, but keeps the colours alive.
fn tint(px: &mut [u8]) {
    let n = (px.len() / 4).max(1) as f32;
    let mean = px.chunks_exact(4).map(luma).sum::<f32>() / n;
    let keep = (0.52 - mean * 0.34).clamp(0.2, 0.52);
    for p in px.chunks_exact_mut(4) {
        let grey = luma(p) * 255.0;
        for (c, base) in p.iter_mut().zip([20.0, 14.0, 12.0]) {
            let vivid = grey + (*c as f32 - grey) * 1.45;
            *c = (vivid * keep + base * (1.0 - keep)).clamp(0.0, 118.0) as u8;
        }
        p[3] = 255;
    }
}

fn luma(p: &[u8]) -> f32 {
    (p[0] as f32 * 0.07 + p[1] as f32 * 0.72 + p[2] as f32 * 0.21) / 255.0
}

/// A light, friendly version of the strongest colour behind the window.
fn accent_of(px: &[u8]) -> Color {
    vivid(px).unwrap_or(rgba(0.50, 0.90, 1.0, 1.0))
}

/// The strongest colour of a picture, unless it is more or less grey.
pub fn vivid(px: &[u8]) -> Option<Color> {
    let (mut r, mut g, mut b, mut sum) = (0.0, 0.0, 0.0, 0.0f32);
    for p in px.chunks_exact(4) {
        let (hi, lo) = (p[0].max(p[1]).max(p[2]) as f32, p[0].min(p[1]).min(p[2]) as f32);
        let k = (hi - lo) * (hi - lo);
        r += p[2] as f32 * k;
        g += p[1] as f32 * k;
        b += p[0] as f32 * k;
        sum += k;
    }
    if sum / ((px.len() / 4).max(1) as f32) < 120.0 {
        return None;
    }
    let (r, g, b) = (r / sum, g / sum, b / sum);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi - lo < 1.0 {
        return None;
    }
    let f = |c: f32| 1.0 - (hi - c) / (hi - lo) * 0.45;
    Some(rgba(f(r), f(g), f(b), 1.0))
}

unsafe fn dib(screen: HDC, w: i32, h: i32) -> Option<(HDC, HBITMAP, HGDIOBJ, *mut u8)> {
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    // SAFETY: the caller releases the objects.
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(Some(screen));
        let old = SelectObject(dc, bmp.into());
        Some((dc, bmp, old, bits as *mut u8))
    }
}

/// Decodes a picture stream, scaled down to at most `max` pixels.
pub fn decode(s: &IStream, max: u32) -> Option<Image> {
    // SAFETY: plain COM calls; the buffer matches the stride and size passed.
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let frame = wic.CreateDecoderFromStream(s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        let k = (max as f32 / w.max(h).max(1) as f32).min(1.0);
        let (w, h) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
        Some(Image { width: w, height: h, pixels })
    }
}

/// Turns any picture file into a PNG.
pub fn encode_png(file: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: plain COM calls; the stream grows as needed and is read back at its final size.
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let from = SHCreateMemStream(Some(file))?;
        let picture = wic.CreateDecoderFromStream(&from, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let to = SHCreateMemStream(None)?;
        let e = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        e.Initialize(&to, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        e.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.WriteSource(&picture, std::ptr::null()).ok()?;
        frame.Commit().ok()?;
        e.Commit().ok()?;
        let mut size = 0u64;
        to.Seek(0, STREAM_SEEK_END, Some(&mut size)).ok()?;
        to.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut v = vec![0u8; size as usize];
        let mut got = 0;
        to.Read(v.as_mut_ptr() as *mut _, v.len() as u32, Some(&mut got)).ok().ok()?;
        (got as usize == v.len()).then_some(v)
    }
}

pub struct Canvas {
    pub scale: f32,
    pub w: i32,
    pub h: i32,
    pub accent: Color,
    /// Empty room around the window body, and how far its shadow reaches.
    pub margin: f32,
    pub shadow: f32,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    glass: Option<ID2D1Bitmap>,
}

/// Room around every window for its shadow.
pub const MARGIN: f32 = 26.0;

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created in `new`, released once.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

const PIXELS: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

impl Canvas {
    pub fn new(g: &Gfx, w: i32, h: i32, scale: f32, glass: &Glass) -> Result<Canvas> {
        // SAFETY: objects are owned by the returned canvas.
        unsafe {
            let screen = GetDC(None);
            let made = dib(screen, w, h);
            ReleaseDC(None, screen);
            let (dc, bmp, old, _) = made.ok_or_else(windows::core::Error::from_thread)?;
            let rt = g.d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: PIXELS,
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            rt.BindDC(dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&white(1.0), None)?;
            let mut c = Canvas { scale, w, h, accent: glass.accent, margin: MARGIN, shadow: 17.0, dc, bmp, old, rt, brush, glass: None };
            c.glass = c.upload(glass.w, glass.h, &glass.px);
            Ok(c)
        }
    }

    /// Replaces the picture of what lies behind the window.
    pub fn set_glass(&mut self, glass: &Glass) {
        self.accent = glass.accent;
        self.glass = self.upload(glass.w, glass.h, &glass.px);
    }

    pub fn upload(&self, w: u32, h: u32, px: &[u8]) -> Option<ID2D1Bitmap> {
        debug_assert_eq!(px.len(), (w * h * 4) as usize);
        let p = D2D1_BITMAP_PROPERTIES { pixelFormat: PIXELS, dpiX: 96.0, dpiY: 96.0 };
        // SAFETY: the pixel buffer covers w*h*4 bytes.
        unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as *const _), w * 4, &p) }.ok()
    }

    /// Everything drawn next is relative to a window body that starts `top` below the upper edge.
    pub fn begin(&self, top: f32) {
        // SAFETY: paired with `finish`.
        unsafe {
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: self.margin, m32: self.margin + top });
            self.rt.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));
        }
    }

    /// Like `begin`, but keeps what is already there.
    pub fn begin_over(&self, top: f32) {
        // SAFETY: as above.
        unsafe {
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: self.margin, m32: self.margin + top });
        }
    }

    pub fn finish(&self) {
        // SAFETY: closes `begin`.
        unsafe {
            let _ = self.rt.EndDraw(None, None);
        }
    }

    /// Copy of the finished picture, premultiplied BGRA.
    pub fn pixels(&self) -> Vec<u8> {
        let mut b = BITMAP::default();
        // SAFETY: our DIB section stays selected and alive during the copy.
        unsafe {
            let _ = GdiFlush();
            GetObjectW(self.bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _));
            std::slice::from_raw_parts(b.bmBits as *const u8, (self.w * self.h * 4) as usize).to_vec()
        }
    }

    /// Puts the finished picture on screen.
    pub fn present(&self, hwnd: HWND, x: i32, y: i32, alpha: f32) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: all pointers live until the call returns.
        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    fn color(&self, c: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: plain COM call.
        unsafe { self.brush.SetColor(&c) };
        &self.brush
    }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        // SAFETY: plain COM call between begin and finish; the same holds for the methods below.
        unsafe { self.rt.FillRoundedRectangle(&r.round(radius.min(r.h / 2.0).min(r.w / 2.0)), self.color(c)) }
    }

    pub fn stroke(&self, r: Rect, radius: f32, c: Color, width: f32) {
        unsafe { self.rt.DrawRoundedRectangle(&r.round(radius), self.color(c), width, None) }
    }

    pub fn dot(&self, x: f32, y: f32, r: f32, c: Color) {
        unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { x, y }, radiusX: r, radiusY: r }, self.color(c)) }
    }

    /// Window body: soft shadow, glass, and a fine light edge.
    /// `behind` is the area the glass snapshot covers, so it stands still while the window grows.
    pub fn panel(&self, r: Rect, radius: f32, behind: Rect) {
        for i in 0..10 {
            let d = i as f32 * self.shadow / 9.0;
            let s = rect(r.x - d, r.y - d + self.shadow * 0.3, r.w + 2.0 * d, r.h + 2.0 * d);
            self.fill(s, radius + d, rgba(0.0, 0.0, 0.0, 0.028));
        }
        match &self.glass {
            Some(b) => self.mapped(b, behind, r, radius, 1.0),
            None => self.fill(r, radius, rgba(0.07, 0.08, 0.1, 1.0)),
        }
        self.gradient(r, radius, white(0.07), white(0.0), None);
        let a = self.accent;
        let edge = r.inset(0.5);
        self.gradient(edge, radius, rgba(a.r, a.g, a.b, 0.55), white(0.10), Some(1.0));
    }

    /// Coloured light that rises from the lower edge.
    pub fn glow(&self, r: Rect, radius: f32, c: Color, strength: f32) {
        self.gradient(r, radius, rgba(c.r, c.g, c.b, 0.0), rgba(c.r, c.g, c.b, strength), None);
    }

    /// Vertical gradient, filled or as an outline.
    fn gradient(&self, r: Rect, radius: f32, top: Color, bottom: Color, outline: Option<f32>) {
        unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: top }, D2D1_GRADIENT_STOP { position: 1.0, color: bottom }];
            let Ok(s) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: r.x, y: r.y },
                endPoint: Vector2 { x: r.x + r.w * 0.3, y: r.bottom() },
            };
            let Ok(b) = self.rt.CreateLinearGradientBrush(&p, None, &s) else { return };
            match outline {
                Some(w) => self.rt.DrawRoundedRectangle(&r.round(radius), &b, w, None),
                None => self.rt.FillRoundedRectangle(&r.round(radius), &b),
            }
        }
    }

    /// Picture with round corners. `crop` fills the area, otherwise it is stretched.
    pub fn picture(&self, b: &ID2D1Bitmap, r: Rect, radius: f32, opacity: f32, crop: bool) {
        let s = unsafe { b.GetSize() };
        let k = (r.w / s.width).max(r.h / s.height);
        let to = if crop { rect(r.x + (r.w - s.width * k) / 2.0, r.y + (r.h - s.height * k) / 2.0, s.width * k, s.height * k) } else { r };
        self.mapped(b, to, r, radius, opacity);
    }

    /// Stretches a picture over `to`, but only paints the part inside `r`.
    fn mapped(&self, b: &ID2D1Bitmap, to: Rect, r: Rect, radius: f32, opacity: f32) {
        unsafe {
            let s = b.GetSize();
            let m = Matrix3x2 { m11: to.w / s.width, m12: 0.0, m21: 0.0, m22: to.h / s.height, m31: to.x, m32: to.y };
            let bp = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };
            if let Ok(brush) = self.rt.CreateBitmapBrush(b, Some(&bp), Some(&D2D1_BRUSH_PROPERTIES { opacity, transform: m })) {
                self.rt.FillRoundedRectangle(&r.round(radius), &brush);
            }
        }
    }

    /// Icon without cropping, centred in `r`.
    pub fn icon_picture(&self, b: &ID2D1Bitmap, r: Rect) {
        let s = unsafe { b.GetSize() };
        let k = (r.w / s.width).min(r.h / s.height);
        let (w, h) = (s.width * k, s.height * k);
        self.picture(b, rect(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h), 0.0, 1.0, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, g: &Gfx, s: &str, r: Rect, size: f32, weight: i32, c: Color, align: Align) {
        let Ok(f) = g.format(Font::Text, size, weight) else { return };
        self.glyphs(&f, s, r, c, align);
    }

    /// Text that wraps, from the top left.
    pub fn block(&self, g: &Gfx, s: &str, r: Rect, size: f32, weight: i32, c: Color) {
        let Ok(f) = g.format(Font::Block, size, weight) else { return };
        self.glyphs(&f, s, r, c, Align::Left);
    }

    /// A line with round ends through all points.
    pub fn line(&self, g: &Gfx, points: &[(f32, f32)], width: f32, c: Color) {
        if let [(x, y)] = points {
            return self.dot(*x, *y, width / 2.0, c);
        }
        let b = self.color(c);
        for p in points.windows(2) {
            let v = |p: (f32, f32)| Vector2 { x: p.0, y: p.1 };
            unsafe { self.rt.DrawLine(v(p[0]), v(p[1]), b, width, &g.round) };
        }
    }

    pub fn ellipse(&self, r: Rect, c: Color, outline: Option<f32>) {
        let e = D2D1_ELLIPSE { point: Vector2 { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 }, radiusX: r.w / 2.0, radiusY: r.h / 2.0 };
        unsafe {
            match outline {
                Some(w) => self.rt.DrawEllipse(&e, self.color(c), w, None),
                None => self.rt.FillEllipse(&e, self.color(c)),
            }
        }
    }

    pub fn icon(&self, g: &Gfx, code: char, r: Rect, size: f32, c: Color) {
        let Ok(f) = g.format(Font::Icon, size, 400) else { return };
        self.glyphs(&f, code.encode_utf8(&mut [0; 4]), r, c, Align::Center);
    }

    fn glyphs(&self, f: &IDWriteTextFormat, s: &str, r: Rect, c: Color, align: Align) {
        let text: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let o = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            self.rt.DrawText(&text, f, &r.d2d(), self.color(c), o, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn clip(&self, r: Rect, draw: impl FnOnce()) {
        unsafe { self.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        draw();
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    /// Digits made of dots, like an old station clock. Returns the width used.
    pub fn dot_text(&self, s: &str, x: f32, y: f32, pitch: f32, c: Color) -> f32 {
        let mut at = x;
        for ch in s.chars() {
            let (cols, rows) = dots(ch);
            for (row, bits) in rows.iter().enumerate() {
                for col in 0..cols {
                    let on = bits >> (cols - 1 - col) & 1 == 1;
                    let color = if on { c } else { rgba(c.r, c.g, c.b, 0.08) };
                    if on || ch != ':' {
                        self.dot(at + (col as f32 + 0.5) * pitch, y + (row as f32 + 0.5) * pitch, pitch * 0.40, color);
                    }
                }
            }
            at += (cols as f32 + 1.0) * pitch;
        }
        at - pitch - x
    }
}

fn dots(c: char) -> (u32, [u8; 7]) {
    match c {
        '0' => (5, [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        '-' => (3, [0, 0, 0, 0b111, 0, 0, 0]),
        '1' => (5, [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        '2' => (5, [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111]),
        '3' => (5, [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110]),
        '4' => (5, [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
        '5' => (5, [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
        '6' => (5, [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        '7' => (5, [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
        '8' => (5, [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
        '9' => (5, [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110]),
        ':' => (1, [0, 0, 1, 0, 1, 0, 0]),
        _ => (2, [0; 7]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn white_text_stays_readable_on_any_wallpaper() {
        for shade in [0u8, 128, 255] {
            let mut px = vec![shade; 400];
            tint(&mut px);
            assert!(px.chunks_exact(4).all(|p| luma(p) < 0.35), "background {shade} is too bright");
        }
    }
}
