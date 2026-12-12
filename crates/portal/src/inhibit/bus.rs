//! The interface on the bus, and the `Request` object of each inhibit.
//!
//! - `Inhibit(o handle, s app_id, s window, u flags, a{sv} options)`
//!   exports `org.freedesktop.impl.portal.Request` at `handle` and, for
//!   `app_id` (`super::hold`), holds the screen on for idle and the
//!   system running for suspend, until the frontend calls `Close` on it.
//!   Logout or user switch, alone or with others, fails the call and
//!   nothing is exported. A `Request` that cannot be exported
//!   fails it too: nothing could `Close` it.
//! - `CreateMonitor` answers that it failed: monitors are not served yet.
//! - `QueryEndResponse` is answered and does nothing.
//!
//! The frontend leaving the bus (a crash, a restart) releases every
//! inhibit it asked for: nobody is left to `Close` them.
//!
//! Not used: `window`.

use std::collections::HashMap;

use mecha_wayland::dbus::BusName;
use mecha_wayland::prelude::*;

use super::hold::{self, Kind};
use crate::PORTAL_PATH;

const IFACE: &str = "org.freedesktop.impl.portal.Inhibit";
const REQUEST_IFACE: &str = "org.freedesktop.impl.portal.Request";

const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";
const FAILED: &str = "org.freedesktop.portal.Error.Failed";

/// The system suspending.
const SUSPEND: u32 = 4;
/// The session going idle (the screen blanking).
const IDLE: u32 = 8;

/// `CreateMonitor`'s answer when no monitor was made.
const MONITOR_FAILED: u32 = 2;

type Options = HashMap<String, Value>;
type InhibitArgs = (ObjectPath, String, String, u32, Options);

/// An inhibit, until the frontend closes it.
struct Inhibit {
    /// Its handle, where its `Request` is.
    handle: String,
    request: ExportId,
    /// The unique name of the frontend that asked for it.
    sender: Option<BusName>,
}

struct Backend {
    bus: BusId,
    export: Option<ExportId>,
    inhibits: Vec<Inhibit>,
    /// Each frontend holding an inhibit, watched for leaving the bus.
    watched: Vec<(BusName, OwnerWatch)>,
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
        inhibits: Vec::new(),
        watched: Vec::new(),
    });
    app.system(on_call).system(on_vanished);
    exported
}

fn on_call(app: &mut App, e: &MethodCallReceived) {
    let (ours, request) = {
        let backend = app.resource::<Backend>();
        let request = backend.inhibits.iter().position(|i| i.request == e.export);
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
    let Ok((handle, app_id, _window, flags, options)) = call.args::<InhibitArgs>() else {
        refuse(app, call, "Inhibit");
        return;
    };
    let reason = options
        .get("reason")
        .and_then(|v| v.get::<String>().ok())
        .unwrap_or_default();
    tracing::info!(
        "portal: Inhibit handle={} app_id={app_id:?} flags={flags} reason={reason:?}",
        handle.as_str()
    );
    if flags & !(IDLE | SUSPEND) != 0 {
        let message = "Inhibiting other than idle or suspend not supported";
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
    let sender = call.sender().cloned();
    app.resource_mut::<Backend>().inhibits.push(Inhibit {
        handle: handle.as_str().to_owned(),
        request,
        sender: sender.clone(),
    });
    if let Some(sender) = sender {
        watch(app, sender);
    }
    for (flag, kind) in [(IDLE, Kind::Screen), (SUSPEND, Kind::System)] {
        if flags & flag != 0 {
            hold::take(app, handle.as_str(), kind, &app_id, &reason);
        }
    }
    app.resource_mut::<DBus>().reply(call, &());
}

/// The frontend closed the `i`th inhibit: end it, and stop watching its
/// frontend if that holds nothing more.
fn close(app: &mut App, i: usize) {
    let inhibit = app.resource_mut::<Backend>().inhibits.swap_remove(i);
    tracing::info!("portal: inhibit {} closed", inhibit.handle);
    let sender = inhibit.sender.clone();
    end(app, inhibit);
    if let Some(sender) = sender {
        unwatch_if_idle(app, &sender);
    }
}

/// Let go of `inhibit`'s holds, and take its `Request` off the bus.
fn end(app: &mut App, inhibit: Inhibit) {
    hold::release(app, &inhibit.handle);
    if let Some(mut b) = app.resource_mut::<DBus>().bus(inhibit.request.bus) {
        b.unexport(inhibit.request);
    }
}

/// Watch `sender` leave the bus, if not yet. One that left before the
/// watch is in place is said gone at once.
fn watch(app: &mut App, sender: BusName) {
    let (bus, watched) = {
        let backend = app.resource::<Backend>();
        let watched = backend.watched.iter().any(|(s, _)| *s == sender);
        (backend.bus, watched)
    };
    if watched {
        return;
    }
    let watch = app
        .resource_mut::<DBus>()
        .bus(bus)
        .map(|mut b| b.watch_owner(sender.clone()));
    if let Some(watch) = watch {
        app.resource_mut::<Backend>().watched.push((sender, watch));
    }
}

/// Stop watching `sender` if it holds no inhibit.
fn unwatch_if_idle(app: &mut App, sender: &BusName) {
    let watch = {
        let mut backend = app.resource_mut::<Backend>();
        if backend
            .inhibits
            .iter()
            .any(|i| i.sender.as_ref() == Some(sender))
        {
            return;
        }
        let Some(at) = backend.watched.iter().position(|(s, _)| s == sender) else {
            return;
        };
        backend.watched.swap_remove(at).1
    };
    if let Some(mut b) = app.resource_mut::<DBus>().bus(watch.bus) {
        b.unwatch_owner(watch);
    }
}

/// A frontend holding inhibits left the bus: end them all.
fn on_vanished(app: &mut App, e: &OwnerChanged) {
    if e.owner.is_some() {
        return;
    }
    let gone: Vec<Inhibit> = {
        let mut backend = app.resource_mut::<Backend>();
        let Some(at) = backend.watched.iter().position(|(_, w)| *w == e.watch) else {
            return;
        };
        let (sender, _) = backend.watched.swap_remove(at);
        let (gone, kept) = std::mem::take(&mut backend.inhibits)
            .into_iter()
            .partition(|i| i.sender.as_ref() == Some(&sender));
        backend.inhibits = kept;
        gone
    };
    if let Some(mut b) = app.resource_mut::<DBus>().bus(e.watch.bus) {
        b.unwatch_owner(e.watch);
    }
    tracing::warn!(
        "portal: the frontend {} left the bus: releasing {} inhibit(s)",
        e.name.as_str(),
        gone.len()
    );
    for inhibit in gone {
        end(app, inhibit);
    }
}

fn create_monitor(app: &mut App, call: &IncomingCall) {
    let Ok((_handle, session, app_id, _window)) =
        call.args::<(ObjectPath, ObjectPath, String, String)>()
    else {
        refuse(app, call, "CreateMonitor");
        return;
    };
    tracing::info!(
        "portal: CreateMonitor session={} app_id={app_id:?}: not served",
        session.as_str()
    );
    app.resource_mut::<DBus>().reply(call, &(MONITOR_FAILED,));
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
