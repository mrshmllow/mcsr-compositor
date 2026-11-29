mod backend;
mod ui;

use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use rgb::Rgba;
use tracing::debug;

use crate::{
    compositor::{
        backend::Backend,
        ui::{Ui, UiEvent},
    },
    config::ConfigEngine,
};

pub fn run(config: &ConfigEngine) -> anyhow::Result<()> {
    let (mut backend, queue) = Backend::new()?;
    let qh = queue.handle();

    let (tree_buffer, background) = Ui::create_buffers(
        &backend,
        &backend.shm,
        &qh,
        Rgba {
            r: config.initial.background.r,
            g: config.initial.background.g,
            b: config.initial.background.b,
            a: config.initial.background.a,
        },
    )?;

    let ui = Ui::new(&backend, &qh, tree_buffer, background);
    ui.show();
    backend.ui = Some(ui);

    let mut event_loop: EventLoop<Backend> = EventLoop::try_new()?;
    let signal = event_loop.get_signal();
    WaylandSource::new(backend.connection.clone(), queue).insert(event_loop.handle())?;

    event_loop.run(None, &mut backend, |backend| {
        let Some(ui) = backend.ui.as_mut() else {
            return;
        };

        while let Some(event) = ui.events.pop_front() {
            match event {
                UiEvent::Close => signal.stop(),
                UiEvent::Resize => {
                    if !ui.mapped {
                        ui.finish_show();
                    }
                    debug!(size = ?ui.dimensions, "ui resize");
                }
            }
        }
    })?;

    event_loop.run(None, &mut backend, |_| {})?;

    Ok(())
}
