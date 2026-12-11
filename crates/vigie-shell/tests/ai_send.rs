//! `--ai-send ollama` against a fake NDJSON server on loopback: answer on stdout, exit 0.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Answers one request with two NDJSON lines, then closes the connection.
fn serve(listener: &TcpListener) -> io::Result<()> {
    let (mut stream, _) = listener.accept()?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut length = 0_usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    reader.read_exact(&mut vec![0; length])?;
    let ndjson = "{\"message\":{\"content\":\"hel\"},\"done\":false}\n\
                  {\"message\":{\"content\":\"lo\"},\"done\":false}\n\
                  {\"done\":true}\n";
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n{ndjson}"
    )
}

fn fake_ollama() -> io::Result<(u16, thread::JoinHandle<io::Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    Ok((port, thread::spawn(move || serve(&listener))))
}

/// Waits for the child with a deadline: a binary that blocks is killed and the error carries
/// its stderr, so the test fails instead of hanging CI.
fn wait_with_deadline(mut child: Child, limit: Duration) -> Result<Output, String> {
    let mut stderr = child.stderr.take().ok_or("no stderr")?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let err = thread::spawn(move || {
        let mut buf = Vec::new();
        stderr.read_to_end(&mut buf).ok();
        buf
    });
    let out = thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).ok();
        buf
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > limit {
            child.kill().ok();
            child.wait().ok();
            let captured = err.join().unwrap_or_default();
            return Err(format!(
                "no exit within {limit:?}; stderr: {}",
                String::from_utf8_lossy(&captured)
            ));
        }
        thread::sleep(Duration::from_millis(20));
    };
    Ok(Output {
        status,
        stdout: out.join().map_err(|_| "stdout reader")?,
        stderr: err.join().map_err(|_| "stderr reader")?,
    })
}

#[test]
fn ollama_answer_on_stdout_and_exit_0() {
    let (port, server) = fake_ollama().expect("fake server");
    let home = std::env::temp_dir().join(format!("vigie-ai-send-{}", std::process::id()));
    let dir = home.join("vigie");
    std::fs::create_dir_all(&dir).expect("config dir");
    std::fs::write(
        dir.join("config.toml"),
        format!("[ai.ollama]\nendpoint = \"http://127.0.0.1:{port}\"\n"),
    )
    .expect("config");
    let mut child = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
        .args(["--ai-send", "ollama"])
        .env("XDG_CONFIG_HOME", &home)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"Say hello")
        .expect("write stdin");
    let out = wait_with_deadline(child, Duration::from_secs(30)).expect("deadline");
    std::fs::remove_dir_all(&home).ok();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello", "{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    // After the asserts: a binary that never connects must fail here, not hang in `accept`.
    server.join().expect("server thread").expect("server io");
}

#[test]
fn unknown_provider_exits_2() {
    let out = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
        .args(["--ai-send", "sk-abc123"])
        .output()
        .expect("spawn");
    assert_eq!(out.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("sk-abc123"));
}

#[test]
fn unreachable_provider_reports_one_line() {
    // Port 1 on loopback: nothing listens, the connection is refused.
    let home = std::env::temp_dir().join(format!("vigie-ai-send-unreach-{}", std::process::id()));
    let dir = home.join("vigie");
    std::fs::create_dir_all(&dir).expect("config dir");
    std::fs::write(
        dir.join("config.toml"),
        "[ai.ollama]\nendpoint = \"http://127.0.0.1:1\"\n",
    )
    .expect("config");
    let mut child = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
        .args(["--ai-send", "ollama"])
        .env("XDG_CONFIG_HOME", &home)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"hi")
        .expect("write stdin");
    let out = wait_with_deadline(child, Duration::from_secs(30)).expect("deadline");
    std::fs::remove_dir_all(&home).ok();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.ends_with("ai-send: Send(Provider(Unreachable))\n"),
        "{stderr}"
    );
    assert_eq!(out.status.code(), Some(1));
}
