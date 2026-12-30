//! Tells the user when the network asks them to log in on a web page (a
//! captive portal): one notification, kept until the network gives internet
//! access or is left. A tap on it opens the login page in the browser.
//!
//! The launcher keeps the notifications itself, so it is added to them
//! directly, not over D-Bus.

use mecha_wayland::prelude::*;
use notifications::actions::{DEFAULT, NotificationActions};
use notifications::dbus_spec::NOTIFICATIONS_CLOSED;
use notifications::image::Image;
use notifications::markup::Markup;
use notifications::notify::{Notification, Notify, append_notifications};
use notifications::notify_signal::NotificationSignal;
use services::{CaptivePortal, CaptivePortalChanged};

/// The app the notification is grouped under.
const APP: &str = "Network";

const TITLE: &str = "Sign in to network";

/// The text when the network's name isn't known.
const UNNAMED: &str = "This network needs you to sign in";

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";

/// The current captive portal, and the ID of the notification about it. The
/// user may have dismissed it since.
#[derive(Default)]
struct Told(Option<(u32, CaptivePortal)>);
impl Resource for Told {}

/// The login page being opened.
#[derive(Default)]
struct Opening {
    /// The page, until its activation token is answered.
    waiting: Option<(TokenRequest, String)>,
    /// The last call, for its failure to be logged.
    call: Option<CallId>,
}
impl Resource for Opening {}

/// The captive portal notification. Installs after `DBusModule` with the
/// session bus and `NotificationsModule`; `NetworkManagerModule` tells it of
/// the portals.
pub struct CaptivePortalModule;

impl Module for CaptivePortalModule {
    fn install(self, app: &mut App) {
        app.init_resource::<Told>()
            .init_resource::<Opening>()
            .system(on_change)
            .system(on_notification)
            .system(on_token)
            .system(on_reply);
    }
}

fn on_change(app: &mut App, e: &CaptivePortalChanged) {
    let old = app.resource_mut::<Told>().0.take();
    if let Some((id, _)) = old {
        app.signal(NotificationSignal::RemoveNotification(
            id,
            NOTIFICATIONS_CLOSED,
        ));
    }
    if let Some(portal) = &e.0 {
        let id = tell(app, portal);
        app.resource_mut::<Told>().0 = Some((id, portal.clone()));
    }
}

/// The notification was tapped: open the login page.
fn on_notification(app: &mut App, e: &NotificationSignal) {
    let NotificationSignal::InvokeAction(id, key) = e else {
        return;
    };
    if key != DEFAULT {
        return;
    }
    let uri = match &app.resource::<Told>().0 {
        Some((told, portal)) if told == id && is_web_page(&portal.check_uri) => {
            portal.check_uri.clone()
        }
        _ => return,
    };
    open(app, &uri);
}

fn is_web_page(uri: &str) -> bool {
    uri.starts_with("http://") || uri.starts_with("https://")
}

/// Open `uri` in the browser, once the activation token that lets its
/// window take the focus is answered. It is the page connectivity is checked
/// with, which the network redirects to its login page.
fn open(app: &mut App, uri: &str) {
    // No app ID: the portal picks the browser.
    let request = request_activation_token(app, "");
    app.resource_mut::<Opening>().waiting = Some((request, uri.to_owned()));
}

/// The token is answered: open the page through the desktop portal, with
/// the token if one came.
fn on_token(app: &mut App, e: &ActivationToken) {
    let waiting = app
        .resource_mut::<Opening>()
        .waiting
        .take_if(|(request, _)| *request == e.request);
    let Some((_, uri)) = waiting else {
        return;
    };
    tracing::info!("captive portal: opening {uri}");
    let mut options = PropMap::new();
    if let Some(token) = &e.token {
        options.insert("activation_token".into(), Value::Str(token.clone()));
    }
    // No parent window.
    let call = app
        .resource_mut::<DBus>()
        .session()
        .object(PORTAL, PORTAL_PATH)
        .call(OPEN_URI, "OpenURI", &("", uri.as_str(), options));
    app.resource_mut::<Opening>().call = Some(call);
}

fn on_reply(app: &mut App, e: &MethodReply) {
    if app.resource::<Opening>().call != Some(e.call) {
        return;
    }
    app.resource_mut::<Opening>().call = None;
    if let Err(error) = &e.result {
        tracing::error!("captive portal: opening the login page failed: {error:?}");
    }
}

/// Add the notification about `portal`; its ID. With no web page to open, a
/// tap on it isn't offered.
fn tell(app: &mut App, portal: &CaptivePortal) -> u32 {
    let mut actions = Vec::new();
    if is_web_page(&portal.check_uri) {
        // The label isn't shown: it is the tap on the card.
        actions.push((DEFAULT.into(), TITLE.into()));
    } else {
        let uri = &portal.check_uri;
        tracing::error!("captive portal: {uri:?} is not a web page, it can't be opened");
    }
    let notify = Notify {
        replaces_id: None,
        notification: Notification {
            app_name: APP.into(),
            summary: TITLE.into(),
            // Not parsed: the name is the network's, not markup.
            body: Markup::plain(portal.ssid.as_deref().unwrap_or(UNNAMED)),
            image: Some(Image::Glyph(assets::icons::wifi::HIGH)),
            actions: NotificationActions::from_pairs(actions),
            ..Notification::default()
        },
    };
    append_notifications(app, &notify)
}

#[cfg(test)]
mod tests {
    use dbus::fake::FakeBus;
    use notifications::notification_store::NotificationStore;
    use notifications::notify_signal::notify_signal;

    use super::*;

    const CHECK_URI: &str = "http://check.example/";

    fn install(app: &mut App) {
        app.init_resource::<NotificationStore>()
            .system(notify_signal);
        app.add_module(CaptivePortalModule);
    }

    fn installed() -> App {
        let mut app = App::new();
        install(&mut app);
        app
    }

    fn installed_with_bus() -> FakeBus {
        let mut bus = FakeBus::new();
        install(&mut bus.app);
        bus
    }

    fn appears(app: &mut App, ssid: Option<&str>) {
        appears_at(app, ssid, CHECK_URI);
    }

    fn appears_at(app: &mut App, ssid: Option<&str>, check_uri: &str) {
        app.signal(CaptivePortalChanged(Some(CaptivePortal {
            ssid: ssid.map(Into::into),
            check_uri: check_uri.into(),
        })));
        app.flush();
    }

    fn goes(app: &mut App) {
        app.signal(CaptivePortalChanged(None));
        app.flush();
    }

    /// Tap the card `id`; the pages opened for it.
    fn tap(bus: &mut FakeBus, id: u32) -> Vec<String> {
        bus.received();
        bus.app
            .signal(NotificationSignal::InvokeAction(id, DEFAULT.into()));
        bus.turn();
        bus.received()
            .iter()
            .filter(|m| m.member().is_some_and(|m| m.as_str() == "OpenURI"))
            .map(|m| m.body::<(String, String, PropMap)>().unwrap().1)
            .collect()
    }

    /// The notifications kept.
    fn kept(app: &App) -> Vec<(u32, Notification)> {
        let store = app.resource::<NotificationStore>();
        let entries = store.entries.values().flatten();
        entries.map(|e| (e.id, e.notification.clone())).collect()
    }

    /// Their titles and texts.
    fn texts(app: &App) -> Vec<(String, String)> {
        let text = |n: Notification| {
            let body = n.body.0.iter().map(|r| r.words.as_str()).collect();
            (n.summary, body)
        };
        kept(app).into_iter().map(|(_, n)| text(n)).collect()
    }

    fn says(text: &str) -> (String, String) {
        (TITLE.into(), text.into())
    }

    #[test]
    fn a_portal_is_told_with_the_networks_name() {
        let mut app = installed();
        appears(&mut app, Some("Cafe"));
        assert_eq!(texts(&app), [says("Cafe")]);
    }

    #[test]
    fn a_portal_with_no_name_is_told_too() {
        let mut app = installed();
        appears(&mut app, None);
        assert_eq!(texts(&app), [says(UNNAMED)]);
    }

    #[test]
    fn a_name_is_not_markup() {
        let mut app = installed();
        appears(&mut app, Some("<b>Cafe</b>"));
        assert_eq!(texts(&app), [says("<b>Cafe</b>")]);
    }

    #[test]
    fn it_stays_until_the_portal_goes() {
        let mut app = installed();
        appears(&mut app, Some("Cafe"));
        assert_eq!(kept(&app)[0].1.expire_timeout, None);
        goes(&mut app);
        assert!(kept(&app).is_empty());
    }

    #[test]
    fn another_portal_replaces_it() {
        let mut app = installed();
        appears(&mut app, Some("Cafe"));
        appears(&mut app, Some("Hotel"));
        assert_eq!(texts(&app), [says("Hotel")]);
    }

    #[test]
    fn a_portal_going_after_it_was_dismissed_removes_nothing_else() {
        let mut app = installed();
        appears(&mut app, Some("Cafe"));
        let id = kept(&app)[0].0;
        app.resource_mut::<NotificationStore>().remove(id);
        let other = Notify {
            replaces_id: None,
            notification: Notification {
                summary: "Other".into(),
                ..Notification::default()
            },
        };
        append_notifications(&mut app, &other);
        goes(&mut app);
        assert_eq!(texts(&app), [("Other".into(), String::new())]);
    }

    #[test]
    fn a_tap_opens_the_check_page_and_removes_the_card() {
        let mut bus = installed_with_bus();
        appears(&mut bus.app, Some("Cafe"));
        let (id, notification) = kept(&bus.app).remove(0);
        assert!(notification.actions.has_default());
        assert_eq!(tap(&mut bus, id), [CHECK_URI]);
        assert!(kept(&bus.app).is_empty());
    }

    #[test]
    fn a_tap_on_another_card_opens_nothing() {
        let mut bus = installed_with_bus();
        appears(&mut bus.app, Some("Cafe"));
        assert!(tap(&mut bus, 99).is_empty());
    }

    #[test]
    fn only_a_web_page_is_opened() {
        let mut bus = installed_with_bus();
        for uri in ["file:///etc/passwd", ""] {
            appears_at(&mut bus.app, Some("Cafe"), uri);
            assert_eq!(texts(&bus.app), [says("Cafe")], "still told");
            let (id, notification) = kept(&bus.app).remove(0);
            assert!(!notification.actions.has_default());
            assert!(tap(&mut bus, id).is_empty());
        }
    }

    #[test]
    fn the_browser_is_passed_the_activation_token() {
        let mut bus = installed_with_bus();
        let request = request_activation_token(&mut bus.app, "");
        // With no compositor it is answered with none: not heard yet.
        bus.turn();
        bus.app.resource_mut::<Opening>().waiting = Some((request, CHECK_URI.into()));
        bus.received();
        bus.app.signal(ActivationToken {
            request,
            token: Some("tok-1".into()),
        });
        bus.turn();
        let calls = bus.received();
        let call = calls
            .iter()
            .find(|m| m.member().is_some_and(|m| m.as_str() == "OpenURI"))
            .unwrap();
        let (_, uri, options) = call.body::<(String, String, PropMap)>().unwrap();
        assert_eq!(uri, CHECK_URI);
        let token = options.get_as::<String>("activation_token");
        assert_eq!(token.unwrap().unwrap(), "tok-1");
    }
}
