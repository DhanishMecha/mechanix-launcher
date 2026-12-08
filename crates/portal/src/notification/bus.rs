//! The interface on the bus.
//!
//! `AddNotification(s app_id, s id, a{sv} notification)` posts the card
//! under `(app_id, id)`, and `RemoveNotification(s app_id, s id)`
//! withdraws it; both are answered at once. A notification from an empty
//! `app_id`, or from an app that is not installed, is refused with
//! `InvalidArgs`: no card is shown.
//! `ActionInvoked` is declared, not yet emitted. `SupportedOptions` is
//! empty: no `category`, button `purpose` or `sound` is understood yet.

use std::collections::HashMap;

use mecha_wayland::prelude::*;
use notifications::post::{PostNotification, WithdrawNotification};

use super::{parse, sender};
use crate::PORTAL_PATH;

const IFACE: &str = "org.freedesktop.impl.portal.Notification";
/// The interface version implemented: 2 has `markup-body`, icons by file
/// descriptor, `display-hint` and the rest.
const VERSION: u32 = 2;

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

type Notification = HashMap<String, Value>;

struct Backend {
    export: Option<ExportId>,
}
impl Resource for Backend {}

/// Export the interface on `bus`; false if that failed.
pub(super) fn install(app: &mut App, bus: BusId) -> bool {
    if app.has_resource::<Backend>() {
        return app.resource::<Backend>().export.is_some();
    }
    let export = {
        let mut dbus = app.resource_mut::<DBus>();
        match dbus.bus(bus) {
            Some(mut b) => {
                let spec = InterfaceSpec::new(IFACE)
                    .method("AddNotification", "ssa{sv}", "")
                    .method("RemoveNotification", "ss", "")
                    .signal("ActionInvoked", "sssav")
                    .property(
                        "SupportedOptions",
                        "a{sv}",
                        Access::Read,
                        Value::from_typed(&Notification::new()),
                    )
                    .property("version", "u", Access::Read, Value::U32(VERSION));
                b.export(PORTAL_PATH, spec)
                    .inspect_err(|e| tracing::error!("portal: exporting Notification: {e:?}"))
                    .ok()
            }
            None => {
                tracing::error!("portal: the session bus is not connected, no notifications");
                None
            }
        }
    };
    let exported = export.is_some();
    app.insert_resource(Backend { export });
    app.system(on_call);
    exported
}

fn on_call(app: &mut App, e: &MethodCallReceived) {
    if app.resource::<Backend>().export != Some(e.export) {
        return;
    }
    match e.call.member().as_str() {
        "AddNotification" => add(app, &e.call),
        "RemoveNotification" => remove(app, &e.call),
        _ => {}
    }
}

fn add(app: &mut App, call: &IncomingCall) {
    let Ok((app_id, id, notification)) = call.args::<(String, String, Notification)>() else {
        tracing::error!("portal: AddNotification: bad arguments");
        app.resource_mut::<DBus>()
            .reply_error(call, INVALID_ARGS, "Bad arguments");
        return;
    };
    let mut keys: Vec<&str> = notification.keys().map(String::as_str).collect();
    keys.sort_unstable();
    tracing::info!("portal: AddNotification app_id={app_id:?} id={id:?} keys={keys:?}");
    let Some(sender) = sender::find(app, &app_id) else {
        tracing::warn!("portal: AddNotification: no installed app {app_id:?}, refused");
        app.resource_mut::<DBus>()
            .reply_error(call, INVALID_ARGS, "Unknown app");
        return;
    };
    let card = {
        let installed = app.resource::<sender::Installed>();
        parse::notification(&sender, &notification, &installed.icon_dirs)
    };
    app.signal(PostNotification {
        app_id,
        id,
        notification: card,
    });
    app.resource_mut::<DBus>().reply(call, &());
}

fn remove(app: &mut App, call: &IncomingCall) {
    let Ok((app_id, id)) = call.args::<(String, String)>() else {
        tracing::error!("portal: RemoveNotification: bad arguments");
        app.resource_mut::<DBus>()
            .reply_error(call, INVALID_ARGS, "Bad arguments");
        return;
    };
    tracing::info!("portal: RemoveNotification app_id={app_id:?} id={id:?}");
    app.signal(WithdrawNotification { app_id, id });
    app.resource_mut::<DBus>().reply(call, &());
}

#[cfg(test)]
mod tests;
