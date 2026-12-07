use dbus::fake::{FakeBus, UNIQUE};
use services::{KeepAwake, KeepAwakeModule};

use super::*;

const FRONTEND: &str = ":1.9";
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
    let options = Options::from([("reason".to_owned(), Value::Str("Playing".into()))]);
    ask(
        bus,
        call("Inhibit").with_body(&(path(handle), app_id, "", flags, options)),
    )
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

#[test]
fn a_monitor_is_not_made_yet() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call("CreateMonitor").with_body(&(path(HANDLE), path(SESSION), VIDEO, "")),
    );
    assert_eq!(answer.body::<(u32,)>().expect("u").0, RESPONSE_FAILED);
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
