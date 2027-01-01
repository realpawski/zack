//! Pictures of a monitor, as Windows hands them out: mouse pointer included, our own windows left out.

use super::gpu::{Gpu, Part};
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Result, factory};

/// What is recorded below the camera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    /// A monitor and the part of it, counted from its upper left corner.
    Monitor(isize, RECT),
    /// A whole window. Used by the tests, which must not look at anybody's screen.
    Window(isize),
}

pub struct Screen {
    source: Source,
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    /// The newest picture. Windows needs the frame back before it can reuse the memory.
    last: Option<(Direct3D11CaptureFrame, ID2D1Bitmap1)>,
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const FRAMES: i32 = 3;

impl Screen {
    pub fn new(g: &Gpu, source: Source) -> Result<Screen> {
        // SAFETY: plain COM calls; an invalid handle only leads to an error.
        unsafe {
            let make = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match source {
                Source::Monitor(m, _) => make.CreateForMonitor(HMONITOR(m as *mut _))?,
                Source::Window(h) => make.CreateForWindow(HWND(h as *mut _))?,
            };
            let device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&g.device.cast::<IDXGIDevice>()?)?.cast()?;
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, FRAMES, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsBorderRequired(false); // Windows 10 draws a yellow line around the screen
            // Left alone, newer versions of Windows wait at least 1/60 s. On a 144 Hz screen that makes 48 pictures.
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { duration: 90_000 });
            session.StartCapture()?;
            Ok(Screen { source, device, pool, session, size, last: None })
        }
    }

    /// Takes the newest picture, if there is one. A screen on which nothing moves sends none.
    pub fn poll(&mut self, g: &Gpu) -> Result<()> {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            newest = Some(f); // dropping the older one gives it back
        }
        let Some(f) = newest else { return Ok(()) };
        let size = f.ContentSize()?;
        if size != self.size && size.Width > 0 && size.Height > 0 {
            // The resolution has changed.
            self.size = size;
            self.last = None;
            drop(f);
            return self.pool.Recreate(&self.device, FORMAT, FRAMES, size);
        }
        // SAFETY: the bitmap is dropped together with the frame it points into.
        let s: IDXGISurface = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        self.last = Some((f, g.wrap(&s)?));
        Ok(())
    }

    pub fn picture(&self) -> Option<(&ID2D1Bitmap1, Part)> {
        let (_, b) = self.last.as_ref()?;
        let (w, h) = (self.size.Width as f32, self.size.Height as f32);
        let part = match self.source {
            Source::Window(_) => Part { x: 0.0, y: 0.0, w, h },
            Source::Monitor(_, r) => {
                let (x, y) = ((r.left as f32).clamp(0.0, w - 2.0), (r.top as f32).clamp(0.0, h - 2.0));
                Part { x, y, w: (r.right as f32).min(w) - x, h: (r.bottom as f32).min(h) - y }
            }
        };
        Some((b, part))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.last = None;
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
