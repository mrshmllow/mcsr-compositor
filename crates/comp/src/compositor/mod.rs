mod backend;
mod ui;

use std::sync::{Arc, Mutex};

use calloop_wayland_source::WaylandSource;
use rgb::Rgba;
use tracing::debug;

use crate::{
    compositor::{
        backend::Backend,
        ui::{SharedUi, Ui, UiEvent},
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

    let (events_tx, events_rx) = calloop::channel::channel::<UiEvent>();

    let shared: SharedUi = Arc::new_cyclic(|weak| {
        Mutex::new(Ui::new(
            &backend,
            &qh,
            weak,
            tree_buffer,
            background,
            events_tx,
        ))
    });

    shared.lock().expect("ui mutex poisoned").show();

    let mut event_loop: calloop::EventLoop<Backend> = calloop::EventLoop::try_new()?;
    let handle = event_loop.handle();

    let signal = event_loop.get_signal();
    handle
        .insert_source(events_rx, move |event, (), _: &mut Backend| match event {
            calloop::channel::Event::Msg(UiEvent::Close) => signal.stop(),
            calloop::channel::Event::Msg(UiEvent::Resize) => {
                {
                    let mut ui = shared.lock().expect("ui mutex poisoned");
                    if !ui.mapped {
                        ui.finish_show();
                    }
                }

                debug!("ui resize");
            }
            calloop::channel::Event::Closed => {}
        })
        .map_err(|err| anyhow::anyhow!("failed to register the ui events channel: {err}"))?;

    WaylandSource::new(backend.connection.clone(), queue).insert(handle)?;

    event_loop.run(None, &mut backend, |_| {})?;

    Ok(())
}
