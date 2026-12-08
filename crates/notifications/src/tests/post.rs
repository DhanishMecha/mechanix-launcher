//! Posting and withdrawing under a key: a new card, an update in place,
//! a removal, and keys from different apps kept apart.
//!
//! The fixture has no D-Bus: a D-Bus signal would panic, so a card
//! withdrawn without one proves nothing was announced.

use mecha_wayland::prelude::*;

use super::sources::panel;
use crate::card::Card;
use crate::markup::Markup;
use crate::notification_store::{NotificationStore, Source};
use crate::notify::Notification;
use crate::post::{PostNotification, WithdrawNotification, on_post, on_withdraw};

fn app() -> App {
    let mut app = panel();
    app.system(on_post).system(on_withdraw);
    app
}

fn post(app: &mut App, app_id: &str, id: &str, body: &str) {
    app.signal(PostNotification {
        app_id: app_id.into(),
        id: id.into(),
        notification: Notification {
            app_name: app_id.into(),
            summary: id.into(),
            body: Markup::plain(body),
            ..Default::default()
        },
    });
    settle(app);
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
