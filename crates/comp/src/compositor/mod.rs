mod backend;
mod server;
mod ui;

use anyhow::Context as _;
use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use rgb::Rgba;
use smithay::reexports::wayland_server::Display;
use tracing::{debug, info};

use crate::compositor::{
    backend::Backend,
    server::Server,
    ui::{Ui, UiEvent, create_bg_buffers},
};
use crate::config::ConfigEngine;

pub const APP_ID: &str = "leahwall";

/// connect to the host compositor, and run the nested compositor
pub fn run(config: &ConfigEngine) -> anyhow::Result<()> {
    let (backend, queue) = Backend::new()?;
    let qh = queue.handle();

    let (tree_buffer, background) = create_bg_buffers(
        &backend.single_pixel_buffer_manager,
        &backend.shm,
        &qh,
        Rgba {
            r: config.initial.background.r,
            g: config.initial.background.g,
            b: config.initial.background.b,
            a: config.initial.background.a,
        },
    )?;

    let display: Display<Server> = Display::new()?;
    let mut server = Server::new(backend, &display.handle());

    let mut ui = Ui::new(&server.backend, &qh, tree_buffer, background);
    ui.show();
    server.set_ui(ui);

    let mut event_loop: EventLoop<Server> = EventLoop::try_new()?;
    let handle = event_loop.handle();

    let socket_name = Server::init(display, &handle)?;
    info!(name = %socket_name.to_string_lossy(), "listening for child clients");

    let signal = event_loop.get_signal();

    handle
        .insert_source(
            WaylandSource::new(server.backend.connection.clone(), queue),
            |(), queue, server| queue.dispatch_pending(&mut server.backend),
        )
        .context("failed to register the host connection source")?;

    event_loop.run(None, &mut server, |server| {
        for event in server.drain_ui_events() {
            match event {
                UiEvent::Close => signal.stop(),
                UiEvent::Resize => {
                    if let Some(phase) = server.ui_phase() {
                        debug!(phase = ?phase, "ui resize");
                    }
                }
            }
        }
    })?;

    Ok(())
}
