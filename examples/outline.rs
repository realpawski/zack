//! Turns lines of text into SVG paths, for the pictures in the README (see assets/readme/make.py).
//!
//! Reads `family|weight|italic (0 or 1)|size|text` from standard input and prints `width|path` for each line.
use std::ffi::c_void;
use std::fmt::Write;
use std::io::BufRead;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::*;
use windows_numerics::Vector2;

type Path = Arc<Mutex<String>>;

#[implement(ID2D1SimplifiedGeometrySink)]
struct Sink {
    path: Path,
    at: Vector2,
}
impl Sink_Impl {
    fn add(&self, letter: char, points: &[Vector2]) {
        let mut p = self.path.lock().unwrap();
        p.push(letter);
        for v in points {
            let short = |f: f32| ((f * 10.0).round() / 10.0).to_string();
            let _ = write!(p, "{} {} ", short(v.x + self.at.x), short(v.y + self.at.y));
        }
    }
}
impl ID2D1SimplifiedGeometrySink_Impl for Sink_Impl {
    fn SetFillMode(&self, _: D2D1_FILL_MODE) {}
    fn SetSegmentFlags(&self, _: D2D1_PATH_SEGMENT) {}
    fn BeginFigure(&self, start: &Vector2, _: D2D1_FIGURE_BEGIN) {
        self.add('M', &[*start]);
    }
    fn AddLines(&self, points: *const Vector2, count: u32) {
        // SAFETY: DirectWrite passes `count` points.
        unsafe { std::slice::from_raw_parts(points, count as usize) }.iter().for_each(|p| self.add('L', &[*p]));
    }
    fn AddBeziers(&self, beziers: *const D2D1_BEZIER_SEGMENT, count: u32) {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts(beziers, count as usize) }.iter().for_each(|b| self.add('C', &[b.point1, b.point2, b.point3]));
    }
    fn EndFigure(&self, _: D2D1_FIGURE_END) {
        self.path.lock().unwrap().push('Z');
    }
    fn Close(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(IDWriteTextRenderer)]
struct Renderer {
    path: Path,
}
impl IDWritePixelSnapping_Impl for Renderer_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(true.into())
    }
    fn GetCurrentTransform(&self, _: *const c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        // SAFETY: valid out pointer.
        unsafe { *m = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}
impl IDWriteTextRenderer_Impl for Renderer_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        x: f32,
        _: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        let sink: ID2D1SimplifiedGeometrySink = Sink { path: self.path.clone(), at: Vector2 { x, y: 0.0 } }.into();
        // SAFETY: the run is valid during this call.
        unsafe {
            let r = &*run;
            let Some(face) = r.fontFace.as_ref() else { return Ok(()) };
            let (advances, offsets) = (Some(r.glyphAdvances), (!r.glyphOffsets.is_null()).then_some(r.glyphOffsets));
            face.GetGlyphRunOutline(r.fontEmSize, r.glyphIndices, advances, offsets, r.glyphCount, r.isSideways.as_bool(), false, &sink)
        }
    }
    fn DrawUnderline(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

fn main() -> Result<()> {
    // SAFETY: plain DirectWrite calls with valid arguments.
    unsafe {
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            let v: Vec<&str> = line.splitn(5, '|').collect();
            let style = if v[2] == "1" { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
            let weight = DWRITE_FONT_WEIGHT(v[1].parse().unwrap());
            let size = v[3].parse().unwrap();
            let f = dw.CreateTextFormat(&HSTRING::from(v[0]), None, weight, style, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let text: Vec<u16> = v[4].encode_utf16().collect();
            let layout = dw.CreateTextLayout(&text, &f, 9999.0, 999.0)?;
            let path = Path::default();
            let r: IDWriteTextRenderer = Renderer { path: path.clone() }.into();
            layout.Draw(None, &r, 0.0, 0.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            println!(
                "{:.2}|{}",
                m.widthIncludingTrailingWhitespace,
                path.lock().unwrap().replace(" L", "L").replace(" C", "C").replace(" Z", "Z")
            );
        }
    }
    Ok(())
}
