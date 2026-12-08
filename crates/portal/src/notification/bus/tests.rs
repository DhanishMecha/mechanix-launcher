use dbus::fake::{FakeBus, UNIQUE};

use super::*;
use crate::notification::sender::tests::installed;

const FRONTEND: &str = ":1.9";

/// What reached the notifications panel: `(post or withdraw, app_id, id,
/// "group name: title")`.
#[derive(Default)]
struct Panel(Vec<(&'static str, String, String, String)>);
impl Resource for Panel {}

fn backend() -> FakeBus {
    let mut bus = FakeBus::new();
    bus.app
        .init_resource::<Panel>()
        .system(|app: &mut App, p: &PostNotification| {
            let seen = (
                "post",
                p.app_id.clone(),
                p.id.clone(),
                format!("{}: {}", p.notification.app_name, p.notification.summary),
            );
            app.resource_mut::<Panel>().0.push(seen);
        })
        .system(|app: &mut App, w: &WithdrawNotification| {
            let seen = ("withdraw", w.app_id.clone(), w.id.clone(), String::new());
            app.resource_mut::<Panel>().0.push(seen);
        });
    bus.app.insert_resource(installed());
    assert!(install(&mut bus.app, BusId::Session));
    bus.turn();
    bus.received();
    bus
}

fn call(iface: &'static str, member: &'static str) -> Message {
    Message::method_call(PORTAL_PATH, member)
        .with_interface(iface)
        .with_destination(UNIQUE)
        .with_sender(FRONTEND)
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

fn property(bus: &mut FakeBus, name: &'static str) -> Value {
    let answer = ask(
        bus,
        call("org.freedesktop.DBus.Properties", "Get").with_body(&(IFACE, name)),
    );
    answer.body::<(Value,)>().expect("v").0
}

fn notification() -> Notification {
    Notification::from([
        ("title".to_owned(), Value::Str("New message".into())),
        ("body".to_owned(), Value::Str("Hi".into())),
        ("priority".to_owned(), Value::Str("high".into())),
    ])
}

#[test]
fn the_version_is_2_and_no_options_are_supported() {
    let mut bus = backend();
    assert_eq!(property(&mut bus, "version"), Value::U32(2));
    assert_eq!(
        property(&mut bus, "SupportedOptions"),
        Value::from_typed(&Notification::new())
    );
}

#[test]
fn adding_a_notification_is_answered() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call(IFACE, "AddNotification").with_body(&("org.example.Chat", "msg-1", notification())),
    );
    assert_eq!(answer.error_name(), None);
    assert!(answer.body::<()>().is_ok());
}

#[test]
fn removing_a_notification_is_answered() {
    let mut bus = backend();
    let answer = ask(
        &mut bus,
        call(IFACE, "RemoveNotification").with_body(&("org.example.Chat", "msg-1")),
    );
    assert_eq!(answer.error_name(), None);
}

#[test]
fn bad_arguments_are_refused() {
    let mut bus = backend();
    for (member, body) in [
        ("AddNotification", ("org.example.Chat", 7u32)),
        ("RemoveNotification", ("org.example.Chat", 7u32)),
    ] {
        let answer = ask(&mut bus, call(IFACE, member).with_body(&body));
        assert_eq!(
            answer.error_name().map(|n| n.as_str()),
            Some(INVALID_ARGS),
            "{member}"
        );
    }
}

fn panel(bus: &mut FakeBus) -> Vec<(&'static str, String, String, String)> {
    bus.app.tick();
    std::mem::take(&mut bus.app.resource_mut::<Panel>().0)
}

#[test]
fn adding_posts_the_card_under_the_key() {
    let mut bus = backend();
    ask(
        &mut bus,
        call(IFACE, "AddNotification").with_body(&("org.example.Chat", "msg-1", notification())),
    );
    assert_eq!(
        panel(&mut bus),
        [(
            "post",
            "org.example.Chat".to_owned(),
            "msg-1".to_owned(),
            "Chat: New message".to_owned()
        )]
    );
}

#[test]
fn removing_withdraws_the_card() {
    let mut bus = backend();
    ask(
        &mut bus,
        call(IFACE, "RemoveNotification").with_body(&("org.example.Chat", "msg-1")),
    );
    assert_eq!(
        panel(&mut bus),
        [(
            "withdraw",
            "org.example.Chat".to_owned(),
            "msg-1".to_owned(),
            String::new()
        )]
    );
}

#[test]
fn refused_calls_reach_nothing() {
    let mut bus = backend();
    ask(
        &mut bus,
        call(IFACE, "AddNotification").with_body(&("org.example.Chat", 7u32)),
    );
    assert_eq!(panel(&mut bus), []);
}

#[test]
fn a_notification_from_no_installed_app_is_refused() {
    let mut bus = backend();
    for app_id in ["", "org.example.Missing"] {
        let answer = ask(
            &mut bus,
            call(IFACE, "AddNotification").with_body(&(app_id, "msg-1", notification())),
        );
        assert_eq!(
            answer.error_name().map(|n| n.as_str()),
            Some(INVALID_ARGS),
            "{app_id:?}"
        );
    }
    assert_eq!(panel(&mut bus), []);
}
