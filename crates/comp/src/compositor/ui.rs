use std::{
    ffi::c_void,
    ops::{Deref, DerefMut},
    os::fd::{AsFd, OwnedFd},
    ptr, slice,
    sync::{Arc, Mutex, Weak},
};

use anyhow::Context;
use calloop::channel::Sender;
use rustix::{
    fs::{MemfdFlags, ftruncate, memfd_create},
    mm::{MapFlags, ProtFlags, mmap, munmap},
};
use tracing::{debug, warn};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    protocol::{
        wl_buffer::WlBuffer,
        wl_region::WlRegion,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    wp::{
        tearing_control::v1::client::wp_tearing_control_v1::{self, WpTearingControlV1},
        viewporter::client::wp_viewport::WpViewport,
    },
    xdg::{
        decoration::zv1::client::zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
        shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::{self, XdgToplevel},
        },
    },
};

use crate::compositor::backend::Backend;

const DEFAULT_WIDTH: i32 = 640;
const DEFAULT_HEIGHT: i32 = 480;

const DEFAULT_BACKGROUND: [u8; 4] = [223, 20, 219, 255];

fn colour_mult(colour: u8) -> u32 {
    u32::try_from((u64::from(colour) * u64::from(u32::MAX)) / u64::from(u8::MAX))
        .expect("at most u32::MAX by construction")
}

fn colour_blend(colour: u8, alpha: u8) -> u32 {
    let blended = (u32::from(colour) * u32::from(alpha)) / u32::from(u8::MAX);
    colour_mult(u8::try_from(blended).expect("at most u8::MAX by construction"))
}

fn premultiply(channel: u8, alpha: u8) -> u8 {
    u8::try_from((u32::from(channel) * u32::from(alpha)) / u32::from(u8::MAX))
        .expect("at most u8::MAX by construction")
}

#[derive(Debug)]
pub struct BgBuffer {
    #[allow(dead_code)]
    fd: Option<OwnedFd>,
    buffer: WlBuffer,
}

struct ShmMap {
    ptr: *mut c_void,
    len: usize,
}

impl Deref for ShmMap {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
}

impl DerefMut for ShmMap {
    fn deref_mut(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.ptr.cast(), self.len) }
    }
}

impl Drop for ShmMap {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.ptr, self.len) };
    }
}

fn bg_buffer_alloc(size: usize) -> anyhow::Result<(OwnedFd, ShmMap)> {
    let fd = memfd_create("leahwall-shm", MemfdFlags::CLOEXEC)
        .context("failed to create memfd for background buffer")?;
    ftruncate(&fd, size as u64).context("failed to truncate memfd for background buffer")?;

    let ptr = unsafe {
        mmap(
            ptr::null_mut(),
            size,
            ProtFlags::WRITE,
            MapFlags::SHARED,
            &fd,
            0,
        )
    }
    .context("failed to mmap memfd for background buffer")?;

    Ok((fd, ShmMap { ptr, len: size }))
}

fn bg_buffer_create(
    shm: &WlShm,
    qh: &QueueHandle<Backend>,
    fd: &OwnedFd,
    width: i32,
    height: i32,
) -> WlBuffer {
    let size = width
        .checked_mul(height)
        .and_then(|size| size.checked_mul(4))
        .expect("buffer size fits in an i32");

    let pool = shm.create_pool(fd.as_fd(), size, qh, ());

    pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wl_shm::Format::Argb8888,
        qh,
        (),
    )
}

fn colour_buffer_new(
    backend: &Backend,
    qh: &QueueHandle<Backend>,
    colour: [u8; 4],
) -> anyhow::Result<BgBuffer> {
    if let Some(manager) = backend.single_pixel_buffer_manager.as_ref() {
        let buffer = manager.create_u32_rgba_buffer(
            colour_blend(colour[0], colour[3]),
            colour_blend(colour[1], colour[3]),
            colour_blend(colour[2], colour[3]),
            colour_mult(colour[3]),
            qh,
            (),
        );

        return Ok(BgBuffer { fd: None, buffer });
    }

    let (fd, mut buf) = bg_buffer_alloc(4)?;

    buf[0] = premultiply(colour[2], colour[3]);
    buf[1] = premultiply(colour[1], colour[3]);
    buf[2] = premultiply(colour[0], colour[3]);
    buf[3] = colour[3];

    drop(buf);

    let buffer = bg_buffer_create(&backend.shm, qh, &fd, 1, 1);
    Ok(BgBuffer {
        fd: Some(fd),
        buffer,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    Close,
    Resize,
}

pub type WeakUi = Weak<Mutex<Ui>>;
pub type SharedUi = Arc<Mutex<Ui>>;

#[derive(Debug)]
pub struct UiRoot {
    pub surface: WlSurface,
    pub viewport: WpViewport,
    #[allow(dead_code)]
    pub tearing_control: Option<WpTearingControlV1>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct UiTree {
    pub buffer: BgBuffer,
    pub surface: WlSurface,
    pub subsurface: WlSubsurface,
}

#[derive(Debug)]
pub struct Ui {
    #[allow(dead_code)]
    pub empty_region: WlRegion,

    pub root: UiRoot,
    #[allow(dead_code)]
    pub tree: UiTree,

    #[allow(dead_code)]
    pub xdg_surface: XdgSurface,
    pub xdg_toplevel: XdgToplevel,
    #[allow(dead_code)]
    pub xdg_decoration: Option<ZxdgToplevelDecorationV1>,

    pub width: i32,
    pub height: i32,
    pub render_width: i32,
    pub render_height: i32,
    pub fullscreen_width: i32,
    pub fullscreen_height: i32,

    pub mapped: bool,
    pub resize: bool,
    pub fullscreen: bool,

    pub background: BgBuffer,

    pub events: Sender<UiEvent>,
}

impl Ui {
    pub fn create_buffers(
        backend: &Backend,
        qh: &QueueHandle<Backend>,
        bg_colour: [u8; 4],
    ) -> anyhow::Result<(BgBuffer, BgBuffer)> {
        let tree = colour_buffer_new(backend, qh, [0, 0, 0, 0])?;

        let background = colour_buffer_new(backend, qh, bg_colour)?;

        Ok((tree, background))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        backend: &Backend,
        qh: &QueueHandle<Backend>,
        weak: &WeakUi,
        tree_buffer: BgBuffer,
        background: BgBuffer,
        events: Sender<UiEvent>,
    ) -> Self {
        let empty_region = backend.compositor.create_region(qh, ());

        let root_surface = backend.compositor.create_surface(qh, ());
        let root_viewport = backend.viewporter.get_viewport(&root_surface, qh, ());

        let root_tearing_control = backend.tearing_control.as_ref().map(|manager| {
            let tearing_control = manager.get_tearing_control(&root_surface, qh, ());
            tearing_control.set_presentation_hint(wp_tearing_control_v1::PresentationHint::Vsync);
            tearing_control
        });

        let tree_surface = backend.compositor.create_surface(qh, ());
        tree_surface.attach(Some(&tree_buffer.buffer), 0, 0);
        tree_surface.set_input_region(Some(&empty_region));
        tree_surface.commit();

        let tree_subsurface =
            backend
                .subcompositor
                .get_subsurface(&tree_surface, &root_surface, qh, ());
        tree_subsurface.set_desync();

        let xdg_surface = backend
            .xdg_wm_base
            .get_xdg_surface(&root_surface, qh, weak.clone());
        let xdg_toplevel = xdg_surface.get_toplevel(qh, weak.clone());

        xdg_toplevel.set_title("leahwall".to_owned());
        xdg_toplevel.set_app_id("leahwall".to_owned());

        let xdg_decoration = backend.xdg_decoration_manager.as_ref().map(|manager| {
            let decoration = manager.get_toplevel_decoration(&xdg_toplevel, qh, ());
            decoration.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            decoration
        });

        Self {
            empty_region,
            root: UiRoot {
                surface: root_surface,
                viewport: root_viewport,
                tearing_control: root_tearing_control,
            },
            tree: UiTree {
                buffer: tree_buffer,
                surface: tree_surface,
                subsurface: tree_subsurface,
            },
            xdg_surface,
            xdg_toplevel,
            xdg_decoration,
            width: 0,
            height: 0,
            render_width: 0,
            render_height: 0,
            fullscreen_width: 0,
            fullscreen_height: 0,
            mapped: false,
            resize: false,
            fullscreen: false,
            background,
            events,
        }
    }

    pub fn show(&self) {
        debug_assert!(!self.mapped);

        self.root.surface.attach(None, 0, 0);
        self.root.surface.commit();
    }

    pub fn finish_show(&mut self) {
        self.root
            .surface
            .attach(Some(&self.background.buffer), 0, 0);
        self.root.surface.commit();

        self.mapped = true;
    }

    #[allow(dead_code)]
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.fullscreen == fullscreen {
            return;
        }

        if fullscreen {
            self.xdg_toplevel.set_fullscreen(None);
        } else {
            self.xdg_toplevel.unset_fullscreen();
        }

        self.fullscreen = fullscreen;
        debug!(fullscreen = self.fullscreen, "ui.fullscreen");
    }

    fn on_toplevel_configure(&mut self, width: i32, height: i32, states: &[u8]) {
        if width > 0 {
            self.width = width;
        } else if self.width == 0 {
            self.width = DEFAULT_WIDTH;
        }

        if height > 0 {
            self.height = height;
        } else if self.height == 0 {
            self.height = DEFAULT_HEIGHT;
        }

        self.resize = true;

        let fullscreen = states
            .as_chunks::<4>()
            .0
            .iter()
            .any(|state| u32::from_ne_bytes(*state) == xdg_toplevel::State::Fullscreen as u32);
        self.fullscreen = fullscreen;

        if fullscreen && self.fullscreen_width > 0 && self.fullscreen_height > 0 {
            self.render_width = self.fullscreen_width;
            self.render_height = self.fullscreen_height;
        } else {
            self.render_width = self.width;
            self.render_height = self.height;
        }

        debug!(fullscreen = self.fullscreen, "ui.fullscreen");
    }

    fn on_toplevel_close(&self) {
        if !self.mapped {
            warn!("received spurious xdg_toplevel.close from remote compositor");
            return;
        }

        let _ = self.events.send(UiEvent::Close);
    }

    fn on_xdg_surface_configure(&mut self, xdg_surface: &XdgSurface, serial: u32) {
        xdg_surface.set_window_geometry(0, 0, self.width, self.height);
        self.root.viewport.set_destination(self.width, self.height);

        xdg_surface.ack_configure(serial);

        if self.resize {
            let _ = self.events.send(UiEvent::Resize);
            self.resize = false;

            debug!(width = self.width, "ui.width");
            debug!(height = self.height, "ui.height");
        }

        self.root.surface.commit();
    }
}

impl Dispatch<XdgSurface, WeakUi> for Backend {
    fn event(
        _: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        ui: &WeakUi,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(ui) = ui.upgrade() else { return };
        let mut ui = ui.lock().expect("ui mutex poisoned");

        if let xdg_surface::Event::Configure { serial } = event {
            ui.on_xdg_surface_configure(xdg_surface, serial);
        }
    }
}

impl Dispatch<XdgToplevel, WeakUi> for Backend {
    fn event(
        _: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        ui: &WeakUi,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(ui) = ui.upgrade() else { return };
        let mut ui = ui.lock().expect("ui mutex poisoned");

        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => ui.on_toplevel_configure(width, height, &states),
            xdg_toplevel::Event::Close => ui.on_toplevel_close(),
            _ => {}
        }
    }
}

delegate_noop!(Backend: ignore WlSurface);
delegate_noop!(Backend: ignore WlBuffer);
delegate_noop!(Backend: ignore WpTearingControlV1);
delegate_noop!(Backend: ignore ZxdgToplevelDecorationV1);

delegate_noop!(Backend: WlRegion);
delegate_noop!(Backend: WlSubsurface);
delegate_noop!(Backend: WlShmPool);
delegate_noop!(Backend: WpViewport);
