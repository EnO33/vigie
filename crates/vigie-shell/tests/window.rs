//! The window loop under a display, watched from outside with the X tools of `tools/engine`: the ready line,
//! the window title following the page, the page view following a resize, the interface coming back after its
//! web process dies, then a clean exit on SIGTERM.
//! Skips itself unless `VIGIE_REQUIRE_X11=1` (the gate sets it under Xvfb), like the wry adapter.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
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
                "<title>{TITLE}</title><p>ok</p><div style=\"position:fixed;right:0;bottom:0;width:20px;height:20px;background:{marker}\"></div>"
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
