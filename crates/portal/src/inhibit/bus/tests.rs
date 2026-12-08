use dbus::fake::{FakeBus, UNIQUE};
use services::{KeepAwake, KeepAwakeModule, SessionLockChanged};

use super::*;

const FRONTEND: &str = ":1.9";
/// A second frontend, as after a restart while the first is still going.
const RESTARTED: &str = ":1.10";
const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_9/t";
const OTHER: &str = "/org/freedesktop/portal/desktop/request/1_9/u";
const SESSION: &str = "/org/freedesktop/portal/desktop/session/1_9/s";
const VIDEO: &str = "org.example.Video";

/// The backend beside the real keep-awake service.
fn backend() -> FakeBus {
    let mut bus = FakeBus::new();
    bus.app.add_module(KeepAwakeModule);
    assert!(install(&mut bus.app, BusId::Session));
    bus.turn();
    bus.received();
    bus
}

fn call(member: &'static str) -> Message {
    Message::method_call(PORTAL_PATH, member)
        .with_interface(IFACE)
        .with_destination(UNIQUE)
        .with_sender(FRONTEND)
}

fn path(p: &str) -> ObjectPath {
    ObjectPath::new(p).unwrap()
}

/// Sends `msg`, and returns the answer to it.
fn ask(bus: &mut FakeBus, msg: Message) -> Message {
    let serial = bus.send(msg);
    bus.turn();
    bus.received()
        .into_iter()
        .find(|m| m.reply_serial() == Some(serial))
        .expect("an answer")
}

fn inhibit(bus: &mut FakeBus, handle: &str, app_id: &str, flags: u32) -> Message {
    inhibit_from(bus, FRONTEND, handle, app_id, flags)
}

fn inhibit_from(
    bus: &mut FakeBus,
    sender: &'static str,
    handle: &str,
    app_id: &str,
    flags: u32,
) -> Message {
    let options = Options::from([("reason".to_owned(), Value::Str("Playing".into()))]);
    ask(
        bus,
        call("Inhibit")
            .with_sender(sender)
            .with_body(&(path(handle), app_id, "", flags, options)),
    )
}

/// `name` leaves the bus.
fn leave(bus: &mut FakeBus, name: &'static str) {
    bus.send(
        Message::signal(
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
        )
        .with_sender("org.freedesktop.DBus")
        .with_body(&(name, name, "")),
    );
    bus.turn();
}

/// The frontend closes the `Request` at `handle`.
fn close(bus: &mut FakeBus, handle: &'static str) -> Message {
    ask(
        bus,
        Message::method_call(handle, "Close")
            .with_interface(REQUEST_IFACE)
            .with_destination(UNIQUE)
            .with_sender(FRONTEND),
    )
}

/// The apps keeping the screen awake, as (app, reasons) pairs.
fn holds(bus: &FakeBus) -> Vec<(String, Vec<String>)> {
    bus.app
        .resource::<KeepAwake>()
        .apps
        .iter()
        .map(|h| (h.app.clone(), h.reasons.clone()))
        .collect()
}

fn video() -> Vec<(String, Vec<String>)> {
    vec![(VIDEO.into(), vec!["Playing".into()])]
}

fn error(answer: &Message) -> Option<&str> {
    answer.error_name().map(|n| n.as_str())
}

#[test]
fn an_idle_inhibit_holds_until_closed() {
    let mut bus = backend();

    let answer = inhibit(&mut bus, HANDLE, VIDEO, IDLE);
    assert_eq!(error(&answer), None);
    assert!(answer.body::<()>().is_ok());
    assert_eq!(holds(&bus), video());

    assert_eq!(error(&close(&mut bus, HANDLE)), None);
    assert_eq!(holds(&bus), []);
    assert!(!bus.app.resource::<KeepAwake>().any());

    // Its `Request` is gone with it.
    assert!(error(&close(&mut bus, HANDLE)).is_some());
}

#[test]
fn closing_one_inhibit_keeps_the_others() {
    let mut bus = backend();
    inhibit(&mut bus, HANDLE, VIDEO, IDLE);
    inhibit(&mut bus, OTHER, VIDEO, IDLE);
    assert_eq!(
        holds(&bus),
        [(VIDEO.into(), vec!["Playing".into(), "Playing".into()])]
    );

    close(&mut bus, HANDLE);
    assert_eq!(holds(&bus), video());
}

#[test]
fn the_frontend_leaving_releases_its_inhibits() {
    let mut bus = backend();
    inhibit_from(&mut bus, FRONTEND, HANDLE, VIDEO, IDLE);
    inhibit_from(&mut bus, FRONTEND, OTHER, VIDEO, IDLE);
    const MUSIC: &str = "/org/freedesktop/portal/desktop/request/1_10/m";
    inhibit_from(&mut bus, RESTARTED, MUSIC, "org.example.Music", IDLE);

    leave(&mut bus, FRONTEND);

    assert_eq!(
        holds(&bus),
        [("org.example.Music".into(), vec!["Playing".into()])]
    );
    assert!(error(&close(&mut bus, HANDLE)).is_some(), "its requests go");
    assert!(error(&close(&mut bus, OTHER)).is_some());
    assert_eq!(error(&close(&mut bus, MUSIC)), None, "the other's stays");
    assert_eq!(holds(&bus), []);
}

#[test]
fn another_name_leaving_changes_nothing() {
    let mut bus = backend();
    inhibit(&mut bus, HANDLE, VIDEO, IDLE);

    leave(&mut bus, ":1.42");

    assert_eq!(holds(&bus), video());
    assert_eq!(error(&close(&mut bus, HANDLE)), None);
}

#[test]
fn flags_other_than_idle_are_refused() {
    let mut bus = backend();
    // Logout, user switch, suspend, idle with suspend, and none.
    for flags in [1, 2, 4, IDLE | 4, 0] {
        let answer = inhibit(&mut bus, HANDLE, VIDEO, flags);
        assert_eq!(error(&answer), Some(FAILED), "flags {flags}");
        assert_eq!(holds(&bus), [], "flags {flags}");
        assert!(error(&close(&mut bus, HANDLE)).is_some(), "flags {flags}");
    }
}

#[test]
fn an_empty_app_id_is_refused() {
    let mut bus = backend();
    let answer = inhibit(&mut bus, HANDLE, "", IDLE);
    assert_eq!(error(&answer), Some(FAILED));
    assert_eq!(holds(&bus), []);
}

#[test]
fn a_handle_in_use_is_refused() {
    let mut bus = backend();
    inhibit(&mut bus, HANDLE, VIDEO, IDLE);
    let answer = inhibit(&mut bus, HANDLE, "org.example.Other", IDLE);
    assert_eq!(error(&answer), Some(FAILED));
    assert_eq!(holds(&bus), video());
}

/// One `StateChanged`: its destination, session, `screensaver-active`
/// and `session-state`.
type State = (String, String, bool, u32);

/// The `StateChanged` signals among `msgs`.
fn states(msgs: Vec<Message>) -> Vec<State> {
    msgs.into_iter()
        .filter(|m| {
            m.kind() == MessageKind::Signal
                && m.member().is_some_and(|n| n.as_str() == "StateChanged")
        })
        .map(|m| {
            let to = m
                .destination()
                .map(|d| d.as_str().to_owned())
                .unwrap_or_default();
            let (session, state) = m.body::<(ObjectPath, Options)>().expect("oa{sv}");
            let active = match state.get("screensaver-active") {
                Some(Value::Bool(b)) => *b,
                other => panic!("screensaver-active: {other:?}"),
            };
            let session_state = match state.get("session-state") {
                Some(Value::U32(u)) => *u,
                other => panic!("session-state: {other:?}"),
            };
            (to, session.as_str().to_owned(), active, session_state)
        })
        .collect()
}

fn state(session: &str, active: bool) -> State {
    (FRONTEND.into(), session.into(), active, SESSION_RUNNING)
}

/// Asks for a monitor at `session`: its answer, and the states sent with it.
fn monitor(bus: &mut FakeBus, session: &str) -> (u32, Vec<State>) {
    let serial =
        bus.send(call("CreateMonitor").with_body(&(path(HANDLE), path(session), VIDEO, "")));
    bus.turn();
    let msgs = bus.received();
    let answer = msgs
        .iter()
        .find(|m| m.reply_serial() == Some(serial))
        .expect("an answer")
        .body::<(u32,)>()
        .expect("u")
        .0;
    (answer, states(msgs))
}

/// The session locks (`true`) or unlocks: the states sent.
fn lock(bus: &mut FakeBus, locked: bool) -> Vec<State> {
    bus.app.signal(SessionLockChanged(locked));
    bus.turn();
    states(bus.received())
}

/// The frontend closes the `Session` at `session`.
fn close_session(bus: &mut FakeBus, session: &'static str) -> Message {
    ask(
        bus,
        Message::method_call(session, "Close")
            .with_interface(SESSION_IFACE)
            .with_destination(UNIQUE)
            .with_sender(FRONTEND),
    )
}

#[test]
fn a_monitor_gets_the_state_at_once() {
    let mut bus = backend();
    let (answer, sent) = monitor(&mut bus, SESSION);
    assert_eq!(answer, RESPONSE_SUCCESS);
    assert_eq!(sent, [state(SESSION, false)]);
}

#[test]
fn a_monitor_made_while_locked_says_so() {
    let mut bus = backend();
    lock(&mut bus, true);
    let (_, sent) = monitor(&mut bus, SESSION);
    assert_eq!(sent, [state(SESSION, true)]);
}

#[test]
fn every_monitor_hears_locking_and_unlocking() {
    let mut bus = backend();
    const OTHER_SESSION: &str = "/org/freedesktop/portal/desktop/session/1_9/r";
    monitor(&mut bus, SESSION);
    monitor(&mut bus, OTHER_SESSION);

    let mut sent = lock(&mut bus, true);
    sent.sort();
    assert_eq!(sent, [state(OTHER_SESSION, true), state(SESSION, true)]);
    assert_eq!(lock(&mut bus, true), [], "no change, nothing sent");
    assert_eq!(lock(&mut bus, false).len(), 2);
}

#[test]
fn a_closed_monitor_hears_no_more() {
    let mut bus = backend();
    monitor(&mut bus, SESSION);

    assert_eq!(error(&close_session(&mut bus, SESSION)), None);
    assert_eq!(lock(&mut bus, true), []);
    assert!(
        error(&close_session(&mut bus, SESSION)).is_some(),
        "it is gone"
    );
}

#[test]
fn a_session_handle_in_use_is_refused() {
    let mut bus = backend();
    monitor(&mut bus, SESSION);
    let (answer, sent) = monitor(&mut bus, SESSION);
    assert_eq!(answer, RESPONSE_FAILED);
    assert_eq!(sent, []);
    assert_eq!(lock(&mut bus, true).len(), 1, "the first still hears");
}

#[test]
fn the_frontend_leaving_closes_its_monitors() {
    let mut bus = backend();
    monitor(&mut bus, SESSION);

    leave(&mut bus, FRONTEND);

    assert_eq!(lock(&mut bus, true), []);
    assert!(error(&close_session(&mut bus, SESSION)).is_some());
}

#[test]
fn a_query_end_response_is_answered() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call("QueryEndResponse").with_body(&(path(SESSION),)),
    );
    assert_eq!(error(&answer), None);
}

#[test]
fn bad_arguments_are_refused() {
    let mut bus = backend();
    for member in ["Inhibit", "CreateMonitor", "QueryEndResponse"] {
        let answer = ask(&mut bus, call(member).with_body(&(VIDEO, 7u32)));
        assert_eq!(error(&answer), Some(INVALID_ARGS), "{member}");
    }
}
