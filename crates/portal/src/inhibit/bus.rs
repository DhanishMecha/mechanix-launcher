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
//!
//! The frontend leaving the bus (a crash, a restart) releases every
//! inhibit it asked for: nobody is left to `Close` them.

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
    /// `NameOwnerChanged` for names that lost their owner.
    vanished: Option<MatchId>,
    held: Vec<Held>,
}

/// An inhibit being held.
struct Held {
    /// Its `Request`.
    request: ExportId,
    /// Its handle, also the key of its hold.
    handle: String,
    /// The unique name of the frontend that asked for it.
    sender: String,
}
impl Resource for Backend {}

/// Export the interface on `bus`; false if that failed.
pub(super) fn install(app: &mut App, bus: BusId) -> bool {
    if app.has_resource::<Backend>() {
        return app.resource::<Backend>().export.is_some();
    }
    let (export, vanished) = {
        let mut dbus = app.resource_mut::<DBus>();
        match dbus.bus(bus) {
            Some(mut b) => {
                let spec = InterfaceSpec::new(IFACE)
                    .method("Inhibit", "ossua{sv}", "")
                    .method("CreateMonitor", "ooss", "u")
                    .method("QueryEndResponse", "o", "")
                    .signal("StateChanged", "oa{sv}");
                let export = b
                    .export(PORTAL_PATH, spec)
                    .inspect_err(|e| tracing::error!("portal: exporting Inhibit: {e:?}"))
                    .ok();
                let vanished = b.add_match(
                    MatchRule::signal()
                        .sender("org.freedesktop.DBus")
                        .interface("org.freedesktop.DBus")
                        .member("NameOwnerChanged")
                        .arg(2, ""),
                );
                (export, Some(vanished))
            }
            None => {
                tracing::error!("portal: the session bus is not connected, no inhibit");
                (None, None)
            }
        }
    };
    let exported = export.is_some();
    app.insert_resource(Backend {
        bus,
        export,
        vanished,
        held: Vec::new(),
    });
    app.system(on_call).system(on_vanished);
    exported
}

fn on_call(app: &mut App, e: &MethodCallReceived) {
    let (ours, request) = {
        let backend = app.resource::<Backend>();
        let request = backend.held.iter().position(|h| h.request == e.export);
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
        .any(|h| h.handle == handle.as_str())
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
    app.resource_mut::<Backend>().held.push(Held {
        request,
        handle: key.clone(),
        sender: call
            .sender()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_default(),
    });
    app.signal(HoldAwake {
        key,
        app: app_id,
        reason,
    });
    app.resource_mut::<DBus>().reply(call, &());
}

/// The frontend closed the `i`th inhibit: let go of it.
fn close(app: &mut App, i: usize) {
    let held = app.resource_mut::<Backend>().held.swap_remove(i);
    tracing::info!("portal: inhibit {} closed", held.handle);
    release(app, held);
}

/// A name left the bus: if it was a frontend, let go of its inhibits.
fn on_vanished(app: &mut App, e: &SignalReceived) {
    let ours = {
        let backend = app.resource::<Backend>();
        e.bus == backend.bus && backend.vanished.is_some_and(|m| e.matches.contains(&m))
    };
    if !ours {
        return;
    }
    let Ok((name, _, _)) = e.msg.body::<(String, String, String)>() else {
        return;
    };
    let gone: Vec<Held> = {
        let mut backend = app.resource_mut::<Backend>();
        let (gone, kept) = std::mem::take(&mut backend.held)
            .into_iter()
            .partition(|h| h.sender == name);
        backend.held = kept;
        gone
    };
    if !gone.is_empty() {
        tracing::warn!(
            "portal: the frontend {name} left the bus: releasing {} inhibit(s)",
            gone.len()
        );
    }
    for held in gone {
        release(app, held);
    }
}

/// Take `held`'s `Request` off the bus and let go of its hold.
fn release(app: &mut App, held: Held) {
    if let Some(mut b) = app.resource_mut::<DBus>().bus(held.request.bus) {
        b.unexport(held.request);
    }
    app.signal(ReleaseAwake { key: held.handle });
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
