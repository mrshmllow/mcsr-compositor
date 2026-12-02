use smithay::{
    backend::renderer::gles::{GlesRenderer, GlesTarget},
    delegate_compositor, delegate_output, delegate_shm,
    input::{SeatHandler, SeatState},
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::wayland_server::{
        Client, DisplayHandle,
        backend::{ClientData, ClientId, DisconnectReason},
        protocol::{wl_buffer::WlBuffer, wl_surface::WlSurface},
    },
    utils::Transform,
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState},
        output::OutputHandler,
        shm::{ShmHandler, ShmState},
    },
};
use tracing::info;

use crate::compositor::{
    APP_ID,
    app::{GuestRequest, HostEvent},
    host::Size,
};

/// the inner guest, minecraf
pub struct Guest {
    pub(crate) display: DisplayHandle,

    output: Output,
    requests: Vec<GuestRequest>,

    size: Size,
    scale: i32,
    refresh: i32,

    compositor_state: CompositorState,
    shm_state: ShmState,
    seat_state: SeatState<Self>,

    buffer: Option<WlBuffer>,
}

impl Guest {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        let mode = Mode {
            size: (1, 1).into(),
            refresh: 0,
        };

        let output = Output::new(
            APP_ID.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: APP_ID.to_owned(),
                model: APP_ID.to_owned(),
            },
        );
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        output.create_global::<Self>(display);

        let shm_state = ShmState::new::<Self>(display, []);
        let seat_state = SeatState::new();

        Self {
            display: display.clone(),
            requests: Vec::new(),
            output,
            refresh: 0,
            size: Size {
                width: 1,
                height: 1,
            },
            scale: 1,
            compositor_state: CompositorState::new::<Self>(display),
            seat_state,
            shm_state,
            buffer: None,
        }
    }

    fn apply_mode(&self) {
        let scale = self.scale.max(1);

        let mode = Mode {
            size: (self.size.width * scale, self.size.height * scale).into(),
            refresh: self.refresh,
        };

        self.output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
        self.output.set_preferred(mode);
    }

    pub(crate) fn handle(&mut self, ev: HostEvent) {
        match ev {
            HostEvent::Resize(size) => {
                self.size = size;
                self.apply_mode();
            }
            HostEvent::Output(info) => {
                if let Some(mode) = info.mode
                    && mode.refresh > 0
                {
                    self.refresh = mode.refresh;
                }

                info!(info = ?info, "got new output info");

                self.scale = info.scale.max(1);
                self.apply_mode();
            }
            HostEvent::Close => {
                info!("should close");
            }
            HostEvent::State(states) => {
                info!(states = ?states, "got states");
            }
        }
    }

    pub(crate) fn drain_requests(&mut self) -> Vec<GuestRequest> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn render(&self, _r: &mut GlesRenderer, _target: &mut GlesTarget) {
        todo!()
    }

    pub(crate) fn send_frames(&self) {
        todo!()
    }
}

impl ShmHandler for Guest {
    fn shm_state(&self) -> &smithay::wayland::shm::ShmState {
        &self.shm_state
    }
}

delegate_shm!(Guest);

impl BufferHandler for Guest {
    fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        if self.buffer.as_ref() == Some(buffer) {
            self.buffer = None;
        }
    }
}

impl SeatHandler for Guest {
    type TouchFocus = WlSurface;
    type PointerFocus = WlSurface;
    type KeyboardFocus = WlSurface;

    fn seat_state(&mut self) -> &mut smithay::input::SeatState<Self> {
        &mut self.seat_state
    }
}

impl OutputHandler for Guest {}

impl CompositorHandler for Guest {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client
            .get_data::<ServerClient>()
            .expect("all clients are created with `ServerClient` data")
            .compositor_state
    }

    fn commit(&mut self, _surface: &WlSurface) {}
}

delegate_output!(Guest);
delegate_compositor!(Guest);

pub struct ServerClient {
    pub(crate) pid: Option<i32>,
    pub(crate) compositor_state: CompositorClientState,
}

impl ClientData for ServerClient {
    fn initialized(&self, id: ClientId) {
        info!(?id, pid = self.pid, "new connection");
    }

    fn disconnected(&self, id: ClientId, _reason: DisconnectReason) {
        info!(?id, pid = self.pid, "connection ended");
    }
}
