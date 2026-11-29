use std::{collections::VecDeque, fs::File, io::Write, os::fd::AsFd};

use rgb::{ColorComponentMap, Rgba};
use rustix::fs::{MemfdFlags, memfd_create};
use tracing::warn;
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

#[derive(Debug, Eq, PartialEq, Clone, Default, Copy)]
pub struct Size {
    width: i32 = 640,
    height: i32 = 480,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Phase {
    /// Surfaces created
    Created,
    /// bufferless commit sent, waiting for the first configure
    Showing,
    /// window is visible
    Mapped { size: Size },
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

    // last acked size
    pub pending: Option<Size>,

    pub phase: Phase,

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
            phase: Phase::Created,
            pending: None,
            background,
            events: VecDeque::new(),
        }
    }

    pub fn show(&mut self) {
        debug_assert_eq!(self.phase, Phase::Created);

        self.root.surface.attach(None, 0, 0);
        self.root.surface.commit();

        self.phase = Phase::Showing;
    }

    pub fn finish_show(&mut self) {
        debug_assert_eq!(self.phase, Phase::Showing);

        self.root.surface.attach(Some(&self.background.0), 0, 0);
        self.root.surface.commit();

        self.phase = Phase::Mapped {
            size: Size::default(),
        };
    }

    fn on_toplevel_configure(&mut self, width: i32, height: i32, _states: &[u8]) {
        // 0 means "client decides": keep whatever we had
        let base = self
            .pending
            .or(if let Phase::Mapped { size } = self.phase {
                Some(size)
            } else {
                None
            })
            .unwrap_or_default();

        self.pending = Some(Size {
            width: if width > 0 { width } else { base.width },
            height: if height > 0 { height } else { base.height },
        });
    }

    fn on_toplevel_close(&mut self) {
        if !matches!(self.phase, Phase::Mapped { .. }) {
            warn!("received spurious xdg_toplevel.close from remote compositor");
            return;
        }

        self.events.push_back(UiEvent::Close);
    }

    fn on_xdg_surface_configure(&mut self, xdg_surface: &XdgSurface, serial: u32) {
        let size = self
            .pending
            .or(if let Phase::Mapped { size } = self.phase {
                Some(size)
            } else {
                None
            })
            .unwrap_or_default();

        xdg_surface.set_window_geometry(0, 0, size.width, size.height);
        self.root.viewport.set_destination(size.width, size.height);
        xdg_surface.ack_configure(serial);

        if let Phase::Mapped { size: mapped_size } = self.phase
            && mapped_size != size
        {
            self.phase = Phase::Mapped { size };
            self.events.push_back(UiEvent::Resize);
        }

        if self.phase == Phase::Showing {
            self.finish_show();
        } else {
            self.root.surface.commit();
        }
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
            ui.on_xdg_surface_configure(xdg_surface, serial);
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
