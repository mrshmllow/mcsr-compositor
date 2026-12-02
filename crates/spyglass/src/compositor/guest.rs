use std::time::Instant;

use anyhow::Context;
use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, format::FormatSet},
        renderer::{
            Frame, ImportAll, ImportDma, Renderer, buffer_dimensions,
            gles::{GlesRenderer, GlesTarget},
        },
    },
    delegate_compositor, delegate_dmabuf, delegate_output, delegate_shm, delegate_xdg_shell,
    input::{SeatHandler, SeatState},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::{
        Client, DisplayHandle,
        backend::{ClientData, ClientId, DisconnectReason},
        protocol::{
            wl_buffer::WlBuffer,
            wl_seat::WlSeat,
            wl_shm::Format::{Argb8888, Xrgb8888},
            wl_surface::WlSurface,
        },
    },
    utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SurfaceAttributes, get_role, with_states,
        },
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        output::OutputHandler,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XDG_TOPLEVEL_ROLE, XdgShellHandler,
            XdgShellState,
        },
        shm::{ShmHandler, ShmState},
    },
};
use tracing::{debug, error, info, instrument, trace, warn};

use crate::compositor::{
    APP_ID,
    app::{GuestRequest, HostEvent},
};

/// the inner guest, minecraf
pub struct Guest {
    pub(crate) display: DisplayHandle,

    output: Output,
    requests: Vec<GuestRequest>,

    size: Size<i32, Logical>,
    scale: smithay::output::Scale,
    refresh: i32,

    start: Instant,

    compositor_state: CompositorState,
    shm_state: ShmState,
    seat_state: SeatState<Self>,
    xdg_shell_state: XdgShellState,
    dmabuf_state: DmabufState,
    #[expect(dead_code)]
    dmabuf_global: Option<DmabufGlobal>,

    buffer: Option<WlBuffer>,
    surface: Option<WlSurface>,
    top_level: Option<ToplevelSurface>,

    last_configured_size: Option<Size<i32, Logical>>,

    pending_imports: Vec<(Dmabuf, ImportNotifier)>,

    dirty: bool,
}

impl Guest {
    pub(crate) fn new(
        display: &DisplayHandle,
        dmabuf_formats: &FormatSet,
        main_device: Option<u64>,
    ) -> anyhow::Result<Self> {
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
            Some(smithay::output::Scale::Integer(1)),
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        output.create_global::<Self>(display);

        let shm_state = ShmState::new::<Self>(display, [Argb8888, Xrgb8888]);
        let seat_state = SeatState::new();
        let xdg_shell_state = XdgShellState::new::<Self>(display);

        let mut dmabuf_state = DmabufState::new();
        let dmabuf_global = if dmabuf_formats.indexset().is_empty() {
            warn!(
                "no dmabuf formats available from the host renderer, clients will fall back to shm"
            );
            None
        } else {
            let feedback =
                // default the device to 0 if unknown
                DmabufFeedbackBuilder::new(main_device.unwrap_or(0) as _, dmabuf_formats.iter().copied())
                    .build()
                    .context("failed to build dmabuf feedback")?;

            Some(dmabuf_state.create_global_with_default_feedback::<Self>(display, &feedback))
        };

        Ok(Self {
            display: display.clone(),
            requests: Vec::new(),
            output,
            refresh: 0,
            start: Instant::now(),
            size: Size::new(1, 1),
            scale: smithay::output::Scale::Integer(1),
            compositor_state: CompositorState::new::<Self>(display),
            xdg_shell_state,
            seat_state,
            shm_state,
            buffer: None,
            surface: None,
            top_level: None,
            last_configured_size: None,
            dmabuf_state,
            dmabuf_global,
            pending_imports: Vec::new(),
            dirty: false,
        })
    }

    fn apply_mode(&self) {
        let scale = self.scale.integer_scale();

        let mode = Mode {
            size: (self.size.w * scale, self.size.h * scale).into(),
            refresh: self.refresh,
        };

        self.output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(smithay::output::Scale::Integer(1)),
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

                self.scale = smithay::output::Scale::Integer(info.scale);
                self.apply_mode();
            }
            HostEvent::Close => {
                info!("should close");
            }
            HostEvent::State(states) => {
                trace!(states = ?states, "got states");
            }
        }
    }

    pub(crate) fn drain_requests(&mut self) -> Vec<GuestRequest> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    #[instrument(skip(self))]
    pub(crate) fn drain_imports(&mut self, renderer: &mut GlesRenderer) {
        for (dmabuf, notifier) in std::mem::take(&mut self.pending_imports) {
            match renderer.import_dmabuf(&dmabuf, None) {
                Ok(_) => {
                    if let Err(err) = notifier.successful::<Self>() {
                        error!(?err, "client died while importing dmabuf");
                    }
                }
                Err(err) => {
                    error!(?err, "dmabuf import failed");
                    notifier.failed();
                }
            }
        }
    }

    #[expect(clippy::cast_possible_truncation)]
    #[instrument(skip_all)]
    pub(crate) fn render(&self, r: &mut GlesRenderer, target: &mut GlesTarget) {
        let Some(ref buffer) = self.buffer else {
            debug!("no buffer");
            return;
        };

        let Some(size) = buffer_dimensions(buffer) else {
            error!("buffer has no size");
            return;
        };

        let damage = [Rectangle::<i32, Buffer>::from_size(size)];

        let output = self
            .size
            .to_physical(smithay::utils::Scale::from(self.scale.integer_scale()));

        let Some(Ok(texture)) = r.import_buffer(buffer, None, &damage) else {
            error!("failed to import buffer");
            return;
        };

        let mut frame = match r.render(target, output, Transform::Flipped180) {
            Ok(frame) => frame,
            Err(err) => {
                error!(?err, "failed to start guest frame");
                return;
            }
        };

        let scale = f64::min(
            f64::from(output.w) / f64::from(size.w),
            f64::from(output.h) / f64::from(size.h),
        );
        let dst_width = (f64::from(size.w) * scale) as i32;
        let dst_height = (f64::from(size.h) * scale) as i32;
        let dst = Rectangle::<i32, Physical>::new(
            Point::<i32, Physical>::new((output.w - dst_width) / 2, (output.h - dst_height) / 2),
            smithay::utils::Size::<i32, Physical>::from((dst_width, dst_height)),
        );
        let src = Rectangle::<i32, Buffer>::from_size(size).to_f64();

        if let Err(err) = Frame::render_texture_from_to(
            &mut frame,
            &texture,
            src,
            dst,
            &[dst],
            &[],
            Transform::Normal,
            1.0,
        ) {
            error!(?err, "failed to render buffer");
        }

        if let Err(err) = frame.finish() {
            error!(?err, "failed to finish frame");
        }
    }

    pub(crate) fn send_frames(&self) {
        let time = u32::try_from(self.start.elapsed().as_millis()).unwrap_or(u32::MAX);
        let Some(surface) = self.surface.as_ref() else {
            return;
        };

        // drain frame callbacks
        let callbacks = with_states(surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceAttributes>();
            std::mem::take(&mut cached.current().frame_callbacks)
        });

        for callback in callbacks {
            // mark callback as completed
            callback.done(time);
        }
    }

    fn configure_top_level(&mut self) {
        let Some(ref top_level) = self.top_level else {
            return;
        };

        // don't reconfigure over and over again
        if self.last_configured_size == Some(self.size) {
            return;
        }

        self.last_configured_size = Some(self.size);

        let size = smithay::utils::Size::<i32, Logical>::from((self.size.w, self.size.h));

        top_level.with_pending_state(|state| {
            state.size = Some(size);
        });
        top_level.send_configure();
    }
}

impl DmabufHandler for Guest {
    fn dmabuf_state(&mut self) -> &mut smithay::wayland::dmabuf::DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        self.pending_imports.push((dmabuf, notifier));
    }
}

delegate_dmabuf!(Guest);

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

    fn commit(&mut self, surface: &WlSurface) {
        if get_role(surface) != Some(XDG_TOPLEVEL_ROLE) {
            return;
        }

        let assignment = with_states(surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceAttributes>();
            cached.current().buffer.take()
        });

        match assignment {
            Some(BufferAssignment::NewBuffer(buffer)) => {
                if let Some(old) = self.buffer.replace(buffer) {
                    old.release();
                }

                self.surface = Some(surface.clone());
                self.dirty = true;
            }
            Some(BufferAssignment::Removed) => {
                if let Some(old) = self.buffer.take() {
                    old.release();
                }

                self.dirty = true;
            }
            None => {}
        }
    }
}

delegate_output!(Guest);
delegate_compositor!(Guest);

impl XdgShellHandler for Guest {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        info!(top_level = ?surface, "new toplevel");
        self.top_level = Some(surface);
        self.configure_top_level();
    }

    fn new_popup(&mut self, _surface: PopupSurface, _positioner: PositionerState) {
        // pass
    }

    fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, _serial: smithay::utils::Serial) {
        surface.send_popup_done();
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        _positioner: PositionerState,
        token: u32,
    ) {
        surface.send_repositioned(token);
    }

    fn toplevel_destroyed(&mut self, _surface: ToplevelSurface) {
        self.top_level = None;
        self.last_configured_size = None;
    }
}

delegate_xdg_shell!(Guest);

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
