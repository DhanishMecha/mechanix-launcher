//! An app's notification, as the portal sends it (a vardict), as a card.
//!
//! Read: `title`, `body` (plain text), `markup-body` (shown instead of
//! `body` when both are sent), `priority`, `icon`, `buttons` (the first
//! three with a label and an action) and `default-action` (invoked by a
//! tap, with `default-action-target`). Any other key, and a key of the
//! wrong type, is left out. The sending app gives the card its
//! group's name, and its icon when `icon` names none that can be drawn.
//!
//! Not supported yet, and ignored: `sound` (no sound is played),
//! `category`, `display-hint`, and a button's `purpose`. A `high`
//! `priority` is shown as a normal one.

use std::collections::HashMap;

use apps::IconDirs;
use mecha_wayland::prelude::*;
use notifications::actions::{DEFAULT, NotificationActions};
use notifications::hints::{Hints, Urgency};
use notifications::markup::Markup;
use notifications::notification_store::PortalAction;
use notifications::notify::Notification;

use super::icon::{self, unwrapped};
use super::sender::Sender;

/// The most buttons a card shows.
const MAX_BUTTONS: usize = 3;

/// `vardict`, sent by `sender`, as a card's notification, what each of
/// its buttons asks of the app (its action key is the index), and what a
/// tap asks (its key is [`DEFAULT`]). A themed icon is looked up in
/// `icon_dirs`.
pub(super) fn notification(
    sender: &Sender,
    vardict: &HashMap<String, Value>,
    icon_dirs: &IconDirs,
) -> (Notification, Vec<PortalAction>, Option<PortalAction>) {
    let text = |key: &str| vardict.get(key).and_then(|v| v.get::<String>().ok());
    let body = match (text("markup-body"), text("body")) {
        (Some(markup), _) => Markup::parse(&markup),
        (None, Some(body)) => Markup::plain(&body),
        (None, None) => Markup::default(),
    };
    let image = vardict
        .get("icon")
        .and_then(|v| icon::icon(v, icon_dirs))
        .or_else(|| sender.icon.clone().map(icon::file_image));
    let (labels, actions): (Vec<String>, Vec<PortalAction>) = buttons(vardict).into_iter().unzip();
    let default_action = text("default-action")
        .filter(|action| !action.is_empty())
        .map(|action| PortalAction {
            action,
            target: vardict.get("default-action-target").map(unwrapped).cloned(),
        });
    let mut keys: Vec<(String, String)> = labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| (i.to_string(), label))
        .collect();
    if default_action.is_some() {
        keys.push((DEFAULT.into(), String::new()));
    }
    let card = Notification {
        app_name: sender.name.clone(),
        summary: text("title").unwrap_or_default(),
        body,
        image,
        actions: NotificationActions::from_pairs(keys),
        hints: Some(Hints {
            urgency: urgency(text("priority").as_deref()),
            ..Default::default()
        }),
        ..Default::default()
    };
    (card, actions, default_action)
}

/// The first [`MAX_BUTTONS`] buttons with a label and an action, as
/// `(label, action)`.
fn buttons(vardict: &HashMap<String, Value>) -> Vec<(String, PortalAction)> {
    let Some(Value::Array { items, .. }) = vardict.get("buttons").map(unwrapped) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|button| {
            let Value::Dict { entries, .. } = unwrapped(button) else {
                return None;
            };
            let field = |name: &str| {
                entries
                    .iter()
                    .find(|(k, _)| matches!(k, Value::Str(k) if k == name))
                    .map(|(_, v)| unwrapped(v))
            };
            let (Some(Value::Str(label)), Some(Value::Str(action))) =
                (field("label"), field("action"))
            else {
                return None;
            };
            let action = PortalAction {
                action: action.clone(),
                target: field("target").cloned(),
            };
            (!label.is_empty() && !action.action.is_empty()).then(|| (label.clone(), action))
        })
        .take(MAX_BUTTONS)
        .collect()
}

/// The portal's four priorities on the three urgencies: `high` is
/// normal, as it is not urgent.
fn urgency(priority: Option<&str>) -> Urgency {
    match priority {
        Some("low") => Urgency::LOW,
        Some("urgent") => Urgency::CRITICAL,
        _ => Urgency::NORMAL,
    }
}

#[cfg(test)]
mod tests {
    use apps::IconFile;
    use notifications::image::Image;

    use super::*;
    use crate::notification::sender::tests::installed;

    fn chat() -> Sender {
        Sender {
            name: "Chat".into(),
            icon: Some(IconFile::Svg("/icons/chat.svg".into())),
        }
    }

    fn parse(entries: &[(&str, Value)]) -> Notification {
        with_buttons(entries).0
    }

    fn with_buttons(entries: &[(&str, Value)]) -> (Notification, Vec<PortalAction>) {
        let (n, actions, _) = parse_all(entries);
        (n, actions)
    }

    fn parse_all(
        entries: &[(&str, Value)],
    ) -> (Notification, Vec<PortalAction>, Option<PortalAction>) {
        let vardict = entries
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        notification(&chat(), &vardict, &installed().icon_dirs)
    }

    fn s(text: &str) -> Value {
        Value::Str(text.into())
    }

    fn urgency_of(n: &Notification) -> Urgency {
        n.hints.clone().unwrap().urgency
    }

    #[test]
    fn title_and_plain_body() {
        let n = parse(&[("title", s("New message")), ("body", s("Use <b> for bold"))]);
        assert_eq!(n.app_name, "Chat");
        assert_eq!(n.summary, "New message");
        assert_eq!(n.body, Markup::plain("Use <b> for bold"));
    }

    #[test]
    fn the_app_icon_is_the_cards_icon() {
        let n = parse(&[]);
        assert!(matches!(&n.image, Some(Image::Path(p)) if p == "/icons/chat.svg"));

        let iconless = Sender {
            name: "Chat".into(),
            icon: None,
        };
        let (n, _, _) = notification(&iconless, &HashMap::new(), &installed().icon_dirs);
        assert!(n.image.is_none());
    }

    fn themed(name: &str) -> Value {
        Value::Struct(vec![
            s("themed"),
            Value::Variant(Box::new(Value::from_typed(&vec![name.to_string()]))),
        ])
    }

    #[test]
    fn the_notifications_own_icon_wins() {
        let n = parse(&[("icon", themed("chat"))]);
        assert!(
            matches!(&n.image, Some(Image::Path(p)) if p.ends_with("hicolor/scalable/apps/chat.svg"))
        );
    }

    #[test]
    fn an_icon_that_cannot_be_drawn_falls_back_to_the_apps() {
        let n = parse(&[("icon", themed("no-such-icon"))]);
        assert!(matches!(&n.image, Some(Image::Path(p)) if p == "/icons/chat.svg"));
    }

    #[test]
    fn markup_body_wins_over_body() {
        let n = parse(&[("body", s("plain")), ("markup-body", s("<b>rich</b>"))]);
        assert_eq!(n.body, Markup::parse("<b>rich</b>"));
    }

    #[test]
    fn variants_are_unwrapped() {
        let n = parse(&[("title", Value::Variant(Box::new(s("Hi"))))]);
        assert_eq!(n.summary, "Hi");
    }

    #[test]
    fn missing_keys_leave_it_empty() {
        let n = parse(&[]);
        assert_eq!(n.summary, "");
        assert_eq!(n.body, Markup::default());
        assert!(matches!(urgency_of(&n), Urgency::NORMAL));
    }

    #[test]
    fn keys_of_the_wrong_type_are_left_out() {
        let n = parse(&[
            ("title", Value::U32(7)),
            ("markup-body", Value::Bool(true)),
            ("body", s("still here")),
            ("priority", Value::U8(2)),
        ]);
        assert_eq!(n.summary, "");
        assert_eq!(n.body, Markup::plain("still here"));
        assert!(matches!(urgency_of(&n), Urgency::NORMAL));
    }

    #[test]
    fn priorities_map_to_urgencies() {
        for (priority, expected) in [
            ("low", Urgency::LOW),
            ("normal", Urgency::NORMAL),
            ("high", Urgency::NORMAL),
            ("urgent", Urgency::CRITICAL),
            ("bogus", Urgency::NORMAL),
        ] {
            let n = parse(&[("priority", s(priority))]);
            assert_eq!(
                std::mem::discriminant(&urgency_of(&n)),
                std::mem::discriminant(&expected),
                "{priority}"
            );
        }
    }

    fn button(fields: &[(&str, Value)]) -> Value {
        Value::Dict {
            key: Signature::new("s").unwrap(),
            val: Signature::new("v").unwrap(),
            entries: fields
                .iter()
                .map(|(k, v)| (s(k), Value::Variant(Box::new(v.clone()))))
                .collect(),
        }
    }

    fn buttons(items: Vec<Value>) -> Value {
        Value::Array {
            elem: Signature::new("a{sv}").unwrap(),
            items,
        }
    }

    fn labels(n: &Notification) -> Vec<(String, String)> {
        n.actions
            .iter()
            .map(|(k, l)| (k.to_string(), l.to_string()))
            .collect()
    }

    #[test]
    fn buttons_become_actions_keyed_by_their_index() {
        let (n, actions) = with_buttons(&[(
            "buttons",
            buttons(vec![
                button(&[("label", s("Open")), ("action", s("app.open"))]),
                button(&[
                    ("label", s("Reply")),
                    ("action", s("app.reply")),
                    ("target", s("hi")),
                    ("purpose", s("system.custom-alert")),
                ]),
            ]),
        )]);
        assert_eq!(
            labels(&n),
            [("0".into(), "Open".into()), ("1".into(), "Reply".into())]
        );
        assert_eq!(
            actions,
            [
                PortalAction {
                    action: "app.open".into(),
                    target: None
                },
                PortalAction {
                    action: "app.reply".into(),
                    target: Some(s("hi"))
                },
            ]
        );
    }

    #[test]
    fn buttons_without_a_label_or_action_are_left_out_and_three_are_kept() {
        let ok = |n: &str| button(&[("label", s(n)), ("action", s(&format!("app.{n}")))]);
        let (n, actions) = with_buttons(&[(
            "buttons",
            buttons(vec![
                button(&[("action", s("app.nolabel"))]),
                button(&[("label", s("No action"))]),
                button(&[("label", s("")), ("action", s("app.empty"))]),
                button(&[("label", Value::U32(1)), ("action", s("app.typed"))]),
                ok("a"),
                ok("b"),
                ok("c"),
                ok("d"),
            ]),
        )]);
        let shown: Vec<String> = labels(&n).into_iter().map(|(_, l)| l).collect();
        assert_eq!(shown, ["a", "b", "c"]);
        assert_eq!(actions.len(), 3);
    }

    #[test]
    fn no_buttons_is_no_actions() {
        let (n, actions) = with_buttons(&[("buttons", s("not a list"))]);
        assert!(labels(&n).is_empty());
        assert!(actions.is_empty());
    }

    #[test]
    fn the_default_action_is_kept_for_a_tap() {
        let (n, actions, default) = parse_all(&[
            ("default-action", s("app.open")),
            (
                "default-action-target",
                Value::Variant(Box::new(s("thread-7"))),
            ),
            (
                "buttons",
                buttons(vec![button(&[
                    ("label", s("Reply")),
                    ("action", s("app.reply")),
                ])]),
            ),
        ]);
        assert_eq!(
            default,
            Some(PortalAction {
                action: "app.open".into(),
                target: Some(s("thread-7")),
            })
        );
        assert_eq!(actions.len(), 1);
        assert!(n.actions.has_default());
        let shown: Vec<&str> = n.actions.buttons().map(|(_, l)| l).collect();
        assert_eq!(shown, ["Reply"]);
    }

    #[test]
    fn no_default_action_is_no_tap() {
        for entries in [
            vec![],
            vec![("default-action", s(""))],
            vec![("default-action", Value::U32(1))],
            vec![("default-action-target", s("orphan"))],
        ] {
            let (n, _, default) = parse_all(&entries);
            assert_eq!(default, None);
            assert!(!n.actions.has_default());
        }
    }
}
