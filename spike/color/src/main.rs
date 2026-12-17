//! Throwaway spike (#929): read and follow the OS colour scheme. Never merged.
//! Modes: `portal` (client), `fake <initial>` (fake portal, flips to 2 on SIGUSR... after 3 s), `gtk`.
use std::{sync::mpsc, thread, time::{Duration, Instant}};
use zbus::{blocking::{Connection, Proxy}, zvariant::OwnedValue};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.Settings";

fn name(v: u32) -> &'static str { if v == 1 { "dark" } else { "light" } }

fn read_once() -> Result<u32, String> {
    let c = Connection::session().map_err(|e| format!("Unavailable(connect): {e}"))?;
    let p = Proxy::new(&c, DEST, PATH, IFACE).map_err(|e| format!("Unavailable(proxy): {e}"))?;
    let v: OwnedValue = p.call("ReadOne", &("org.freedesktop.appearance", "color-scheme"))
        .map_err(|e| format!("Unavailable(call): {e}"))?;
    u32::try_from(v).map_err(|e| format!("UnknownValue: {e}"))
}

fn client() {
    let t0 = Instant::now();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || { let _ = tx.send(read_once()); });
    match rx.recv_timeout(Duration::from_millis(50)) {
        Ok(Ok(v)) => println!("{} (read in {:?})", name(v), t0.elapsed()),
        Ok(Err(e)) => { println!("error {e} -> light (after {:?})", t0.elapsed()); return }
        Err(_) => { println!("error Timeout -> light (after {:?})", t0.elapsed()); return }
    }
    // Follow changes on a worker thread.
    let Ok(c) = Connection::session() else { return };
    let Ok(p) = Proxy::new(&c, DEST, PATH, IFACE) else { return };
    let Ok(sigs) = p.receive_signal("SettingChanged") else { println!("no signal stream"); return };
    for m in sigs {
        if let Ok((ns, key, val)) = m.body().deserialize::<(String, String, OwnedValue)>() {
            if ns == "org.freedesktop.appearance" && key == "color-scheme" {
                if let Ok(v) = u32::try_from(val) { println!("{} (SettingChanged, no restart)", name(v)); }
            }
        }
    }
}

struct Fake(u32);
#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Fake {
    fn read_one(&self, _ns: String, _key: String) -> zbus::zvariant::OwnedValue {
        zbus::zvariant::Value::from(self.0).try_into().expect("u32 variant")
    }
    #[zbus(signal)]
    async fn setting_changed(emitter: &zbus::object_server::SignalEmitter<'_>, ns: &str, key: &str, value: zbus::zvariant::Value<'_>) -> zbus::Result<()>;
}

fn fake(initial: u32) {
    let c = zbus::blocking::connection::Builder::session().unwrap()
        .name(DEST).unwrap().serve_at(PATH, Fake(initial)).unwrap().build().unwrap();
    eprintln!("fake portal up, color-scheme={initial}");
    thread::sleep(Duration::from_secs(4));
    c.emit_signal(None::<&str>, PATH, IFACE, "SettingChanged",
        &("org.freedesktop.appearance", "color-scheme", zbus::zvariant::Value::from(2u32))).unwrap();
    eprintln!("fake emitted SettingChanged -> 2");
    thread::sleep(Duration::from_secs(60));
}

fn gtk_probe() {
    gtk::init().expect("gtk init");
    let s = gtk::Settings::default().expect("settings");
    use gtk::prelude::*;
    println!("gtk-theme-name={:?} prefer-dark={}", s.gtk_theme_name(), s.is_gtk_application_prefer_dark_theme());
    s.connect_gtk_theme_name_notify(|s| println!("notify::gtk-theme-name -> {:?}", s.gtk_theme_name()));
    let l = gtk::glib::MainLoop::new(None, false);
    let l2 = l.clone();
    gtk::glib::timeout_add_seconds_local(8, move || { l2.quit(); gtk::glib::ControlFlow::Break });
    l.run();
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("fake") => fake(std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(1)),
        Some("gtk") => gtk_probe(),
        _ => client(),
    }
}
