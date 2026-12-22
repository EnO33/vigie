//! XDG portal adapter: follows the OS colour scheme through `org.freedesktop.portal.Settings`
//! (ADR-0016 §6). The only crate that names `zbus`; no D-Bus type appears in its public API.

use std::ops::ControlFlow;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use vigie_app::appearance::ColorScheme;
use vigie_app::ports::{ColorSchemeError, ColorSchemeSource, SchemeSink};
use zbus::blocking::connection::Builder;
use zbus::blocking::proxy::{Builder as ProxyBuilder, SignalIterator};
use zbus::blocking::{Connection, Proxy};
use zbus::proxy::CacheProperties;
use zbus::zvariant::OwnedValue;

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
    let (_connection, proxy, signals) = match subscribe(source) {
        Ok(parts) => parts,
        Err(error) => {
            delivery.deliver_last(Err(error));
            return;
        }
    };
    if delivery.deliver(read_one(&proxy)).is_break() {
        return;
    }
    for message in signals {
        let reading = message
            .body()
            .deserialize::<(String, String, OwnedValue)>()
            .map_or(Err(ColorSchemeError::UnknownValue), |(_, _, value)| {
                scheme_from(value)
            });
        if delivery.deliver(reading).is_break() {
            return;
        }
    }
    delivery.deliver_last(Err(ColorSchemeError::Unavailable));
}

/// Steps 0 to 3 of ADR-0016 §6 point 1: connect, activate, find the owner, subscribe to it.
fn subscribe(
    source: &PortalColorScheme,
) -> Result<(Connection, Proxy<'static>, SignalIterator<'static>), ColorSchemeError> {
    let builder = match &source.bus_address {
        Some(address) => Builder::address(address.as_str()),
        None => Builder::session(),
    };
    let connection = builder
        .and_then(|b| b.method_timeout(source.call_bound).build())
        .map_err(|e| map_error(&e))?;
    let bus = |method: &'static str, body: &(&str, u32)| {
        connection.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            method,
            body,
        )
    };
    // `ServiceUnknown` means no service file: the portal may still own the name (checked on a
    // private bus), so `GetNameOwner` decides; with no owner it fails and the worker ends.
    match bus("StartServiceByName", &(PORTAL, 0)) {
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => {}
        other => {
            other.map_err(|e| map_error(&e))?;
        }
    }
    let owner: String = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &PORTAL,
        )
        .map_err(|e| map_error(&e))?
        .body()
        .deserialize()
        .map_err(|e| map_error(&e))?;
    let proxy = ProxyBuilder::<Proxy<'static>>::new(&connection)
        .destination(owner)
        .and_then(|b| b.path(PATH))
        .and_then(|b| b.interface(INTERFACE))
        .and_then(|b| b.cache_properties(CacheProperties::No).build())
        .map_err(|e| map_error(&e))?;
    let signals = proxy
        .receive_signal_with_args("SettingChanged", &[(0, NAMESPACE), (1, KEY)])
        .map_err(|e| map_error(&e))?;
    Ok((connection, proxy, signals))
}

fn read_one(proxy: &Proxy<'_>) -> Reading {
    let reply = proxy
        .call_method("ReadOne", &(NAMESPACE, KEY))
        .map_err(|e| map_error(&e))?;
    let value = reply
        .body()
        .deserialize::<OwnedValue>()
        .map_err(|_| ColorSchemeError::UnknownValue)?;
    scheme_from(value)
}

fn scheme_from(value: OwnedValue) -> Reading {
    match u32::try_from(value) {
        Ok(0 | 2) => Ok(ColorScheme::Light),
        Ok(1) => Ok(ColorScheme::Dark),
        Ok(_) | Err(_) => Err(ColorSchemeError::UnknownValue),
    }
}

#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "zbus::Error is non_exhaustive"
)]
fn map_error(error: &zbus::Error) -> ColorSchemeError {
    match error {
        zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            ColorSchemeError::Timeout
        }
        zbus::Error::MethodError(name, _, _) => match name.as_str() {
            "org.freedesktop.portal.Error.NotFound" => ColorSchemeError::SettingNotFound,
            "org.freedesktop.DBus.Error.UnknownMethod"
            | "org.freedesktop.DBus.Error.UnknownInterface" => ColorSchemeError::Unsupported,
            _ => ColorSchemeError::Unavailable,
        },
        _ => ColorSchemeError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn value(v: impl Into<Value<'static>>) -> OwnedValue {
        OwnedValue::try_from(v.into()).expect("owned value")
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

    fn method_error(name: &str) -> zbus::Error {
        let call = zbus::Message::method_call("/", "M")
            .and_then(|b| b.build(&()))
            .expect("call");
        let reply = zbus::Message::error(&call.header(), name)
            .and_then(|b| b.build(&()))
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
                "org.freedesktop.DBus.Error.ServiceUnknown",
                ColorSchemeError::Unavailable,
            ),
        ] {
            assert_eq!(map_error(&method_error(name)), expected, "{name}");
        }
        assert_eq!(
            map_error(&zbus::Error::Unsupported),
            ColorSchemeError::Unavailable
        );
    }
}
