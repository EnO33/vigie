//! The window loop under a display, watched from outside with the X tools of `tools/engine`: the ready line,
//! the window title following the page, the page view following a resize, the interface coming back after its
//! web process dies, then a clean exit on SIGTERM.
//! Skips itself unless `VIGIE_REQUIRE_X11=1` (the gate sets it under Xvfb), like the wry adapter.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// Under the mutation timeout: a loop that stops answering fails the test instead of timing out.
const LIMIT: Duration = Duration::from_secs(3);
const TITLE: &str = "window loop page";
/// The window size after the resize, bigger than the default one.
const RESIZED: (u32, u32) = (1000, 700);
/// Exit 0 when the page's marker block (the colour of `ui_drive.py`) is drawn in the 80 px square at the
/// bottom-right corner of a window of `argv[2]` x `argv[3]` at the screen origin. The layout check of
/// `ui_drive.py` does not know the card margin around the pages.
const MARKER_AT_CORNER: &str = "
import ctypes, sys
sys.path.insert(0, sys.argv[1])
import ui_drive, xlib
w, h = int(sys.argv[2]), int(sys.argv[3])
image = ui_drive.read_image(w - 80, h - 80, 80, 80)
if not image:
    sys.exit(2)
pixels = ctypes.cast(image, ctypes.POINTER(xlib.XImage)).contents
found = any(ui_drive.color_at(pixels, x, y) == ui_drive.MARKER_COLOR for x in range(80) for y in range(80))
sys.exit(0 if found else 1)
";

/// Prints the colour (0xRRGGBB) of the window pixel `argv[3]`,`argv[4]`, clicks there when `argv[2]` is `click`,
/// only moves the pointer there when it is `point`,
/// types `argv[3]` then Enter when it is `type`, presses Tab when it is `tab`, or presses `Ctrl+Shift+S` over the window when it is `reveal`, `Ctrl+Shift+A` when it is `panel`. The window sits at the screen origin (no window manager).
/// Raw input only: the `ui_drive.py` subcommands (`appearance-compact`, ...) go through `tool`, never through this script.
const DRIVE: &str = "
import sys
sys.path.insert(0, sys.argv[1])
import ui_drive, xlib
from ui_drive import xtst, ORIGIN, CONTROL, SHIFT
if sys.argv[2] == 'reveal':
    xlib.save_keycode(ui_drive.display)
    xtst.XTestFakeMotionEvent(ui_drive.display, -1, ORIGIN[0] + 600, ORIGIN[1] + 300, 0)
    ui_drive.key_with((CONTROL, SHIFT), ord('s'))
elif sys.argv[2] == 'panel':
    ui_drive.key_with((CONTROL, SHIFT), ord('a'))
elif sys.argv[2] == 'space':
    ui_drive.key(0x20)
elif sys.argv[2] == 'tab':
    ui_drive.key(ui_drive.KEY_NAMES['tab'])
elif sys.argv[2] == 'type':
    ui_drive.type_text(sys.argv[3])
    ui_drive.key(0xFF0D)
elif sys.argv[2] == 'point':
    xtst.XTestFakeMotionEvent(ui_drive.display, -1, ORIGIN[0] + int(sys.argv[3]), ORIGIN[1] + int(sys.argv[4]), 0)
    xlib.x11.XFlush(ui_drive.display)
elif sys.argv[2] == 'click':
    ui_drive.click(int(sys.argv[3]), int(sys.argv[4]))
else:
    print(ui_drive.pixel(int(sys.argv[3]), int(sys.argv[4])))
";
/// White: the page's own background, read in the middle of its area.
const PAGE_PIXEL: &str = "16777215";
/// The page's background once it got a Tab key (see `serve_pages`): the page has the keyboard focus.
const FOCUSED_PAGE_PIXEL: &str = "65280";
/// A point of the address field, and its colour while the chrome does not have the focus.
const FIELD: (&str, &str) = ("20", "24");
const FIELD_PIXEL: &str = "2895154";
/// A window point left of the chrome's width, at mid-height of both window sizes.
const PROBE: (&str, &str) = ("10", "400");
/// Inside the page's left-edge strip (see `serve_pages`) once the page starts at the docked chrome's right edge
/// (`CHROME_WIDTH` is 300). In overlay the page starts at 0 and the chrome covers this point: it never shows the strip.
const BESIDE_CHROME: (&str, &str) = ("310", "50");
/// The window's left edge, which reveals a compact chrome, and a point of the page away from the chrome.
const EDGE: (&str, &str) = ("1", "300");
const OFF_CHROME: (&str, &str) = ("600", "300");
/// The strip's colour (`#ff00ff`), distinct from the page, the chrome and the marker.
const STRIP_PIXEL: &str = "16711935";
/// The appearance theme of the shell under test, and so of `chrome_pixel`.
const THEME: &str = "dark";

fn drive(args: &[&str]) -> Option<String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/engine");
    let out = Command::new("python3")
        .args(["-I", "-c", DRIVE])
        .arg(dir)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    // A failed click or key injection exits non-zero: the step must not pass on it.
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout)
        .ok()
        .map(|s| s.trim().to_owned())
}

/// The sidebar colour of `THEME` as the decimal `drive` prints, from `ui_drive.py` rather than a copy of `design.rs`.
/// Read once: it never changes.
fn chrome_pixel() -> Option<&'static str> {
    static CHROME: OnceLock<Option<String>> = OnceLock::new();
    CHROME
        .get_or_init(|| {
            let out = tool("ui_drive.py")
                .args(["sidebar-colour", THEME])
                .output()
                .ok()?;
            let hex = String::from_utf8(out.stdout).ok()?;
            let rgb = u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).ok()?;
            Some(rgb.to_string())
        })
        .as_deref()
}

/// The hover watch runs: the pointer on the left edge reveals the concealed chrome, back on the page hides it.
fn hover_reveals_and_hides() -> bool {
    let point = |at: (&str, &str)| drive(&["point", at.0, at.1]).is_some();
    point(OFF_CHROME)
        && chrome_shown(false)
        && point(EDGE)
        && chrome_shown(true)
        && point(OFF_CHROME)
        && chrome_shown(false)
}

/// Whether the probe pixel is the chrome's (`true`) or the page's (`false`) within the limit.
fn chrome_shown(shown: bool) -> bool {
    probe_is(PROBE, shown)
}

/// Within the limit, the pixel at `at` is the chrome's (`true`) or the page's (`false`), read by its colour.
fn probe_is(at: (&str, &str), chrome: bool) -> bool {
    let Some(chrome_colour) = chrome_pixel() else {
        return false;
    };
    eventually(|| {
        drive(&["pixel", at.0, at.1])
            .is_some_and(|c| (c == chrome_colour) == chrome && (chrome || c == PAGE_PIXEL))
    })
}

/// Within the limit, the pixel at `at` has the colour `colour`.
fn pixel_is(at: (&str, &str), colour: &str) -> bool {
    eventually(|| drive(&["pixel", at.0, at.1]).as_deref() == Some(colour))
}

/// The tests read the same screen origin: one window at a time.
static SCREEN: Mutex<()> = Mutex::new(());

fn tool(script: &str) -> Command {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/engine");
    let mut command = Command::new("python3");
    command.arg("-I").arg(dir.join(script));
    command
}

/// Runs until `done` holds or the limit passes; true when it held.
fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < LIMIT {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

fn marker_at_corner((w, h): (u32, u32)) -> bool {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/engine");
    succeeds(
        Command::new("python3")
            .args(["-I", "-c", MARKER_AT_CORNER])
            .arg(dir)
            .args([w.to_string(), h.to_string()]),
    )
}

fn succeeds(command: &mut Command) -> bool {
    command
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Answers every connection with the scenario page (a title and a marker block at the bottom-right corner).
fn serve_pages(marker: String) -> io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let Ok(clone) = stream.try_clone() else {
                continue;
            };
            // The request head ends at the first blank line.
            for line in BufReader::new(clone).lines().map_while(Result::ok) {
                if line.is_empty() {
                    break;
                }
            }
            let body = format!(
                "<title>{TITLE}</title><p>ok</p><script>addEventListener('keydown',e=>{{if(e.key==='Tab')document.body.style.background='#00ff00'}})</script><div style=\"position:fixed;right:0;bottom:0;width:20px;height:20px;background:{marker}\"></div><div style=\"position:fixed;left:0;top:0;width:20px;height:100px;background:#ff00ff\"></div>"
            );
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .ok();
        }
    });
    Ok(port)
}

/// Sends every line of `source` to the channel, until it closes.
fn lines_of(source: impl io::Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            tx.send(line).ok();
        }
    });
    rx
}

/// Waits for a line that holds `needle`, within the limit.
fn line_with(rx: &mpsc::Receiver<String>, needle: &str) -> bool {
    let start = Instant::now();
    while let Some(left) = LIMIT.checked_sub(start.elapsed()) {
        match rx.recv_timeout(left) {
            Ok(line) if line.contains(needle) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

#[test]
fn the_loop_follows_the_page_the_window_and_a_lost_interface_then_exits_on_sigterm() {
    let _screen = SCREEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1") {
        let marker = tool("ui_drive.py")
            .arg("marker-color")
            .output()
            .expect("marker colour");
        let marker = String::from_utf8(marker.stdout).expect("utf-8");
        let port = serve_pages(marker.trim().to_owned()).expect("server");
        let mut child = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
            .args(["--ready-marker", &format!("http://127.0.0.1:{port}/")])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        let out = lines_of(child.stdout.take().expect("stdout"));
        let err = lines_of(child.stderr.take().expect("stderr"));
        let pid = child.id().to_string();
        // The first step that fails stops the next waits: a broken loop must fail inside the mutation timeout.
        let mut failed = None;
        let mut step = |name, run: &mut dyn FnMut() -> bool| {
            if failed.is_none() && !run() {
                failed = Some(name);
            }
        };
        step("ready line", &mut || line_with(&out, "VIGIE_SPIKE_READY"));
        // The interface is up before anything is taken from it.
        step("interface shown", &mut || {
            line_with(&err, "interface shown")
        });
        // `Browse::refresh_all`: the window title follows the page.
        step("window title follows the page", &mut || {
            eventually(|| succeeds(tool("find_window_title.py").arg(TITLE)))
        });
        // `WindowLoop::on_resized`: the page view follows, its marker block sits at the new corner.
        let (w, h) = (RESIZED.0.to_string(), RESIZED.1.to_string());
        step("page view follows the resize", &mut || {
            succeeds(tool("resize_window.py").args([TITLE, &w, &h]))
                && eventually(|| marker_at_corner(RESIZED))
        });
        // `WindowLoop::recover`: the interface is loaded again after its web process died.
        step("web process killed", &mut || {
            succeeds(Command::new("pkill").args(["-KILL", "-P", &pid, "WebKitWebProc"]))
        });
        step("interface loaded again", &mut || {
            line_with(&err, "interface shown")
        });
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .expect("kill");
        let (tx_done, rx_done) = mpsc::channel();
        thread::spawn(move || tx_done.send(child.wait()).ok());
        let status = rx_done.recv_timeout(LIMIT);
        // A loop that ignored SIGTERM must not outlive the test.
        Command::new("kill").args(["-KILL", &pid]).status().ok();
        assert_eq!(failed, None, "first failed step");
        assert_eq!(
            status.expect("exit within limit").expect("wait").code(),
            Some(0)
        );
    }
}

/// A running shell on a config dir that holds `appearance.toml` with the given compact flag.
struct Shell {
    child: std::process::Child,
    out: mpsc::Receiver<String>,
    config: PathBuf,
    port: u16,
    /// The shell's stderr, for the `ui_drive.py` subcommands that wait for its lines (`VIGIE_SHELL_ERR`).
    err: PathBuf,
}

impl Shell {
    fn launch(compact: bool) -> io::Result<Self> {
        let config = std::env::temp_dir().join(format!(
            "vigie-window-compact-{compact}-{}",
            std::process::id()
        ));
        let dir = config.join("vigie");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("appearance.toml"),
            format!(
                "theme = \"{THEME}\"\naccent = \"blue\"\nbackdrop = \"tint\"\ncard = false\ncompact = {compact}\ndensity = \"standard\"\n"
            ),
        )?;
        let marker = tool("ui_drive.py").arg("marker-color").output()?;
        if !marker.status.success() {
            return Err(io::Error::other("marker-color failed"));
        }
        let marker = String::from_utf8(marker.stdout).map_err(io::Error::other)?;
        let port = serve_pages(marker.trim().to_owned())?;
        let err = config.join("shell.err");
        let mut child = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
            .args(["--ready-marker", &format!("http://127.0.0.1:{port}/")])
            .env("XDG_CONFIG_HOME", &config)
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&err)?)
            .spawn()?;
        let out = lines_of(
            child
                .stdout
                .take()
                .ok_or_else(|| io::Error::other("no stdout"))?,
        );
        Ok(Self {
            child,
            out,
            config,
            port,
            err,
        })
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
        std::fs::remove_dir_all(&self.config).ok();
    }
}

#[test]
fn compact_mode_hides_the_chrome_and_ctrl_shift_s_reveals_it_over_the_page() {
    let _screen = SCREEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1") {
        let shell = Shell::launch(true).expect("launch");
        let mut failed = None;
        let mut step = |name, run: &mut dyn FnMut() -> bool| {
            if failed.is_none() && !run() {
                failed = Some(name);
            }
        };
        step("ready line", &mut || {
            line_with(&shell.out, "VIGIE_SPIKE_READY")
        });
        step("window title follows the page", &mut || {
            eventually(|| succeeds(tool("find_window_title.py").arg(TITLE)))
        });
        // `on_look` at start: compact lays the page over the chrome's place and conceals it.
        step("page over the chrome at start", &mut || chrome_shown(false));
        // `sync_hover` at launch: the saved compact mode starts the watch.
        step("hover reveals the chrome", &mut hover_reveals_and_hides);
        // `on_user_event` -> `on_reveal`: the chord raises the chrome over the page.
        step("chord reveals the chrome", &mut || {
            drive(&["reveal"]).is_some() && chrome_shown(true)
        });
        // `focus_chrome`: the first Tab goes to the chrome's address field.
        step("chord gives the chrome the focus", &mut || {
            drive(&["tab"]).is_some()
                && eventually(|| {
                    drive(&["pixel", FIELD.0, FIELD.1]).is_some_and(|c| c != FIELD_PIXEL)
                })
        });
        step("chord conceals the chrome", &mut || {
            drive(&["reveal"]).is_some() && chrome_shown(false)
        });
        // `conceal` hands the keyboard to the page: the Tab after the concealing chord reaches the page, which turns green.
        step("chord gives the page the focus", &mut || {
            drive(&["tab"]).is_some()
                && eventually(|| {
                    drive(&["pixel", "600", "300"]).as_deref() == Some(FOCUSED_PAGE_PIXEL)
                })
        });
        // `sync_panel` after `on_dock`: the open AI panel reveals the hidden chrome and holds it, its close hides it.
        step("opening the AI panel reveals the chrome", &mut || {
            drive(&["panel"]).is_some() && chrome_shown(true)
        });
        step("closing the AI panel conceals the chrome", &mut || {
            // The page kept the green the Tab gave it.
            drive(&["panel"]).is_some() && pixel_is(PROBE, FOCUSED_PAGE_PIXEL)
        });
        // `raise_chrome` in `on_resized`: a shown chrome follows the window.
        let (w, h) = (RESIZED.0.to_string(), RESIZED.1.to_string());
        step("chrome shown again", &mut || {
            drive(&["reveal"]).is_some() && chrome_shown(true)
        });
        step("chrome still shown after a resize", &mut || {
            succeeds(tool("resize_window.py").args([TITLE, &w, &h])) && chrome_shown(true)
        });
        // `raise_chrome` after `on_browse`: a page view created while the chrome is shown is put on top of it by
        // the host layout, and must not stay there ("Nouvel onglet", the address field, the page's address).
        let address = format!("127.0.0.1:{}", shell.port);
        step("a page in a second tab", &mut || {
            // The new row's accent bar, then the focus in the address field, before the typing starts.
            drive(&["click", "150", "110"]).is_some()
                && eventually(|| {
                    drive(&["pixel", "6", "104"])
                        .is_some_and(|c| chrome_pixel().is_some_and(|chrome| c != chrome))
                })
                && drive(&["click", "150", "24"]).is_some()
                && {
                    thread::sleep(Duration::from_millis(300));
                    drive(&["type", &address]).is_some()
                }
                && eventually(|| drive(&["pixel", "600", "300"]).as_deref() == Some(PAGE_PIXEL))
        });
        step("chrome still shown over the new page", &mut || {
            chrome_shown(true)
        });
        assert_eq!(failed, None, "first failed step");
    }
}

#[test]
fn toggling_compact_in_the_appearance_panel_lays_the_pages_over_the_chrome_and_back() {
    let _screen = SCREEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1") {
        let shell = Shell::launch(false).expect("launch");
        let mut failed = None;
        let mut step = |name, run: &mut dyn FnMut() -> bool| {
            if failed.is_none() && !run() {
                failed = Some(name);
            }
        };
        step("ready line", &mut || {
            line_with(&shell.out, "VIGIE_SPIKE_READY")
        });
        step("window title follows the page", &mut || {
            eventually(|| succeeds(tool("find_window_title.py").arg(TITLE)))
        });
        step("chrome docked at start", &mut || chrome_shown(true));
        step("page right of the docked chrome", &mut || {
            pixel_is(BESIDE_CHROME, STRIP_PIXEL)
        });
        step("appearance panel open and compact toggled", &mut || {
            succeeds(
                tool("ui_drive.py")
                    .arg("appearance-compact")
                    .env("VIGIE_SHELL_ERR", &shell.err),
            )
        });
        // `on_look`: compact on feeds `Compact(Overlay)` after the relayout, the chrome is concealed.
        step("compact on lays the page over the chrome", &mut || {
            // The page covers the probe, not only "not the chrome".
            probe_is(PROBE, false)
        });
        // `sync_hover` after `on_look`: turning compact on starts the watch.
        step("hover reveals the chrome", &mut hover_reveals_and_hides);
        step("chord reveals the chrome", &mut || {
            drive(&["reveal"]).is_some() && chrome_shown(true)
        });
        // Compact off while shown: docked layout, the chrome stays.
        step("compact off shows the docked chrome", &mut || {
            // The docked layout is back: the page starts right of the chrome, which stays.
            drive(&["space"]).is_some()
                && pixel_is(BESIDE_CHROME, STRIP_PIXEL)
                && chrome_shown(true)
        });
        assert_eq!(failed, None, "first failed step");
    }
}
