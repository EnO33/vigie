//! Private-bus harness: a throwaway `dbus-daemon` and a fake `org.freedesktop.portal.Desktop`.
//! Never touches the real session bus.

use std::io::{BufRead, BufReader};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;
use vigie_app::appearance::ColorScheme;
use vigie_app::ports::{ColorSchemeError, SchemeSink};
use zbus::Connection;
use zbus::block_on;
use zbus::connection::Builder;
use zbus::object_server::Interface;
use zbus::zvariant::DynamicType;
use zbus::{OwnedVariant, Variant};

pub(crate) const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
/// Read by the activated fake portal (see `follow.rs` and `errors.rs`): the bus it must join.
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

    /// A service file whose `Exec` never takes the name, and a bus activation timeout of
    /// `start_timeout`.
    pub(crate) fn start_with_activation_timeout(start_timeout: Duration) -> Self {
        Self::start_configured(Some("/bin/sleep 30"), Some(start_timeout))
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
        Self::start_configured(service_exec, None)
    }

    fn start_configured(service_exec: Option<&str>, start_timeout: Option<Duration>) -> Self {
        let limit = start_timeout.map_or_else(String::new, |t| {
            format!(
                "<limit name=\"service_start_timeout\">{}</limit>",
                t.as_millis()
            )
        });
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
                "<busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>{limit}\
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
        block_on(Builder::address(self.address.as_str()).build()).expect("connect")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Best effort: the daemon may already be gone.
        self.kill();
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
    /// Activated child process only (in-process `serve` would kill the test runner): exits on the call, so the bus connection drops with a reply pending.
    Exit,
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
pub(crate) struct BareReplyPortal;

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl BareReplyPortal {
    #[expect(clippy::unused_self, reason = "zbus interface methods take &self")]
    fn read_one(&self, namespace: &str, key: &str) -> u32 {
        assert_eq!(
            (namespace, key),
            ("org.freedesktop.appearance", "color-scheme")
        );
        1
    }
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

fn owned(value: u32) -> OwnedVariant {
    OwnedVariant::try_from(Variant::U32(value)).expect("owned value")
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl FakePortal {
    async fn read_one(
        &self,
        namespace: String,
        key: String,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<OwnedVariant, Failure> {
        assert_eq!(
            (namespace.as_str(), key.as_str()),
            ("org.freedesktop.appearance", "color-scheme")
        );
        let reply = match self.outcome {
            Outcome::Hang => std::future::pending().await,
            Outcome::Exit => std::process::exit(0),
            Outcome::NotFound => return Err(Failure::NotFound),
            Outcome::UnknownMethod => return Err(Failure::UnknownMethod),
            Outcome::UnknownInterface => return Err(Failure::UnknownInterface),
            Outcome::Text => OwnedVariant::try_from(Variant::from("dark")).expect("owned value"),
            Outcome::Value => owned(self.value),
        };
        // Blocking is fine: the delay is the point, and nothing else is served meanwhile.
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
                        Variant::U32(value),
                    ),
                )
                .await
                .expect("emit");
        }
        Ok(reply)
    }
}

/// A served fake portal. A dedicated thread drives the connection with `zbus::block_on` until
/// the handle is dropped, so no thread outlives its test while holding the bus name.
pub(crate) struct Served {
    connection: Connection,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::ops::Deref for Served {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

impl Served {
    /// Blocks until the connection closes (the daemon went away).
    pub(crate) fn wait_closed(&self) {
        block_on(self.connection.closed());
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        // Closing ends the serving thread's `closed()` wait; best effort if already closed.
        match block_on(self.connection.clone().close()) {
            Ok(()) | Err(_) => {}
        }
        if let Some(thread) = self.thread.take() {
            match thread.join() {
                Ok(()) | Err(_) => {}
            }
        }
    }
}

/// Owns `PORTAL` on `address` and serves `interface` at the portal path.
pub(crate) fn serve<I: Interface>(address: &str, interface: I) -> Served {
    let address = address.to_owned();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        block_on(async {
            let connection = Builder::address(address.as_str())
                .name(PORTAL)
                .serve_at(PATH, interface)
                .build()
                .await
                .expect("serve connection");
            tx.send(connection.clone()).expect("hand over connection");
            connection.closed().await;
        });
    });
    let connection = rx.recv().expect("serving thread connection");
    Served {
        connection,
        thread: Some(thread),
    }
}

/// Emits a `SettingChanged` with the given body from `connection`. Runs `block_on` on the
/// calling thread: allowed on any thread but a zbus task, and the test thread is not one.
fn emit_body<B: Serialize + DynamicType>(connection: &Connection, body: &B) {
    block_on(connection.emit_signal(None::<&str>, PATH, INTERFACE, "SettingChanged", body))
        .expect("emit signal");
}

/// Emits `SettingChanged(appearance, color-scheme, value)` from `connection`.
pub(crate) fn emit(connection: &Connection, value: u32) {
    emit_body(
        connection,
        &(
            "org.freedesktop.appearance",
            "color-scheme",
            Variant::U32(value),
        ),
    );
}

/// Emits a `SettingChanged` whose body is `(ssu)`, not `(ssv)`.
pub(crate) fn emit_bare(connection: &Connection, value: u32) {
    emit_body(
        connection,
        &("org.freedesktop.appearance", "color-scheme", value),
    );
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
