//! Private-bus harness: a throwaway `dbus-daemon` and a fake `org.freedesktop.portal.Desktop`.
//! Never touches the real session bus.

use std::io::{BufRead, BufReader};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use vigie_app::appearance::ColorScheme;
use vigie_app::ports::{ColorSchemeError, SchemeSink};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedValue, Value};

pub(crate) const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
/// Read by the activated fake portal (see `follow.rs`): the bus it must join.
pub(crate) const ACTIVATED_BUS_ENV: &str = "VIGIE_TEST_ACTIVATED_PORTAL_BUS";

pub(crate) type Reading = Result<ColorScheme, ColorSchemeError>;

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub(crate) struct Bus {
    child: Child,
    _stdout: BufReader<ChildStdout>,
    dir: PathBuf,
    pub(crate) address: String,
}

impl Bus {
    pub(crate) fn start() -> Self {
        Self::start_with_service(None)
    }

    /// `service_exec`: a D-Bus service file that activates `PORTAL` with this command line.
    pub(crate) fn start_with_service(service_exec: Option<&str>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "vigie-portal-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let services = dir.join("services");
        std::fs::create_dir_all(&services).expect("create bus dir");
        // `StartServiceByName` fails with `ServiceUnknown` for a name that has no service file,
        // even when it is owned (checked on this bus), so the fake always has one.
        let exec = service_exec.unwrap_or("/bin/false");
        std::fs::write(
            services.join("portal.service"),
            format!("[D-BUS Service]\nName={PORTAL}\nExec={exec}\n"),
        )
        .expect("write service file");
        let address = format!("unix:path={}", dir.join("bus").display());
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>\
                 <servicedir>{}</servicedir><policy context=\"default\"><allow send_destination=\"*\" \
                 eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                services.display()
            ),
        )
        .expect("write bus config");
        let mut child = Command::new("/usr/bin/dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--print-address", "--nofork"])
            .env(ACTIVATED_BUS_ENV, &address)
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn dbus-daemon");
        let mut stdout = BufReader::new(child.stdout.take().expect("daemon stdout"));
        let mut line = String::new();
        stdout.read_line(&mut line).expect("daemon address");
        assert!(!line.trim().is_empty(), "dbus-daemon printed no address");
        Self {
            child,
            _stdout: stdout,
            dir,
            address,
        }
    }

    pub(crate) fn connect(&self) -> Connection {
        Builder::address(self.address.as_str())
            .expect("address")
            .build()
            .expect("connect")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Best effort: the daemon may already be gone.
        match self.child.kill() {
            Ok(()) | Err(_) => {}
        }
        match self.child.wait() {
            Ok(_) | Err(_) => {}
        }
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) | Err(_) => {}
        }
    }
}

/// The fake `Settings` object: what `ReadOne` does.
pub(crate) struct FakePortal {
    pub(crate) value: u32,
    pub(crate) delay: Duration,
    /// Emitted as a `SettingChanged` before the reply: a change between subscribe and read.
    pub(crate) emit_before_reply: Option<u32>,
}

impl FakePortal {
    pub(crate) const fn replying(value: u32) -> Self {
        Self {
            value,
            delay: Duration::ZERO,
            emit_before_reply: None,
        }
    }
}

fn owned(value: u32) -> OwnedValue {
    OwnedValue::try_from(Value::U32(value)).expect("owned value")
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl FakePortal {
    async fn read_one(
        &self,
        namespace: String,
        key: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedValue {
        assert_eq!(
            (namespace.as_str(), key.as_str()),
            ("org.freedesktop.appearance", "color-scheme")
        );
        std::thread::sleep(self.delay);
        if let Some(value) = self.emit_before_reply {
            connection
                .emit_signal(
                    None::<&str>,
                    PATH,
                    INTERFACE,
                    "SettingChanged",
                    &(
                        "org.freedesktop.appearance",
                        "color-scheme",
                        Value::U32(value),
                    ),
                )
                .await
                .expect("emit");
        }
        owned(self.value)
    }
}

/// Owns `PORTAL` on `address` and serves `fake`.
pub(crate) fn serve(address: &str, fake: FakePortal) -> Connection {
    Builder::address(address)
        .expect("address")
        .name(PORTAL)
        .expect("name")
        .serve_at(PATH, fake)
        .expect("serve")
        .build()
        .expect("serve connection")
}

/// Emits `SettingChanged(appearance, color-scheme, value)` from `connection`.
pub(crate) fn emit(connection: &Connection, value: u32) {
    connection
        .emit_signal(
            None::<&str>,
            PATH,
            INTERFACE,
            "SettingChanged",
            &(
                "org.freedesktop.appearance",
                "color-scheme",
                Value::U32(value),
            ),
        )
        .expect("emit signal");
}

/// A sink that forwards to a channel; the channel closes when the worker drops the sink.
/// `break_after`: the sink returns `Break` once it has seen that many results.
pub(crate) fn channel_sink(break_after: Option<usize>) -> (SchemeSink, mpsc::Receiver<Reading>) {
    let (tx, rx) = mpsc::channel();
    let mut remaining = break_after;
    let sink: SchemeSink = Box::new(move |reading| {
        remaining = remaining.map(|n| n.saturating_sub(1));
        match tx.send(reading) {
            Ok(()) if remaining != Some(0) => ControlFlow::Continue(()),
            Ok(()) | Err(_) => ControlFlow::Break(()),
        }
    });
    (sink, rx)
}
