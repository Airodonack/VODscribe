//! The surface on Windows: a child window of the app's window, over the
//! page's WebView2 control, covering the player's box, drawn into with Direct3D
//! through wgpu. Where Direct3D has only WARP (software: a VM, a remote
//! session, a CI runner), it's drawn with GDI instead: WARP took 160 ms a
//! 720p frame in a VM, a GDI blit a few. VODSCRIBE_DRAW=gpu or gdi picks.
//! GDI also takes over where Direct3D fails for good, in a window of its own
//! (`Inner::spare`): once Direct3D has shown a picture in a window, GDI's
//! doesn't show there any more, even with the swap chain gone.
//! The window is layered and transparent to the pointer (`layer`), so it's
//! composed over WebView2 and clicks and the pointer go through to the page.
//! Under the page (`set_under`: a site's player in the page stays on top) it's
//! a plain child at the bottom instead: its drawing goes to the app window's
//! own surface, which shows where WebView2's background is clear.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use anyhow::{Context, Result};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACKNESS, BLENDFUNCTION, BeginPaint,
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    EndPaint, GetDC, HALFTONE, HDC, PAINTSTRUCT, PatBlt, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx,
    SetStretchBltMode, StretchDIBits,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetWindowLongPtrW, HTTRANSPARENT,
    HWND_BOTTOM, HWND_TOP, LWA_ALPHA, PostMessageW, RegisterClassW, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_ERASEBKGND, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

use crate::compose::{self, SurfacePainter};
use crate::decode::{Frame, Layout};
use crate::{Overlay, Rect, View};

/// The surface in the app's window, to tell what to show.
#[derive(Clone)]
pub struct Screen {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    /// The child window (an HWND, kept as a number: it's used from any thread).
    hwnd: isize,
    /// A second one, hidden, for GDI to go on in should Direct3D fail.
    spare: Option<isize>,
    /// The one Direct3D failed in, and Direct3D's drawing there if it's to be
    /// let go of, till GDI's takes its place (`take_over`).
    left: Option<(isize, Option<Draw>)>,
    parent: isize,
    /// Under the page, not over it.
    under: bool,
    frame: Option<Arc<Frame>>,
    overlay: Option<Arc<Overlay>>,
    /// None once closed (`Screen::close`): nothing is painted again.
    painter: Option<Draw>,
    /// Where the window is in its parent, in pixels (none: hidden), and its
    /// size, as last set.
    at: Option<(i32, i32)>,
    size: (u32, u32),
    /// The window's pixels to each of the page's, as the box was last set.
    scale: f64,
    /// Paints done, and the time they took in all (for measuring).
    painted: (u64, std::time::Duration),
}

/// The class the surface's windows are of, registered once.
static CLASS: AtomicIsize = AtomicIsize::new(0);

/// Our own message to the window GDI goes on in, to take the other's place.
const TAKE_OVER: u32 = WM_APP;

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The pointer is the page's: Windows gives it to the control below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: Windows' own window, in its WM_PAINT; ended below.
            unsafe { BeginPaint(hwnd, &mut ps) };
            // What GDI drew is gone where the window was covered: drawn
            // again (unless a paint is under way, which draws it anyway).
            // SAFETY: one of the screen's windows (only they have this procedure).
            if let Some(inner) = unsafe { screen_of(hwnd) }
                && let Ok(mut inner) = inner.try_lock()
                && matches!(inner.painter, Some(Draw::Gdi(_)))
            {
                inner.paint();
            }
            // SAFETY: the paint begun above.
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        TAKE_OVER => {
            // SAFETY: one of the screen's windows (only they have this procedure).
            if let Some(inner) = unsafe { screen_of(hwnd) } {
                let left = inner.lock().unwrap().take_over();
                // Without the lock: a GPU's device can take long to go.
                drop(left);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            // SAFETY: the window's own slot, emptied as it goes.
            let held = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            if held != 0 {
                // SAFETY: put there by `attach` from `Weak::into_raw`, taken back once.
                drop(unsafe { Weak::from_raw(held as *const Mutex<Inner>) });
            }
            // SAFETY: the message as Windows gave it.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // SAFETY: the message as Windows gave it.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Makes `hwnd` a layered window that the pointer goes through. A plain
/// child's GDI drawing goes to its parent's surface, under WebView2, which
/// draws through DirectComposition; a layered child is composed on its own,
/// in its place among its siblings. And hit-testing as transparent only hands
/// the pointer on to windows of the same thread, while WebView2's take it in
/// another process; a layered window that's also WS_EX_TRANSPARENT is passed
/// over by hit-testing altogether. Windows allows layered children only to a
/// program whose manifest says it's for Windows 8 or later (the app's does);
/// otherwise the window stays plain, which does where nothing is over its
/// parent (the dev binary).
fn layer(hwnd: HWND) {
    // SAFETY: the screen's own window.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize);
        if SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).is_err() {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        }
    }
}

/// Makes `hwnd` a plain child again (`layer` undone), under the page: drawn
/// into its parent's surface, the pointer going to WebView2 over it.
fn unlayer(hwnd: HWND) {
    // SAFETY: the screen's own window.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !((WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize));
    }
}

/// The screen whose window `hwnd` is, if it's still there.
///
/// # Safety
///
/// `hwnd` is a window of the screen's class, whose user data is null or a
/// `Weak` put there by `attach`.
unsafe fn screen_of(hwnd: HWND) -> Option<Arc<Mutex<Inner>>> {
    // SAFETY: reading a window's slot is sound for any window.
    let held = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Mutex<Inner>;
    if held.is_null() {
        return None;
    }
    // SAFETY: a `Weak` kept in the window until WM_NCDESTROY; borrowed, not taken.
    let weak = std::mem::ManuallyDrop::new(unsafe { Weak::from_raw(held) });
    weak.upgrade()
}

fn class() -> Result<PCWSTR> {
    let name = w!("VODscribeScreen");
    if CLASS.load(Ordering::Acquire) == 0 {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            // SAFETY: the running program's own module, not kept past it.
            hInstance: unsafe { GetModuleHandleW(None)? }.into(),
            lpszClassName: name,
            ..Default::default()
        };
        // SAFETY: a class with a window procedure of the right signature.
        if unsafe { RegisterClassW(&class) } == 0 {
            anyhow::bail!("the screen's window class couldn't be registered");
        }
        CLASS.store(1, Ordering::Release);
    }
    Ok(name)
}

/// A window for the surface in the window `parent`, a pixel in size.
fn child(parent: isize, visible: WINDOW_STYLE) -> Result<HWND> {
    let class = class()?;
    // SAFETY: a child of a window the app owns; the class is registered.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("VODscribe screen"),
            WS_CHILD | WS_CLIPSIBLINGS | visible,
            -1,
            -1,
            1,
            1,
            Some(HWND(parent as *mut _)),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    }?;
    layer(hwnd);
    Ok(hwnd)
}

impl Screen {
    /// Puts a surface in the window `parent` (an HWND), a pixel in size
    /// until there's a box to cover. Call on the window's thread.
    pub fn attach(parent: isize) -> Result<Screen> {
        let hwnd = child(parent, WS_VISIBLE)?;
        let painter = Draw::new(hwnd.0 as isize);
        let spare = match painter {
            Draw::Gpu(_) => child(parent, WINDOW_STYLE(0)).ok(),
            Draw::Gdi(_) => None,
        };
        let inner = Inner {
            hwnd: hwnd.0 as isize,
            spare: spare.map(|hwnd| hwnd.0 as isize),
            left: None,
            parent,
            under: false,
            frame: None,
            overlay: None,
            painter: Some(painter),
            at: Some((-1, -1)),
            size: (1, 1),
            scale: 1.0,
            painted: Default::default(),
        };
        let inner = Arc::new(Mutex::new(inner));
        for hwnd in spare.into_iter().chain([hwnd]) {
            // SAFETY: the window's own data, taken back at WM_NCDESTROY.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Weak::into_raw(Arc::downgrade(&inner)) as isize) };
        }
        Ok(Screen { inner })
    }

    /// Puts the picture under the page (true) or over it (false, as it
    /// starts), from any thread. Under, it's a plain child at the bottom of
    /// the app window's children, drawn into the window's own surface, which
    /// shows where WebView2's background is clear; over, a layered child at
    /// the top, composed over WebView2.
    pub fn set_under(&self, under: bool) {
        let mut inner = self.inner.lock().unwrap();
        if inner.under == under {
            return;
        }
        inner.under = under;
        for hwnd in inner.spare.into_iter().chain([inner.hwnd]) {
            let hwnd = HWND(hwnd as *mut _);
            // SAFETY: the screen's own window: its styles, then its place among
            // its siblings, with the frame told of the change.
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                if under {
                    unlayer(hwnd);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_CLIPSIBLINGS.0 as isize));
                } else {
                    layer(hwnd);
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_CLIPSIBLINGS.0 as isize);
                }
                let order = if under { HWND_BOTTOM } else { HWND_TOP };
                let _ = SetWindowPos(
                    hwnd,
                    Some(order),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
                );
            }
        }
        inner.paint();
    }

    /// Shows the picture in `rect` (none: nowhere), from any thread: the
    /// window moves to that box.
    pub fn set(&self, rect: Option<Rect>) {
        self.set_measured(rect, None);
    }

    /// As `set`, for a box in the page's own pixels, which it measured when it
    /// was as `view` says: it knows how many of the window's each is. That
    /// isn't the screen's scale alone, as WebView2 zooms the page by the text
    /// size set in Windows too.
    pub fn set_measured(&self, rect: Option<Rect>, view: Option<View>) {
        let mut inner = self.inner.lock().unwrap();
        // SAFETY: the app's window, there while the screen is.
        let dpi = unsafe { GetDpiForWindow(HWND(inner.parent as *mut _)) };
        let scale = view.map_or(dpi as f64 / 96.0, |view| view.ratio);
        let Some(r) = rect else {
            // Nowhere: hidden, till a box comes.
            inner.at = None;
            // SAFETY: hiding a window the screen made; fine from any thread.
            let _ = unsafe {
                SetWindowPos(
                    HWND(inner.hwnd as *mut _),
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW,
                )
            };
            return;
        };
        let (x, y, w, h) = r.pixels(scale);
        let order = if inner.under { HWND_BOTTOM } else { HWND_TOP };
        // SAFETY: moving a window the screen made; fine from any thread.
        let _ = unsafe {
            SetWindowPos(HWND(inner.hwnd as *mut _), Some(order), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)
        };
        inner.at = Some((x, y));
        inner.size = (w as u32, h as u32);
        inner.scale = scale;
        inner.paint();
    }

    /// Shows `frame` (none: black), from any thread.
    pub fn show(&self, frame: Option<Arc<Frame>>) {
        let mut inner = self.inner.lock().unwrap();
        inner.frame = frame;
        inner.paint();
    }

    /// Shows `overlay` over the picture (none: nothing), from any thread.
    pub fn overlay(&self, overlay: Option<Arc<Overlay>>) {
        let mut inner = self.inner.lock().unwrap();
        inner.overlay = overlay;
        inner.paint();
    }

    /// Paints done, and the time they took in all.
    pub fn painted(&self) -> (u64, std::time::Duration) {
        self.inner.lock().unwrap().painted
    }

    /// Stops drawing for good, from any thread, once a paint under way has
    /// finished, and lets Direct3D's surface go. Call before the app's
    /// window goes or the program ends while the player may still be
    /// painting: its thread isn't stopped, and a paint into a window and
    /// GPU driver torn down under it crashed NVIDIA's driver on Linux.
    pub fn close(&self) {
        let mut inner = self.inner.lock().unwrap();
        (inner.painter, inner.left) = (None, None);
    }
}

impl Inner {
    fn paint(&mut self) {
        let (size, frame, overlay) = (self.size, self.frame.clone(), self.overlay.clone());
        let overlay = overlay.as_deref().map(|o| (o, self.scale));
        let began = std::time::Instant::now();
        match &mut self.painter {
            Some(Draw::Gpu(painter)) => {
                if let Err(e) = painter.paint(size, frame.as_deref(), overlay) {
                    without_direct3d(&e);
                    return self.turn_to_gdi();
                }
            }
            Some(Draw::Gdi(gdi)) => gdi.paint(self.hwnd, size, frame.as_deref(), overlay),
            None => return,
        }
        self.painted.0 += 1;
        self.painted.1 += began.elapsed();
    }

    /// Goes on with GDI, in the spare window. This can be the player's thread,
    /// with the windows' waiting for the lock to move or hide the box, so that
    /// one puts the window in place when it gets to it (`take_over`).
    fn turn_to_gdi(&mut self) {
        let direct3d = match self.painter.replace(Draw::Gdi(Gdi::default())) {
            // Kept till the program ends. With the device lost, wgpu takes all
            // drawing for done and lets go of what's drawn with, while
            // Direct3D's software adapter goes on with it: that crashed. While
            // it's kept Direct3D makes no other device on that GPU; nothing
            // asks for one.
            Some(Draw::Gpu(painter)) if painter.is_lost() => {
                std::mem::forget(painter);
                None
            }
            painter => painter,
        };
        let Some(spare) = self.spare.take() else { return };
        self.left = Some((std::mem::replace(&mut self.hwnd, spare), direct3d));
        // SAFETY: a message to the screen's own window, whose procedure takes it.
        if let Err(e) = unsafe { PostMessageW(Some(HWND(spare as *mut _)), TAKE_OVER, WPARAM(0), LPARAM(0)) } {
            eprintln!("The player's screen can't go on in another window: {e}");
        }
    }

    /// Puts GDI's window where the box is by now, if anywhere, in place of the
    /// one Direct3D failed in. Gives Direct3D's drawing, if it's to be let go
    /// of, which is done without the lock. On the windows' thread.
    fn take_over(&mut self) -> Option<Draw> {
        // None once closed.
        let (old, direct3d) = self.left.take()?;
        if let Some((x, y)) = self.at {
            let order = if self.under { HWND_BOTTOM } else { HWND_TOP };
            let (w, h) = (self.size.0 as i32, self.size.1 as i32);
            // SAFETY: placing a window the screen made.
            let _ = unsafe {
                SetWindowPos(HWND(self.hwnd as *mut _), Some(order), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)
            };
            self.paint();
        }
        let hide = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_HIDEWINDOW;
        // SAFETY: hiding a window the screen made.
        let _ = unsafe { SetWindowPos(HWND(old as *mut _), None, 0, 0, 0, 0, hide) };
        direct3d
    }
}

/// Says why GDI draws where Direct3D should.
fn without_direct3d(why: &anyhow::Error) {
    eprintln!("The player's screen goes on without Direct3D: {why:#}");
}

/// How the window is drawn.
enum Draw {
    Gpu(Box<SurfacePainter>),
    Gdi(Gdi),
}

impl Draw {
    fn new(hwnd: isize) -> Draw {
        let choice = std::env::var("VODSCRIBE_DRAW").unwrap_or_default();
        if choice == "gdi" {
            return Draw::Gdi(Gdi::default());
        }
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12;
        let instance = wgpu::Instance::new(desc);
        let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
        let hardware = adapters.iter().any(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
        if !hardware && choice != "gpu" {
            return Draw::Gdi(Gdi::default());
        }
        match painter(instance, hwnd, (1, 1)) {
            Ok(painter) => Draw::Gpu(Box::new(painter)),
            Err(e) => {
                without_direct3d(&e);
                Draw::Gdi(Gdi::default())
            }
        }
    }
}

/// Where `frame` goes in a box of `size` pixels: fitted and centred, as
/// x, y, width, height.
fn fit(frame: &Frame, size: (u32, u32)) -> (f64, f64, f64, f64) {
    crate::compose::fit(frame, (size.0 as f64, size.1 as f64))
}

/// Drawing with GDI: the frame stretched from memory into a bitmap the
/// window's size, the overlay blended over it, and the bitmap copied to the
/// window at once (drawn straight onto the window, the overlay would flicker).
#[derive(Default)]
struct Gdi {
    /// The frame as 32-bit BGRX, which a DIB takes, and which frame it is.
    bgrx: Vec<u8>,
    id: Option<u64>,
    /// The overlay as premultiplied BGRA, which AlphaBlend takes, and which it is.
    over: Vec<u8>,
    over_id: Option<u64>,
}

/// A DIB's header for `size` pixels of 32 bits, rows from the top.
fn dib(size: (u32, u32)) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.0 as i32,
            biHeight: -(size.1 as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

impl Gdi {
    fn paint(&mut self, hwnd: isize, size: (u32, u32), frame: Option<&Frame>, overlay: Option<(&Overlay, f64)>) {
        let hwnd = HWND(hwnd as *mut _);
        let (w, h) = (size.0 as i32, size.1 as i32);
        // SAFETY: the window's own DC, and a memory DC and bitmap made here,
        // all released below.
        unsafe {
            let dc = GetDC(Some(hwnd));
            if dc.is_invalid() {
                return;
            }
            let back = CreateCompatibleDC(Some(dc));
            let bitmap = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(back, bitmap.into());
            let _ = PatBlt(back, 0, 0, w, h, BLACKNESS);
            if let Some(frame) = frame {
                self.picture(back, size, frame);
            }
            if let Some((overlay, scale)) = overlay {
                self.overlay(back, overlay, scale);
            }
            let _ = BitBlt(dc, 0, 0, w, h, Some(back), 0, 0, SRCCOPY);
            SelectObject(back, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(back);
            ReleaseDC(Some(hwnd), dc);
        }
    }

    /// Stretches `frame` into `dc`, fitted in `size` and centred.
    fn picture(&mut self, dc: HDC, size: (u32, u32), frame: &Frame) {
        if self.id != Some(frame.id) {
            // GDI takes RGB: the frame is turned into it here, on the CPU.
            frame.to_rgb(Layout::Bgrx, &mut self.bgrx);
            self.id = Some(frame.id);
        }
        let (x, y, fw, fh) = fit(frame, size);
        let info = dib((frame.width, frame.height));
        // SAFETY: the pixels are `width` by `height` of 4 bytes, as `info` says.
        unsafe {
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            StretchDIBits(
                dc,
                x as i32,
                y as i32,
                fw as i32,
                fh as i32,
                0,
                0,
                frame.width as i32,
                frame.height as i32,
                Some(self.bgrx.as_ptr() as *const _),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    /// Blends `overlay` over `dc`, its box in CSS pixels of `scale` device pixels.
    fn overlay(&mut self, dc: HDC, overlay: &Overlay, scale: f64) {
        if self.over_id != Some(overlay.id) {
            self.over.clear();
            self.over.extend(overlay.pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]));
            self.over_id = Some(overlay.id);
        }
        let r = overlay.rect;
        let (x, y) = ((r.x * scale).round() as i32, (r.y * scale).round() as i32);
        let (w, h) = ((r.width * scale).round() as i32, (r.height * scale).round() as i32);
        let info = dib(overlay.size);
        // SAFETY: a DIB section the overlay's size, filled from `over` (its
        // size times 4 bytes), selected into a memory DC, all released here.
        unsafe {
            let mut bits = std::ptr::null_mut();
            let Ok(section) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return };
            std::ptr::copy_nonoverlapping(self.over.as_ptr(), bits as *mut u8, self.over.len());
            let src = CreateCompatibleDC(Some(dc));
            let old = SelectObject(src, section.into());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = AlphaBlend(dc, x, y, w, h, src, 0, 0, overlay.size.0 as i32, overlay.size.1 as i32, blend);
            SelectObject(src, old);
            let _ = DeleteDC(src);
            let _ = DeleteObject(section.into());
        }
    }
}

/// Drawing with Direct3D: the compositor (compose.rs) drawing into the
/// window's surface.
fn painter(instance: wgpu::Instance, hwnd: isize, size: (u32, u32)) -> Result<SurfacePainter> {
    use raw_window_handle::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
    let window = Win32WindowHandle::new(std::num::NonZeroIsize::new(hwnd).context("no window")?);
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
        raw_window_handle: RawWindowHandle::Win32(window),
    };
    // SAFETY: the window outlives the surface (both are the screen's).
    let surface = unsafe { instance.create_surface_unsafe(target) }?;
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
    let device = compose::open_device(&adapter)?;
    let mut config = surface.get_default_config(&adapter, size.0.max(1), size.1.max(1)).context("no surface")?;
    config.format = config.format.remove_srgb_suffix();
    SurfacePainter::new(surface, config, device, adapter.get_info())
}
