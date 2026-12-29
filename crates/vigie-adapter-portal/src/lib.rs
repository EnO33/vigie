//! XDG portal adapter: follows the OS colour scheme through `org.freedesktop.portal.Settings`
//! (ADR-0016 §6). The only crate that names `zbus`; no D-Bus type appears in its public API.

use std::ops::ControlFlow;
use std::sync::mpsc;
use std::task::Poll;
use std::thread;
use std::time::Duration;

use futures_core::Stream;
use vigie_app::appearance::ColorScheme;
use vigie_app::ports::{ColorSchemeError, ColorSchemeSource, SchemeSink};
use zbus::OwnedVariant;
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties, SignalStream};
use zbus::{Connection, MatchRule, Message, MessageStream, Proxy};

/// Bound of every bus call after the connection is open (ADR-0016 §6 point 4).
pub const CALL_BOUND: Duration = Duration::from_secs(10);
/// How long `follow` waits for the first value before returning `None` (§6 point 3).
pub const STARTUP_BOUND: Duration = Duration::from_millis(50);

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

type Reading = Result<ColorScheme, ColorSchemeError>;

/// Follows the colour scheme published by the XDG desktop portal.
#[derive(Debug, Clone)]
pub struct PortalColorScheme {
    call_bound: Duration,
    bus_address: Option<String>,
}

impl PortalColorScheme {
    /// A source on the session bus; every bus call after the connection opens is bounded by
    /// `call_bound`.
    #[must_use]
    pub const fn new(call_bound: Duration) -> Self {
        Self {
            call_bound,
            bus_address: None,
        }
    }

    /// Connects to this bus address instead of the session bus (private buses in tests).
    #[must_use]
    pub fn with_bus_address(mut self, address: impl Into<String>) -> Self {
        self.bus_address = Some(address.into());
        self
    }
}

impl ColorSchemeSource for PortalColorScheme {
    fn follow(self: Box<Self>, sink: SchemeSink) -> Option<Reading> {
        let (tx, rx) = mpsc::channel();
        let mut delivery = Delivery {
            sink,
            first: Some(tx),
        };
        let spawned = thread::Builder::new()
            .name("portal-color-scheme".to_owned())
            .spawn(move || run(&self, &mut delivery));
        match spawned {
            Ok(_detached) => rx.recv_timeout(STARTUP_BOUND).ok(),
            // The closure, and the sink with it, is already dropped (§6 point 6).
            Err(_) => Some(Err(ColorSchemeError::Unavailable)),
        }
    }
}

/// Gives each result to the startup wait (first only) and to the sink.
struct Delivery {
    sink: SchemeSink,
    first: Option<mpsc::Sender<Reading>>,
}

impl Delivery {
    fn deliver(&mut self, reading: Reading) -> ControlFlow<()> {
        if let Some(tx) = self.first.take() {
            // The startup wait may be over: the value still goes to the sink (§6 point 3).
            match tx.send(reading) {
                Ok(()) | Err(_) => {}
            }
        }
        (self.sink)(reading)
    }

    /// Final result: the worker ends whatever the sink answers.
    fn deliver_last(&mut self, reading: Reading) {
        match self.deliver(reading) {
            ControlFlow::Continue(()) | ControlFlow::Break(()) => {}
        }
    }
}

fn run(source: &PortalColorScheme, delivery: &mut Delivery) {
    // One `block_on` for the whole worker: the connection is driven by this thread.
    zbus::block_on(follow_portal(source, delivery));
}

/// What woke the follow loop.
enum Event {
    Setting(Option<Message>),
    Owner(Option<zbus::Result<Message>>),
}

async fn follow_portal(source: &PortalColorScheme, delivery: &mut Delivery) {
    let Subscription {
        proxy,
        signals,
        owner_changes,
        owner,
        ..
    } = match subscribe(source).await {
        Ok(parts) => parts,
        Err(error) => {
            delivery.deliver_last(Err(error));
            return;
        }
    };
    let first = read_one(&proxy).await;
    // The portal's connection is gone: the signal stream can never deliver again (ADR-0016 §6).
    if first == Err(ColorSchemeError::Disconnected) {
        delivery.deliver_last(first);
        return;
    }
    if delivery.deliver(first).is_break() {
        return;
    }
    let mut signals = std::pin::pin!(signals);
    let mut owner_changes = std::pin::pin!(owner_changes);
    loop {
        // Settings first, then the owner watch (§6 point 1).
        let event = std::future::poll_fn(|cx| {
            if let Poll::Ready(m) = signals.as_mut().poll_next(cx) {
                return Poll::Ready(Event::Setting(m));
            }
            if let Poll::Ready(m) = owner_changes.as_mut().poll_next(cx) {
                return Poll::Ready(Event::Owner(m));
            }
            Poll::Pending
        })
        .await;
        match event {
            Event::Setting(Some(message)) => {
                let reading = message
                    .body()
                    .deserialize::<(String, String, OwnedVariant)>()
                    .map_or(Err(ColorSchemeError::UnknownValue), |(_, _, value)| {
                        scheme_from(value)
                    });
                if delivery.deliver(reading).is_break() {
                    return;
                }
            }
            Event::Owner(Some(Ok(message))) => {
                if portal_lost(&message, &owner) {
                    delivery.deliver_last(Err(ColorSchemeError::Disconnected));
                    return;
                }
            }
            // A failed read is followed by the end of the stream.
            Event::Owner(Some(Err(_))) => {}
            Event::Setting(None) | Event::Owner(None) => {
                delivery.deliver_last(Err(ColorSchemeError::Unavailable));
                return;
            }
        }
    }
}

/// Whether this `NameOwnerChanged` says that `owner` let go of the portal name. Any other
/// change, or a body of another type, is not about the portal we follow.
fn portal_lost(message: &Message, owner: &str) -> bool {
    message
        .body()
        .deserialize::<(&str, &str, &str)>()
        .is_ok_and(|(_, old_owner, _)| old_owner == owner)
}

/// The streams and the owner found by `subscribe`; `_connection` keeps the bus open.
struct Subscription {
    _connection: Connection,
    proxy: Proxy<'static>,
    signals: SignalStream<'static>,
    owner_changes: MessageStream,
    owner: String,
}

/// ADR-0016 §6 point 1: connect, activate, watch the name, find the owner, subscribe to it.
async fn subscribe(source: &PortalColorScheme) -> Result<Subscription, ColorSchemeError> {
    let builder = match &source.bus_address {
        Some(address) => Builder::address(address.as_str()),
        None => Builder::session(),
    };
    let connection = builder
        .method_timeout(source.call_bound)
        .build()
        .await
        .map_err(|e| map_error(&e))?;
    // Which refusals are tolerated here: see `ignored_at_start`.
    let started = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "StartServiceByName",
            &(PORTAL, 0u32),
        )
        .await;
    if let Err(e) = started
        && !ignored_at_start(&e)
    {
        return Err(map_error(&e));
    }
    // Opened before `GetNameOwner`: no owner change after it can be missed. The sender is the
    // bus's unique-style name, so zbus checks it against the header sender (`MatchRule::matches`).
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .path("/org/freedesktop/DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, PORTAL)
        .build()
        .map_err(|e| map_error(&e))?;
    let owner_changes = MessageStream::for_match_rule(rule, &connection, None)
        .await
        .map_err(|e| map_error(&e))?;
    let owner: String = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &PORTAL,
        )
        .await
        .map_err(|e| map_error(&e))?
        .body()
        .deserialize()
        .map_err(|e| map_error(&e))?;
    let proxy = ProxyBuilder::<Proxy<'static>>::new(&connection)
        .destination(owner.clone())
        .path(PATH)
        .interface(INTERFACE)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|e| map_error(&e))?;
    let signals = proxy
        .receive_signal_with_args("SettingChanged", &[(0, NAMESPACE), (1, KEY)])
        .await
        .map_err(|e| map_error(&e))?;
    Ok(Subscription {
        _connection: connection,
        proxy,
        signals,
        owner_changes,
        owner,
    })
}

/// Step 1 tolerates a bus refusal unless it is a timeout (ADR-0016 §6 point 1, #1165).
/// zbus 6 reports any error name that `fdo::Error` defines as `Error::FDO`, whoever sent the
/// reply; other names stay `MethodError`.
fn ignored_at_start(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(..) | zbus::Error::FDO(_))
        && map_error(error) != ColorSchemeError::Timeout
}

async fn read_one(proxy: &Proxy<'_>) -> Reading {
    let reply = proxy
        .call_method("ReadOne", &(NAMESPACE, KEY))
        .await
        .map_err(|e| map_error(&e))?;
    let value = reply
        .body()
        .deserialize::<OwnedVariant>()
        .map_err(|_| ColorSchemeError::UnknownValue)?;
    scheme_from(value)
}

fn scheme_from(value: OwnedVariant) -> Reading {
    match u32::try_from(value) {
        Ok(0 | 2) => Ok(ColorScheme::Light),
        Ok(1) => Ok(ColorScheme::Dark),
        Ok(_) | Err(_) => Err(ColorSchemeError::UnknownValue),
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "zbus::Error is non_exhaustive; for fdo::Error (exhaustive) the wildcard deliberately folds every other bus failure into Unavailable"
)]
fn map_error(error: &zbus::Error) -> ColorSchemeError {
    match error {
        zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            ColorSchemeError::Timeout
        }
        zbus::Error::MethodError(name, _, _) => match name.as_str() {
            "org.freedesktop.portal.Error.NotFound" => ColorSchemeError::SettingNotFound,
            _ => ColorSchemeError::Unavailable,
        },
        zbus::Error::FDO(e) => match **e {
            zbus::fdo::Error::UnknownMethod(_) | zbus::fdo::Error::UnknownInterface(_) => {
                ColorSchemeError::Unsupported
            }
            zbus::fdo::Error::TimedOut(_) | zbus::fdo::Error::Timeout(_) => {
                ColorSchemeError::Timeout
            }
            zbus::fdo::Error::NoReply(_) => ColorSchemeError::Disconnected,
            _ => ColorSchemeError::Unavailable,
        },
        _ => ColorSchemeError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    fn value(v: impl Into<Variant<'static>>) -> OwnedVariant {
        OwnedVariant::try_from(v.into()).expect("owned value")
    }

    #[test]
    fn scheme_from_maps_known_values() {
        assert_eq!(scheme_from(value(0u32)), Ok(ColorScheme::Light));
        assert_eq!(scheme_from(value(1u32)), Ok(ColorScheme::Dark));
        assert_eq!(scheme_from(value(2u32)), Ok(ColorScheme::Light));
    }

    #[test]
    fn scheme_from_rejects_the_rest() {
        let unknown = Err(ColorSchemeError::UnknownValue);
        assert_eq!(scheme_from(value(3u32)), unknown);
        assert_eq!(scheme_from(value(u32::MAX)), unknown);
        assert_eq!(scheme_from(value("dark")), unknown);
        assert_eq!(scheme_from(value(1i32)), unknown);
    }

    fn owner_changed<B: serde::Serialize + zbus::zvariant::DynamicType>(body: &B) -> Message {
        Message::signal(
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
        )
        .build(body)
        .expect("signal")
    }

    #[test]
    fn portal_lost_only_when_the_followed_owner_lets_go() {
        let lost = owner_changed(&("p", ":1.1", ""));
        let taken_over = owner_changed(&("p", ":1.1", ":1.9"));
        let appeared = owner_changed(&("p", "", ":1.5"));
        let wrong_type = owner_changed(&(1u32, 2u32));
        assert!(portal_lost(&lost, ":1.1"));
        assert!(portal_lost(&taken_over, ":1.1"));
        assert!(!portal_lost(&appeared, ":1.1"));
        assert!(!portal_lost(&lost, ":1.2"));
        assert!(!portal_lost(&wrong_type, ":1.1"));
    }

    fn error_reply(name: &str) -> zbus::Error {
        let call = Message::method_call("/", "M").build(&()).expect("call");
        let reply = Message::error(&call.header(), name)
            .build(&())
            .expect("error reply");
        zbus::Error::from(reply)
    }

    #[test]
    fn map_error_maps_timeout_and_names() {
        let io = |kind| zbus::Error::InputOutput(std::io::Error::from(kind).into());
        assert_eq!(
            map_error(&io(std::io::ErrorKind::TimedOut)),
            ColorSchemeError::Timeout
        );
        assert_eq!(
            map_error(&io(std::io::ErrorKind::BrokenPipe)),
            ColorSchemeError::Unavailable
        );
        for (name, expected) in [
            (
                "org.freedesktop.portal.Error.NotFound",
                ColorSchemeError::SettingNotFound,
            ),
            (
                "org.freedesktop.DBus.Error.UnknownMethod",
                ColorSchemeError::Unsupported,
            ),
            (
                "org.freedesktop.DBus.Error.UnknownInterface",
                ColorSchemeError::Unsupported,
            ),
            (
                "org.freedesktop.DBus.Error.NoReply",
                ColorSchemeError::Disconnected,
            ),
            (
                "org.freedesktop.DBus.Error.TimedOut",
                ColorSchemeError::Timeout,
            ),
            (
                "org.freedesktop.DBus.Error.Timeout",
                ColorSchemeError::Timeout,
            ),
            (
                "org.freedesktop.DBus.Error.ServiceUnknown",
                ColorSchemeError::Unavailable,
            ),
        ] {
            assert_eq!(map_error(&error_reply(name)), expected, "{name}");
        }
        assert_eq!(
            map_error(&zbus::Error::Unsupported),
            ColorSchemeError::Unavailable
        );
    }

    #[test]
    fn step_one_forwards_timeouts_and_ignores_the_rest() {
        for name in [
            "org.freedesktop.DBus.Error.TimedOut",
            "org.freedesktop.DBus.Error.Timeout",
        ] {
            assert!(!ignored_at_start(&error_reply(name)), "{name}");
        }
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.AccessDenied",
            "org.freedesktop.portal.Error.NotFound",
        ] {
            assert!(ignored_at_start(&error_reply(name)), "{name}");
        }
        let io =
            zbus::Error::InputOutput(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
        assert!(!ignored_at_start(&io));
        let broken =
            zbus::Error::InputOutput(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into());
        assert!(!ignored_at_start(&broken));
    }
}
