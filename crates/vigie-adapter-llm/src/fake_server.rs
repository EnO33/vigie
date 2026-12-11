//! Scripted one-connection HTTP server on `127.0.0.1:0` for tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;
use vigie_app::ai::CancelToken;

/// How the body ends.
#[derive(Clone, Copy)]
pub(crate) enum Mode {
    /// Send every chunk, then end the body properly.
    Complete,
    /// Repeat the chunks forever.
    Endless,
    /// Send every chunk, then close the socket without ending the body.
    CutOff,
}

/// What the server answers.
pub(crate) struct Script {
    status: u16,
    chunks: Vec<(Duration, Vec<u8>)>,
    mode: Mode,
    /// Wait before the status line and headers.
    head_delay: Duration,
    /// Close the connection after `head_delay` without answering.
    hang_up: bool,
}

impl Script {
    /// One chunk, sent at once, body ended properly.
    pub(crate) fn new(status: u16, body: &[u8]) -> Self {
        Self {
            status,
            chunks: vec![(Duration::ZERO, body.to_vec())],
            mode: Mode::Complete,
            head_delay: Duration::ZERO,
            hang_up: false,
        }
    }

    /// Waits `delay` before sending the headers.
    pub(crate) fn head_after(mut self, delay: Duration) -> Self {
        self.head_delay = delay;
        self
    }

    /// Accepts the request, waits `delay`, then closes without answering.
    pub(crate) fn hang_up_after(mut self, delay: Duration) -> Self {
        self.head_delay = delay;
        self.hang_up = true;
        self
    }

    /// Several delayed chunks, ended according to `mode`.
    pub(crate) fn chunked(status: u16, chunks: Vec<(Duration, Vec<u8>)>, mode: Mode) -> Self {
        Self {
            status,
            chunks,
            mode,
            head_delay: Duration::ZERO,
            hang_up: false,
        }
    }
}

/// The request the server captured.
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Request {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A running fake server.
pub(crate) struct Server {
    port: u16,
    request: Receiver<Request>,
    /// Set once a write to the client failed: the client closed the connection.
    pub(crate) client_closed: Arc<AtomicBool>,
}

impl Server {
    pub(crate) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub(crate) fn request(&self) -> Request {
        self.request.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    /// Whether a client connected and sent a request within `wait`.
    pub(crate) fn connected_within(&self, wait: Duration) -> bool {
        self.request.recv_timeout(wait).is_ok()
    }

    pub(crate) fn wait_client_closed(&self) -> bool {
        for _ in 0..500 {
            if self.client_closed.load(Ordering::SeqCst) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

/// URL of a port nobody listens on: bound then released, as in `http.rs`.
pub(crate) fn closed_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

/// Runs `f`, and cancels `cancel` if `f` is still running after 3 s so a stream that never
/// delivers fails fast. Returns as soon as `f` does: the watchdog does not outlive it.
pub(crate) fn watchdog<T>(cancel: &CancelToken, f: impl FnOnce() -> T) -> T {
    let (done, finished) = channel::<()>();
    thread::scope(|s| {
        s.spawn(move || {
            if finished.recv_timeout(Duration::from_secs(3)) == Err(RecvTimeoutError::Timeout) {
                cancel.cancel();
            }
        });
        let out = f();
        done.send(()).ok();
        out
    })
}

pub(crate) fn serve(script: Script) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, request) = channel();
    let client_closed = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&client_closed);
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let Some(req) = read_request(&stream) else {
            return;
        };
        tx.send(req).ok();
        if respond(&mut stream, &script).is_err() {
            closed.store(true, Ordering::SeqCst);
        }
    });
    Server {
        port,
        request,
        client_closed,
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        line.clear();
        reader.read_line(&mut line).ok()?;
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        let (k, v) = trimmed.split_once(':')?;
        headers.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    let len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn respond(stream: &mut TcpStream, script: &Script) -> std::io::Result<()> {
    thread::sleep(script.head_delay);
    if script.hang_up {
        return Ok(());
    }
    let mut head = format!(
        "HTTP/1.1 {} X\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n",
        script.status
    );
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    loop {
        for (delay, data) in &script.chunks {
            thread::sleep(*delay);
            // An empty chunk would be the terminator `0\r\n\r\n`: skip it.
            if data.is_empty() {
                continue;
            }
            stream.write_all(format!("{:x}\r\n", data.len()).as_bytes())?;
            stream.write_all(data)?;
            stream.write_all(b"\r\n")?;
            stream.flush()?;
        }
        match script.mode {
            Mode::Endless => thread::sleep(Duration::from_millis(5)),
            Mode::Complete => return stream.write_all(b"0\r\n\r\n"),
            Mode::CutOff => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::loopback_agent;
    use crate::line_reader::{Line, LineReader};
    use std::time::Instant;
    use vigie_app::ai::CancelToken;
    use vigie_app::ports::LlmError;

    fn lines(n: usize) -> Vec<(Duration, Vec<u8>)> {
        (0..n)
            .map(|i| (Duration::ZERO, format!("line {i}\n").into_bytes()))
            .collect()
    }

    #[test]
    fn captures_request_and_serves_lines() {
        let server = serve(Script::new(200, b"a\nb\n"));
        let resp = loopback_agent()
            .post(server.url("/p"))
            .send(b"hello".as_slice())
            .unwrap();
        let mut r = LineReader::new(resp.into_body().into_reader());
        let cancel = CancelToken::default();
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("a"));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("b"));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Eof);
        let req = server.request();
        assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/p"));
        assert_eq!(req.body, b"hello");
    }

    #[test]
    fn endless_answer_is_cancelled_and_connection_closed() {
        let server = serve(Script::chunked(200, lines(1), Mode::Endless));
        let resp = loopback_agent().get(server.url("/")).call().unwrap();
        let mut r = LineReader::new(resp.into_body().into_reader());
        let cancel = CancelToken::default();
        for _ in 0..3 {
            assert!(matches!(r.next_line(&cancel).unwrap(), Line::Text(_)));
        }
        cancel.cancel();
        let started = Instant::now();
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Cancelled);
        let latency = started.elapsed();
        Write::write_fmt(
            &mut std::io::stderr(),
            format_args!("cancel-latency-ms={}\n", latency.as_secs_f64() * 1000.0),
        )
        .ok(); // read by measure-llm.sh (M5)
        assert!(latency < Duration::from_millis(200));
        drop(r);
        assert!(server.wait_client_closed());
    }

    #[test]
    fn empty_chunk_does_not_cut_the_body() {
        let chunks = vec![
            (Duration::ZERO, b"a\n".to_vec()),
            (Duration::ZERO, Vec::new()),
            (Duration::ZERO, b"b\n".to_vec()),
        ];
        let server = serve(Script::chunked(200, chunks, Mode::Complete));
        let resp = loopback_agent().get(server.url("/")).call().unwrap();
        let mut r = LineReader::new(resp.into_body().into_reader());
        let cancel = CancelToken::default();
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("a"));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("b"));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Eof);
    }

    #[test]
    fn body_cut_before_any_byte_is_interrupted() {
        let server = serve(Script::chunked(200, Vec::new(), Mode::CutOff));
        let resp = loopback_agent().get(server.url("/")).call().unwrap();
        let mut r = LineReader::new(resp.into_body().into_reader());
        assert_eq!(
            r.next_line(&CancelToken::default()),
            Err(LlmError::Interrupted)
        );
    }

    #[test]
    fn cut_body_is_interrupted() {
        let server = serve(Script::chunked(200, lines(1), Mode::CutOff));
        let resp = loopback_agent().get(server.url("/")).call().unwrap();
        let mut r = LineReader::new(resp.into_body().into_reader());
        let cancel = CancelToken::default();
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("line 0"));
        assert_eq!(r.next_line(&cancel), Err(LlmError::Interrupted));
    }
}
