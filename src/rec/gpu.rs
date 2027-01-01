//! Puts camera and screen together on the graphics card: one tall picture for the file, a small
//! one for the preview.

use crate::engine::Image;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{Interface, Result};
use windows_numerics::Matrix3x2;

/// The size of the finished video.
pub const W: u32 = 1080;
pub const H: u32 = 1920;

/// Part of a picture, in its pixels.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Part {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Part {
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
    /// The largest part of a `w` x `h` picture with the shape `aspect`, `zoom` times closer.
    /// `dx` and `dy` move it from the middle (0) to the edges (-1 and 1).
    pub fn crop(w: f32, h: f32, aspect: f32, zoom: f32, dx: f32, dy: f32) -> Part {
        let (cw, ch) = if w / h > aspect { (h * aspect, h) } else { (w, w / aspect) };
        let (cw, ch) = (cw / zoom, ch / zoom);
        Part { x: (w - cw) * (dx + 1.0) / 2.0, y: (h - ch) * (dy + 1.0) / 2.0, w: cw, h: ch }
    }
}

const BGRA: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE };
const CLEAR: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

pub struct Gpu {
    pub device: ID3D11Device,
    pub manager: IMFDXGIDeviceManager,
    context: ID3D11DeviceContext,
    d2d: ID2D1DeviceContext,
    full_bitmap: ID2D1Bitmap1,
    small: Option<Small>,
    yuv: Yuv,
}

/// The preview travels back to main memory. Reading a frame late keeps the graphics card from waiting.
struct Small {
    w: u32,
    h: u32,
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
    back: [ID3D11Texture2D; 2],
    turn: usize,
}

/// Turns the finished picture into the colours video files use.
struct Yuv {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    list: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    input: ID3D11VideoProcessorInputView,
}

fn texture(d: &ID3D11Device, w: u32, h: u32, bind: D3D11_BIND_FLAG, usage: D3D11_USAGE) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: if usage == D3D11_USAGE_STAGING { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let mut t = None;
    // SAFETY: valid description and out pointer.
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut t))? };
    t.ok_or_else(windows::core::Error::from_thread)
}

impl Gpu {
    pub fn new() -> Result<Gpu> {
        // SAFETY: plain COM calls with valid out pointers; everything is owned by the result.
        unsafe {
            let (mut device, mut context) = (None, None);
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            let mut create = |kind| {
                let none = HMODULE::default();
                D3D11CreateDevice(None, kind, none, flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))
            };
            create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
            let (Some(device), Some(context)) = (device, context) else { return Err(windows::core::Error::from_thread()) };
            // The encoder works on the same device from threads of its own.
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);

            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(windows::core::Error::from_thread)?;
            manager.ResetDevice(&device, token)?;

            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let d2d = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let full = texture(&device, W, H, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT)?;
            let full_bitmap = target(&d2d, &full)?;
            let yuv = Yuv::new(&device, &context, &full)?;
            Ok(Gpu { device, manager, context, d2d, full_bitmap, small: None, yuv })
        }
    }

    /// Wraps a captured screen picture. The texture has to stay alive as long as the bitmap.
    pub fn wrap(&self, s: &IDXGISurface) -> Result<ID2D1Bitmap1> {
        let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: BGRA, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        // SAFETY: plain COM call.
        unsafe { self.d2d.CreateBitmapFromDxgiSurface(s, Some(&p)) }
    }

    /// Uploads a picture, into the same bitmap if it still fits. Cameras leave the transparency empty.
    pub fn upload(&self, to: &mut Option<ID2D1Bitmap1>, i: &Image, clear: bool) -> Result<()> {
        let size = D2D_SIZE_U { width: i.width, height: i.height };
        // SAFETY: the pixels cover width x height x 4 bytes.
        unsafe {
            if to.as_ref().is_none_or(|b| b.GetPixelSize() != size) {
                let format = if clear { CLEAR } else { BGRA };
                let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: format, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                *to = Some(self.d2d.CreateBitmap(size, None, 0, &p)?);
            }
            to.as_ref().unwrap().CopyFromMemory(None, i.pixels.as_ptr() as *const _, i.width * 4)
        }
    }

    /// Draws camera (above) and screen (below), and `over` on top of both. `split` is the height of the camera.
    pub fn compose(
        &self,
        cam: Option<(&ID2D1Bitmap1, Part, bool)>,
        screen: Option<(&ID2D1Bitmap1, Part)>,
        over: &[(&ID2D1Bitmap1, Part)],
        split: f32,
    ) -> Result<()> {
        let (w, h) = (W as f32, H as f32);
        // SAFETY: drawing between BeginDraw and EndDraw on the one thread that owns the context.
        unsafe {
            let c = &self.d2d;
            c.SetTarget(&self.full_bitmap);
            c.BeginDraw();
            c.Clear(Some(&D2D1_COLOR_F { r: 0.055, g: 0.05, b: 0.07, a: 1.0 }));
            let draw = |b: &ID2D1Bitmap1, from: Part, top: f32, bottom: f32| {
                let to = D2D_RECT_F { left: 0.0, top, right: w, bottom };
                // Looks at all pixels when it makes a picture smaller, so small writing stays readable.
                c.DrawBitmap(b, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&from.d2d()), None);
            };
            if let Some((b, from, mirror)) = cam {
                if mirror {
                    c.SetTransform(&Matrix3x2 { m11: -1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: w, m32: 0.0 });
                }
                draw(b, from, 0.0, split);
                c.SetTransform(&Matrix3x2::identity());
            }
            if let Some((b, from)) = screen {
                draw(b, from, split, h);
            }
            for (b, to) in over {
                c.DrawBitmap(*b, Some(&to.d2d()), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            let r = c.EndDraw(None, None);
            c.SetTarget(None);
            r
        }
    }

    /// A small copy of the last composed picture; the one from the call before, to be exact.
    pub fn preview(&mut self, w: u32, h: u32) -> Result<Option<Image>> {
        // SAFETY: as above; the mapped memory is only read while it is mapped.
        unsafe {
            if self.small.as_ref().is_none_or(|s| (s.w, s.h) != (w, h)) {
                let t = texture(&self.device, w, h, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, D3D11_USAGE_DEFAULT)?;
                let back = || texture(&self.device, w, h, D3D11_BIND_FLAG(0), D3D11_USAGE_STAGING);
                self.small = Some(Small { w, h, bitmap: target(&self.d2d, &t)?, texture: t, back: [back()?, back()?], turn: 0 });
            }
            let s = self.small.as_mut().unwrap();
            let c = &self.d2d;
            c.SetTarget(&s.bitmap);
            c.BeginDraw();
            let to = D2D_RECT_F { left: 0.0, top: 0.0, right: w as f32, bottom: h as f32 };
            c.DrawBitmap(&self.full_bitmap, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            let r = c.EndDraw(None, None);
            c.SetTarget(None);
            r?;
            let (now, before) = (&s.back[s.turn % 2], &s.back[(s.turn + 1) % 2]);
            self.context.CopyResource(now, &s.texture);
            s.turn += 1;
            if s.turn < 2 {
                return Ok(None);
            }
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(before, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut pixels = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                let row = (m.pData as *const u8).add((y * m.RowPitch) as usize);
                pixels.extend_from_slice(std::slice::from_raw_parts(row, w as usize * 4));
            }
            self.context.Unmap(before, 0);
            pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            Ok(Some(Image { width: w, height: h, pixels }))
        }
    }

    /// Writes the composed picture into a video sample.
    pub fn convert(&self, to: &IMFSample) -> Result<()> {
        // SAFETY: plain COM calls; the sample comes from our own allocator and holds a texture.
        unsafe {
            let b: IMFDXGIBuffer = to.GetBufferByIndex(0)?.cast()?;
            let mut t: Option<ID3D11Texture2D> = None;
            b.GetResource(&ID3D11Texture2D::IID, &mut t as *mut _ as *mut _)?;
            let t = t.ok_or_else(windows::core::Error::from_thread)?;
            self.yuv.convert(&t, b.GetSubresourceIndex()?)
        }
    }
}

fn target(c: &ID2D1DeviceContext, t: &ID3D11Texture2D) -> Result<ID2D1Bitmap1> {
    let p = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: BGRA,
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    // SAFETY: plain COM call.
    unsafe { c.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&p)) }
}

impl Yuv {
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, from: &ID3D11Texture2D) -> Result<Yuv> {
        // SAFETY: plain COM calls with valid descriptions.
        unsafe {
            let (device, context): (ID3D11VideoDevice, ID3D11VideoContext1) = (device.cast()?, context.cast()?);
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let list = device.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: W,
                InputHeight: H,
                OutputFrameRate: rate,
                OutputWidth: W,
                OutputHeight: H,
                Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
            })?;
            let processor = device.CreateVideoProcessor(&list, 0)?;
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            let mut input = None;
            device.CreateVideoProcessorInputView(from, &list, &desc, Some(&mut input))?;
            let input = input.ok_or_else(windows::core::Error::from_thread)?;
            // Drivers love to "improve" the picture on their own.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            context.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            let all = RECT { left: 0, top: 0, right: W as i32, bottom: H as i32 };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&all));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&all));
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&all));
            Ok(Yuv { device, context, list, processor, input })
        }
    }

    fn convert(&self, to: &ID3D11Texture2D, slice: u32) -> Result<()> {
        // SAFETY: as above. The stream only borrows the input view for the length of the call.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            to.GetDesc(&mut desc);
            let mut view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
            if desc.ArraySize > 1 {
                view.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2DARRAY;
                view.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_VPOV { MipSlice: 0, FirstArraySlice: slice, ArraySize: 1 };
            }
            let mut output = None;
            self.device.CreateVideoProcessorOutputView(to, &self.list, &view, Some(&mut output))?;
            let output = output.ok_or_else(windows::core::Error::from_thread)?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), ..Default::default() };
            stream.pInputSurface = std::mem::ManuallyDrop::new(Some(self.input.clone()));
            let r = self.context.VideoProcessorBlt(&self.processor, &output, 0, std::slice::from_ref(&stream));
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_camera_fills_its_field() {
        let p = Part::crop(1920.0, 1080.0, 1080.0 / 1312.0, 1.0, 0.0, 0.0);
        assert!((p.w / p.h - 1080.0 / 1312.0).abs() < 1e-3);
        assert_eq!(p.h, 1080.0);
        assert!((p.x + p.w / 2.0 - 960.0).abs() < 1e-3, "in the middle");
        // As far as it goes to the right, and closer.
        let p = Part::crop(1920.0, 1080.0, 1080.0 / 1312.0, 2.0, 1.0, -1.0);
        assert!((p.x + p.w - 1920.0).abs() < 1e-3 && p.y == 0.0 && p.h == 540.0);
        // A camera that stands upright.
        let p = Part::crop(1080.0, 1920.0, 1080.0 / 1312.0, 1.0, 0.0, 0.0);
        assert!(p.w == 1080.0 && (p.h - 1312.0).abs() < 1e-2);
    }
}
