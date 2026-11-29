mod backend;
mod server;
mod ui;

use std::{
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::Context as _;
use calloop::{
    EventLoop,
    channel::{Event as ChannelEvent, channel},
};
use calloop_wayland_source::WaylandSource;
use rgb::Rgba;
use smithay::reexports::wayland_server::Display;
use tracing::{debug, info, warn};

use crate::compositor::{
    backend::Backend,
    server::Server,
    ui::{Ui, UiEvent, create_bg_buffers},
};
use crate::config::ConfigEngine;

pub const APP_ID: &str = "leahwall";

// connect to the host compositor, and run the nested compositor
pub fn run(config: &ConfigEngine, arguments: &[String]) -> anyhow::Result<()> {
    let (backend, queue) = Backend::new()?;
    let qh = queue.handle();

    let (tree_buffer, background) = create_bg_buffers(
        backend.single_pixel_buffer_manager.as_ref(),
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

    // Report the child's exit into the event loop
    let (tx, exit_channel) = channel::<Option<ExitStatus>>();

    handle
        .insert_source(exit_channel, {
            let signal = signal.clone();
            move |event, (), _| {
                match event {
                    ChannelEvent::Msg(status) => info!(?status, "child process ended"),
                    ChannelEvent::Closed => {}
                }

                signal.stop();
            }
        })
        .map_err(|err| anyhow::anyhow!("failed to register the child exit source: {err}"))?;

    handle
        .insert_source(
            WaylandSource::new(server.backend.connection.clone(), queue),
            |(), queue, server| queue.dispatch_pending(&mut server.backend),
        )
        .context("failed to register the host connection source")?;

    let (program, args) = arguments.split_first().context("no command to wrap")?;
    let mut child = Command::new(program)
        .args(args)
        .env("WAYLAND_DISPLAY", &socket_name)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("failed to spawn `{program}`"))?;
    info!(pid = child.id(), command = %program, "started child process");

    let shutdown = Arc::new(AtomicBool::new(false));
    let watcher = {
        let shutdown = Arc::clone(&shutdown);
        thread::spawn(move || {
            const POLL_INTERVAL: Duration = Duration::from_millis(100);

            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) => {}
                    Err(err) => {
                        warn!(?err, "failed to poll child process");
                        break None;
                    }
                }

                if shutdown.load(Ordering::Relaxed) {
                    info!("shutting down child process");
                    let _ = child.kill();
                    break child.wait().ok();
                }

                thread::sleep(POLL_INTERVAL);
            };

            let _ = tx.send(status);
        })
    };

    let result = event_loop.run(None, &mut server, |server| {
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
    });

    shutdown.store(true, Ordering::Relaxed);
    watcher.join().expect("child watcher thread panicked");

    result?;

    Ok(())
}
