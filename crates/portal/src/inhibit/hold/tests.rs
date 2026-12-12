use dbus::Flags;
use dbus::fake::FakeBus;

use super::*;

const H1: &str = "/org/freedesktop/portal/desktop/request/1_9/t1";
const H2: &str = "/org/freedesktop/portal/desktop/request/1_9/t2";

fn holds() -> FakeBus {
    let mut bus = FakeBus::new();
    install(&mut bus.app, BusId::Session);
    bus.turn();
    bus.received();
    bus
}

/// Take `key`'s screen hold; the `Inhibit` call it made.
fn take_(bus: &mut FakeBus, key: &str) -> Message {
    take_kind(bus, key, Kind::Screen)
}

/// Take `key`'s hold of `kind`; the `Inhibit` call it made.
fn take_kind(bus: &mut FakeBus, key: &str, kind: Kind) -> Message {
    take(&mut bus.app, key, kind, "org.example.Video", "Playing");
    bus.turn();
    bus.expect_call("Inhibit")
}

fn release_(bus: &mut FakeBus, key: &str) {
    release(&mut bus.app, key);
    bus.turn();
}

/// Answer `call` as mxpowerd does: with `cookie`.
fn answer(bus: &mut FakeBus, call: &Message, cookie: u32) {
    bus.reply(call, &(cookie,));
    bus.turn();
}

/// The cookies the app let go of since last asked.
fn uninhibited(bus: &mut FakeBus) -> Vec<u32> {
    uninhibited_at(bus).into_iter().map(|(_, c)| c).collect()
}

/// The interface and cookie of each `UnInhibit` since last asked.
fn uninhibited_at(bus: &mut FakeBus) -> Vec<(String, u32)> {
    bus.received()
        .into_iter()
        .filter(|m| m.member().is_some_and(|x| x.as_str() == "UnInhibit"))
        .map(|m| {
            let interface = m.interface().unwrap().as_str().to_owned();
            (interface, m.body::<(u32,)>().unwrap().0)
        })
        .collect()
}

#[test]
fn a_hold_asks_the_screen_saver() {
    let mut bus = holds();
    let call = take_(&mut bus, H1);
    assert_eq!(call.destination().unwrap().as_str(), SCREEN_SAVER);
    assert_eq!(call.path().unwrap().as_str(), SCREEN_SAVER_PATH);
    assert_eq!(call.interface().unwrap().as_str(), SCREEN_SAVER);
    assert_eq!(
        call.body::<(String, String)>().unwrap(),
        ("org.example.Video".into(), "Playing".into())
    );
}

#[test]
fn a_system_hold_asks_power_management() {
    let mut bus = holds();
    let call = take_kind(&mut bus, H1, Kind::System);
    assert_eq!(call.destination().unwrap().as_str(), POWER_MANAGEMENT);
    assert_eq!(call.path().unwrap().as_str(), POWER_MANAGEMENT_PATH);
    assert_eq!(
        call.interface().unwrap().as_str(),
        POWER_MANAGEMENT_INTERFACE
    );
    assert_eq!(
        call.body::<(String, String)>().unwrap(),
        ("org.example.Video".into(), "Playing".into())
    );

    answer(&mut bus, &call, 6);
    release_(&mut bus, H1);
    let unin = bus.expect_call("UnInhibit");
    assert_eq!(unin.destination().unwrap().as_str(), POWER_MANAGEMENT);
    assert_eq!(unin.path().unwrap().as_str(), POWER_MANAGEMENT_PATH);
    assert_eq!(
        unin.interface().unwrap().as_str(),
        POWER_MANAGEMENT_INTERFACE
    );
    assert_eq!(unin.body::<(u32,)>().unwrap(), (6,));
}

#[test]
fn releasing_a_key_lets_go_of_each_of_its_holds_where_it_was_taken() {
    let mut bus = holds();
    let screen = take_kind(&mut bus, H1, Kind::Screen);
    let system = take_kind(&mut bus, H1, Kind::System);
    let other = take_kind(&mut bus, H2, Kind::System);
    answer(&mut bus, &screen, 3);
    answer(&mut bus, &other, 5);

    // The system hold's cookie is yet to come.
    release_(&mut bus, H1);
    assert_eq!(uninhibited_at(&mut bus), [(SCREEN_SAVER.into(), 3)]);
    answer(&mut bus, &system, 4);
    assert_eq!(
        uninhibited_at(&mut bus),
        [(POWER_MANAGEMENT_INTERFACE.into(), 4)]
    );
    assert_eq!(bus.app.resource::<Holds>().holds.len(), 1, "H2 kept");
}

#[test]
fn releasing_lets_go_of_its_cookie() {
    let mut bus = holds();
    let first = take_(&mut bus, H1);
    let second = take_(&mut bus, H2);
    answer(&mut bus, &first, 3);
    answer(&mut bus, &second, 4);

    release_(&mut bus, H1);
    let unin = bus.expect_call("UnInhibit");
    assert_eq!(unin.destination().unwrap().as_str(), SCREEN_SAVER);
    assert_eq!(unin.body::<(u32,)>().unwrap(), (3,));
    assert!(unin.flags().contains(Flags::NO_REPLY_EXPECTED));

    release_(&mut bus, H2);
    assert_eq!(uninhibited(&mut bus), [4]);
}

#[test]
fn released_before_its_cookie_it_is_let_go_when_it_comes() {
    let mut bus = holds();
    let call = take_(&mut bus, H1);
    release_(&mut bus, H1);
    assert!(uninhibited(&mut bus).is_empty());

    answer(&mut bus, &call, 5);
    assert_eq!(uninhibited(&mut bus), [5]);
    assert!(bus.app.resource::<Holds>().dropped.is_empty());
}

#[test]
fn a_failed_hold_is_forgotten() {
    let mut bus = holds();
    let call = take_(&mut bus, H1);
    bus.error(
        &call,
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "no mxpowerd",
    );
    bus.turn();
    assert!(bus.app.resource::<Holds>().holds.is_empty());

    release_(&mut bus, H1);
    assert!(uninhibited(&mut bus).is_empty());
}

#[test]
fn a_release_failing_before_its_cookie_lets_go_of_nothing() {
    let mut bus = holds();
    let call = take_(&mut bus, H1);
    release_(&mut bus, H1);
    bus.error(
        &call,
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "no mxpowerd",
    );
    bus.turn();
    assert!(uninhibited(&mut bus).is_empty());
    assert!(bus.app.resource::<Holds>().dropped.is_empty());
}

#[test]
fn releasing_an_unknown_key_does_nothing() {
    let mut bus = holds();
    let call = take_(&mut bus, H1);
    answer(&mut bus, &call, 3);
    release_(&mut bus, H2);
    assert!(uninhibited(&mut bus).is_empty());
    assert_eq!(bus.app.resource::<Holds>().holds.len(), 1);
}
