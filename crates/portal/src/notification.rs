//! `org.freedesktop.impl.portal.Notification`: apps' notifications sent
//! through the portal.
//!
//! The frontend passes each app's `AddNotification` and
//! `RemoveNotification` on, with the app's ID. For now they are only
//! logged; `notification-plan.md` has the steps that make them cards.
//!
//! - `bus`: the interface.

mod bus;

use mecha_wayland::prelude::*;

/// Serve the interface on `bus`; false if exporting failed.
pub(crate) fn install(app: &mut App, bus: BusId) -> bool {
    bus::install(app, bus)
}
