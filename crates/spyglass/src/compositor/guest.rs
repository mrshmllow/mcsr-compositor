use smithay::{
    backend::renderer::gles::{GlesRenderer, GlesTarget},
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::Transform,
};
use tracing::info;

use crate::compositor::{
    APP_ID,
    app::{GuestRequest, HostEvent},
    host::Size,
};

/// the inner guest, minecraf
pub struct Guest {
    output: Output,
    requests: Vec<GuestRequest>,

    size: Size,
    scale: i32,
    refresh: i32,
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

        Ok(Self {
            requests: Vec::new(),
            output,
            refresh: 0,
            size: Size {
                width: 1,
                height: 1,
            },
            scale: 1,
        })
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
        }
    }

    pub(crate) fn drain_requests(&mut self) -> Vec<GuestRequest> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn render(&mut self, _r: &mut GlesRenderer, _target: &mut GlesTarget) {
        todo!()
    }

    pub(crate) fn send_frames(&mut self) {
        todo!()
    }
}
