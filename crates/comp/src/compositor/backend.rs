//! Translation of waywall's `waywall/server/backend.c`

use std::collections::VecDeque;

use tracing::{debug, info};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor,
        wl_data_device::WlDataDevice,
        wl_data_device_manager::WlDataDeviceManager,
        wl_keyboard::WlKeyboard,
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_subcompositor::WlSubcompositor,
    },
};
use wayland_protocols::{
    wp::{
        alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1,
        cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        linux_drm_syncobj::v1::client::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
        tearing_control::v1::client::wp_tearing_control_manager_v1::WpTearingControlManagerV1,
        viewporter::client::wp_viewporter::WpViewporter,
    },
    xdg::{
        decoration::zv1::client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        shell::client::xdg_wm_base::{self, XdgWmBase},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendEvent {
    SeatDataDevice,
    SeatKeyboard,
    SeatPointer,
    ShmFormat(WEnum<wl_shm::Format>),
}

#[derive(Debug)]
pub struct SeatGlobal {
    name: u32,
    proxy: WlSeat,
}

#[derive(Debug, Default)]
pub struct Seat {
    pub remote: Option<SeatGlobal>,
    pub caps: u32,

    #[allow(dead_code)] // populated by a future translation of server.c
    pub data_device: Option<WlDataDevice>,
    pub keyboard: Option<WlKeyboard>,
    pub pointer: Option<WlPointer>,
}

#[derive(Debug)]
pub struct Backend {
    pub seat: Seat,

    pub shm_formats: Vec<WEnum<wl_shm::Format>>,

    pub compositor: WlCompositor,
    #[allow(dead_code)]
    pub data_device_manager: WlDataDeviceManager,
    #[allow(dead_code)]
    pub linux_dmabuf: ZwpLinuxDmabufV1,
    #[allow(dead_code)]
    pub pointer_constraints: ZwpPointerConstraintsV1,
    #[allow(dead_code)]
    pub relative_pointer_manager: ZwpRelativePointerManagerV1,
    pub shm: WlShm,
    pub subcompositor: WlSubcompositor,
    pub viewporter: WpViewporter,
    pub xdg_wm_base: XdgWmBase,

    #[allow(dead_code)]
    pub alpha_modifier: Option<WpAlphaModifierV1>,
    #[allow(dead_code)]
    pub cursor_shape_manager: Option<WpCursorShapeManagerV1>,
    #[allow(dead_code)]
    pub linux_drm_syncobj_manager: Option<WpLinuxDrmSyncobjManagerV1>,
    pub single_pixel_buffer_manager: Option<WpSinglePixelBufferManagerV1>,
    pub tearing_control: Option<WpTearingControlManagerV1>,
    pub xdg_decoration_manager: Option<ZxdgDecorationManagerV1>,

    pub events: VecDeque<BackendEvent>,
    pub registry: WlRegistry,
    pub connection: Connection,
}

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
impl Global for ZwpRelativePointerManagerV1 {}
impl Global for WpAlphaModifierV1 {}
impl Global for WpCursorShapeManagerV1 {}
impl Global for WpLinuxDrmSyncobjManagerV1 {}
impl Global for WpSinglePixelBufferManagerV1 {}
impl Global for WpTearingControlManagerV1 {}
impl Global for ZxdgDecorationManagerV1 {}

fn bind<I>(globals: &GlobalList, qh: &QueueHandle<Backend>) -> anyhow::Result<I>
where
    I: Proxy + 'static + Global,
    Backend: Dispatch<I, ()>,
{
    let name = I::interface().name;
    globals
        .bind(qh, I::MIN_VERSION..=I::interface().version, ())
        .map_err(|e| anyhow::anyhow!("host compositor: {name} (need v{}+): {e}", I::MIN_VERSION))
}

struct StartupGlobals {
    compositor: WlCompositor,
    data_device_manager: WlDataDeviceManager,
    linux_dmabuf: ZwpLinuxDmabufV1,
    pointer_constraints: ZwpPointerConstraintsV1,
    relative_pointer_manager: ZwpRelativePointerManagerV1,
    shm: WlShm,
    subcompositor: WlSubcompositor,
    viewporter: WpViewporter,
    xdg_wm_base: XdgWmBase,

    alpha_modifier: Option<WpAlphaModifierV1>,
    cursor_shape_manager: Option<WpCursorShapeManagerV1>,
    linux_drm_syncobj_manager: Option<WpLinuxDrmSyncobjManagerV1>,
    single_pixel_buffer_manager: Option<WpSinglePixelBufferManagerV1>,
    tearing_control: Option<WpTearingControlManagerV1>,
    xdg_decoration_manager: Option<ZxdgDecorationManagerV1>,
}

fn bind_globals(globals: &GlobalList, qh: &QueueHandle<Backend>) -> anyhow::Result<StartupGlobals> {
    Ok(StartupGlobals {
        alpha_modifier: bind::<WpAlphaModifierV1>(globals, qh).ok(),
        compositor: bind::<WlCompositor>(globals, qh)?,
        cursor_shape_manager: bind::<WpCursorShapeManagerV1>(globals, qh).ok(),
        data_device_manager: bind::<WlDataDeviceManager>(globals, qh)?,
        linux_dmabuf: bind::<ZwpLinuxDmabufV1>(globals, qh)?,
        linux_drm_syncobj_manager: bind::<WpLinuxDrmSyncobjManagerV1>(globals, qh).ok(),
        pointer_constraints: bind::<ZwpPointerConstraintsV1>(globals, qh)?,
        relative_pointer_manager: bind::<ZwpRelativePointerManagerV1>(globals, qh)?,
        shm: bind::<WlShm>(globals, qh)?,
        single_pixel_buffer_manager: bind::<WpSinglePixelBufferManagerV1>(globals, qh).ok(),
        subcompositor: bind::<WlSubcompositor>(globals, qh)?,
        tearing_control: bind::<WpTearingControlManagerV1>(globals, qh).ok(),
        viewporter: bind::<WpViewporter>(globals, qh)?,
        xdg_decoration_manager: bind::<ZxdgDecorationManagerV1>(globals, qh).ok(),
        xdg_wm_base: bind::<XdgWmBase>(globals, qh)?,
    })
}

impl Backend {
    /// `server_backend_create`.in waywall
    pub fn new() -> anyhow::Result<(Self, EventQueue<Self>)> {
        let conn = Connection::connect_to_env()?;

        let (globals, mut queue) = registry_queue_init::<Self>(&conn)?;
        let qh = queue.handle();

        let startup = bind_globals(&globals, &qh)?;

        let mut backend = Self {
            seat: Seat::default(),
            shm_formats: Vec::new(),

            compositor: startup.compositor,
            data_device_manager: startup.data_device_manager,
            linux_dmabuf: startup.linux_dmabuf,
            pointer_constraints: startup.pointer_constraints,
            relative_pointer_manager: startup.relative_pointer_manager,
            shm: startup.shm,
            subcompositor: startup.subcompositor,
            viewporter: startup.viewporter,
            xdg_wm_base: startup.xdg_wm_base,

            alpha_modifier: startup.alpha_modifier,
            cursor_shape_manager: startup.cursor_shape_manager,
            linux_drm_syncobj_manager: startup.linux_drm_syncobj_manager,
            single_pixel_buffer_manager: startup.single_pixel_buffer_manager,
            tearing_control: startup.tearing_control,
            xdg_decoration_manager: startup.xdg_decoration_manager,

            events: VecDeque::new(),
            registry: globals.registry().clone(),
            connection: conn,
        };

        globals.contents().with_list(|list| {
            for global in list {
                if global.interface == WlSeat::interface().name {
                    backend.on_seat_global(global.name, global.version, &qh);
                }
            }
        });

        queue.roundtrip(&mut backend)?;

        backend.events.clear();

        Ok((backend, queue))
    }

    fn on_seat_global(&mut self, name: u32, version: u32, qh: &QueueHandle<Self>) {
        let interface = WlSeat::interface();

        // todo: what version?
        // if version < WlSeat::MIN_VERSION {
        //     error!(
        //         "host compositor provides outdated {} ({version} < {MIN_SEAT_VERSION})",
        //         interface.name
        //     );
        //     return;
        // }

        if self.seat.remote.is_some() {
            info!("ignoring additional {} (global {name})", interface.name);
            return;
        }

        let proxy = self
            .registry
            .bind(name, version.min(interface.version), qh, ());
        self.seat.remote = Some(SeatGlobal { name, proxy });
        self.events.push_back(BackendEvent::SeatDataDevice);
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Backend {
    /// See `on_registry_global` in waywall
    fn event(
        state: &mut Self,
        _registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "wl_seat" {
                state.on_seat_global(name, version, qh);
            } else {
                debug!("ignoring global {interface} (v{version})");
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for Backend {
    fn event(
        state: &mut Self,
        _seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            let caps = match capabilities {
                WEnum::Value(value) => value.bits(),
                WEnum::Unknown(bits) => bits,
            };
            state.seat.caps = caps;

            let keyboard_bound = state.seat.keyboard.is_some();
            let keyboard_caps = (caps & wl_seat::Capability::Keyboard.bits()) != 0;
            if keyboard_bound != keyboard_caps {
                if let Some(keyboard) = state.seat.keyboard.take() {
                    keyboard.release();
                }

                info!("seat updated (keyboard: {keyboard_caps})");
                state.events.push_back(BackendEvent::SeatKeyboard);
            }

            let pointer_bound = state.seat.pointer.is_some();
            let pointer_caps = (caps & wl_seat::Capability::Pointer.bits()) != 0;
            if pointer_bound != pointer_caps {
                if let Some(pointer) = state.seat.pointer.take() {
                    pointer.release();
                }

                info!("seat updated (pointer: {pointer_caps})");
                state.events.push_back(BackendEvent::SeatPointer);
            }
        }
    }
}

impl Dispatch<WlShm, ()> for Backend {
    fn event(
        state: &mut Self,
        _shm: &WlShm,
        event: wl_shm::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_shm::Event::Format { format } = event {
            state.shm_formats.push(format);
            state.events.push_back(BackendEvent::ShmFormat(format));
        }
    }
}

impl Dispatch<XdgWmBase, ()> for Backend {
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

delegate_noop!(Backend: WlCompositor);
delegate_noop!(Backend: WlDataDeviceManager);
delegate_noop!(Backend: WlSubcompositor);
delegate_noop!(Backend: WpViewporter);
delegate_noop!(Backend: ZwpPointerConstraintsV1);
delegate_noop!(Backend: ZwpRelativePointerManagerV1);
delegate_noop!(Backend: WpAlphaModifierV1);
delegate_noop!(Backend: WpCursorShapeManagerV1);
delegate_noop!(Backend: WpLinuxDrmSyncobjManagerV1);
delegate_noop!(Backend: WpSinglePixelBufferManagerV1);
delegate_noop!(Backend: WpTearingControlManagerV1);
delegate_noop!(Backend: ZxdgDecorationManagerV1);
delegate_noop!(Backend: ignore ZwpLinuxDmabufV1);
