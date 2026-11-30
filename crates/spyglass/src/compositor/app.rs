use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use calloop_wayland_source::WaylandSource;
use smithay::reexports::wayland_server::Display;
use wayland_client::EventQueue;

use crate::compositor::{
    guest::Guest,
    host::{Host, OutputInfo, Size},
};

/// host -> guest events (outer window -> minecraft)
pub enum HostEvent {
    /// Host window resized
    Resize(Size),
    /// Changed output
    Output(OutputInfo),
}

/// guest -> host events (minecraft -> outer window)
pub enum GuestRequest {}

pub struct App {
    pub(crate) host: Host,
    pub(crate) guest: Guest,
}

impl App {
    pub(crate) const fn after_dispatch(&mut self) {}

    pub(crate) fn insert(
        &self,
        display: Display<Guest>,
        queue: EventQueue<Host>,
        handle: LoopHandle<Self>,
    ) -> anyhow::Result<()> {
        handle.insert_source(
            WaylandSource::new(self.host.connection.clone(), queue),
            |(), queue, app: &mut Self| {
                let n = queue.dispatch_pending(&mut app.host)?;

                app.pump();

                Ok(n)
            },
        )?;

        handle.insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, app: &mut Self| {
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
