//! Notifications keyed by their app's ID and an ID the app chose, as the
//! notification portal sends them.
//!
//! Posting under a key already shown updates that card in place;
//! withdrawing removes it. Neither, nor closing such a card, is announced
//! on `org.freedesktop.Notifications`.

use std::time::SystemTime;

use mecha_wayland::prelude::*;

use crate::dbus_spec::NOTIFICATIONS_CLOSED;
use crate::notification_store::{NotificationStore, Source};
use crate::notify::Notification;
use crate::notify_signal::NotificationSignal;

/// Show `notification` as `app_id`'s `id`.
pub struct PostNotification {
    pub app_id: String,
    pub id: String,
    pub notification: Notification,
}

impl Signal for PostNotification {}

/// Remove `app_id`'s `id`, if it is shown.
pub struct WithdrawNotification {
    pub app_id: String,
    pub id: String,
}

impl Signal for WithdrawNotification {}

pub fn on_post(app: &mut App, post: &PostNotification) {
    let shown = app
        .resource::<NotificationStore>()
        .find_portal(&post.app_id, &post.id);
    if let Some(id) = shown {
        if let Some(entry) = app.resource_mut::<NotificationStore>().get_mut(id) {
            entry.notification = post.notification.clone();
            entry.received_time = SystemTime::now();
        }
        app.signal(NotificationSignal::UpdateNotification(id));
        return;
    }
    let source = Source::Portal {
        app_id: post.app_id.clone(),
        id: post.id.clone(),
    };
    let id = app
        .resource_mut::<NotificationStore>()
        .add(post.notification.clone(), source);
    app.signal(NotificationSignal::AddNotification(
        id,
        post.notification.app_name.clone(),
    ));
}

pub fn on_withdraw(app: &mut App, withdraw: &WithdrawNotification) {
    let shown = app
        .resource::<NotificationStore>()
        .find_portal(&withdraw.app_id, &withdraw.id);
    if let Some(id) = shown {
        app.signal(NotificationSignal::RemoveNotification(
            id,
            NOTIFICATIONS_CLOSED,
        ));
    }
}
