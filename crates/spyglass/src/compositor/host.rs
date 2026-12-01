use std::collections::HashMap;
use std::sync::Mutex;
use std::{ffi::c_void, sync::Arc};
use std::{fs::File, io::Write, os::fd::AsFd};

use rgb::Rgba;
use rustix::fs::{MemfdFlags, memfd_create};
use smithay::backend::egl::display::EGLDisplayHandle;
use smithay::backend::egl::native::{EGLNativeDisplay, EGLNativeSurface, EGLPlatform};
use smithay::backend::egl::{EGLContext, EGLDisplay, EGLError, EGLSurface, ffi, wrap_egl_call_ptr};
use smithay::backend::renderer::Bind;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTarget};
use smithay::egl_platform;
use smithay::output::Mode;
use tracing::{debug, error};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_surface;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalList, GlobalListContents},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_data_device_manager::WlDataDeviceManager,
        wl_pointer,
        wl_registry::{self, WlRegistry},
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_surface::WlSurface,
    },
};
use wayland_egl::WlEglSurface;
use wayland_protocols::xdg::shell::client::xdg_toplevel::State;
use wayland_protocols::{
    wp::{
        alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1,
        cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        tearing_control::v1::client::{
            wp_tearing_control_manager_v1::WpTearingControlManagerV1,
            wp_tearing_control_v1::WpTearingControlV1,
        },
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
    xdg::{
        decoration::zv1::client::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
            zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
        },
        shell::client::{
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::{self, XdgToplevel},
            xdg_wm_base::{self, XdgWmBase},
        },
    },
};

use crate::compositor::{
    APP_ID,
    app::{GuestRequest, HostEvent},
    colour::{premultiply, widen_colour},
};

trait Global: Proxy + 'static {
    const MIN_VERSION: u32 = 1;
}

impl Global for WlShm {}
impl Global for WlSeat {
    const MIN_VERSION: u32 = wl_pointer::REQ_RELEASE_SINCE;
}
impl Global for WlCompositor {
    // v4 is needed to forward wl_surface.damage_buffer to host surfaces
    // wl_surface.offset, v5, is never sent.
    const MIN_VERSION: u32 = 4;
}
impl Global for WlDataDeviceManager {
    // todo: comment why 2 is needed
    const MIN_VERSION: u32 = 2;
}
impl Global for ZwpLinuxDmabufV1 {
    // todo: comment why 4 is needed
    const MIN_VERSION: u32 = 4;
}
impl Global for WlSubcompositor {}
impl Global for WpViewporter {}
impl Global for XdgWmBase {}
impl Global for ZwpPointerConstraintsV1 {}
impl Global for wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 {}
impl Global for WpAlphaModifierV1 {}
impl Global for WlOutput {}
impl Global for WpCursorShapeManagerV1 {}
impl Global for WpLinuxDrmSyncobjManagerV1 {}
impl Global for WpSinglePixelBufferManagerV1 {}
impl Global for WpTearingControlManagerV1 {}
impl Global for ZxdgDecorationManagerV1 {}

#[derive(Debug)]
pub struct OwnedBuffer(WlBuffer);

impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        self.0.destroy();
    }
}

#[derive(Debug, Eq, PartialEq, Clone, Default, Copy)]
pub struct Size {
    pub(crate) width: i32 = 640,
    pub(crate) height: i32 = 480,
}

#[derive(Debug, Clone, Default)]
pub struct OutputInfo {
    pub scale: i32,
    pub mode: Option<Mode>,
    pub preferred: Option<Mode>,
    pub subpixel: Option<wl_output::Subpixel>,
    pub transform: Option<wl_output::Transform>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub make: String,
    pub model: String,
    pub physical_width: i32,
    pub physical_height: i32,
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

struct HostWindow {
    pub xdg_surface: XdgSurface,
    pub xdg_toplevel: XdgToplevel,
    pub xdg_decoration: Option<ZxdgToplevelDecorationV1>,

    // last acked size
    pub pending: Option<Size>,

    pub phase: Phase,
}
/// the outer window
pub struct Host {
    events: Vec<HostEvent>,
    pub window: HostWindow,

    pub frame_pending: bool,
    pub dirty: bool,

    pub connection: Connection,
    pub qh: QueueHandle<Self>,
    pub host_surface: WlSurface,

    pub viewport: WpViewport,
    pub tearing_control: Option<WpTearingControlV1>,

    pub background: OwnedBuffer,

    pub outputs: HashMap<WlOutput, Arc<Mutex<OutputInfo>>>,
    pub entered_output: Option<WlOutput>,

    pub presenter: Option<HostPresenter>,
}

impl Host {
    pub(crate) fn new(
        globals: GlobalList,
        qh: QueueHandle<Self>,
        conn: Connection,
        bg_colour: Rgba<u8>,
    ) -> anyhow::Result<Self> {
        let compositor = bind::<WlCompositor>(&globals, &qh)?;
        let host_surface = compositor.create_surface(&qh, ());

        let viewporter = bind::<WpViewporter>(&globals, &qh)?;
        let viewport = viewporter.get_viewport(&host_surface, &qh, ());

        let tearing_control = bind::<WpTearingControlManagerV1>(&globals, &qh)
            .ok()
            .map(|manager| {
                let control = manager.get_tearing_control(&host_surface, &qh, ());
                control.set_presentation_hint(
                    wayland_protocols::wp::tearing_control::v1::client::wp_tearing_control_v1::PresentationHint::Vsync,
                );
                control
            });

        let xdg_wm_base = bind::<XdgWmBase>(&globals, &qh)?;
        let xdg_surface = xdg_wm_base.get_xdg_surface(&host_surface, &qh, ());
        let xdg_toplevel = xdg_surface.get_toplevel(&qh, ());

        xdg_toplevel.set_title(APP_ID.to_string());
        xdg_toplevel.set_app_id(APP_ID.to_string());

        let xdg_decoration_manager = bind::<ZxdgDecorationManagerV1>(&globals, &qh).ok();
        let xdg_decoration = xdg_decoration_manager.as_ref().map(|manager| {
            let decoration = manager.get_toplevel_decoration(&xdg_toplevel, &qh, ());
            decoration.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            decoration
        });

        let shm = bind::<WlShm>(&globals, &qh)?;
        let single_pixel_buffer_manager = bind::<WpSinglePixelBufferManagerV1>(&globals, &qh).ok();
        let background =
            colour_buffer_new(single_pixel_buffer_manager.as_ref(), &shm, &qh, bg_colour)?;

        let registry = globals.registry();
        let mut outputs = HashMap::new();

        for global in globals.contents().clone_list() {
            if global.interface != WlOutput::interface().name {
                continue;
            }

            let info = Arc::new(Mutex::new(OutputInfo::default()));
            outputs.insert(
                bind_output(registry, global.name, global.version, &qh, info.clone()),
                info,
            );
        }

        Ok(Self {
            events: Vec::new(),
            window: HostWindow {
                pending: None,
                phase: Phase::Created,
                xdg_surface,
                xdg_toplevel,
                xdg_decoration,
            },
            connection: conn,
            qh,
            host_surface,
            dirty: false,
            frame_pending: false,
            outputs,
            entered_output: None,
            viewport,
            tearing_control,
            background,
            presenter: None,
        })
    }

    pub(crate) fn drain_events(&mut self) -> Vec<HostEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn show(&mut self) {
        debug_assert_eq!(self.window.phase, Phase::Created);

        self.host_surface.attach(None, 0, 0);
        self.host_surface.commit();

        self.window.phase = Phase::Showing;
    }

    fn on_toplevel_configure(&mut self, width: i32, height: i32, states: Vec<u8>) {
        let states: Vec<State> = states
            .chunks_exact(4)
            .filter_map(|chunk| {
                let raw = u32::from_ne_bytes(chunk.try_into().unwrap());
                State::try_from(raw).ok()
            })
            .collect();

        let base = self
            .window
            .pending
            .or(if let Phase::Mapped { size } = self.window.phase {
                Some(size)
            } else {
                None
            })
            .unwrap_or_default();

        self.window.pending = Some(Size {
            width: if width > 0 { width } else { base.width },
            height: if height > 0 { height } else { base.height },
        });

        self.events.push(HostEvent::State(states));
    }

    fn on_xdg_surface_configure(&mut self, xdg_surface: &XdgSurface, serial: u32) {
        let size = self
            .window
            .pending
            .take()
            .or(if let Phase::Mapped { size } = self.window.phase {
                Some(size)
            } else {
                None
            })
            .unwrap_or_default();

        xdg_surface.set_window_geometry(0, 0, size.width, size.height);
        self.viewport.set_destination(size.width, size.height);
        xdg_surface.ack_configure(serial);

        let previous = match self.window.phase {
            Phase::Mapped { size } => Some(size),
            _ => None,
        };

        if self.window.phase == Phase::Showing {
            self.host_surface.attach(Some(&self.background.0), 0, 0);
            tracing::info!(?size, "host window mapped");
        }

        self.window.phase = Phase::Mapped { size };

        match self.presenter.as_mut() {
            None => match self.create_presenter(size) {
                Ok(p) => self.presenter = Some(p),
                Err(e) => {
                    error!(error = ?e, "presenter");
                    return;
                }
            },
            Some(p) => {
                p.resize(size.width, size.height);
            }
        }

        if previous != Some(size) {
            self.events.push(HostEvent::Resize(size));
        }

        self.host_surface.commit();
    }

    fn output_changed(&mut self, output: &WlOutput) {
        self.entered_output = Some(output.clone());

        if self.entered_output.as_ref() != Some(output) {
            return;
        }

        let info = match self.outputs.get(output) {
            Some(info) => info.lock().unwrap().clone(),
            None => return,
        };

        self.events.push(HostEvent::Output(info));
    }

    pub(crate) fn create_presenter(&self, size: Size) -> anyhow::Result<HostPresenter> {
        let egl_window = WlEglSurface::new(self.host_surface.id(), size.width, size.height)?;

        let wl_display = self.connection.backend().display_ptr().cast();
        let egl_display = unsafe { EGLDisplay::new(WaylandNativeDisplay(wl_display))? };

        let context = EGLContext::new_with_config(
            &egl_display,
            smithay::backend::egl::context::GlAttributes {
                version: (2, 0),
                profile: None,
                debug: false,
                vsync: false,
            },
            smithay::backend::egl::context::PixelFormatRequirements::_8_bit(),
        )?;
        let egl_surface = unsafe {
            EGLSurface::new(
                &egl_display,
                context.pixel_format().unwrap(),
                context.config_id(),
                WlEglWindow(egl_window),
            )?
        };

        let renderer = unsafe { GlesRenderer::new(context)? };

        Ok(HostPresenter {
            egl_surface,
            renderer,
        })
    }

    fn request_redraw(&mut self) {
        todo!()
    }

    pub(crate) fn apply(&mut self, _req: GuestRequest) {
        todo!()
    }

    pub(crate) fn present(&mut self, draw: impl FnOnce(&mut GlesRenderer, &mut GlesTarget)) {}

    pub(crate) const fn wants_frame(&self) -> bool {
        matches!(self.window.phase, Phase::Mapped { .. }) && !self.frame_pending && self.dirty
    }
}

impl Dispatch<WlOutput, Arc<Mutex<OutputInfo>>> for Host {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: <WlOutput as Proxy>::Event,
        info: &Arc<Mutex<OutputInfo>>,
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
        let mut info = info.lock().unwrap();

        match event {
            wl_output::Event::Geometry {
                physical_width,
                physical_height,
                subpixel,
                make,
                model,
                transform,
                ..
            } => {
                info.physical_width = physical_width;
                info.physical_height = physical_height;
                info.subpixel = subpixel.into_result().ok();
                info.make = make;
                info.model = model;
                info.transform = transform.into_result().ok();
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                refresh,
            } => {
                let mode = Mode {
                    size: (width, height).into(),
                    refresh,
                };
                let flags = flags
                    .into_result()
                    .unwrap_or_else(|_| wl_output::Mode::empty());

                if flags.contains(wl_output::Mode::Current) {
                    info.mode = Some(mode);
                }
                if flags.contains(wl_output::Mode::Preferred) {
                    info.preferred = Some(mode);
                }
            }
            wl_output::Event::Scale { factor } => info.scale = factor,
            wl_output::Event::Name { name } => info.name = Some(name),
            wl_output::Event::Description { description } => info.description = Some(description),
            wl_output::Event::Done => {
                drop(info);
                state.output_changed(output);
            }
            _ => todo!(),
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Host {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                state.on_toplevel_configure(width, height, states);
            }
            xdg_toplevel::Event::Close => state.events.push(HostEvent::Close),
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, ()> for Host {
    fn event(
        state: &mut Self,
        proxy: &XdgSurface,
        event: <XdgSurface as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            state.on_xdg_surface_configure(proxy, serial);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Host {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            // todo: add global remove for outputs
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                let info = Arc::new(Mutex::new(OutputInfo::default()));

                state.outputs.insert(
                    bind_output(registry, name, version, qh, Arc::clone(&info)),
                    info,
                );

                debug!("hotplugged WlOutput");
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSurface, ()> for Host {
    fn event(
        state: &mut Self,
        _surface: &WlSurface,
        event: wl_surface::Event,
        _data: &(),
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { output } => {
                state.output_changed(&output);
            }
            wl_surface::Event::Leave { output }
                if state.entered_output.as_ref() == Some(&output) =>
            {
                state.entered_output = None;
            }
            _ => {}
        }
    }
}

pub fn create_bg_buffers(
    single_pixel_buffer_manager: Option<&WpSinglePixelBufferManagerV1>,
    shm: &WlShm,
    qh: &QueueHandle<Host>,
    bg_colour: Rgba<u8>,
) -> anyhow::Result<(OwnedBuffer, OwnedBuffer)> {
    let tree = colour_buffer_new(single_pixel_buffer_manager, shm, qh, Rgba::default())?;

    let background = colour_buffer_new(single_pixel_buffer_manager, shm, qh, bg_colour)?;

    Ok((tree, background))
}

fn colour_buffer_new(
    single_pixel_buffer_manager: Option<&WpSinglePixelBufferManagerV1>,
    shm: &WlShm,
    qh: &QueueHandle<Host>,
    colour: Rgba<u8>,
) -> anyhow::Result<OwnedBuffer> {
    let premult = premultiply(colour);

    if let Some(manager) = single_pixel_buffer_manager.as_ref() {
        let premultiplied = widen_colour(premult);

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

    let fd = memfd_create("spyglass-shm", MemfdFlags::CLOEXEC)?;
    let mut file = File::from(fd);
    // Argb8888 is a little-endian 0xAARRGGBB word
    file.write_all(&[premult.b, premult.g, premult.r, premult.a])?;

    let pool = shm.create_pool(file.as_fd(), 4, qh, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();

    Ok(OwnedBuffer(buffer))
}

fn bind<I>(globals: &GlobalList, qh: &QueueHandle<Host>) -> anyhow::Result<I>
where
    I: Proxy + 'static + Global,
    Host: Dispatch<I, ()>,
{
    let name = I::interface().name;
    globals
        .bind(qh, I::MIN_VERSION..=I::interface().version, ())
        .map_err(|e| anyhow::anyhow!("host compositor: {name} (need v{}+): {e}", I::MIN_VERSION))
}

// binds a WlOutput with a minimum version of v4
fn bind_output(
    registry: &WlRegistry,
    name: u32,
    version: u32,
    qh: &QueueHandle<Host>,
    info: Arc<Mutex<OutputInfo>>,
) -> WlOutput {
    registry.bind(
        name,
        // require minimum of wl_output v4 for name and description
        version.min(4),
        qh,
        Arc::clone(&info),
    )
}

delegate_noop!(Host: ignore WlBuffer);

delegate_noop!(Host: WlCompositor);
delegate_noop!(Host: WlDataDeviceManager);
delegate_noop!(Host: ignore WlShm);
delegate_noop!(Host: WlSubcompositor);
delegate_noop!(Host: WpViewporter);
delegate_noop!(Host: WpViewport);
delegate_noop!(Host: ignore WpTearingControlV1);
delegate_noop!(Host: WpTearingControlManagerV1);
delegate_noop!(Host: ZwpPointerConstraintsV1);
delegate_noop!(Host: ZwpRelativePointerManagerV1);
delegate_noop!(Host: WpAlphaModifierV1);
delegate_noop!(Host: WpCursorShapeManagerV1);
delegate_noop!(Host: WpLinuxDrmSyncobjManagerV1);
delegate_noop!(Host: WpSinglePixelBufferManagerV1);
delegate_noop!(Host: ZxdgDecorationManagerV1);
delegate_noop!(Host: ignore ZwpLinuxDmabufV1);

delegate_noop!(Host: ignore ZxdgToplevelDecorationV1);
delegate_noop!(Host: WlShmPool);

impl Dispatch<XdgWmBase, ()> for Host {
    fn event(
        _: &mut Self,
        base: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

struct WlEglWindow(WlEglSurface);

unsafe impl EGLNativeSurface for WlEglWindow {
    unsafe fn create(
        &self,
        display: &Arc<EGLDisplayHandle>,
        config_id: ffi::egl::types::EGLConfig,
    ) -> Result<*const c_void, EGLError> {
        // Same surface attributes as Smithay's winit backend.
        static ATTRIBUTES: [ffi::EGLint; 3] = [
            ffi::egl::RENDER_BUFFER.cast_signed(),
            ffi::egl::BACK_BUFFER.cast_signed(),
            ffi::egl::NONE.cast_signed(),
        ];

        wrap_egl_call_ptr(|| unsafe {
            ffi::egl::CreatePlatformWindowSurfaceEXT(
                display.handle,
                config_id,
                self.0.ptr().cast_mut(),
                ATTRIBUTES.as_ptr(),
            )
        })
    }

    fn resize(&self, width: i32, height: i32, dx: i32, dy: i32) -> bool {
        self.0.resize(width, height, dx, dy);
        true
    }

    fn identifier(&self) -> Option<String> {
        Some(APP_ID.to_string())
    }
}

pub struct HostPresenter {
    pub egl_surface: EGLSurface,
    pub renderer: GlesRenderer,
}

impl HostPresenter {
    pub fn resize(&self, width: i32, height: i32) {
        self.egl_surface.resize(width, height, 0, 0);
    }
}

struct WaylandNativeDisplay(*mut c_void);

unsafe impl Send for WaylandNativeDisplay {}

impl EGLNativeDisplay for WaylandNativeDisplay {
    fn supported_platforms(&self) -> Vec<EGLPlatform<'_>> {
        vec![
            // see: https://www.khronos.org/registry/EGL/extensions/KHR/EGL_KHR_platform_wayland.txt
            egl_platform!(PLATFORM_WAYLAND_KHR, self.0, &["EGL_KHR_platform_wayland"]),
            // see: https://www.khronos.org/registry/EGL/extensions/EXT/EGL_EXT_platform_wayland.txt
            egl_platform!(PLATFORM_WAYLAND_EXT, self.0, &["EGL_EXT_platform_wayland"]),
        ]
    }
}
