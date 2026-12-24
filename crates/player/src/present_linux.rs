//! The surface on Linux: a native surface of its own over the window,
//! covering the player's box (or, under Wayland, under the window's surface:
//! `set_under`), drawn by the compositor (compose.rs) through
//! wgpu: Vulkan, or under X11 OpenGL where there's no Vulkan adapter. Under Wayland
//! it's a subsurface of the window's surface; under X11, a child window of
//! the window's. Either way GTK and the page know nothing of it: drawing a
//! GtkGLArea in the window's widget tree instead put GTK 3 on drawing the
//! whole window through GL, and with a real compositor or GPU driver
//! (GNOME on Wayland; X11 on NVIDIA) the page then showed black.
//!
//! The surface takes no input (an empty input region), so clicks, the
//! pointer and the wheel go to the page under it. It's made on the main
//! thread when a box is first set (and the window is on screen), taken off
//! the screen while there's no box, and painted from any thread.
//!
//! It goes before the window does (`attach` drops it as the anchor is
//! unrealized), and for good before the program ends (`close`). The player's
//! thread paints each frame as it comes; when a quit while playing let the
//! window and the GPU driver be torn down under a paint, NVIDIA's driver
//! crashed in the swapchain's acquire. Paints, the drop and `close` all
//! hold the screen's lock, so once one of them has the surface gone, no
//! paint can still be in it.

use std::ffi::{CString, c_void};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use gtk::prelude::*;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle, XlibDisplayHandle, XlibWindowHandle,
};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry, wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use x11_dl::xlib;

use crate::compose::{self, SurfacePainter};
use crate::decode::Frame;
use crate::say::say;
use crate::{Overlay, Rect, View};

/// The surface in the app's window, to tell what to show.
#[derive(Clone)]
pub struct Screen {
    inner: Arc<Mutex<Inner>>,
    anchor: glib::SendWeakRef<gtk::Widget>,
}

struct Inner {
    rect: Option<Rect>,
    /// The page when it measured `rect`, if it said.
    measured_in: Option<View>,
    /// Where the surface is, in the window's surface; none without a box.
    placed: Option<Place>,
    /// Taken off the screen (`Inner::hide`): there's no box, or it would
    /// cover the whole window (`Inner::keep_window_clear`).
    hidden: bool,
    /// Nothing here could draw in the box when it was last placed, or since.
    refused: bool,
    /// Told of that (`Screen::on_refused`).
    told: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Under the window's surface, not over it (Wayland only).
    under: bool,
    frame: Option<Arc<Frame>>,
    overlay: Option<Arc<Overlay>>,
    /// The surface and its drawing, from the first box on, while the window
    /// is shown.
    drawn: Option<Drawn>,
    /// The surface's size in pixels.
    size: (u32, u32),
    /// Paints done, and the time they took in all (for measuring).
    painted: (u64, Duration),
    /// Closed for good (`Screen::close`): nothing is made or painted again.
    closed: bool,
}

impl Screen {
    /// A surface over `anchor`, a widget in a window: the box it's set to is in
    /// the anchor's coordinates (for the app, the page's view). Call on the
    /// main thread. Nothing shows until a box is set.
    pub fn attach(anchor: &gtk::Widget) -> Screen {
        let inner = Inner {
            rect: None,
            measured_in: None,
            placed: None,
            hidden: false,
            refused: false,
            told: None,
            under: false,
            frame: None,
            overlay: None,
            drawn: None,
            size: (1, 1),
            painted: Default::default(),
            closed: false,
        };
        let screen = Screen { inner: Arc::new(Mutex::new(inner)), anchor: glib::SendWeakRef::from(anchor.downgrade()) };
        // A box set before the window was on screen is placed once it is.
        let again = screen.clone();
        anchor.connect_map(move |_| {
            // The window has its surface once this is over.
            let again = again.clone();
            glib::idle_add_local_once(move || again.place_soon());
        });
        // The page's view resized (the window did): placed again, so a box
        // left out for the size the view had (`Inner::place`) goes in once
        // the view has it, and a surface left over the whole window goes.
        let resized = screen.clone();
        anchor.connect_size_allocate(move |anchor, _| {
            resized.inner.lock().unwrap().place_or_say(anchor);
        });
        // The surface is a child of the window's: it goes, under the lock,
        // before the window's does (the window closed), so a paint from the
        // player's thread never draws into a surface whose parent is gone.
        // Mapped again, it's made again.
        let gone = screen.clone();
        anchor.connect_unrealize(move |_| {
            gone.inner.lock().unwrap().drawn = None;
        });
        // Under Wayland GDK's hidden window loses its surface too.
        let gone = screen.clone();
        anchor.connect_unmap(move |_| {
            gone.inner.lock().unwrap().drawn = None;
        });
        screen
    }

    /// Shows the picture in `rect` (in the anchor's coordinates), from any
    /// thread: the surface goes to that box, or goes away with none.
    pub fn set(&self, rect: Option<Rect>) {
        self.set_measured(rect, None);
    }

    /// As `set`, for a box in the page's own pixels, which it measured when it
    /// was as `view` says: a box measured at another size than the page's view
    /// has now is left out (`Inner::place`).
    pub fn set_measured(&self, rect: Option<Rect>, view: Option<View>) {
        {
            let mut inner = self.inner.lock().unwrap();
            inner.rect = rect;
            inner.measured_in = view;
        }
        self.place_soon();
    }

    /// Puts the surface where the box is, on the main thread.
    fn place_soon(&self) {
        let (inner, anchor) = (self.inner.clone(), self.anchor.clone());
        glib::MainContext::default().invoke(move || {
            let Some(anchor) = anchor.upgrade() else { return };
            inner.lock().unwrap().place_or_say(&anchor);
        });
    }

    /// Whether the picture can show in the box it was last set to: not where
    /// there's nothing to draw it with (`painter`). Set on the main thread, a
    /// box is placed by the time `set` returns.
    pub fn draws(&self) -> bool {
        !self.inner.lock().unwrap().refused
    }

    /// `told` is called, on the main thread, each time the picture turns out
    /// not to show in its box: as it's placed, or once the GPU is gone.
    pub fn on_refused(&self, told: impl Fn() + Send + Sync + 'static) {
        self.inner.lock().unwrap().told = Some(Arc::new(told));
    }

    /// Puts the picture under the window's surface (true) or over it (false,
    /// as it starts), from any thread. Under, it shows only where the window
    /// and page are clear: what's in the page over the box (a site's player)
    /// stays on top. Only under Wayland (`can_go_under`); X11 stays over.
    pub fn set_under(&self, under: bool) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.under == under {
                return;
            }
            inner.under = under;
        }
        self.place_soon();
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
    pub fn painted(&self) -> (u64, Duration) {
        self.inner.lock().unwrap().painted
    }

    /// Takes the surface away for good, from any thread, once a paint under
    /// way has finished; nothing is drawn after. Call before the program
    /// ends while the player may still be painting: its thread isn't
    /// stopped, and the GPU driver's teardown at exit with a paint in it
    /// crashed (NVIDIA's).
    pub fn close(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.closed = true;
        inner.drawn = None;
    }
}

/// Whether the picture can go under the window's surface: under Wayland,
/// but not with NVIDIA's own driver loaded. There (GNOME 48, driver 615) the
/// window doesn't come out see-through: drawn through the GPU it's opaque,
/// and drawn without it (WebKit's DMABuf renderer off, or GDK_GL=disable)
/// it isn't drawn whole. VODSCRIBE_PICTURE_UNDER=1 or 0 says otherwise.
/// Call on the main thread.
pub(crate) fn can_go_under() -> bool {
    use gtk::glib::prelude::ObjectExt;
    let wayland = gtk::gdk::Display::default().is_some_and(|d| d.type_().name() == "GdkWaylandDisplay");
    match std::env::var("VODSCRIBE_PICTURE_UNDER").as_deref() {
        Ok("1") => wayland,
        Ok("0") => false,
        _ => wayland && !std::path::Path::new("/sys/module/nvidia_drm").exists(),
    }
}

impl Inner {
    /// As `place`, and says what's wrong if it can't.
    fn place_or_say(&mut self, anchor: &gtk::Widget) {
        self.refused = false;
        if let Err(e) = self.place(anchor) {
            say(format!("The player's screen: {e:#}"));
            self.refuse();
        }
    }

    /// Nothing shows in the box, till a surface made anew as it's next placed.
    fn refuse(&mut self) {
        self.drawn = None;
        self.refused = true;
        if let Some(told) = self.told.clone() {
            glib::idle_add_once(move || told());
        }
    }

    /// Puts the surface where the box is (on the main thread).
    fn place(&mut self, anchor: &gtk::Widget) -> Result<()> {
        let Some(rect) = self.rect.filter(|r| r.width >= 1.0 && r.height >= 1.0 && !self.closed) else {
            // Kept for the next box, off the screen: making one takes a GPU's
            // driver up to half a second, with the window standing still, and
            // the box goes and comes back with each dialog over it.
            self.placed = None;
            self.hide(true);
            return Ok(());
        };
        if !anchor.is_mapped() {
            // Placed when it's mapped (`attach`).
            self.drawn = None;
            return Ok(());
        }
        let toplevel = anchor.toplevel().context("the anchor isn't in a window")?;
        // A box the page measured at a size its view no longer has: going
        // full screen, GTK first gives the window a passing size larger than
        // the screen, and the page's box for it is larger than the screen
        // too; leaving it, the box for full screen is larger than the window.
        // Such a box is left out, and the surface stays where it was till the
        // page's box for its view's size comes, unless it covers the whole
        // window there (`keep_window_clear`).
        let size = (anchor.allocated_width() as f64, anchor.allocated_height() as f64);
        let scale = toplevel.scale_factor().max(1);
        let Some(zoom) = self.measured_in.map_or(Some(1.0), |page| page.zoom(size, scale as f64)) else {
            self.keep_window_clear(&toplevel);
            return Ok(());
        };
        let window = toplevel.window().context("the window isn't realized")?;
        // The box in the window's surface: GTK's widget coordinates in a
        // toplevel are its surface's (decorations and shadow included).
        let at = anchor.translate_coordinates(&toplevel, 0, 0).context("the anchor isn't in its window")?;
        let mut place = Place::of(rect, zoom, at, scale);
        let kept = self.drawn.is_some();
        match self.drawn.as_mut() {
            Some(drawn) => drawn.native.place(place),
            None => {
                self.drawn = Some(Drawn::new(&window, place)?);
                self.hidden = false;
            }
        }
        // Where that's more pixels than the GPU draws, the surface has fewer
        // to each of the page's, and the system scales it up. X11 doesn't:
        // there the picture is as large as the GPU draws it.
        if let Some(Drawn { painter, native: Native::Wayland(w) }) = &mut self.drawn {
            place.scale = compose::scale_within((place.width, place.height), scale, painter.largest());
            w.place(place);
        }
        self.placed = Some(place);
        self.keep_window_clear(&toplevel);
        if let Some(Native::Wayland(w)) = self.drawn.as_ref().map(|d| &d.native) {
            w.stack(self.under);
        }
        if matches!(self.drawn.as_ref().map(|d| &d.native), Some(Native::Wayland(_))) {
            // A subsurface's position takes effect when its parent commits.
            toplevel.queue_draw();
        }
        self.size = ((place.width * place.scale) as u32, (place.height * place.scale) as u32);
        match self.draw() {
            // Made before the GPU was lost, as its driver restarting does:
            // once more with one made now.
            Err(e) if kept => {
                say(format!("The player's screen is made anew: {e:#}"));
                self.place(anchor)
            }
            drew => drew,
        }
    }

    /// Under Wayland, takes the surface off the screen while it would cover
    /// the whole window, and lets it back once it doesn't. GNOME sends no
    /// frame callbacks to a window a surface covers whole, so the page would
    /// draw nothing more and never send the box that moves the surface: the
    /// picture stayed over the screen, cropped, without the controls, or
    /// filled the window when full screen was left.
    fn keep_window_clear(&mut self, toplevel: &gtk::Widget) {
        // Nowhere, it's off the screen already.
        let Some(p) = self.placed else { return };
        let (width, height) = (toplevel.allocated_width(), toplevel.allocated_height());
        let covers = matches!(self.drawn, Some(Drawn { native: Native::Wayland(_), .. }))
            && p.x <= 0
            && p.y <= 0
            && p.x + p.width >= width
            && p.y + p.height >= height;
        self.hide(covers);
    }

    /// Takes the surface off the screen, or lets it back there with its next
    /// paint. Off the screen, nothing is painted on it.
    fn hide(&mut self, hidden: bool) {
        if let Some(drawn) = &self.drawn
            && hidden != self.hidden
        {
            if hidden { drawn.native.hide() } else { drawn.native.show() }
        }
        self.hidden = hidden;
    }

    /// Draws what's to show now.
    fn paint(&mut self) {
        if let Err(e) = self.draw() {
            say(format!("The player's screen couldn't draw: {e:#}"));
            self.refuse();
        }
    }

    /// As `paint`; an error if the GPU can't any more, with the surface gone.
    fn draw(&mut self) -> Result<()> {
        if self.hidden {
            return Ok(());
        }
        let Some(drawn) = self.drawn.as_mut() else { return Ok(()) };
        let began = std::time::Instant::now();
        // Device pixels to the page's CSS pixels.
        let scale = self.placed.map_or(1.0, |p| p.scale as f64 * p.zoom);
        let overlay = self.overlay.as_deref().map(|o| (o, scale));
        let drew = drawn.paint(self.size, self.frame.as_deref(), overlay);
        if let Err(e) = drew {
            if let Some(drawn) = self.drawn.take() {
                drawn.abandon();
            }
            return Err(e);
        }
        self.painted.0 += 1;
        self.painted.1 += began.elapsed();
        Ok(())
    }
}

/// Where the surface goes in its window's surface, in logical pixels, and
/// the window's scale.
#[derive(Clone, Copy, Debug)]
struct Place {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: i32,
    /// Logical pixels to each of the page's (`View::zoom`).
    zoom: f64,
}

impl Place {
    /// The page's box `rect`, in a view that starts at `anchor`.
    fn of(rect: Rect, zoom: f64, anchor: (i32, i32), scale: i32) -> Place {
        let (x, y, width, height) = rect.pixels(zoom);
        Place { x: anchor.0 + x, y: anchor.1 + y, width, height, scale, zoom }
    }
}

/// The native surface and the drawing on it. The drawing goes first: its
/// wgpu surface is made on the native one.
struct Drawn {
    painter: SurfacePainter,
    native: Native,
}

// SAFETY: the raw handles in it are used only under the screen's lock, by
// one thread at a time.
unsafe impl Send for Drawn {}

impl Drawn {
    /// A surface over `window`'s (a GTK toplevel), at `place`.
    fn new(window: &gtk::gdk::Window, place: Place) -> Result<Drawn> {
        let native = match window.display().type_().name() {
            "GdkWaylandDisplay" => Native::Wayland(Box::new(Wayland::new(window, place)?)),
            "GdkX11Display" => Native::X11(Box::new(X11::new(window, place)?)),
            other => bail!("no surface for {other}"),
        };
        let size = ((place.width * place.scale).max(1) as u32, (place.height * place.scale).max(1) as u32);
        let painter = painter(&native, size)?;
        Ok(Drawn { painter, native })
    }

    /// Off the screen and never freed, once its GPU is lost: wgpu panics,
    /// which ends the program, if the surface goes while a picture drawn for
    /// it isn't shown, and with the GPU gone none is.
    fn abandon(self) {
        self.native.hide();
        std::mem::forget(self);
    }

    fn paint(&mut self, size: (u32, u32), frame: Option<&Frame>, overlay: Option<(&Overlay, f64)>) -> Result<()> {
        self.painter.paint(size, frame, overlay)?;
        if let Native::Wayland(w) = &mut self.native {
            // Our queue only gets the surface's own news (outputs it enters).
            let _ = w.queue.dispatch_pending(&mut Ignore);
        }
        Ok(())
    }
}

/// The display the native surface is on, for a wgpu instance to use.
#[derive(Debug)]
struct Display(RawDisplayHandle);

// SAFETY: the handle points at GTK's display connection (an X11 `Display`
// or a `wl_display`), which lasts as long as the app; wgpu only reads it.
unsafe impl Send for Display {}
unsafe impl Sync for Display {}

impl raw_window_handle::HasDisplayHandle for Display {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: as above: valid for as long as anything here can borrow it.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.0) })
    }
}

/// The compositor drawing into a wgpu surface on the native one.
fn painter(native: &Native, size: (u32, u32)) -> Result<SurfacePainter> {
    let (display, window) = native.handles()?;
    // Vulkan where there's an adapter for it (a GPU's driver, or Mesa's
    // lavapipe), else OpenGL. Not under Wayland: OpenGL there waits, as it
    // shows a frame, for the compositor to ask for one, which GNOME doesn't
    // while the window hasn't been drawn since the surface was made or can't
    // be seen, so the window's own thread could wait for itself. And it's
    // on the EGL display GTK draws with, which wgpu ends with its last
    // instance: the window was never drawn again. The page draws the picture
    // then (`Screen::draws`).
    let mut last = None;
    let all: &[wgpu::Backends] = match native {
        Native::Wayland(_) => &[wgpu::Backends::VULKAN],
        Native::X11(_) => &[wgpu::Backends::VULKAN, wgpu::Backends::GL],
    };
    for &backends in all {
        // The instance on the surface's own display: OpenGL's (EGL's)
        // display is chosen when the instance is made, and without it
        // no GL adapter suits an X11 window ("gl not compatible with
        // provided surface"), so with no Vulkan the picture stayed black.
        let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(Display(display)));
        desc.backends = backends;
        let instance = wgpu::Instance::new(desc);
        let target =
            wgpu::SurfaceTargetUnsafe::RawHandle { raw_display_handle: Some(display), raw_window_handle: window };
        // SAFETY: the native surface outlives this one (`Drawn` drops the painter first).
        let surface = match unsafe { instance.create_surface_unsafe(target) } {
            Ok(surface) => surface,
            Err(e) => {
                last = Some(anyhow::Error::from(e));
                continue;
            }
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }));
        let adapter = match adapter {
            Ok(adapter) => adapter,
            Err(e) => {
                last = Some(e.into());
                continue;
            }
        };
        let (device, queue) = match compose::open_device(&adapter) {
            Ok(opened) => opened,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        let caps = surface.get_capabilities(&adapter);
        let Some(mut config) = surface.get_default_config(&adapter, size.0, size.1) else {
            last = Some(anyhow::anyhow!("no surface format"));
            continue;
        };
        config.format = config.format.remove_srgb_suffix();
        // Each frame shown as it comes, never waiting for the screen: a
        // hidden subsurface's would otherwise wait for good under Wayland.
        config.present_mode = [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
            .into_iter()
            .find(|m| caps.present_modes.contains(m))
            .unwrap_or(wgpu::PresentMode::Fifo);
        config.alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };
        match SurfacePainter::new(surface, config, (device, queue), adapter.get_info()) {
            Ok(painter) => return Ok(painter),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no GPU adapter"))).context("the screen's GPU")
}

enum Native {
    Wayland(Box<Wayland>),
    X11(Box<X11>),
}

impl Native {
    /// Its display and window, for wgpu.
    fn handles(&self) -> Result<(RawDisplayHandle, RawWindowHandle)> {
        Ok(match self {
            Native::Wayland(w) => (
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                    NonNull::new(w.display as *mut c_void).context("no Wayland display")?,
                )),
                RawWindowHandle::Wayland(WaylandWindowHandle::new(
                    NonNull::new(w.surface.id().as_ptr() as *mut c_void).context("no Wayland surface")?,
                )),
            ),
            Native::X11(x) => (
                RawDisplayHandle::Xlib(XlibDisplayHandle::new(NonNull::new(x.display as *mut c_void), x.screen)),
                RawWindowHandle::Xlib(XlibWindowHandle::new(x.window)),
            ),
        })
    }

    fn place(&mut self, place: Place) {
        match self {
            Native::Wayland(w) => w.place(place),
            Native::X11(x) => x.place(place),
        }
    }

    /// Off the screen.
    fn hide(&self) {
        match self {
            Native::Wayland(w) => w.hide(),
            Native::X11(x) => x.map(false),
        }
    }

    /// Back on it.
    fn show(&self) {
        match self {
            // The next frame drawn on it shows it.
            Native::Wayland(_) => {}
            Native::X11(x) => x.map(true),
        }
    }
}

/// Wayland's events for our objects, which nothing here needs.
struct Ignore;

delegate_noop!(Ignore: WlCompositor);
delegate_noop!(Ignore: WlSubcompositor);
delegate_noop!(Ignore: WlRegion);
delegate_noop!(Ignore: WlSubsurface);
delegate_noop!(Ignore: ignore WlSurface);

impl Dispatch<WlRegistry, GlobalListContents> for Ignore {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// A subsurface of the window's surface, on GTK's own connection (a
/// subsurface must be on its parent's), with its own event queue.
struct Wayland {
    display: *mut wayland_sys::client::wl_display,
    conn: Connection,
    queue: EventQueue<Ignore>,
    surface: WlSurface,
    subsurface: WlSubsurface,
    /// The window's surface, which it's a subsurface of.
    parent: WlSurface,
}

impl Wayland {
    fn new(window: &gtk::gdk::Window, place: Place) -> Result<Wayland> {
        use gtk::glib::translate::ToGlibPtr;
        let gdk_display: *mut gtk::gdk::ffi::GdkDisplay = window.display().to_glib_none().0;
        let gdk_window: *mut gtk::gdk::ffi::GdkWindow = window.to_glib_none().0;
        // SAFETY: a Wayland display and window of GTK's (checked by the caller).
        let (display, parent) = unsafe {
            (
                gdk_wayland_sys::gdk_wayland_display_get_wl_display(gdk_display as *mut _)
                    as *mut wayland_sys::client::wl_display,
                gdk_wayland_sys::gdk_wayland_window_get_wl_surface(gdk_window as *mut _)
                    as *mut wayland_sys::client::wl_proxy,
            )
        };
        if display.is_null() || parent.is_null() {
            bail!("the window has no Wayland surface yet");
        }
        // SAFETY: GTK's display, alive as long as the program; the backend
        // makes its own event queue on it and doesn't close it.
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display) });
        let (globals, queue) = registry_queue_init::<Ignore>(&conn).context("Wayland's globals")?;
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=4, ()).context("wl_compositor")?;
        let subcompositor: WlSubcompositor = globals.bind(&qh, 1..=1, ()).context("wl_subcompositor")?;
        // SAFETY: GTK's surface for the window, alive while it's shown.
        let parent = WlSurface::from_id(&conn, unsafe { ObjectId::from_ptr(WlSurface::interface(), parent) }?)?;
        let surface = compositor.create_surface(&qh, ());
        let subsurface = subcompositor.get_subsurface(&surface, &parent, &qh, ());
        // Frames go up as they're drawn, not when GTK next draws the window.
        subsurface.set_desync();
        let nothing = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        let mut wayland = Wayland { display, conn, queue, surface, subsurface, parent };
        wayland.place(place);
        Ok(wayland)
    }

    /// Off the screen till the next frame is drawn on it (which shows it):
    /// no buffer, so it covers nothing.
    fn hide(&self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        let _ = self.conn.flush();
    }

    /// Over the window's surface, or under it (where the window and the page
    /// are clear). Takes effect as the window's surface next commits.
    fn stack(&self, under: bool) {
        if under {
            self.subsurface.place_below(&self.parent);
        } else {
            self.subsurface.place_above(&self.parent);
        }
        let _ = self.conn.flush();
    }

    fn place(&mut self, place: Place) {
        // Its size is its buffers', which wgpu makes the box's in device pixels.
        self.subsurface.set_position(place.x, place.y);
        self.surface.set_buffer_scale(place.scale);
        let _ = self.conn.flush();
    }
}

impl Drop for Wayland {
    fn drop(&mut self) {
        // After wgpu's surface on it (`Drawn` drops the painter first).
        self.subsurface.destroy();
        self.surface.destroy();
        let _ = self.conn.flush();
    }
}

/// A child window of the window's, on a connection of our own (so it's
/// used from any thread without GTK's).
struct X11 {
    xlib: xlib::Xlib,
    display: *mut xlib::Display,
    screen: i32,
    window: xlib::Window,
    colormap: xlib::Colormap,
}

impl X11 {
    fn new(window: &gtk::gdk::Window, place: Place) -> Result<X11> {
        use gtk::glib::translate::ToGlibPtr;
        let xlib = xlib::Xlib::open().context("libX11")?;
        let xfixes = x11_dl::xfixes::Xlib::open().context("libXfixes")?;
        let gdk_window: *mut gtk::gdk::ffi::GdkWindow = window.to_glib_none().0;
        // SAFETY: an X11 window of GTK's (checked by the caller).
        let parent = unsafe { gdk_x11_sys::gdk_x11_window_get_xid(gdk_window as *mut _) };
        let name = CString::new(window.display().name().as_str())?;
        // SAFETY: plain Xlib calls on our own connection, checked as they go.
        unsafe {
            let display = (xlib.XOpenDisplay)(name.as_ptr());
            if display.is_null() {
                bail!("can't connect to X display {name:?}");
            }
            let screen = (xlib.XDefaultScreen)(display);
            let mut x11 = X11 { xlib, display, screen, window: 0, colormap: 0 };
            // The screen's own opaque visual (GTK's window may have an RGBA one).
            let (visual, depth) =
                ((x11.xlib.XDefaultVisual)(display, screen), (x11.xlib.XDefaultDepth)(display, screen));
            x11.colormap = (x11.xlib.XCreateColormap)(display, parent, visual, xlib::AllocNone);
            let mut attributes: xlib::XSetWindowAttributes = std::mem::zeroed();
            attributes.colormap = x11.colormap;
            attributes.background_pixmap = 0;
            attributes.border_pixel = 0;
            x11.window = (x11.xlib.XCreateWindow)(
                display,
                parent,
                place.x * place.scale,
                place.y * place.scale,
                (place.width * place.scale).max(1) as u32,
                (place.height * place.scale).max(1) as u32,
                0,
                depth,
                xlib::InputOutput as u32,
                visual,
                xlib::CWColormap | xlib::CWBackPixmap | xlib::CWBorderPixel,
                &mut attributes,
            );
            if x11.window == 0 {
                bail!("no child window");
            }
            // No input: the pointer goes to the window under it, the page's.
            const SHAPE_INPUT: i32 = 2;
            let nothing = (xfixes.XFixesCreateRegion)(display, std::ptr::null_mut(), 0);
            (xfixes.XFixesSetWindowShapeRegion)(display, x11.window, SHAPE_INPUT, 0, 0, nothing);
            (xfixes.XFixesDestroyRegion)(display, nothing);
            (x11.xlib.XMapWindow)(display, x11.window);
            (x11.xlib.XSync)(display, 0);
            Ok(x11)
        }
    }

    fn place(&mut self, place: Place) {
        // SAFETY: our window, on our connection.
        unsafe {
            (self.xlib.XMoveResizeWindow)(
                self.display,
                self.window,
                place.x * place.scale,
                place.y * place.scale,
                (place.width * place.scale).max(1) as u32,
                (place.height * place.scale).max(1) as u32,
            );
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Puts it on the screen, or takes it off.
    fn map(&self, on: bool) {
        // SAFETY: our window, on our connection.
        unsafe {
            if on {
                (self.xlib.XMapWindow)(self.display, self.window);
            } else {
                (self.xlib.XUnmapWindow)(self.display, self.window);
            }
            (self.xlib.XFlush)(self.display);
        }
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        // SAFETY: ours, made in `new`; wgpu's surface on the window goes
        // first (`Drawn` drops the painter before this).
        unsafe {
            if self.window != 0 {
                (self.xlib.XDestroyWindow)(self.display, self.window);
            }
            if self.colormap != 0 {
                (self.xlib.XFreeColormap)(self.display, self.colormap);
            }
            (self.xlib.XCloseDisplay)(self.display);
        }
    }
}
