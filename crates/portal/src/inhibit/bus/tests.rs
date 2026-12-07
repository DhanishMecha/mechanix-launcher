use dbus::fake::{FakeBus, UNIQUE};

use super::*;

const FRONTEND: &str = ":1.9";
const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_9/t";
const SESSION: &str = "/org/freedesktop/portal/desktop/session/1_9/s";

fn backend() -> FakeBus {
    let mut bus = FakeBus::new();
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

#[test]
fn an_inhibit_is_answered() {
    let mut bus = backend();
    let options = Options::from([("reason".to_owned(), Value::Str("Playing".into()))]);
    let answer = ask(
        &mut bus,
        call("Inhibit").with_body(&(path(HANDLE), "org.example.Video", "", 8u32, options)),
    );
    assert_eq!(answer.error_name(), None);
    assert!(answer.body::<()>().is_ok());
}

#[test]
fn a_monitor_is_not_made_yet() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call("CreateMonitor").with_body(&(path(HANDLE), path(SESSION), "org.example.Video", "")),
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
    assert_eq!(answer.error_name(), None);
}

#[test]
fn bad_arguments_are_refused() {
    let mut bus = backend();
    for member in ["Inhibit", "CreateMonitor", "QueryEndResponse"] {
        let answer = ask(
            &mut bus,
            call(member).with_body(&("org.example.Video", 7u32)),
        );
        assert_eq!(
            answer.error_name().map(|n| n.as_str()),
            Some(INVALID_ARGS),
            "{member}"
        );
    }
}
