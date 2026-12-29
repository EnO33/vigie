//! Main-path tests of `PortalColorScheme` on a private bus with a fake portal.
#![allow(clippy::expect_used, missing_docs, dead_code, reason = "tests")]

mod common;

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use common::{Bus, FakePortal, Reading, channel_sink, emit, serve};
use vigie_adapter_portal::{CALL_BOUND, PortalColorScheme};
use vigie_app::appearance::ColorScheme::{Dark, Light};
use vigie_app::ports::{ColorSchemeError, ColorSchemeSource};

const WAIT: Duration = Duration::from_secs(5);

fn source(bus: &Bus) -> PortalColorScheme {
    PortalColorScheme::new(CALL_BOUND).with_bus_address(bus.address.as_str())
}

fn next(rx: &Receiver<Reading>) -> Option<Reading> {
    rx.recv_timeout(WAIT).ok()
}

#[test]
fn reply_then_signal_reach_the_sink() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
}

#[test]
fn follow_returns_the_first_value_when_fast() {
    let bus = Bus::start();
    let _portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    // The 50 ms bound is generous for a local read.
    assert_eq!(Box::new(source(&bus)).follow(sink), Some(Ok(Dark)));
    assert_eq!(next(&rx), Some(Ok(Dark)));
}

#[test]
fn signal_between_subscribe_and_read_is_delivered_after_the_read_value() {
    let bus = Bus::start();
    let _portal = serve(
        &bus.address,
        FakePortal {
            emit_before_reply: Some(2),
            ..FakePortal::replying(1)
        },
    );
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    assert_eq!(next(&rx), Some(Ok(Light)));
}

#[test]
fn signal_from_a_non_owner_is_ignored() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    let impostor = bus.connect();
    emit(&impostor, 3);
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout)
    );
}

#[test]
fn late_reply_returns_none_and_still_reaches_the_sink() {
    let bus = Bus::start();
    let _portal = serve(
        &bus.address,
        FakePortal {
            delay: Duration::from_millis(400),
            ..FakePortal::replying(1)
        },
    );
    let (sink, rx) = channel_sink(None);
    assert_eq!(Box::new(source(&bus)).follow(sink), None);
    assert_eq!(next(&rx), Some(Ok(Dark)));
}

#[test]
fn missing_bus_is_unavailable_and_the_worker_ends() {
    let source =
        PortalColorScheme::new(CALL_BOUND).with_bus_address("unix:path=/nonexistent/vigie-bus");
    let (sink, rx) = channel_sink(None);
    let first = Box::new(source).follow(sink);
    assert!(matches!(
        first,
        Some(Err(ColorSchemeError::Unavailable)) | None
    ));
    assert_eq!(next(&rx), Some(Err(ColorSchemeError::Unavailable)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn break_ends_the_worker() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(Some(2));
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
    emit(&portal, 1);
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// Service entry point: the dbus-daemon starts this test binary through a service file, with
/// the env var set. Without it (a normal run) the test does nothing.
#[test]
fn serve_activated_fake_portal() {
    let Ok(address) = std::env::var(common::ACTIVATED_BUS_ENV) else {
        return;
    };
    let portal = serve(&address, FakePortal::replying(1));
    // Ends when the daemon goes away and the connection closes.
    portal.wait_closed();
}

#[test]
fn portal_is_activated_by_start_service_by_name() {
    let exe = std::env::current_exe().expect("test exe");
    let exec = format!(
        "\"{}\" --exact serve_activated_fake_portal --nocapture",
        exe.display()
    );
    let bus = Bus::start_with_service(Some(&exec));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
}

/// A client that is not the bus sends `NameOwnerChanged` straight to every other client: the
/// owner watch only accepts the bus as sender, so nothing is delivered. Whether the daemon
/// routes such a unicast is not verified; the assertions hold either way.
#[test]
fn forged_name_owner_changed_is_ignored() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    let forger = bus.connect();
    let names: Vec<String> = zbus::block_on(forger.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "ListNames",
        &(),
    ))
    .expect("ListNames")
    .body()
    .deserialize()
    .expect("names");
    let own = forger.unique_name().expect("forger name").to_string();
    let body = (
        common::PORTAL,
        portal.unique_name().expect("portal name").as_str(),
        "",
    );
    for target in names.iter().filter(|n| n.starts_with(':') && **n != own) {
        zbus::block_on(forger.emit_signal(
            Some(target.as_str()),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
            &body,
        ))
        .expect("forge");
    }
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout)
    );
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
}

#[test]
fn unrelated_name_change_is_ignored() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    // On the portal's own connection: its unique name is the step-2 owner, so only the arg0
    // filter and the `old_owner` check keep this change out.
    zbus::block_on(portal.request_name("org.example.Unrelated")).expect("request name");
    zbus::block_on(portal.release_name("org.example.Unrelated")).expect("release name");
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout)
    );
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
}

/// A client takes the name over (the fake portal allows replacement): the owner of step 2 lost
/// it, so the worker ends while that portal still runs (ADR-0016 §6 point 10.2).
#[test]
fn name_takeover_is_disconnected_and_the_worker_ends() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    let squatter = bus.connect();
    zbus::block_on(squatter.request_name(common::PORTAL)).expect("take the name over");
    assert_eq!(next(&rx), Some(Err(ColorSchemeError::Disconnected)));
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Disconnected)
    );
    drop(portal);
}
