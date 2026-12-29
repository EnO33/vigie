//! Error rows and follow-on rules of ADR-0016 §6 points 5 and 6, on a private bus.
#![allow(clippy::expect_used, missing_docs, dead_code, reason = "tests")]

mod common;

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use common::{
    BareReplyPortal, Bus, FakePortal, Outcome, Reading, channel_sink, emit, emit_bare, serve,
};
use vigie_adapter_portal::{CALL_BOUND, PortalColorScheme};
use vigie_app::appearance::ColorScheme::{Dark, Light};
use vigie_app::ports::ColorSchemeError::{
    Disconnected, SettingNotFound, Timeout, Unavailable, UnknownValue, Unsupported,
};
use vigie_app::ports::ColorSchemeSource;

const WAIT: Duration = Duration::from_secs(5);

fn source(bus: &Bus) -> PortalColorScheme {
    PortalColorScheme::new(CALL_BOUND).with_bus_address(bus.address.as_str())
}

fn next(rx: &Receiver<Reading>) -> Option<Reading> {
    rx.recv_timeout(WAIT).ok()
}

fn portal_with(outcome: Outcome) -> FakePortal {
    FakePortal {
        outcome,
        ..FakePortal::replying(1)
    }
}

/// Starts following a fake that answers `ReadOne` with `outcome`; returns what the sink gets.
fn follow_with(outcome: Outcome) -> (Bus, common::Served, Receiver<Reading>) {
    let bus = Bus::start();
    let portal = serve(&bus.address, portal_with(outcome));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    (bus, portal, rx)
}

/// Row `ReadOne` call timeout. The bound is 1 s: only `ReadOne` is held, steps 1 to 3 are
/// local and fast, so the bound only applies to the step under test.
#[test]
fn read_one_timeout_is_reported_and_following_goes_on() {
    let bus = Bus::start();
    let portal = serve(&bus.address, portal_with(Outcome::Hang));
    let (sink, rx) = channel_sink(None);
    let source =
        PortalColorScheme::new(Duration::from_secs(1)).with_bus_address(bus.address.as_str());
    Box::new(source).follow(sink);
    assert_eq!(next(&rx), Some(Err(Timeout)));
    emit(&portal, 1);
    assert_eq!(next(&rx), Some(Ok(Dark)));
}

#[test]
fn not_found_is_setting_not_found() {
    let (_bus, _portal, rx) = follow_with(Outcome::NotFound);
    assert_eq!(next(&rx), Some(Err(SettingNotFound)));
}

#[test]
fn unknown_method_is_unsupported() {
    let (_bus, _portal, rx) = follow_with(Outcome::UnknownMethod);
    assert_eq!(next(&rx), Some(Err(Unsupported)));
}

#[test]
fn unknown_interface_is_unsupported() {
    let (_bus, _portal, rx) = follow_with(Outcome::UnknownInterface);
    assert_eq!(next(&rx), Some(Err(Unsupported)));
}

#[test]
fn unknown_reply_value_then_unknown_signal_value_keep_following() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(3));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Err(UnknownValue)));
    emit(&portal, 3);
    assert_eq!(next(&rx), Some(Err(UnknownValue)));
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
}

#[test]
fn string_reply_is_unknown_value() {
    let (_bus, _portal, rx) = follow_with(Outcome::Text);
    assert_eq!(next(&rx), Some(Err(UnknownValue)));
}

#[test]
fn reply_body_that_is_not_a_variant_is_unknown_value() {
    let bus = Bus::start();
    let _portal = serve(&bus.address, BareReplyPortal);
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Err(UnknownValue)));
}

#[test]
fn signal_body_that_is_not_ssv_is_unknown_value_and_following_goes_on() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    emit_bare(&portal, 1);
    assert_eq!(next(&rx), Some(Err(UnknownValue)));
    emit(&portal, 2);
    assert_eq!(next(&rx), Some(Ok(Light)));
}

#[test]
fn no_portal_at_start_is_unavailable_and_a_later_portal_is_not_followed() {
    let bus = Bus::start();
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Err(Unavailable)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// Pins the `dbus-daemon` reply for an owned name with no service file (the bus has none).
#[test]
fn running_portal_without_service_file_is_read() {
    let bus = Bus::start();
    let _portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
}

#[test]
fn killed_bus_is_unavailable_and_the_worker_ends() {
    let mut bus = Bus::start();
    let _portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    bus.kill();
    assert_eq!(next(&rx), Some(Err(Unavailable)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// B4: the bus answers a timed-out activation with `TimedOut`; step 1 forwards it.
#[test]
fn bus_activation_timeout_is_reported_and_the_worker_ends() {
    let bus = Bus::start_with_activation_timeout(Duration::from_millis(500));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Err(Timeout)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// Service entry point of the exiting portal (see `portal_exit_during_read_one_...`). Without
/// the env var (a normal run) the test does nothing.
#[test]
fn serve_exiting_fake_portal() {
    let Ok(address) = std::env::var(common::ACTIVATED_BUS_ENV) else {
        return;
    };
    let portal = serve(&address, portal_with(Outcome::Exit));
    portal.wait_closed();
}

/// The portal process exits while `ReadOne` is pending: the bus answers `NoReply`, mapped to
/// `Disconnected`; the signal stream can never deliver again, so the worker ends (#1191).
#[test]
fn portal_exit_during_read_one_is_disconnected_and_the_worker_ends() {
    let exe = std::env::current_exe().expect("test exe");
    let exec = format!(
        "\"{}\" --exact serve_exiting_fake_portal --nocapture",
        exe.display()
    );
    let bus = Bus::start_with_service(Some(&exec));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Err(Disconnected)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

/// The portal's connection closes while the worker waits for signals: the unique-name signal
/// stream cannot see it, the owner watch does (#1192).
#[test]
fn portal_closing_while_following_is_disconnected_and_the_worker_ends() {
    let bus = Bus::start();
    let portal = serve(&bus.address, FakePortal::replying(1));
    let (sink, rx) = channel_sink(None);
    Box::new(source(&bus)).follow(sink);
    assert_eq!(next(&rx), Some(Ok(Dark)));
    drop(portal);
    assert_eq!(next(&rx), Some(Err(Disconnected)));
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}
