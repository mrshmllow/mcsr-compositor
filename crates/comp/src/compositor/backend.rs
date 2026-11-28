//! Translation of waywall's `waywall/server/backend.c`

use std::collections::VecDeque;

use tracing::{debug, error, info, warn};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::{BindError, GlobalList, GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor,
        wl_data_device::WlDataDevice,
        wl_data_device_manager::WlDataDeviceManager,
        wl_keyboard::WlKeyboard,
        wl_pointer::WlPointer,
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
const USE_COMPOSITOR_VERSION: u32 = 5;
const USE_CURSOR_SHAPE_VERSION: u32 = 1;
const USE_DATA_DEVICE_MANAGER_VERSION: u32 = 2;
const USE_LINUX_DMABUF_VERSION: u32 = 4;
const USE_LINUX_DRM_SYNCOBJ_VERSION: u32 = 1;
const USE_POINTER_CONSTRAINTS_VERSION: u32 = 1;
const USE_RELATIVE_POINTER_MANAGER_VERSION: u32 = 1;
const USE_SEAT_VERSION: u32 = 5;
const USE_SHM_VERSION: u32 = 1;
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

fn advertised_version(globals: &GlobalList, interface: &'static str) -> u32 {
    globals.contents().with_list(|list| {
        list.iter()
            .find(|global| global.interface == interface)
            .map_or(0, |global| global.version)
    })
}

fn log_outdated_warn(name: &'static str, advertised: u32, version: u32) {
    warn!("host compositor provides outdated {name} ({advertised} < {version})");
}

fn log_outdated_info(name: &'static str, advertised: u32, version: u32) {
    info!("host compositor provides outdated {name} ({advertised} < {version})");
}

fn bind_required<I, U>(
    globals: &GlobalList,
    qh: &QueueHandle<Backend>,
    version: u32,
    udata: U,
) -> Result<I, BindError>
where
    I: Proxy + 'static,
    Backend: Dispatch<I, U>,
    U: Send + Sync + 'static,
{
    match globals.bind(qh, version..=version, udata) {
        Ok(global) => Ok(global),
        Err(err @ BindError::NotPresent) => Err(err),
        Err(BindError::UnsupportedVersion) => {
            let name = I::interface().name;
            let advertised = advertised_version(globals, name);
            error!("host compositor provides outdated {name} ({advertised} < {version})");
            Err(BindError::UnsupportedVersion)
        }
    }
}

fn bind_optional<I, U>(
    globals: &GlobalList,
    qh: &QueueHandle<Backend>,
    version: u32,
    log_outdated: fn(&'static str, u32, u32),
    udata: U,
) -> Option<I>
where
    I: Proxy + 'static,
    Backend: Dispatch<I, U>,
    U: Send + Sync + 'static,
{
    match globals.bind(qh, version..=version, udata) {
        Ok(global) => Some(global),
        // C: the arm leaves the field null without logging.
        Err(BindError::NotPresent) => None,
        Err(BindError::UnsupportedVersion) => {
            let name = I::interface().name;
            let advertised = advertised_version(globals, name);
            log_outdated(name, advertised, version);
            None
        }
    }
}

fn require<I>(name: &str, global: Result<I, BindError>) -> anyhow::Result<I> {
    global.map_err(|_| anyhow::anyhow!("host compositor does not provide {name}"))
}

struct StartupGlobals {
    compositor: Result<WlCompositor, BindError>,
    data_device_manager: Result<WlDataDeviceManager, BindError>,
    linux_dmabuf: Result<ZwpLinuxDmabufV1, BindError>,
    pointer_constraints: Result<ZwpPointerConstraintsV1, BindError>,
    relative_pointer_manager: Result<ZwpRelativePointerManagerV1, BindError>,
    shm: Result<WlShm, BindError>,
    subcompositor: Result<WlSubcompositor, BindError>,
    viewporter: Result<WpViewporter, BindError>,
    xdg_wm_base: Result<XdgWmBase, BindError>,

    alpha_modifier: Option<WpAlphaModifierV1>,
    cursor_shape_manager: Option<WpCursorShapeManagerV1>,
    linux_drm_syncobj_manager: Option<WpLinuxDrmSyncobjManagerV1>,
    single_pixel_buffer_manager: Option<WpSinglePixelBufferManagerV1>,
    tearing_control: Option<WpTearingControlManagerV1>,
    xdg_decoration_manager: Option<ZxdgDecorationManagerV1>,
}

fn bind_globals(globals: &GlobalList, qh: &QueueHandle<Backend>) -> StartupGlobals {
    StartupGlobals {
        alpha_modifier: bind_optional(
            globals,
            qh,
            USE_ALPHA_MODIFIER_VERSION,
            log_outdated_warn,
            (),
        ),
        compositor: bind_required(globals, qh, USE_COMPOSITOR_VERSION, ()),
        cursor_shape_manager: bind_optional(
            globals,
            qh,
            USE_CURSOR_SHAPE_VERSION,
            log_outdated_warn,
            (),
        ),
        data_device_manager: bind_required(globals, qh, USE_DATA_DEVICE_MANAGER_VERSION, ()),
        linux_dmabuf: bind_required(globals, qh, USE_LINUX_DMABUF_VERSION, ()),
        linux_drm_syncobj_manager: bind_optional(
            globals,
            qh,
            USE_LINUX_DRM_SYNCOBJ_VERSION,
            log_outdated_warn,
            (),
        ),
        pointer_constraints: bind_required(globals, qh, USE_POINTER_CONSTRAINTS_VERSION, ()),
        relative_pointer_manager: bind_required(
            globals,
            qh,
            USE_RELATIVE_POINTER_MANAGER_VERSION,
            (),
        ),
        shm: bind_required(globals, qh, USE_SHM_VERSION, ()),
        single_pixel_buffer_manager: bind_optional(
            globals,
            qh,
            USE_SINGLE_PIXEL_BUFFER_VERSION,
            log_outdated_info,
            (),
        ),
        subcompositor: bind_required(globals, qh, USE_SUBCOMPOSITOR_VERSION, ()),
        tearing_control: bind_optional(
            globals,
            qh,
            USE_TEARING_CONTROL_VERSION,
            log_outdated_warn,
            (),
        ),
        viewporter: bind_required(globals, qh, USE_VIEWPORTER_VERSION, ()),
        xdg_decoration_manager: bind_optional(
            globals,
            qh,
            USE_XDG_DECORATION_VERSION,
            log_outdated_warn,
            (),
        ),
        xdg_wm_base: bind_required(globals, qh, USE_XDG_WM_BASE_VERSION, ()),
    }
}

impl Backend {
    /// `server_backend_create`.in waywall
    pub fn new() -> anyhow::Result<(Self, EventQueue<Self>)> {
        let conn = Connection::connect_to_env()?;

        let (globals, mut queue) = registry_queue_init::<Self>(&conn)?;
        let qh = queue.handle();

        let startup = bind_globals(&globals, &qh);

        let compositor = require("wl_compositor", startup.compositor)?;
        let data_device_manager = require("wl_data_device_manager", startup.data_device_manager)?;
        let linux_dmabuf = require("zwp_linux_dmabuf", startup.linux_dmabuf)?;
        let shm = require("wl_shm", startup.shm)?;
        let subcompositor = require("wl_subcompositor", startup.subcompositor)?;
        let viewporter = require("wp_viewporter", startup.viewporter)?;
        let xdg_wm_base = require("xdg_wm_base", startup.xdg_wm_base)?;
        let pointer_constraints = require("zwp_pointer_constraints", startup.pointer_constraints)?;
        let relative_pointer_manager = require(
            "zwp_relative_pointer_manager",
            startup.relative_pointer_manager,
        )?;

        if startup.alpha_modifier.is_none() {
            info!("host compositor does not provide wp_alpha_modifier");
        }
        if startup.cursor_shape_manager.is_none() {
            warn!("host compositor does not provide wp_cursor_shape_manager");
        }
        if startup.linux_drm_syncobj_manager.is_none() {
            info!("host compositor does not provide wp_linux_drm_syncobj_manager");
        }
        if startup.single_pixel_buffer_manager.is_none() {
            info!("host compositor does not provide wp_single_pixel_buffer_manager");
        }
        if startup.tearing_control.is_none() {
            info!("host compositor does not provide wp_tearing_control_manager");
        }
        if startup.xdg_decoration_manager.is_none() {
            warn!("host compositor does not provide zxdg_decoration_manager");
        }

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
