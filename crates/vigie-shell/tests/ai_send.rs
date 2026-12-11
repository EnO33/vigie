//! `--ai-send ollama` against a fake NDJSON server on loopback: answer on stdout, exit 0.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::thread;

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
    let out = child.wait_with_output().expect("wait");
    std::fs::remove_dir_all(&home).ok();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello", "{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    // After the asserts: a binary that never connects must fail here, not hang in `accept`.
    server.join().expect("server thread").expect("server io");
}

#[test]
fn unknown_provider_exits_2() {
    let out = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
        .args(["--ai-send", "gpt"])
        .output()
        .expect("spawn");
    assert_eq!(out.status.code(), Some(2));
}
