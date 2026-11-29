//! Translation of waywall's `waywall/server/backend.c`

use std::collections::VecDeque;

use tracing::{Level, debug, error, info, trace, warn};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{BindError, GlobalList, GlobalListContents, registry_queue_init},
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

const USE_ALPHA_MODIFIER_VERSION: u32 = 1;
const USE_CURSOR_SHAPE_VERSION: u32 = 1;
const USE_DATA_DEVICE_MANAGER_VERSION: u32 = 2;
const USE_LINUX_DMABUF_VERSION: u32 = 4;
const USE_LINUX_DRM_SYNCOBJ_VERSION: u32 = 1;
const USE_POINTER_CONSTRAINTS_VERSION: u32 = 1;
const USE_RELATIVE_POINTER_MANAGER_VERSION: u32 = 1;
const USE_SEAT_VERSION: u32 = 5;
const USE_SINGLE_PIXEL_BUFFER_VERSION: u32 = 1;
const USE_SUBCOMPOSITOR_VERSION: u32 = 1;
const USE_TEARING_CONTROL_VERSION: u32 = 1;
const USE_VIEWPORTER_VERSION: u32 = 1;
const USE_XDG_DECORATION_VERSION: u32 = 1;
const USE_XDG_WM_BASE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendEvent {
    SeatDataDevice,
    SeatKeyboard,
    SeatPointer,
    ShmFormat(WEnum<wl_shm::Format>),
}

#[derive(Debug, Default)]
pub struct Seat {
    pub names: Vec<u32>,
    pub remote: Option<WlSeat>,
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
    const MIN_VERSION: u32 = USE_DATA_DEVICE_MANAGER_VERSION;
}
impl Global for WlSubcompositor {
    const MIN_VERSION: u32 = USE_SUBCOMPOSITOR_VERSION;
}
impl Global for WpViewporter {
    const MIN_VERSION: u32 = USE_VIEWPORTER_VERSION;
}
impl Global for XdgWmBase {
    const MIN_VERSION: u32 = USE_XDG_WM_BASE_VERSION;
}
impl Global for ZwpLinuxDmabufV1 {
    const MIN_VERSION: u32 = USE_LINUX_DMABUF_VERSION;
}
impl Global for ZwpPointerConstraintsV1 {
    const MIN_VERSION: u32 = USE_POINTER_CONSTRAINTS_VERSION;
}
impl Global for ZwpRelativePointerManagerV1 {
    const MIN_VERSION: u32 = USE_RELATIVE_POINTER_MANAGER_VERSION;
}
impl Global for WpAlphaModifierV1 {
    const MIN_VERSION: u32 = USE_ALPHA_MODIFIER_VERSION;
}
impl Global for WpCursorShapeManagerV1 {
    const MIN_VERSION: u32 = USE_CURSOR_SHAPE_VERSION;
}
impl Global for WpLinuxDrmSyncobjManagerV1 {
    const MIN_VERSION: u32 = USE_LINUX_DRM_SYNCOBJ_VERSION;
}
impl Global for WpSinglePixelBufferManagerV1 {
    const MIN_VERSION: u32 = USE_SINGLE_PIXEL_BUFFER_VERSION;
}
impl Global for WpTearingControlManagerV1 {
    const MIN_VERSION: u32 = USE_TEARING_CONTROL_VERSION;
}
impl Global for ZxdgDecorationManagerV1 {
    const MIN_VERSION: u32 = USE_XDG_DECORATION_VERSION;
}

fn bind<I: Global>(globals: &GlobalList, qh: &QueueHandle<Backend>) -> Result<I, BindError>
where
    Backend: Dispatch<I, ()>,
{
    globals.bind(qh, I::MIN_VERSION..=I::interface().version, ())
}

fn bind_required<I: Global>(globals: &GlobalList, qh: &QueueHandle<Backend>) -> anyhow::Result<I>
where
    Backend: Dispatch<I, ()>,
{
    let name = I::interface().name;
    bind(globals, qh).map_err(|err| match err {
        BindError::NotPresent => {
            anyhow::anyhow!("host compositor does not provide {name}")
        }
        BindError::UnsupportedVersion => {
            let advertised = advertised_version(globals, name);
            anyhow::anyhow!(
                "host compositor provides outdated {name} ({advertised} < {})",
                I::MIN_VERSION
            )
        }
    })
}

fn bind_optional<I: Global>(globals: &GlobalList, qh: &QueueHandle<Backend>) -> Option<I>
where
    Backend: Dispatch<I, ()>,
{
    let name = I::interface().name;
    match bind(globals, qh) {
        Ok(global) => Some(global),
        Err(BindError::NotPresent) => {
            warn!("host compositor does not provide {name}");
            None
        }
        Err(BindError::UnsupportedVersion) => {
            let advertised = advertised_version(globals, name);
            error!(
                "host compositor provides outdated {name} ({advertised} < {})",
                I::MIN_VERSION
            );
            None
        }
    }
}

fn advertised_version(globals: &GlobalList, interface: &'static str) -> u32 {
    globals.contents().with_list(|list| {
        list.iter()
            .find(|global| global.interface == interface)
            .map_or(0, |global| global.version)
    })
}

struct StartupGlobals {
    compositor: anyhow::Result<WlCompositor>,
    data_device_manager: anyhow::Result<WlDataDeviceManager>,
    linux_dmabuf: anyhow::Result<ZwpLinuxDmabufV1>,
    pointer_constraints: anyhow::Result<ZwpPointerConstraintsV1>,
    relative_pointer_manager: anyhow::Result<ZwpRelativePointerManagerV1>,
    shm: anyhow::Result<WlShm>,
    subcompositor: anyhow::Result<WlSubcompositor>,
    viewporter: anyhow::Result<WpViewporter>,
    xdg_wm_base: anyhow::Result<XdgWmBase>,

    alpha_modifier: Option<WpAlphaModifierV1>,
    cursor_shape_manager: Option<WpCursorShapeManagerV1>,
    linux_drm_syncobj_manager: Option<WpLinuxDrmSyncobjManagerV1>,
    single_pixel_buffer_manager: Option<WpSinglePixelBufferManagerV1>,
    tearing_control: Option<WpTearingControlManagerV1>,
    xdg_decoration_manager: Option<ZxdgDecorationManagerV1>,
}

fn bind_globals(globals: &GlobalList, qh: &QueueHandle<Backend>) -> StartupGlobals {
    StartupGlobals {
        alpha_modifier: bind_optional::<WpAlphaModifierV1>(globals, qh),
        compositor: bind_required::<WlCompositor>(globals, qh),
        cursor_shape_manager: bind_optional::<WpCursorShapeManagerV1>(globals, qh),
        data_device_manager: bind_required::<WlDataDeviceManager>(globals, qh),
        linux_dmabuf: bind_required::<ZwpLinuxDmabufV1>(globals, qh),
        linux_drm_syncobj_manager: bind_optional::<WpLinuxDrmSyncobjManagerV1>(globals, qh),
        pointer_constraints: bind_required::<ZwpPointerConstraintsV1>(globals, qh),
        relative_pointer_manager: bind_required::<ZwpRelativePointerManagerV1>(globals, qh),
        shm: bind_required::<WlShm>(globals, qh),
        single_pixel_buffer_manager: bind_optional::<WpSinglePixelBufferManagerV1>(globals, qh),
        subcompositor: bind_required::<WlSubcompositor>(globals, qh),
        tearing_control: bind_optional::<WpTearingControlManagerV1>(globals, qh),
        viewporter: bind_required::<WpViewporter>(globals, qh),
        xdg_decoration_manager: bind_optional::<ZxdgDecorationManagerV1>(globals, qh),
        xdg_wm_base: bind_required::<XdgWmBase>(globals, qh),
    }
}

impl Backend {
    /// `server_backend_create`.in waywall
    pub fn new() -> anyhow::Result<(Self, EventQueue<Self>)> {
        let conn = Connection::connect_to_env()?;

        let (globals, mut queue) = registry_queue_init::<Self>(&conn)?;
        let qh = queue.handle();

        let startup = bind_globals(&globals, &qh);

        let compositor = startup.compositor?;
        let data_device_manager = startup.data_device_manager?;
        let linux_dmabuf = startup.linux_dmabuf?;
        let shm = startup.shm?;
        let subcompositor = startup.subcompositor?;
        let viewporter = startup.viewporter?;
        let xdg_wm_base = startup.xdg_wm_base?;
        let pointer_constraints = startup.pointer_constraints?;
        let relative_pointer_manager = startup.relative_pointer_manager?;

        let mut backend = Self {
            seat: Seat::default(),
            shm_formats: Vec::new(),

            compositor,
            data_device_manager,
            linux_dmabuf,
            pointer_constraints,
            relative_pointer_manager,
            shm,
            subcompositor,
            viewporter,
            xdg_wm_base,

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
                if global.interface == "wl_seat" {
                    backend.on_seat_global(global.name, global.version, &qh);
                }
            }
        });

        queue.roundtrip(&mut backend)?;

        backend.events.clear();

        Ok((backend, queue))
    }

    fn on_seat_global(&mut self, name: u32, version: u32, qh: &QueueHandle<Self>) {
        if version < USE_SEAT_VERSION {
            error!("host compositor provides outdated wl_seat ({version} < {USE_SEAT_VERSION})");
            return;
        }

        if self.seat.names.is_empty() {
            self.seat.remote = Some(self.registry.bind(name, USE_SEAT_VERSION, qh, ()));
        } else {
            info!("received duplicate wl_seat");
        }

        self.seat.names.push(name);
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
