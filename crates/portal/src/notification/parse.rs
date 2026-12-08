//! An app's notification, as the portal sends it (a vardict), as a card.
//!
//! Read: `title`, `body` (plain text), `markup-body` (shown instead of
//! `body` when both are sent) and `priority`. Any other key, and a key
//! of the wrong type, is left out. The sending app gives the card its
//! group's name, and its icon when `icon` names none that can be drawn.

use std::collections::HashMap;

use apps::IconDirs;
use mecha_wayland::prelude::*;
use notifications::hints::{Hints, Urgency};
use notifications::markup::Markup;
use notifications::notify::Notification;

use super::icon;
use super::sender::Sender;

/// `vardict`, sent by `sender`, as a card's notification; a themed icon
/// is looked up in `icon_dirs`.
pub(super) fn notification(
    sender: &Sender,
    vardict: &HashMap<String, Value>,
    icon_dirs: &IconDirs,
) -> Notification {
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
    Notification {
        app_name: sender.name.clone(),
        summary: text("title").unwrap_or_default(),
        body,
        image,
        hints: Some(Hints {
            urgency: urgency(text("priority").as_deref()),
            ..Default::default()
        }),
        ..Default::default()
    }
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
        let n = notification(&iconless, &HashMap::new(), &installed().icon_dirs);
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
}
