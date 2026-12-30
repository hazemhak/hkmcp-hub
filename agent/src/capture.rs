//! Pictures of the screen: Desktop Duplication on the graphics card, then Windows Graphics Capture, then GDI.
use crate::{
    shared::{Fail, Res, fail},
    sys, win,
};
use hkcua_protocol::Monitor;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND, RECT},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC},
                *,
            },
            Gdi::*,
        },
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, HICON, ICONINFO},
    },
    core::Interface,
};

/// Pixels as blue, green, red and one unused byte, without gaps.
pub struct Frame {
    /// Changes when the picture does.
    pub version: u64,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub source: &'static str,
}

struct Gpu {
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    staging: Option<ID3D11Texture2D>,
}
impl Gpu {
    fn new(adapter: Option<IDXGIAdapter>) -> windows::core::Result<Self> {
        let (mut device, mut context) = (None, None);
        let kinds: &[_] = if adapter.is_some() { &[D3D_DRIVER_TYPE_UNKNOWN] } else { &[D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] };
        let mut r = Ok(());
        for k in kinds {
            r = unsafe {
                D3D11CreateDevice(
                    adapter.as_ref(),
                    *k,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            if r.is_ok() {
                break;
            }
        }
        r?;
        Ok(Self { context: context.expect("a context"), device: device.expect("a device"), staging: None })
    }
    /// Copies a texture into memory that the processor can read.
    fn read(&mut self, t: &ID3D11Texture2D, out: &mut Vec<u8>, release: impl FnOnce()) -> windows::core::Result<(u32, u32)> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut d);
            let fits = self.staging.as_ref().is_some_and(|s| {
                let mut o = D3D11_TEXTURE2D_DESC::default();
                s.GetDesc(&mut o);
                (o.Width, o.Height, o.Format) == (d.Width, d.Height, d.Format)
            });
            if !fits {
                let n = D3D11_TEXTURE2D_DESC {
                    MipLevels: 1,
                    ArraySize: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..d
                };
                self.staging = None;
                self.device.CreateTexture2D(&n, None, Some(&mut self.staging))?;
            }
            let s = self.staging.as_ref().expect("a texture");
            self.context.CopyResource(s, t);
            release();
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(s, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let row = d.Width as usize * 4;
            out.clear();
            out.reserve(row * d.Height as usize);
            for y in 0..d.Height as usize {
                out.extend_from_slice(std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize), row));
            }
            self.context.Unmap(s, 0);
            Ok((d.Width, d.Height))
        }
    }
}

enum Way {
    Duplicate(Gpu, IDXGIOutputDuplication),
    Graphics(Gpu, Direct3D11CaptureFramePool, GraphicsCaptureSession),
    Gdi,
}
impl Drop for Way {
    fn drop(&mut self) {
        if let Self::Graphics(_, p, s) = self {
            let _ = s.Close();
            let _ = p.Close();
        }
    }
}

struct Grabber {
    way: Way,
    /// Ways that did not work here are not tried again.
    level: u8,
    monitor: Monitor,
    last: Option<Arc<Frame>>,
    used: Instant,
}
// Only used behind the lock below. The objects of Direct3D do not belong to one thread.
unsafe impl Send for Grabber {}

static ALL: LazyLock<Mutex<HashMap<u32, Grabber>>> = LazyLock::new(Mutex::default);

fn duplicate(m: HMONITOR) -> windows::core::Result<Way> {
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        for a in 0.. {
            let Ok(adapter) = f.EnumAdapters1(a) else { break };
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                let d = output.GetDesc()?;
                if d.Monitor != m {
                    continue;
                }
                if d.Rotation != DXGI_MODE_ROTATION_IDENTITY && d.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
                    // These pictures come without the rotation. The next way gives them as people see them.
                    return Err(DXGI_ERROR_UNSUPPORTED.into());
                }
                let gpu = Gpu::new(Some(adapter.cast()?))?;
                let dup = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&gpu.device)?;
                return Ok(Way::Duplicate(gpu, dup));
            }
        }
        Err(DXGI_ERROR_NOT_FOUND.into())
    }
}
fn graphics(m: HMONITOR) -> windows::core::Result<Way> {
    let gpu = Gpu::new(None)?;
    let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?) }?.cast()?;
    let item: GraphicsCaptureItem = unsafe { windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(m) }?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
    let s = pool.CreateCaptureSession(&item)?;
    let _ = s.SetIsCursorCaptureEnabled(false);
    let _ = s.SetIsBorderRequired(false);
    s.StartCapture()?;
    Ok(Way::Graphics(gpu, pool, s))
}

/// Copies a part of the screen without the graphics card.
fn gdi(x: i32, y: i32, w: u32, h: u32, from: Option<HWND>) -> Res<Vec<u8>> {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let i = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let b = CreateDIBSection(Some(dc), &i, DIB_RGB_COLORS, &mut bits, None, 0);
        let r = match &b {
            Ok(b) => {
                let old = SelectObject(dc, (*b).into());
                let ok = match from {
                    // 2: also what the graphics card draws.
                    Some(win) => PrintWindow(win, dc, PRINT_WINDOW_FLAGS(2)).as_bool(),
                    None => BitBlt(dc, 0, 0, w as i32, h as i32, Some(screen), x, y, SRCCOPY | CAPTUREBLT).is_ok(),
                };
                let _ = GdiFlush();
                let v = ok.then(|| std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4).to_vec());
                SelectObject(dc, old);
                let _ = DeleteObject((*b).into());
                v
            }
            Err(_) => None,
        };
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        r.ok_or_else(|| {
            if sys::locked() {
                Fail { code: "locked", message: "The desktop is locked, so there is no picture.".into() }
            } else {
                Fail { code: "failed", message: "Windows gave no picture of the screen.".into() }
            }
        })
    }
}

impl Grabber {
    fn new(m: HMONITOR, monitor: Monitor, level: u8) -> Self {
        let (way, level) = match level {
            0 => duplicate(m).map(|w| (w, 0)),
            _ => Err(DXGI_ERROR_UNSUPPORTED.into()),
        }
        .or_else(|_| if level < 2 { graphics(m).map(|w| (w, 1)) } else { Err(DXGI_ERROR_UNSUPPORTED.into()) })
        .unwrap_or((Way::Gdi, 2));
        Self { way, level, monitor, last: None, used: Instant::now() }
    }

    /// The newest picture. The same one again when nothing changed.
    fn grab(&mut self) -> Res<Arc<Frame>> {
        self.used = Instant::now();
        let m = &self.monitor;
        let mut data = vec![];
        let first = self.last.is_none();
        let mut wait = if first { Duration::from_millis(300) } else { Duration::ZERO };
        let (size, source) = match &mut self.way {
            Way::Duplicate(gpu, dup) => loop {
                let (mut i, mut r) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
                match unsafe { dup.AcquireNextFrame(wait.as_millis() as u32, &mut i, &mut r) } {
                    Ok(()) => {}
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => match &self.last {
                        Some(l) => return Ok(l.clone()),
                        None => return Err(e.into()),
                    },
                    Err(e) => return Err(e.into()),
                }
                if i.LastPresentTime == 0 {
                    // Only the pointer moved, or the first picture is not ready.
                    unsafe { dup.ReleaseFrame() }?;
                    match &self.last {
                        Some(l) => return Ok(l.clone()),
                        None if wait.is_zero() => return Err(windows::core::Error::from(DXGI_ERROR_WAIT_TIMEOUT).into()),
                        None => wait = wait.saturating_sub(Duration::from_millis(100)),
                    }
                    continue;
                }
                let t: ID3D11Texture2D = r.expect("a picture").cast()?;
                break (gpu.read(&t, &mut data, || drop(unsafe { dup.ReleaseFrame() }))?, "dxgi");
            },
            Way::Graphics(gpu, pool, _) => {
                let end = Instant::now() + wait;
                let mut frame = None;
                loop {
                    // Only the newest one counts.
                    while let Ok(f) = pool.TryGetNextFrame() {
                        frame = Some(f);
                    }
                    if frame.is_some() || Instant::now() >= end {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                let Some(f) = frame else {
                    return self.last.clone().ok_or_else(|| Fail { code: "failed", message: "Windows gave no picture of the screen.".into() });
                };
                let t: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface() }?;
                (gpu.read(&t, &mut data, || drop(f.Close()))?, "wgc")
            }
            Way::Gdi => {
                data = gdi(m.x, m.y, m.width, m.height, None)?;
                if let Some(l) = self.last.as_ref().filter(|l| l.data == data) {
                    return Ok(l.clone());
                }
                ((m.width, m.height), "gdi")
            }
        };
        let version = crate::shared::now_us();
        let f = Arc::new(Frame { version, x: m.x, y: m.y, w: size.0, h: size.1, data, source });
        self.last = Some(f.clone());
        Ok(f)
    }
}

/// A picture of one monitor, and how long it took.
pub fn monitor(index: u32) -> Res<(Arc<Frame>, u64)> {
    let mut all = ALL.lock().unwrap();
    let t = Instant::now();
    if let Some(g) = all.get_mut(&index)
        && let Ok(f) = g.grab()
    {
        return Ok((f, t.elapsed().as_micros() as u64));
    }
    // New, or the screen changed: another size, a locked desktop, a new graphics card.
    let old = all.remove(&index).map_or(0, |g| if g.last.is_some() { 0 } else { g.level + 1 });
    let Some(m) = sys::handles().get(index as usize).copied() else {
        return fail("invalid_request", format!("There is no monitor {index}."));
    };
    let info = sys::monitor(m, index);
    let mut error = None;
    for level in old.min(2)..=2 {
        let mut g = Grabber::new(m, info.clone(), level);
        if g.level < level {
            continue;
        }
        // The time to set this up is not the time that a picture takes.
        let t = Instant::now();
        match g.grab() {
            Ok(f) => {
                all.insert(index, g);
                return Ok((f, t.elapsed().as_micros() as u64));
            }
            Err(e) => error = Some(e),
        }
    }
    Err(error.unwrap_or(Fail { code: "failed", message: "Windows gave no picture of the screen.".into() }))
}
/// Gives the graphics card's memory back when nobody looked for a while.
pub fn tidy(limit: Duration) {
    ALL.lock().unwrap().retain(|_, g| g.used.elapsed() < limit);
}

/// A part of the desktop, which may lie on several monitors.
pub fn region(x: i32, y: i32, w: u32, h: u32) -> Res<(Arc<Frame>, u64)> {
    let all = sys::monitors();
    let inside = all.iter().find(|m| x >= m.x && y >= m.y && x + w as i32 <= m.x + m.width as i32 && y + h as i32 <= m.y + m.height as i32);
    if let Some(m) = inside {
        let t = Instant::now();
        let (f, us) = monitor(m.index)?;
        let cut = Instant::now();
        let (l, t0) = ((x - f.x).max(0) as usize, (y - f.y).max(0) as usize);
        let (w, h) = ((w as usize).min(f.w as usize - l), (h as usize).min(f.h as usize - t0));
        let mut data = Vec::with_capacity(w * h * 4);
        for r in t0..t0 + h {
            let s = (r * f.w as usize + l) * 4;
            data.extend_from_slice(&f.data[s..s + w * 4]);
        }
        let us = us.min(t.elapsed().as_micros() as u64) + cut.elapsed().as_micros() as u64;
        return Ok((Arc::new(Frame { version: f.version, x, y, w: w as u32, h: h as u32, data, source: f.source }), us));
    }
    let t = Instant::now();
    let data = gdi(x, y, w, h, None)?;
    Ok((Arc::new(Frame { version: 0, x, y, w, h, data, source: "gdi" }), t.elapsed().as_micros() as u64))
}

/// One window. A window behind others is drawn by its own program.
pub fn window(w: HWND) -> Res<(Arc<Frame>, u64)> {
    if win::minimized(w) {
        return fail("failed", format!("\"{}\" is minimized, so there is no picture of it.", win::title(w)));
    }
    let r = win::area(w);
    let (cx, cy) = ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32);
    if win::front().is_some_and(|f| win::root(f) == win::root(w)) {
        return region(r.left, r.top, cx, cy);
    }
    let t = Instant::now();
    // This draws the window with its invisible border, which is cut off again.
    let mut full = RECT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(w, &mut full) }?;
    let (fw, fh) = ((full.right - full.left).max(1) as u32, (full.bottom - full.top).max(1) as u32);
    let all = gdi(0, 0, fw, fh, Some(w))?;
    let (l, top) = ((r.left - full.left).max(0) as usize, (r.top - full.top).max(0) as usize);
    let (cw, ch) = ((cx as usize).min(fw as usize - l), (cy as usize).min(fh as usize - top));
    let mut data = Vec::with_capacity(cw * ch * 4);
    for y in top..top + ch {
        let s = (y * fw as usize + l) * 4;
        data.extend_from_slice(&all[s..s + cw * 4]);
    }
    Ok((Arc::new(Frame { version: 0, x: r.left, y: r.top, w: cw as u32, h: ch as u32, data, source: "gdi" }), t.elapsed().as_micros() as u64))
}

/// Where the pointer is, and its shape. For the live view, whose pictures come without it.
pub fn pointer() -> Option<(i32, i32, isize)> {
    let mut c = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut c) }.ok()?;
    (c.flags == CURSOR_SHOWING).then_some((c.ptScreenPos.x, c.ptScreenPos.y, c.hCursor.0 as isize))
}
/// Draws the pointer into a picture.
pub fn draw_pointer(f: &Frame, data: &mut [u8], p: (i32, i32, isize)) {
    const N: i32 = 96;
    unsafe {
        let icon = HICON(p.2 as *mut _);
        let mut i = ICONINFO::default();
        if GetIconInfo(icon, &mut i).is_err() {
            return;
        }
        let _ = DeleteObject(i.hbmMask.into());
        let _ = DeleteObject(i.hbmColor.into());
        let (x, y) = (p.0 - i.xHotspot as i32 - f.x, p.1 - i.yHotspot as i32 - f.y);
        let dc = CreateCompatibleDC(None);
        let b = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: N,
                biHeight: -N,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(dc), &b, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bmp.into());
            let small = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (N * N * 4) as usize);
            // The part of the picture below the pointer goes in, gets the pointer, and goes back.
            let rows = |copy: &mut dyn FnMut(usize, usize, usize)| {
                for r in 0..N {
                    let (from, to) = (x.max(0), (x + N).min(f.w as i32));
                    if (0..f.h as i32).contains(&(y + r)) && from < to {
                        copy(((y + r) as usize * f.w as usize + from as usize) * 4, ((r * N + from - x) * 4) as usize, (to - from) as usize * 4);
                    }
                }
            };
            rows(&mut |big, s, n| small[s..s + n].copy_from_slice(&data[big..big + n]));
            let _ = DrawIconEx(dc, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);
            let _ = GdiFlush();
            rows(&mut |big, s, n| data[big..big + n].copy_from_slice(&small[s..s + n]));
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
    }
}
