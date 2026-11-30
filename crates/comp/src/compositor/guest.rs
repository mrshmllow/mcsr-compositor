use std::time::Duration;

use smithay::{
    backend::renderer::gles::{GlesRenderer, GlesTarget},
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::wayland_server::{Display, DisplayHandle},
    utils::Transform,
};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use crate::compositor::{
    APP_ID,
    app::{GuestRequest, HostEvent},
};

/// the inner guest, minecraf
pub(crate) struct Guest {
    output: Output,
    requests: Vec<GuestRequest>,
}

impl Guest {
    pub(crate) fn new() -> anyhow::Result<Self> {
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

        Ok(Guest {
            requests: Vec::new(),
            output,
        })
    }

    pub(crate) fn handle(&mut self, ev: HostEvent) {
        todo!()
    }

    pub(crate) fn drain_requests(&mut self) -> Vec<GuestRequest> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn render(&mut self, r: &mut GlesRenderer, target: &mut GlesTarget) {
        todo!()
    }

    pub(crate) fn send_frames(&mut self) {
        todo!()
    }
}
