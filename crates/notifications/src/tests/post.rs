//! Posting and withdrawing under a key: a new card, an update in place,
//! a removal, keys from different apps kept apart, and buttons that go
//! back to their app.
//!
//! The fixture has no D-Bus: a D-Bus signal would panic, so a card
//! withdrawn without one proves nothing was announced.

use mecha_wayland::prelude::*;

use super::sources::panel;
use crate::actions::NotificationActions;
use crate::card::Card;
use crate::markup::Markup;
use crate::notification_store::{NotificationStore, PortalAction, Source};
use crate::notify::Notification;
use crate::notify_signal::NotificationSignal;
use crate::post::{
    PortalActionInvoked, PostNotification, WithdrawNotification, on_post, on_withdraw,
};

/// The actions raised for apps, in order.
#[derive(Default)]
struct Invoked(Vec<PortalActionInvoked>);
impl Resource for Invoked {}

fn app() -> App {
    let mut app = panel();
    app.init_resource::<Invoked>()
        .system(on_post)
        .system(on_withdraw)
        .system(|app: &mut App, e: &PortalActionInvoked| {
            app.resource_mut::<Invoked>().0.push(e.clone());
        });
    app
}

fn post(app: &mut App, app_id: &str, id: &str, body: &str) {
    post_with(app, app_id, id, body, Vec::new());
}

/// Posts with a button labelled after each action.
fn post_with(app: &mut App, app_id: &str, id: &str, body: &str, actions: Vec<PortalAction>) {
    let buttons = (0..actions.len())
        .map(|i| (i.to_string(), format!("button {i}")))
        .collect();
    app.signal(PostNotification {
        app_id: app_id.into(),
        id: id.into(),
        notification: Notification {
            app_name: app_id.into(),
            summary: id.into(),
            body: Markup::plain(body),
            actions: NotificationActions::from_pairs(buttons),
            ..Default::default()
        },
        actions,
    });
    settle(app);
}

fn action(name: &str, target: Option<Value>) -> PortalAction {
    PortalAction {
        action: name.into(),
        target,
    }
}

fn press(app: &mut App, id: u32, key: &str) {
    app.signal(NotificationSignal::InvokeAction(id, key.into()));
    settle(app);
}

fn invoked(app: &mut App) -> Vec<PortalActionInvoked> {
    std::mem::take(&mut app.resource_mut::<Invoked>().0)
}

fn withdraw(app: &mut App, app_id: &str, id: &str) {
    app.signal(WithdrawNotification {
        app_id: app_id.into(),
        id: id.into(),
    });
    settle(app);
}

fn settle(app: &mut App) {
    app.tick();
    app.tick();
}

/// The cards' notification IDs, in no order.
fn cards(app: &mut App) -> Vec<u32> {
    let mut ids: Vec<u32> = app
        .widgets::<Card>()
        .map(|(_, card)| card.notification_id)
        .collect();
    ids.sort_unstable();
    ids
}

fn shown(app: &App, app_id: &str, id: &str) -> Option<u32> {
    app.resource::<NotificationStore>().find_portal(app_id, id)
}

fn body(app: &App, id: u32) -> Markup {
    let store = app.resource::<NotificationStore>();
    store.get(id).unwrap().notification.body.clone()
}

#[test]
fn posting_shows_a_card_under_the_key() {
    let mut app = app();
    post(&mut app, "org.example.Chat", "msg-1", "hello");

    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();
    assert_eq!(cards(&mut app), [id]);
    let store = app.resource::<NotificationStore>();
    assert_eq!(
        store.get(id).unwrap().source,
        Source::Portal {
            app_id: "org.example.Chat".into(),
            id: "msg-1".into(),
            actions: Vec::new(),
        }
    );
}

#[test]
fn posting_the_same_key_again_updates_that_card() {
    let mut app = app();
    post(&mut app, "org.example.Chat", "msg-1", "hello");
    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();

    post(&mut app, "org.example.Chat", "msg-1", "hello again");

    assert_eq!(shown(&app, "org.example.Chat", "msg-1"), Some(id));
    assert_eq!(cards(&mut app), [id]);
    assert_eq!(body(&app, id), Markup::plain("hello again"));
}

#[test]
fn withdrawing_removes_the_card_without_a_signal() {
    let mut app = app();
    post(&mut app, "org.example.Chat", "msg-1", "hello");
    post(&mut app, "org.example.Chat", "msg-2", "there");
    let kept = shown(&app, "org.example.Chat", "msg-2").unwrap();

    withdraw(&mut app, "org.example.Chat", "msg-1");

    assert_eq!(shown(&app, "org.example.Chat", "msg-1"), None);
    assert_eq!(cards(&mut app), [kept]);
}

#[test]
fn withdrawing_an_unknown_key_changes_nothing() {
    let mut app = app();
    post(&mut app, "org.example.Chat", "msg-1", "hello");
    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();

    withdraw(&mut app, "org.example.Chat", "msg-9");
    withdraw(&mut app, "org.example.Mail", "msg-1");

    assert_eq!(cards(&mut app), [id]);
}

#[test]
fn the_same_id_from_two_apps_is_two_cards() {
    let mut app = app();
    post(&mut app, "org.example.Chat", "1", "chat");
    post(&mut app, "org.example.Mail", "1", "mail");
    let chat = shown(&app, "org.example.Chat", "1").unwrap();
    let mail = shown(&app, "org.example.Mail", "1").unwrap();
    assert_ne!(chat, mail);
    assert_eq!(cards(&mut app), [chat.min(mail), chat.max(mail)]);

    withdraw(&mut app, "org.example.Chat", "1");

    assert_eq!(cards(&mut app), [mail]);
    assert_eq!(body(&app, mail), Markup::plain("mail"));
}

#[test]
fn pressing_a_button_asks_its_app_and_removes_the_card() {
    let mut app = app();
    let reply = Some(Value::Str("hi".into()));
    post_with(
        &mut app,
        "org.example.Chat",
        "msg-1",
        "hello",
        vec![action("app.open", None), action("app.reply", reply.clone())],
    );
    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();

    press(&mut app, id, "1");

    assert_eq!(
        invoked(&mut app),
        [PortalActionInvoked {
            app_id: "org.example.Chat".into(),
            id: "msg-1".into(),
            action: "app.reply".into(),
            target: reply,
        }]
    );
    assert_eq!(cards(&mut app), []);
}

#[test]
fn an_update_replaces_the_buttons() {
    let mut app = app();
    post_with(
        &mut app,
        "org.example.Chat",
        "msg-1",
        "a",
        vec![action("app.old", None)],
    );
    post_with(
        &mut app,
        "org.example.Chat",
        "msg-1",
        "b",
        vec![action("app.new", None)],
    );
    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();

    press(&mut app, id, "0");

    let names: Vec<String> = invoked(&mut app).into_iter().map(|i| i.action).collect();
    assert_eq!(names, ["app.new"]);
}

#[test]
fn a_key_with_no_action_asks_nothing() {
    let mut app = app();
    post_with(
        &mut app,
        "org.example.Chat",
        "msg-1",
        "a",
        vec![action("app.open", None)],
    );
    let id = shown(&app, "org.example.Chat", "msg-1").unwrap();

    press(&mut app, id, "7");
    press(&mut app, id, "default");

    assert_eq!(invoked(&mut app), []);
}

#[test]
fn a_freedesktop_card_is_not_asked_through_the_portal() {
    // Its press goes to `org.freedesktop.Notifications`, which this fixture
    // lacks; what decides the way is tested here.
    assert_eq!(crate::post::invoked(&Source::Freedesktop, "0"), None);
}
