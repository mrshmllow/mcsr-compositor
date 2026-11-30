mod app;
mod colour;
mod guest;
mod host;

use calloop::EventLoop;
use rgb::Rgba;
use smithay::reexports::wayland_server::Display;
use wayland_client::{Connection, globals::registry_queue_init};

use crate::compositor::{app::App, guest::Guest, host::Host};
use crate::config::ConfigEngine;

pub const APP_ID: &str = "leahwall";

// connect to the host compositor, and run the nested compositor
pub fn run(config: &ConfigEngine, arguments: &[String]) -> anyhow::Result<()> {
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let handle = event_loop.handle();

    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Host>(&conn)?;
    let qh = queue.handle();

    let display: Display<Guest> = Display::new()?;
    let guest = Guest::new()?;

    let bg_colour = Rgba {
        r: config.initial.background.r,
        g: config.initial.background.g,
        b: config.initial.background.b,
        a: config.initial.background.a,
    };

    let mut host = Host::new(globals, qh, conn, bg_colour)?;
    host.show();

    let mut app = App { host, guest };

    app.insert(display, queue, handle)?;

    event_loop.run(None, &mut app, |app| app.after_dispatch())?;

    Ok(())
}
