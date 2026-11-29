use std::{collections::VecDeque, fs::File, io::Write, os::fd::AsFd};

use rgb::{ColorComponentMap, Rgba};
use rustix::fs::{MemfdFlags, memfd_create};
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

fn premultiply(colour: Rgba<u8>) -> Rgba<u8> {
    let a = u16::from(colour.a);

    colour.map_colors(|c| u8::try_from(u16::from(c) * a / 255).expect("at most u8::MAX"))
}

// replicate u8 across u32
fn widen_colour(colour: Rgba<u8>) -> Rgba<u32> {
    colour
        .map_colors(|x| u32::from(x) * 0x0101_0101)
        .map_alpha(|a| u32::from(a) * 0x0101_0101)
}

fn colour_buffer_new(
    backend: &Backend,
    shm: &WlShm,
    qh: &QueueHandle<Backend>,
    colour: Rgba<u8>,
) -> anyhow::Result<OwnedBuffer> {
    if let Some(manager) = backend.single_pixel_buffer_manager.as_ref() {
        let premultiplied = widen_colour(premultiply(colour));

        let buffer = manager.create_u32_rgba_buffer(
            premultiplied.r,
            premultiplied.g,
            premultiplied.b,
            premultiplied.a,
            qh,
            (),
        );

        return Ok(OwnedBuffer(buffer));
    }

    let premultiplied = premultiply(colour);

    let fd = memfd_create("leahwall-shm", MemfdFlags::CLOEXEC)?;
    let mut file = File::from(fd);
    // Argb8888 is a little-endian 0xAARRGGBB word
    file.write_all(
        &u32::from_be_bytes([
            premultiplied.a,
            premultiplied.r,
            premultiplied.g,
            premultiplied.b,
        ])
        .to_le_bytes(),
    )?;

    let pool = shm.create_pool(file.as_fd(), 4, qh, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();

    Ok(OwnedBuffer(buffer))
}

#[derive(Debug)]
pub struct OwnedBuffer(WlBuffer);

impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        self.0.destroy();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiEvent {
    Close,
    Resize,
}

#[derive(Debug)]
pub struct UiRoot {
    pub surface: WlSurface,
    pub viewport: WpViewport,
    pub tearing_control: Option<WpTearingControlV1>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct UiTree {
    pub buffer: OwnedBuffer,
    pub surface: WlSurface,
    pub subsurface: WlSubsurface,
}

#[derive(Debug)]
pub struct Ui {
    pub empty_region: WlRegion,

    pub root: UiRoot,
    #[allow(dead_code)]
    pub tree: UiTree,

    pub xdg_surface: XdgSurface,
    pub xdg_toplevel: XdgToplevel,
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

    pub background: OwnedBuffer,

    pub events: VecDeque<UiEvent>,
}

impl Ui {
    pub fn create_buffers(
        backend: &Backend,
        shm: &WlShm,
        qh: &QueueHandle<Backend>,
        bg_colour: Rgba<u8>,
    ) -> anyhow::Result<(OwnedBuffer, OwnedBuffer)> {
        let tree = colour_buffer_new(
            backend,
            shm,
            qh,
            Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
        )?;

        let background = colour_buffer_new(backend, shm, qh, bg_colour)?;

        Ok((tree, background))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        backend: &Backend,
        qh: &QueueHandle<Backend>,
        tree_buffer: OwnedBuffer,
        background: OwnedBuffer,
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
        tree_surface.attach(Some(&tree_buffer.0), 0, 0);
        tree_surface.set_input_region(Some(&empty_region));
        tree_surface.commit();

        let tree_subsurface =
            backend
                .subcompositor
                .get_subsurface(&tree_surface, &root_surface, qh, ());
        tree_subsurface.set_desync();

        let xdg_surface = backend.xdg_wm_base.get_xdg_surface(&root_surface, qh, ());
        let xdg_toplevel = xdg_surface.get_toplevel(qh, ());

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
            events: VecDeque::new(),
        }
    }

    pub fn show(&self) {
        debug_assert!(!self.mapped);

        self.root.surface.attach(None, 0, 0);
        self.root.surface.commit();
    }

    pub fn finish_show(&mut self) {
        self.root.surface.attach(Some(&self.background.0), 0, 0);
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

    fn on_toplevel_close(&mut self) {
        if !self.mapped {
            warn!("received spurious xdg_toplevel.close from remote compositor");
            return;
        }

        self.events.push_back(UiEvent::Close);
    }

    fn on_xdg_surface_configure(
        &mut self,
        xdg_surface: &XdgSurface,
        serial: u32,
    ) -> Option<UiEvent> {
        xdg_surface.set_window_geometry(0, 0, self.width, self.height);
        self.root.viewport.set_destination(self.width, self.height);

        xdg_surface.ack_configure(serial);

        let resized = std::mem::take(&mut self.resize);

        if resized {
            debug!(width = self.width, "ui.width");
            debug!(height = self.height, "ui.height");
        }

        self.root.surface.commit();

        resized.then_some(UiEvent::Resize)
    }
}

impl Drop for UiRoot {
    fn drop(&mut self) {
        if let Some(ref control) = self.tearing_control {
            control.destroy();
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        if let Some(d) = &self.xdg_decoration {
            d.destroy();
        }
        self.xdg_toplevel.destroy();
        self.xdg_surface.destroy();
    }
}

impl Dispatch<XdgSurface, ()> for Backend {
    fn event(
        state: &mut Self,
        xdg_surface: &XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(ui) = state.ui.as_mut() else { return };

        if let xdg_surface::Event::Configure { serial } = event {
            if let Some(event) = ui.on_xdg_surface_configure(xdg_surface, serial) {
                ui.events.push_back(event);
            }
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Backend {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(ui) = state.ui.as_mut() else { return };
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
