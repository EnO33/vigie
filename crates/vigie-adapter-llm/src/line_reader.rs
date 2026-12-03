//! Bounded `\n`-terminated line reader over a response body.

use std::io::Read;
use std::str;

use vigie_app::ai::CancelToken;
use vigie_app::ports::LlmError;

/// Longest accepted line, without its `\n`.
pub const MAX_LINE_BYTES: usize = 262_144;
/// Most raw body bytes accepted from one answer, framing included.
pub const MAX_ANSWER_BYTES: usize = 8_388_608;
const READ_CHUNK: usize = 8_192;

/// What [`LineReader::next_line`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Line<'a> {
    /// One line, `\n` removed.
    Text(&'a str),
    /// The body ended.
    Eof,
    /// The cancel token was set.
    Cancelled,
}

/// Reads lines from `R` within the bounds above.
pub struct LineReader<R> {
    reader: R,
    pending: Vec<u8>,
    /// Bytes of `pending` already handed out, removed at the next call.
    consumed: usize,
    total: usize,
}

impl<R: Read> LineReader<R> {
    /// Wraps `reader`.
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            pending: Vec::new(),
            consumed: 0,
            total: 0,
        }
    }

    /// Next line. A body that ends without `\n` yields its last line, then `Eof`.
    ///
    /// # Errors
    ///
    /// [`LlmError::MalformedAnswer`] on a bound or an encoding error,
    /// [`LlmError::Interrupted`] if the body read fails.
    pub fn next_line(&mut self, cancel: &CancelToken) -> Result<Line<'_>, LlmError> {
        self.pending.drain(..self.consumed);
        self.consumed = 0;
        if cancel.is_cancelled() {
            return Ok(Line::Cancelled);
        }
        let len = loop {
            if let Some(pos) = self.pending.iter().position(|&b| b == b'\n') {
                self.consumed = pos.saturating_add(1);
                break pos;
            }
            if self.pending.len() > MAX_LINE_BYTES {
                return Err(LlmError::MalformedAnswer);
            }
            let mut chunk = [0_u8; READ_CHUNK];
            let read = self.reader.read(&mut chunk);
            // Cancel first: a read that fails because of the cancel is not an error.
            if cancel.is_cancelled() {
                return Ok(Line::Cancelled);
            }
            // Any body read error is `Interrupted`, even before the first byte
            // (the response headers already arrived).
            let n = read.map_err(|_| LlmError::Interrupted)?;
            if n == 0 {
                if self.pending.is_empty() {
                    return Ok(Line::Eof);
                }
                self.consumed = self.pending.len();
                break self.pending.len();
            }
            self.total = self.total.saturating_add(n);
            if self.total > MAX_ANSWER_BYTES {
                return Err(LlmError::MalformedAnswer);
            }
            self.pending
                .extend_from_slice(chunk.get(..n).unwrap_or_default());
        };
        if len > MAX_LINE_BYTES {
            return Err(LlmError::MalformedAnswer);
        }
        let bytes = self.pending.get(..len).unwrap_or_default();
        // CRLF framing: drop one `\r` before the `\n`. A lone `\r` is not supported.
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        str::from_utf8(bytes)
            .map(Line::Text)
            .map_err(|_| LlmError::MalformedAnswer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Errors on a third EOF read, so a reader that loops on EOF fails fast, not by timeout.
    struct EofOnce<'a>(&'a [u8], u8);
    impl<'a> EofOnce<'a> {
        fn new(body: &'a [u8]) -> Self {
            Self(body, 0)
        }
    }
    impl Read for EofOnce<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            if n == 0 {
                self.1 = self.1.saturating_add(1);
                // One read for the last line, one for the final `Eof`; a third means a loop.
                if self.1 > 2 {
                    return Err(std::io::ErrorKind::Other.into());
                }
            }
            Ok(n)
        }
    }

    fn collect(body: &[u8]) -> Result<Vec<String>, LlmError> {
        let mut r = LineReader::new(EofOnce::new(body));
        let cancel = CancelToken::default();
        let mut out = Vec::new();
        loop {
            match r.next_line(&cancel)? {
                Line::Text(s) => out.push(s.to_owned()),
                Line::Eof => return Ok(out),
                Line::Cancelled => return Err(LlmError::Interrupted),
            }
        }
    }

    #[test]
    fn valid_lines() {
        assert_eq!(collect(b"a\nbc\n\nd\n").unwrap(), ["a", "bc", "", "d"]);
    }

    #[test]
    fn empty_body_is_eof() {
        assert_eq!(collect(b"").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn eof_is_not_read_past() {
        let mut r = LineReader::new(EofOnce::new(b""));
        assert_eq!(r.next_line(&CancelToken::default()).unwrap(), Line::Eof);
    }

    #[test]
    fn last_line_without_newline() {
        assert_eq!(collect(b"a\nb").unwrap(), ["a", "b"]);
    }

    #[test]
    fn line_bound() {
        let mut ok = vec![b'a'; MAX_LINE_BYTES];
        ok.push(b'\n');
        assert_eq!(collect(&ok).unwrap().len(), 1);
        let mut bad = vec![b'a'; MAX_LINE_BYTES + 1];
        bad.push(b'\n');
        assert_eq!(collect(&bad), Err(LlmError::MalformedAnswer));
        // no newline at all
        assert_eq!(
            collect(&vec![b'a'; MAX_LINE_BYTES + 1]),
            Err(LlmError::MalformedAnswer)
        );
    }

    #[test]
    fn answer_bound() {
        let line = [vec![b'a'; 1023], vec![b'\n']].concat();
        let body = line.repeat(MAX_ANSWER_BYTES / 1024 + 1);
        assert_eq!(collect(&body), Err(LlmError::MalformedAnswer));
    }

    #[test]
    fn answer_of_exactly_the_bound_is_accepted() {
        let line = [vec![b'a'; 1023], vec![b'\n']].concat();
        let body = line.repeat(MAX_ANSWER_BYTES / 1024);
        assert_eq!(body.len(), MAX_ANSWER_BYTES);
        assert_eq!(collect(&body).unwrap().len(), MAX_ANSWER_BYTES / 1024);
    }

    #[test]
    fn cancel_during_read_loop() {
        // Cancels on its second read, before any `\n` has arrived.
        struct CancelOnSecondRead(CancelToken, u8);
        impl Read for CancelOnSecondRead {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.1 = self.1.saturating_add(1);
                if self.1 == 2 {
                    self.0.cancel();
                }
                buf.fill(b'a');
                Ok(buf.len().min(10))
            }
        }
        let cancel = CancelToken::default();
        let mut r = LineReader::new(CancelOnSecondRead(cancel.clone(), 0));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Cancelled);
    }

    #[test]
    fn invalid_utf8() {
        assert_eq!(collect(&[0xff, 0xfe]), Err(LlmError::MalformedAnswer));
        assert_eq!(
            collect(&[0xff, 0xfe, b'\n']),
            Err(LlmError::MalformedAnswer)
        );
    }

    #[test]
    fn read_failure_is_interrupted() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::UnexpectedEof.into())
            }
        }
        let mut r = LineReader::new(Broken);
        assert_eq!(
            r.next_line(&CancelToken::default()),
            Err(LlmError::Interrupted)
        );
    }

    #[test]
    fn crlf_is_stripped() {
        assert_eq!(collect(b"a\r\nb\r\n\r\n").unwrap(), ["a", "b", ""]);
    }

    #[test]
    fn read_error_after_cancel_is_cancelled() {
        struct CancelThenFail(CancelToken);
        impl Read for CancelThenFail {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.0.cancel();
                Err(std::io::ErrorKind::ConnectionReset.into())
            }
        }
        let cancel = CancelToken::default();
        let mut r = LineReader::new(CancelThenFail(cancel.clone()));
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Cancelled);
    }

    #[test]
    fn cancel_is_seen() {
        let cancel = CancelToken::default();
        let mut r = LineReader::new(&b"a\nb\nc\n"[..]);
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Text("a"));
        cancel.cancel();
        assert_eq!(r.next_line(&cancel).unwrap(), Line::Cancelled);
    }

    proptest! {
        #[test]
        fn never_panics_never_exceeds_bounds(body in proptest::collection::vec(any::<u8>(), 0..2048)) {
            if let Ok(lines) = collect(&body) {
                for l in lines {
                    prop_assert!(l.len() <= MAX_LINE_BYTES);
                }
            }
        }
    }
}
