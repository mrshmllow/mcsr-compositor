use std::{ffi::OsString, os::unix::net::UnixStream, sync::Arc};

use anyhow::Context as _;
use calloop::{Interest, LoopHandle, Mode as LoopMode, PostAction, generic::Generic};
use rustix::net::sockopt::socket_peercred;
use smithay::{
    delegate_compositor, delegate_output,
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::wayland_server::{
        Client, Display, DisplayHandle,
        backend::{ClientData, ClientId, DisconnectReason, GlobalId},
        protocol::wl_surface::WlSurface,
    },
    utils::Transform,
    wayland::{
        compositor::{CompositorClientState, CompositorHandler, CompositorState},
        output::OutputHandler,
        socket::ListeningSocketSource,
    },
};
use tracing::{info, warn};

use crate::compositor::{
    backend::Backend,
    ui::{Phase, Ui, UiEvent},
};

const OUTPUT_NAME: &str = "leahwall";

pub struct Server {
    display: DisplayHandle,

    /// fake output advertised to child clients
    #[allow(dead_code)]
    output: Output,

    /// keeps the `wl_output` global alive
    #[allow(dead_code)]
    output_global: GlobalId,
    compositor_state: CompositorState,

    pub(crate) backend: Backend,
}

impl Server {
    pub fn new(backend: Backend, display: &DisplayHandle) -> Self {
        let mode = Mode {
            size: (1, 1).into(),
            refresh: 0,
        };

        let output = Output::new(
            OUTPUT_NAME.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: OUTPUT_NAME.to_owned(),
                model: OUTPUT_NAME.to_owned(),
            },
        );
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
        output.set_preferred(mode);

        Self {
            display: display.clone(),
            compositor_state: CompositorState::new::<Self>(display),
            output_global: output.create_global::<Self>(display),
            output,
            backend,
        }
    }

    pub fn set_ui(&mut self, ui: Ui) {
        self.backend.ui = Some(ui);
    }

    /// remove and return all pending events from Ui
    pub fn drain_ui_events(&mut self) -> Vec<UiEvent> {
        match self.backend.ui.as_mut() {
            Some(ui) => ui.events.drain(..).collect(),
            None => Vec::new(),
        }
    }

    pub fn ui_phase(&self) -> Option<&Phase> {
        self.backend.ui.as_ref().map(|ui| &ui.phase)
    }

    /// add the child display and its listening socket into the calloop event loop.
    pub fn init(
        display: Display<Self>,
        handle: &LoopHandle<'static, Self>,
    ) -> anyhow::Result<OsString> {
        handle
            .insert_source(
                Generic::new(display, Interest::READ, LoopMode::Level),
                |_, display, state| {
                    let display = unsafe { display.get_mut() };

                    display.dispatch_clients(state)?;

                    // a `WouldBlock` flush means the client's socket buffer is full
                    if let Err(err) = display.flush_clients()
                        && err.kind() != std::io::ErrorKind::WouldBlock
                    {
                        return Err(err);
                    }

                    Ok(PostAction::Continue)
                },
            )
            .context("failed to register the child display source")?;

        let socket =
            ListeningSocketSource::new_auto().context("failed to create a listening socket")?;
        let socket_name = socket.socket_name().to_owned();

        handle
            .insert_source(socket, |client: UnixStream, (), state| {
                let pid = socket_peercred(&client)
                    .ok()
                    .map(|cred| cred.pid.as_raw_pid());
                let data = Arc::new(ServerClient {
                    pid,
                    compositor_state: CompositorClientState::default(),
                });

                if let Err(err) = state.display.insert_client(client, data) {
                    warn!("failed to insert wayland client: {err}");
                }
            })
            .context("failed to register the listening socket")?;

        Ok(socket_name)
    }
}

impl OutputHandler for Server {}

impl CompositorHandler for Server {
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

delegate_output!(Server);
delegate_compositor!(Server);

pub struct ServerClient {
    pid: Option<i32>,
    compositor_state: CompositorClientState,
}

impl ClientData for ServerClient {
    fn initialized(&self, id: ClientId) {
        info!(?id, pid = self.pid, "new connection");
    }

    fn disconnected(&self, id: ClientId, _reason: DisconnectReason) {
        info!(?id, pid = self.pid, "connection ended");
    }
}
