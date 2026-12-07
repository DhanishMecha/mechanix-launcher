//! `org.freedesktop.impl.portal.Inhibit`: apps asking that the screen
//! not blank while they need it, and watching the session's state.
//!
//! See `inhibit-plan.md`. Idle inhibits hold the screen awake through
//! `services::KeepAwake`; monitors are not made yet.

mod bus;

use mecha_wayland::prelude::*;

/// Serve the interface on `bus`; false if that failed.
pub(crate) fn install(app: &mut App, bus: BusId) -> bool {
    bus::install(app, bus)
}
