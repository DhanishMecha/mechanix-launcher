//! Holding the device awake through mxpowerd, which serves
//! `org.freedesktop.ScreenSaver` (keep the screen on) and
//! `org.freedesktop.PowerManagement.Inhibit` (keep the system running,
//! the screen may go off): the launcher asks as any app would.
//!
//! [`take`] calls `Inhibit(app_id, reason)` on the [`Kind`]'s interface
//! and keeps the cookie it answers with; [`release`] calls
//! `UnInhibit(cookie)` there, for every hold under the key. One released
//! before its cookie came is let go as soon as it comes. A failed
//! `Inhibit` (mxpowerd not running) is logged and forgotten: nothing is
//! held, and releasing it does nothing. If the launcher goes, mxpowerd
//! lets go of its holds by itself.

use mecha_wayland::prelude::*;

const SCREEN_SAVER: &str = "org.freedesktop.ScreenSaver";
const SCREEN_SAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
const POWER_MANAGEMENT: &str = "org.freedesktop.PowerManagement";
const POWER_MANAGEMENT_PATH: &str = "/org/freedesktop/PowerManagement/Inhibit";
const POWER_MANAGEMENT_INTERFACE: &str = "org.freedesktop.PowerManagement.Inhibit";

/// What a hold keeps awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The screen: `org.freedesktop.ScreenSaver`.
    Screen,
    /// The system, the screen may go off:
    /// `org.freedesktop.PowerManagement.Inhibit`.
    System,
}

impl Kind {
    /// Its (name, path, interface) on the bus.
    fn service(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Kind::Screen => (SCREEN_SAVER, SCREEN_SAVER_PATH, SCREEN_SAVER),
            Kind::System => (
                POWER_MANAGEMENT,
                POWER_MANAGEMENT_PATH,
                POWER_MANAGEMENT_INTERFACE,
            ),
        }
    }
}

/// Where a hold is.
enum State {
    /// `Inhibit` was called; its cookie is yet to come.
    Asking(CallId),
    /// Held under this cookie.
    Held(u32),
}

struct Hold {
    /// Whose hold it is: the inhibit's handle.
    key: String,
    kind: Kind,
    state: State,
}

struct Holds {
    bus: BusId,
    holds: Vec<Hold>,
    /// Released while asking: let go once their cookie comes.
    dropped: Vec<(CallId, Kind)>,
}
impl Resource for Holds {}

pub(super) fn install(app: &mut App, bus: BusId) {
    if app.has_resource::<Holds>() {
        return;
    }
    app.insert_resource(Holds {
        bus,
        holds: Vec::new(),
        dropped: Vec::new(),
    });
    app.system(on_reply);
}

/// Hold what `kind` keeps awake for `app_id`, giving `reason`, until
/// [`release`] with `key`.
pub(super) fn take(app: &mut App, key: &str, kind: Kind, app_id: &str, reason: &str) {
    let bus = app.resource::<Holds>().bus;
    let (name, path, interface) = kind.service();
    let call = {
        let mut dbus = app.resource_mut::<DBus>();
        dbus.bus(bus).map(|b| {
            b.object(name, path)
                .call(interface, "Inhibit", &(app_id, reason))
        })
    };
    let Some(call) = call else {
        tracing::error!("portal: the session bus is not connected, {key} not held");
        return;
    };
    app.resource_mut::<Holds>().holds.push(Hold {
        key: key.to_owned(),
        kind,
        state: State::Asking(call),
    });
}

/// Let go of `key`'s holds, if there are any.
pub(super) fn release(app: &mut App, key: &str) {
    let released: Vec<Hold> = {
        let mut holds = app.resource_mut::<Holds>();
        let (released, kept) = std::mem::take(&mut holds.holds)
            .into_iter()
            .partition(|h| h.key == key);
        holds.holds = kept;
        released
    };
    for hold in released {
        match hold.state {
            State::Asking(call) => app.resource_mut::<Holds>().dropped.push((call, hold.kind)),
            State::Held(cookie) => uninhibit(app, hold.kind, cookie),
        }
    }
}

fn uninhibit(app: &mut App, kind: Kind, cookie: u32) {
    let bus = app.resource::<Holds>().bus;
    let (name, path, interface) = kind.service();
    if let Some(b) = app.resource_mut::<DBus>().bus(bus) {
        b.object(name, path)
            .call_no_reply(interface, "UnInhibit", &(cookie,));
    }
}

/// `Inhibit`'s cookie, or why there is none.
fn cookie(e: &MethodReply) -> Result<u32, String> {
    let msg = e.result.as_ref().map_err(|error| format!("{error:?}"))?;
    let (cookie,) = msg.body::<(u32,)>().map_err(|error| format!("{error:?}"))?;
    Ok(cookie)
}

fn on_reply(app: &mut App, e: &MethodReply) {
    let asking = app
        .resource::<Holds>()
        .holds
        .iter()
        .position(|h| matches!(h.state, State::Asking(call) if call == e.call));
    if let Some(i) = asking {
        match cookie(e) {
            Ok(cookie) => {
                let mut holds = app.resource_mut::<Holds>();
                let hold = &mut holds.holds[i];
                tracing::info!("portal: {} held, cookie {cookie}", hold.key);
                hold.state = State::Held(cookie);
            }
            Err(error) => {
                let hold = app.resource_mut::<Holds>().holds.swap_remove(i);
                tracing::warn!("portal: {} not held: {error}", hold.key);
            }
        }
        return;
    }
    let dropped = {
        let mut holds = app.resource_mut::<Holds>();
        let at = holds.dropped.iter().position(|(c, _)| *c == e.call);
        at.map(|i| holds.dropped.swap_remove(i))
    };
    if let Some((_, kind)) = dropped
        && let Ok(cookie) = cookie(e)
    {
        uninhibit(app, kind, cookie);
    }
}

#[cfg(test)]
mod tests;
