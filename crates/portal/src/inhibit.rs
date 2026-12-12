//! `org.freedesktop.impl.portal.Inhibit`: apps asking that the screen not
//! blank, or the system not suspend, while they need it, and watching the
//! session's state.
//!
//! - `bus`: the interface, and the `Request` object of each inhibit;
//! - `hold`: each inhibit's holds, through mxpowerd's
//!   `org.freedesktop.ScreenSaver` and
//!   `org.freedesktop.PowerManagement.Inhibit`.

mod bus;
mod hold;

use mecha_wayland::prelude::*;

/// Serve the interface on `bus`; false if exporting failed.
pub(crate) fn install(app: &mut App, bus: BusId) -> bool {
    hold::install(app, bus);
    bus::install(app, bus)
}
