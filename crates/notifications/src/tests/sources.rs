//! A portal card goes without any D-Bus signal: no `NotificationClosed`
//! when it is closed, no `ActionInvoked` or `NotificationReplied` when it
//! is acted on.
//!
//! The fixture has no D-Bus: emitting a signal would panic, so a portal
//! card removed without one proves nothing was emitted.

use mecha_wayland::prelude::*;
use screen::Screen;

use super::responsive::app;
use crate::Notifications;
use crate::card::Card;
use crate::dbus_spec::NOTIFIFICATION_DISMISSED;
use crate::notification_store::{NotificationStore, Source};
use crate::notify::Notification;
use crate::notify_signal::NotificationSignal;

/// A panel in a window.
pub(super) fn panel() -> App {
    let mut app = app();
    show_panel(&mut app);
    app
}

/// The panel, in a new window of `app`.
pub(crate) fn show_panel(app: &mut App) {
    let window = app
        .spawn(
            app.root(),
            window().layout(LayoutStyle::default().size(px(540.0), px(620.0))),
        )
        .id();
    Notifications.build(app, window);
}

/// Adds a portal notification from `app_id` and shows its card.
fn post(app: &mut App, app_id: &str, id: &str) -> u32 {
    let notification = Notification {
        app_name: app_id.into(),
        summary: id.into(),
        ..Default::default()
    };
    let source = Source::Portal {
        app_id: app_id.into(),
        id: id.into(),
        actions: Vec::new(),
        default_action: None,
        reply: None,
    };
    let id = app
        .resource_mut::<NotificationStore>()
        .add(notification, source);
    app.signal(NotificationSignal::AddNotification(id, app_id.into()));
    app.tick();
    id
}

/// Sends `signal`, and lets it and what it raises run.
fn send(app: &mut App, signal: NotificationSignal) {
    app.signal(signal);
    app.tick();
    app.tick();
}

fn cards(app: &mut App) -> usize {
    app.widgets::<Card>().count()
}

fn stored(app: &App) -> usize {
    app.resource::<NotificationStore>()
        .entries
        .values()
        .map(Vec::len)
        .sum()
}

#[test]
fn a_dismissed_portal_card_goes_without_a_signal() {
    let mut app = panel();
    let id = post(&mut app, "org.example.Chat", "msg-1");
    post(&mut app, "org.example.Chat", "msg-2");
    assert_eq!(cards(&mut app), 2);

    send(
        &mut app,
        NotificationSignal::RemoveNotification(id, NOTIFIFICATION_DISMISSED),
    );

    assert_eq!(cards(&mut app), 1);
    assert_eq!(stored(&app), 1);
}

#[test]
fn clearing_a_portal_group_goes_without_a_signal() {
    let mut app = panel();
    post(&mut app, "org.example.Chat", "msg-1");
    post(&mut app, "org.example.Chat", "msg-2");
    post(&mut app, "org.example.Mail", "inbox");

    send(
        &mut app,
        NotificationSignal::CloseGroupNotifications("org.example.Chat".into()),
    );

    assert_eq!(cards(&mut app), 1);
    assert_eq!(stored(&app), 1);
}

#[test]
fn clearing_all_portal_cards_goes_without_a_signal() {
    let mut app = panel();
    post(&mut app, "org.example.Chat", "msg-1");
    post(&mut app, "org.example.Mail", "inbox");

    send(&mut app, NotificationSignal::CloseAllNotifications);

    assert_eq!(cards(&mut app), 0);
    assert_eq!(stored(&app), 0);
}

#[test]
fn acting_on_a_portal_card_goes_without_a_signal() {
    let mut app = panel();
    let action = post(&mut app, "org.example.Chat", "msg-1");
    let reply = post(&mut app, "org.example.Chat", "msg-2");

    send(
        &mut app,
        NotificationSignal::InvokeAction(action, "open".into()),
    );
    send(
        &mut app,
        NotificationSignal::ReplyToNotifications(reply, "hi".into()),
    );

    assert_eq!(cards(&mut app), 0);
    assert_eq!(stored(&app), 0);
}
