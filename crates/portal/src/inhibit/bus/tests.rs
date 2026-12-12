use dbus::fake::{FakeBus, UNIQUE};

use super::*;

const FRONTEND: &str = ":1.9";
const H1: &str = "/org/freedesktop/portal/desktop/request/1_9/t1";
const H2: &str = "/org/freedesktop/portal/desktop/request/1_9/t2";
const SESSION: &str = "/org/freedesktop/portal/desktop/session/1_9/s1";

const LOGOUT: u32 = 1;
const USER_SWITCH: u32 = 2;

/// The whole interface, holds included.
fn backend() -> FakeBus {
    let mut bus = FakeBus::new();
    assert!(crate::inhibit::install(&mut bus.app, BusId::Session));
    bus.turn();
    bus.received();
    bus
}

fn call(path: &'static str, iface: &'static str, member: &'static str) -> Message {
    Message::method_call(path, member)
        .with_interface(iface)
        .with_destination(UNIQUE)
        .with_sender(FRONTEND)
}

/// Send `msg`; its answer, and the calls the backend made meanwhile,
/// but those to the bus daemon (watching the frontend).
fn exchange(bus: &mut FakeBus, msg: Message) -> (Message, Vec<Message>) {
    let serial = bus.send(msg);
    bus.turn();
    let (answers, calls): (Vec<Message>, Vec<Message>) = bus
        .received()
        .into_iter()
        .filter(|m| {
            let to_daemon = m
                .destination()
                .is_some_and(|d| d.as_str() == "org.freedesktop.DBus");
            m.reply_serial() == Some(serial) || (m.kind() == MessageKind::MethodCall && !to_daemon)
        })
        .partition(|m| m.reply_serial() == Some(serial));
    (answers.into_iter().next().expect("an answer"), calls)
}

/// Send `msg`, and take its answer.
fn ask(bus: &mut FakeBus, msg: Message) -> Message {
    exchange(bus, msg).0
}

fn inhibit_call(handle: &'static str, app_id: &str, flags: u32) -> Message {
    let options = Options::from([("reason".to_owned(), Value::Str("Playing".into()))]);
    call(PORTAL_PATH, IFACE, "Inhibit").with_body(&(
        ObjectPath::from(handle),
        app_id,
        "wayland:abc",
        flags,
        options,
    ))
}

fn inhibit(bus: &mut FakeBus, handle: &'static str, app_id: &str, flags: u32) -> Message {
    ask(bus, inhibit_call(handle, app_id, flags))
}

fn close_call(handle: &'static str) -> Message {
    call(handle, REQUEST_IFACE, "Close")
}

fn close(bus: &mut FakeBus, handle: &'static str) -> Message {
    ask(bus, close_call(handle))
}

/// Each call's member and its destination.
fn calls(msgs: &[Message]) -> Vec<(&str, &str)> {
    msgs.iter()
        .map(|m| {
            (
                m.member().map_or("", |x| x.as_str()),
                m.destination().map_or("", |x| x.as_str()),
            )
        })
        .collect()
}

fn error_name(m: &Message) -> Option<&str> {
    m.error_name().map(|n| n.as_str())
}

/// The handles of the inhibits held.
fn handles(bus: &FakeBus) -> Vec<&str> {
    let backend = bus.app.resource::<Backend>();
    backend.inhibits.iter().map(|i| i.handle.as_str()).collect()
}

#[test]
fn an_idle_inhibit_lasts_until_closed() {
    let mut bus = backend();
    let answer = inhibit(&mut bus, H1, "org.example.Video", IDLE);
    assert_eq!(answer.kind(), MessageKind::MethodReturn);
    assert_eq!(handles(&bus), [H1]);

    assert_eq!(close(&mut bus, H1).kind(), MessageKind::MethodReturn);
    assert!(handles(&bus).is_empty());
    // Its `Request` left the bus with it.
    assert_eq!(close(&mut bus, H1).kind(), MessageKind::Error);
}

#[test]
fn an_inhibit_holds_through_the_screen_saver_until_closed() {
    let mut bus = backend();
    let (_, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Video", IDLE));
    assert_eq!(calls(&made), [("Inhibit", "org.freedesktop.ScreenSaver")]);
    assert_eq!(
        made[0].body::<(String, String)>().unwrap(),
        ("org.example.Video".into(), "Playing".into())
    );
    bus.reply(&made[0], &(7u32,));
    bus.turn();

    let (_, made) = exchange(&mut bus, close_call(H1));
    assert_eq!(calls(&made), [("UnInhibit", "org.freedesktop.ScreenSaver")]);
    assert_eq!(made[0].body::<(u32,)>().unwrap(), (7,));
}

#[test]
fn a_suspend_inhibit_holds_through_power_management_until_closed() {
    let mut bus = backend();
    let (answer, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Music", SUSPEND));
    assert_eq!(answer.kind(), MessageKind::MethodReturn);
    assert_eq!(
        calls(&made),
        [("Inhibit", "org.freedesktop.PowerManagement")]
    );
    assert_eq!(
        made[0].body::<(String, String)>().unwrap(),
        ("org.example.Music".into(), "Playing".into())
    );
    bus.reply(&made[0], &(8u32,));
    bus.turn();

    let (_, made) = exchange(&mut bus, close_call(H1));
    assert_eq!(
        calls(&made),
        [("UnInhibit", "org.freedesktop.PowerManagement")]
    );
    assert_eq!(made[0].body::<(u32,)>().unwrap(), (8,));
}

#[test]
fn idle_and_suspend_together_take_both_holds_and_close_together() {
    let mut bus = backend();
    let (answer, made) = exchange(
        &mut bus,
        inhibit_call(H1, "org.example.Video", IDLE | SUSPEND),
    );
    assert_eq!(answer.kind(), MessageKind::MethodReturn);
    assert_eq!(
        calls(&made),
        [
            ("Inhibit", "org.freedesktop.ScreenSaver"),
            ("Inhibit", "org.freedesktop.PowerManagement"),
        ]
    );
    bus.reply(&made[0], &(1u32,));
    bus.reply(&made[1], &(2u32,));
    bus.turn();

    let (_, mut made) = exchange(&mut bus, close_call(H1));
    made.sort_by_key(|m| m.body::<(u32,)>().unwrap());
    assert_eq!(
        calls(&made),
        [
            ("UnInhibit", "org.freedesktop.ScreenSaver"),
            ("UnInhibit", "org.freedesktop.PowerManagement"),
        ]
    );
}

#[test]
fn a_refused_inhibit_holds_nothing() {
    let mut bus = backend();
    let (answer, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Video", LOGOUT));
    assert_eq!(error_name(&answer), Some(FAILED));
    assert!(made.is_empty());

    inhibit(&mut bus, H1, "org.example.Video", IDLE);
    // The path is taken: refused, and no second hold.
    let (answer, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Slides", IDLE));
    assert_eq!(error_name(&answer), Some(FAILED));
    assert!(made.is_empty());
}

#[test]
fn closing_one_inhibit_keeps_the_others() {
    let mut bus = backend();
    inhibit(&mut bus, H1, "org.example.Video", IDLE);
    inhibit(&mut bus, H2, "org.example.Slides", IDLE);
    close(&mut bus, H1);
    assert_eq!(handles(&bus), [H2]);
    assert_eq!(close(&mut bus, H2).kind(), MessageKind::MethodReturn);
}

#[test]
fn logout_and_user_switch_are_refused_alone_or_with_others() {
    let mut bus = backend();
    for flags in [LOGOUT, USER_SWITCH, IDLE | LOGOUT, SUSPEND | USER_SWITCH] {
        let answer = inhibit(&mut bus, H1, "org.example.Video", flags);
        assert_eq!(error_name(&answer), Some(FAILED), "flags {flags}");
    }
    assert!(handles(&bus).is_empty());
    assert_eq!(close(&mut bus, H1).kind(), MessageKind::Error);
}

#[test]
fn no_flags_and_an_empty_app_id_are_served() {
    let mut bus = backend();
    let (none, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Video", 0));
    assert_eq!(none.kind(), MessageKind::MethodReturn);
    assert!(made.is_empty(), "no flags, nothing held");
    let host = inhibit(&mut bus, H2, "", IDLE);
    assert_eq!(host.kind(), MessageKind::MethodReturn);
    assert_eq!(handles(&bus), [H1, H2]);
}

#[test]
fn a_request_that_cannot_be_exported_is_refused() {
    let mut bus = backend();
    inhibit(&mut bus, H1, "org.example.Video", IDLE);
    // The path is taken: the second `Request` cannot be exported there.
    let again = inhibit(&mut bus, H1, "org.example.Slides", IDLE);
    assert_eq!(error_name(&again), Some(FAILED));
    assert_eq!(handles(&bus), [H1]);
}

#[test]
fn a_monitor_is_not_served_yet() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call(PORTAL_PATH, IFACE, "CreateMonitor").with_body(&(
            ObjectPath::from(H1),
            ObjectPath::from(SESSION),
            "org.example.Video",
            "",
        )),
    );
    assert_eq!(answer.body::<(u32,)>().unwrap(), (MONITOR_FAILED,));
}

#[test]
fn a_query_end_response_is_answered() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call(PORTAL_PATH, IFACE, "QueryEndResponse").with_body(&(ObjectPath::from(SESSION),)),
    );
    assert_eq!(answer.kind(), MessageKind::MethodReturn);
}

#[test]
fn bad_arguments_are_refused() {
    let mut bus = backend();
    for member in ["Inhibit", "CreateMonitor", "QueryEndResponse"] {
        let answer = ask(
            &mut bus,
            call(PORTAL_PATH, IFACE, member).with_body(&("x",)),
        );
        assert_eq!(error_name(&answer), Some(INVALID_ARGS), "{member}");
    }
    assert!(handles(&bus).is_empty());
}

/// `name` leaves the bus.
fn vanish(bus: &mut FakeBus, name: &str) {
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

/// The `UnInhibit` calls the backend made since last asked: interface
/// and cookie.
fn uninhibited(bus: &mut FakeBus) -> Vec<(String, u32)> {
    let mut made: Vec<(String, u32)> = bus
        .received()
        .into_iter()
        .filter(|m| m.member().is_some_and(|x| x.as_str() == "UnInhibit"))
        .map(|m| {
            let interface = m.interface().unwrap().as_str().to_owned();
            (interface, m.body::<(u32,)>().unwrap().0)
        })
        .collect();
    made.sort_by_key(|(_, cookie)| *cookie);
    made
}

fn watched(bus: &FakeBus) -> usize {
    bus.app.resource::<Backend>().watched.len()
}

#[test]
fn the_frontend_leaving_releases_every_inhibit_it_asked_for() {
    let mut bus = backend();
    let (_, screen) = exchange(&mut bus, inhibit_call(H1, "org.example.Video", IDLE));
    let (_, system) = exchange(&mut bus, inhibit_call(H2, "org.example.Music", SUSPEND));
    bus.reply(&screen[0], &(1u32,));
    bus.reply(&system[0], &(2u32,));
    bus.turn();
    bus.received();
    assert_eq!(watched(&bus), 1, "one watch per frontend");

    vanish(&mut bus, FRONTEND);
    assert_eq!(
        uninhibited(&mut bus),
        [
            ("org.freedesktop.ScreenSaver".into(), 1),
            ("org.freedesktop.PowerManagement.Inhibit".into(), 2),
        ]
    );
    assert!(handles(&bus).is_empty());
    assert_eq!(watched(&bus), 0);
    // Their `Request`s left the bus with them.
    assert_eq!(close(&mut bus, H1).kind(), MessageKind::Error);
}

#[test]
fn another_name_leaving_keeps_the_inhibits() {
    let mut bus = backend();
    let (_, made) = exchange(&mut bus, inhibit_call(H1, "org.example.Video", IDLE));
    bus.reply(&made[0], &(1u32,));
    bus.turn();
    bus.received();

    vanish(&mut bus, ":1.30");
    assert!(uninhibited(&mut bus).is_empty());
    assert_eq!(handles(&bus), [H1]);
}

#[test]
fn a_frontend_gone_before_it_is_watched_releases_its_inhibit() {
    let mut bus = backend();
    // It asked, then left before the watch was in place.
    bus.gone.push(FRONTEND.into());
    inhibit(&mut bus, H1, "org.example.Video", IDLE);
    bus.turn();
    assert!(handles(&bus).is_empty());
    assert_eq!(watched(&bus), 0);
}

#[test]
fn closing_its_last_inhibit_stops_watching_the_frontend() {
    let mut bus = backend();
    inhibit(&mut bus, H1, "org.example.Video", IDLE);
    inhibit(&mut bus, H2, "org.example.Slides", IDLE);
    close(&mut bus, H1);
    assert_eq!(watched(&bus), 1, "H2 still held");
    close(&mut bus, H2);
    assert_eq!(watched(&bus), 0);
}
