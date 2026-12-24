//! The window loop under a display: the ready line after a page load, then a clean exit on SIGTERM.
//! Skips itself unless `VIGIE_REQUIRE_X11=1` (the gate sets it under Xvfb), like the wry adapter.

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Under the mutation timeout: a loop that stops answering fails the test instead of timing out.
const LIMIT: Duration = Duration::from_secs(10);

/// Answers every connection with a small HTML page, until the test process ends.
fn serve_pages() -> io::Result<u16> {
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
            let body = "<html><head><title>t</title></head><body>ok</body></html>";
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

#[test]
fn page_load_prints_ready_and_sigterm_exits_cleanly() {
    if std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1") {
        let port = serve_pages().expect("server");
        let mut child = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
            .args(["--ready-marker", &format!("http://127.0.0.1:{port}/")])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                tx.send(line).ok();
            }
        });
        let ready = rx.recv_timeout(LIMIT);
        let pid = child.id().to_string();
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .expect("kill");
        let (tx_done, rx_done) = mpsc::channel();
        thread::spawn(move || tx_done.send(child.wait()).ok());
        let status = rx_done.recv_timeout(LIMIT);
        // A loop that ignored SIGTERM must not outlive the test.
        Command::new("kill").args(["-KILL", &pid]).status().ok();
        assert_eq!(ready.as_deref(), Ok("VIGIE_SPIKE_READY"));
        assert_eq!(
            status.expect("exit within limit").expect("wait").code(),
            Some(0)
        );
    }
}
