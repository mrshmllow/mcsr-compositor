use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use calloop_wayland_source::WaylandSource;
use smithay::reexports::wayland_server::Display;
use wayland_client::{Connection, EventQueue};

use crate::compositor::{guest::Guest, host::Host};

/// host -> guest events (outer window -> minecraft)
pub(crate) enum HostEvent {}

/// guest -> host events (minecraft -> outer window)
pub(crate) enum GuestRequest {}

pub(crate) struct App {
    pub(crate) host: Host,
    pub(crate) guest: Guest,
}

impl App {
    pub(crate) fn after_dispatch(&mut self) {}

    pub(crate) fn insert(
        &self,
        display: Display<Guest>,
        queue: EventQueue<Host>,
        handle: LoopHandle<Self>,
    ) -> anyhow::Result<()> {
        handle.insert_source(
            WaylandSource::new(self.host.connection.clone(), queue),
            |_, queue, app: &mut App| {
                let n = queue.dispatch_pending(&mut app.host)?;

                app.pump();

                Ok(n)
            },
        )?;

        handle.insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, app: &mut App| {
                unsafe { display.get_mut().dispatch_clients(&mut app.guest)? };
                app.pump();
                Ok(PostAction::Continue)
            },
        )?;

        Ok(())
    }

    pub(crate) fn pump(&mut self) {
        for ev in self.host.drain_events() {
            self.guest.handle(ev);
        }
        for req in self.guest.drain_requests() {
            self.host.apply(req);
        }

        if self.host.wants_frame() {
            let guest = &mut self.guest;
            self.host.present(|r, t| guest.render(r, t));
            self.guest.send_frames();
        }
    }
}
