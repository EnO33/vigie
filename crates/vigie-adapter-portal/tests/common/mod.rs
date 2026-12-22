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

    /// Kills the daemon: every client sees the connection close.
    pub(crate) fn kill(&mut self) {
        match self.child.kill() {
            Ok(()) | Err(_) => {}
        }
        match self.child.wait() {
            Ok(_) | Err(_) => {}
        }
    }

    /// `service_exec`: a D-Bus service file that activates `PORTAL` with this command line;
    /// `None`: no service file at all.
    pub(crate) fn start_with_service(service_exec: Option<&str>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "vigie-portal-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let services = dir.join("services");
        std::fs::create_dir_all(&services).expect("create bus dir");
        if let Some(exec) = service_exec {
            std::fs::write(
                services.join("portal.service"),
                format!("[D-BUS Service]\nName={PORTAL}\nExec={exec}\n"),
            )
            .expect("write service file");
        }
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
    pub(crate) outcome: Outcome,
}

/// What `ReadOne` answers.
#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    /// A `v` holding `value`.
    Value,
    /// A `v` holding a string.
    Text,
    /// Never replies.
    Hang,
    NotFound,
    UnknownMethod,
    UnknownInterface,
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop", impl_display = true)]
enum Failure {
    #[zbus(error)]
    ZBus(zbus::Error),
    #[zbus(name = "portal.Error.NotFound")]
    NotFound,
    #[zbus(name = "DBus.Error.UnknownMethod")]
    UnknownMethod,
    #[zbus(name = "DBus.Error.UnknownInterface")]
    UnknownInterface,
}

/// A portal whose `ReadOne` reply is a bare `u32`, not a `v`.
pub(crate) struct BareReplyPortal {
    value: u32,
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl BareReplyPortal {
    fn read_one(&self, namespace: &str, key: &str) -> u32 {
        assert_eq!(
            (namespace, key),
            ("org.freedesktop.appearance", "color-scheme")
        );
        self.value
    }
}

/// Owns `PORTAL` on `address` and answers `ReadOne` with a bare `u32`.
pub(crate) fn serve_bare(address: &str) -> Connection {
    Builder::address(address)
        .expect("address")
        .name(PORTAL)
        .expect("name")
        .serve_at(PATH, BareReplyPortal { value: 1 })
        .expect("serve")
        .build()
        .expect("serve connection")
}

/// Emits a `SettingChanged` whose body is `(ssu)`, not `(ssv)`.
pub(crate) fn emit_bare(connection: &Connection, value: u32) {
    connection
        .emit_signal(
            None::<&str>,
            PATH,
            INTERFACE,
            "SettingChanged",
            &("org.freedesktop.appearance", "color-scheme", value),
        )
        .expect("emit signal");
}

impl FakePortal {
    pub(crate) const fn replying(value: u32) -> Self {
        Self {
            value,
            delay: Duration::ZERO,
            emit_before_reply: None,
            outcome: Outcome::Value,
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
    ) -> Result<OwnedValue, Failure> {
        assert_eq!(
            (namespace.as_str(), key.as_str()),
            ("org.freedesktop.appearance", "color-scheme")
        );
        match self.outcome {
            Outcome::Hang => std::future::pending::<()>().await,
            Outcome::NotFound => return Err(Failure::NotFound),
            Outcome::UnknownMethod => return Err(Failure::UnknownMethod),
            Outcome::UnknownInterface => return Err(Failure::UnknownInterface),
            Outcome::Value | Outcome::Text => {}
        }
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
        Ok(match self.outcome {
            Outcome::Text => OwnedValue::try_from(Value::from("dark")).expect("owned value"),
            Outcome::Value
            | Outcome::Hang
            | Outcome::NotFound
            | Outcome::UnknownMethod
            | Outcome::UnknownInterface => owned(self.value),
        })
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
