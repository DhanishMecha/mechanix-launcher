//! The interface on the bus.
//!
//! `Inhibit(o handle, s app_id, s window, u flags, a{sv} options)`,
//! `CreateMonitor(o handle, o session_handle, s app_id, s window) → u` and
//! `QueryEndResponse(o session_handle)` are logged and answered at once:
//! nothing is held, and `CreateMonitor` answers `2` (failed), no monitor
//! being made yet. `StateChanged` is declared, not yet emitted.

use std::collections::HashMap;

use mecha_wayland::prelude::*;

use crate::PORTAL_PATH;

const IFACE: &str = "org.freedesktop.impl.portal.Inhibit";

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

/// `CreateMonitor`'s answer when no monitor was made.
const RESPONSE_FAILED: u32 = 2;

type Options = HashMap<String, Value>;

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
                    .method("Inhibit", "ossua{sv}", "")
                    .method("CreateMonitor", "ooss", "u")
                    .method("QueryEndResponse", "o", "")
                    .signal("StateChanged", "oa{sv}");
                b.export(PORTAL_PATH, spec)
                    .inspect_err(|e| tracing::error!("portal: exporting Inhibit: {e:?}"))
                    .ok()
            }
            None => {
                tracing::error!("portal: the session bus is not connected, no inhibit");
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
        "Inhibit" => inhibit(app, &e.call),
        "CreateMonitor" => create_monitor(app, &e.call),
        "QueryEndResponse" => query_end_response(app, &e.call),
        _ => {}
    }
}

fn inhibit(app: &mut App, call: &IncomingCall) {
    let Ok((handle, app_id, _window, flags, options)) =
        call.args::<(ObjectPath, String, String, u32, Options)>()
    else {
        refuse(app, call, "Inhibit");
        return;
    };
    let reason = match options.get("reason") {
        Some(Value::Str(reason)) => reason.as_str(),
        _ => "",
    };
    tracing::info!(
        "portal: Inhibit handle={} app_id={app_id:?} flags={flags} reason={reason:?}",
        handle.as_str()
    );
    app.resource_mut::<DBus>().reply(call, &());
}

fn create_monitor(app: &mut App, call: &IncomingCall) {
    let Ok((_handle, session, app_id, _window)) =
        call.args::<(ObjectPath, ObjectPath, String, String)>()
    else {
        refuse(app, call, "CreateMonitor");
        return;
    };
    tracing::info!(
        "portal: CreateMonitor session={} app_id={app_id:?}",
        session.as_str()
    );
    app.resource_mut::<DBus>().reply(call, &(RESPONSE_FAILED,));
}

fn query_end_response(app: &mut App, call: &IncomingCall) {
    let Ok((session,)) = call.args::<(ObjectPath,)>() else {
        refuse(app, call, "QueryEndResponse");
        return;
    };
    tracing::info!("portal: QueryEndResponse session={}", session.as_str());
    app.resource_mut::<DBus>().reply(call, &());
}

fn refuse(app: &mut App, call: &IncomingCall, method: &str) {
    tracing::error!("portal: {method}: bad arguments");
    app.resource_mut::<DBus>()
        .reply_error(call, INVALID_ARGS, "Bad arguments");
}

#[cfg(test)]
mod tests;
