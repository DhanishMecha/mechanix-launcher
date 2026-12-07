//! The interface on the bus, and the `Request` object of each inhibit.
//!
//! - `Inhibit(o handle, s app_id, s window, u flags, a{sv} options)` with
//!   exactly the idle flag exports an `org.freedesktop.impl.portal.Request`
//!   at `handle` and holds the screen awake for `app_id`
//!   ([`HoldAwake`], keyed by the handle) until the frontend calls `Close`
//!   on it ([`ReleaseAwake`]). Any other flag, alone or with idle, and an
//!   empty `app_id`, fail the call: nothing is exported or held.
//! - `CreateMonitor(o handle, o session_handle, s app_id, s window) → u`
//!   answers `2` (failed): no monitor is made yet. `StateChanged` is
//!   declared, not yet emitted.
//! - `QueryEndResponse(o session_handle)` is answered and does nothing.

use std::collections::HashMap;

use mecha_wayland::prelude::*;
use services::{HoldAwake, ReleaseAwake};

use crate::PORTAL_PATH;

const IFACE: &str = "org.freedesktop.impl.portal.Inhibit";
const REQUEST_IFACE: &str = "org.freedesktop.impl.portal.Request";

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const FAILED: &str = "org.freedesktop.portal.Error.Failed";

/// The only flag held: the session going idle (the screen blanking).
const IDLE: u32 = 8;

/// `CreateMonitor`'s answer when no monitor was made.
const RESPONSE_FAILED: u32 = 2;

type Options = HashMap<String, Value>;

struct Backend {
    bus: BusId,
    export: Option<ExportId>,
    /// The inhibits held: each one's `Request` and its handle.
    held: Vec<(ExportId, String)>,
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
    app.insert_resource(Backend {
        bus,
        export,
        held: Vec::new(),
    });
    app.system(on_call);
    exported
}

fn on_call(app: &mut App, e: &MethodCallReceived) {
    let (ours, request) = {
        let backend = app.resource::<Backend>();
        let request = backend.held.iter().position(|(id, _)| *id == e.export);
        (backend.export == Some(e.export), request)
    };
    if ours {
        match e.call.member().as_str() {
            "Inhibit" => inhibit(app, &e.call),
            "CreateMonitor" => create_monitor(app, &e.call),
            "QueryEndResponse" => query_end_response(app, &e.call),
            _ => {}
        }
    } else if let Some(i) = request
        && e.call.member().as_str() == "Close"
    {
        close(app, i);
        app.resource_mut::<DBus>().reply(&e.call, &());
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
        Some(Value::Str(reason)) => reason.clone(),
        _ => String::new(),
    };
    tracing::info!(
        "portal: Inhibit handle={} app_id={app_id:?} flags={flags} reason={reason:?}",
        handle.as_str()
    );
    let refusal = if app_id.is_empty() {
        Some("An app ID is needed")
    } else if flags != IDLE {
        Some("Inhibiting other than idle not supported")
    } else if app
        .resource::<Backend>()
        .held
        .iter()
        .any(|(_, h)| h == handle.as_str())
    {
        Some("Handle already in use")
    } else {
        None
    };
    if let Some(message) = refusal {
        tracing::warn!("portal: Inhibit refused: {message}");
        app.resource_mut::<DBus>()
            .reply_error(call, FAILED, message);
        return;
    }
    let request = {
        let bus = app.resource::<Backend>().bus;
        let mut dbus = app.resource_mut::<DBus>();
        dbus.bus(bus).and_then(|mut b| {
            let spec = InterfaceSpec::new(REQUEST_IFACE).method("Close", "", "");
            b.export(handle.clone(), spec)
                .inspect_err(|e| tracing::warn!("portal: exporting the request: {e:?}"))
                .ok()
        })
    };
    let Some(request) = request else {
        app.resource_mut::<DBus>()
            .reply_error(call, FAILED, "Could not export the request");
        return;
    };
    let key = handle.as_str().to_owned();
    app.resource_mut::<Backend>()
        .held
        .push((request, key.clone()));
    app.signal(HoldAwake {
        key,
        app: app_id,
        reason,
    });
    app.resource_mut::<DBus>().reply(call, &());
}

/// The frontend closed the `i`th inhibit: let go of it, and take its
/// `Request` off the bus.
fn close(app: &mut App, i: usize) {
    let (request, key) = app.resource_mut::<Backend>().held.swap_remove(i);
    tracing::info!("portal: inhibit {key} closed");
    if let Some(mut b) = app.resource_mut::<DBus>().bus(request.bus) {
        b.unexport(request);
    }
    app.signal(ReleaseAwake { key });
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
