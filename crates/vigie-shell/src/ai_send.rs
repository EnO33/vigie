//! `--ai-send <provider>`: a diagnostic mode that makes one real send from the command line,
//! without a window (ADR-0010 §5, §8). Reads one user message on stdin, writes the answer to
//! stdout and the typed end category to stderr. Exit code 0 only on `Done`.

use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;
use std::sync::mpsc::{Sender, channel};

use vigie_app::ai::{Conversation, ConversationError, MAX_MESSAGE_BYTES};
use vigie_app::ai::{Message, MessageText, MessageTextError, ProviderKind, Role};
use vigie_app::ports::StreamEnd;
use vigie_app::send_to_model::SendError;

use vigie_app::ai_panel::AnswerEnd;

use crate::ai::{AiEvent, AiWorker, AiWorkerError};

/// Why the mode did not end in `Done`. Only `Worker(Spawn)` carries OS text (an `io::Error`,
/// never a secret); every other `Debug` form is the category written to stderr.
#[derive(Debug, thiserror::Error)]
enum AiSendError {
    #[error("stdin is not readable UTF-8")]
    Input,
    #[error("stdin is longer than {MAX_MESSAGE_BYTES} bytes")]
    InputTooLong,
    #[error(transparent)]
    Message(#[from] MessageTextError),
    #[error(transparent)]
    Conversation(#[from] ConversationError),
    #[error(transparent)]
    Worker(#[from] AiWorkerError),
    #[error("stdout is not writable")]
    Output,
    /// The AI thread ended without posting its `End`.
    #[error("the AI thread ended without a verdict")]
    WorkerLost,
    /// The AI thread stopped unexpectedly.
    #[error("the AI thread was interrupted")]
    Interrupted,
    #[error(transparent)]
    Send(SendError),
    #[error("the send did not finish: {0:?}")]
    Ended(StreamEnd),
}

/// Runs the mode on the real stdin, stdout and adapters.
pub(crate) fn run(provider: ProviderKind) -> ExitCode {
    let stdout = std::io::stdout();
    let on_terminal = stdout.is_terminal();
    let result = drive(
        provider,
        std::io::stdin().lock(),
        &mut stdout.lock(),
        on_terminal,
        |tx| {
            AiWorker::new(
                move |event| {
                    tx.send(event).ok();
                },
                // No end log here: the mode reports failures on the exit path, `Done` stays silent.
                |_| {},
            )
        },
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            crate::report(&format_args!("ai-send: {error:?}"));
            ExitCode::FAILURE
        }
    }
}

fn drive(
    provider: ProviderKind,
    input: impl Read,
    out: &mut impl Write,
    strip_controls: bool,
    make_worker: impl FnOnce(Sender<AiEvent>) -> AiWorker,
) -> Result<(), AiSendError> {
    let conversation = read_conversation(input)?;
    let (tx, rx) = channel();
    let mut worker = make_worker(tx);
    let id = worker.send(provider, conversation)?;
    // Keep the worker until `End`: dropping it would cancel the send. Under unwinding a dying
    // thread posts `End(Interrupted)` itself (release builds abort instead). This `tx` clone
    // lives in the worker, so `WorkerLost` is reachable only when `post` is replaced.
    loop {
        let event = rx.recv().map_err(|_| AiSendError::WorkerLost)?;
        match event {
            AiEvent::Ready(from) | AiEvent::End(from, _) if from != id => {}
            AiEvent::Ready(_) => write_pending(&worker, id, out, strip_controls)?,
            AiEvent::End(_, outcome) => {
                // Text still pending at `End` is written before the verdict.
                let written = write_pending(&worker, id, out, strip_controls);
                // A closed stdout must not hide the real category: only `Done` reports it.
                return match outcome {
                    AnswerEnd::Finished(StreamEnd::Done) => {
                        written.and_then(|()| out.flush().map_err(|_| AiSendError::Output))
                    }
                    AnswerEnd::Finished(end) => Err(AiSendError::Ended(end)),
                    AnswerEnd::Failed(error) => Err(AiSendError::Send(error)),
                    AnswerEnd::Interrupted => Err(AiSendError::Interrupted),
                };
            }
        }
    }
}

fn write_pending(
    worker: &AiWorker,
    id: crate::ai::SendId,
    out: &mut impl Write,
    strip_controls: bool,
) -> Result<(), AiSendError> {
    let Some(text) = worker.take(id) else {
        return Ok(());
    };
    let written = if strip_controls {
        out.write_all(without_controls(&text).as_bytes())
    } else {
        out.write_all(text.as_bytes())
    };
    written.map_err(|_| AiSendError::Output)
}

/// Drops control characters other than `\n` and `\t` (ESC, BEL, CR, C1...): a terminal would
/// interpret them. Applied only when stdout is a terminal.
fn without_controls(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// Reads at most `MAX_MESSAGE_BYTES` plus one byte: a longer input is refused unsent.
fn read_conversation(input: impl Read) -> Result<Conversation, AiSendError> {
    let mut bytes = Vec::new();
    // On overflow (never on real targets) the limit is unbounded, so `InputTooLong` still holds.
    let limit = u64::try_from(MAX_MESSAGE_BYTES).map_or(u64::MAX, |max| max.saturating_add(1));
    input
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|_| AiSendError::Input)?;
    // shortcut: a message of exactly the maximum plus a trailing newline is refused too.
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(AiSendError::InputTooLong);
    }
    let raw = String::from_utf8(bytes).map_err(|_| AiSendError::Input)?;
    Ok(Conversation::new(vec![Message {
        role: Role::User,
        text: MessageText::parse(&raw)?,
    }])?)
}

#[cfg(test)]
mod tests {

    use vigie_app::ai::{AnswerChunk, CancelToken};

    use super::*;
    use crate::ai::{TestRun, WAIT};

    /// A worker that forwards its events to `tx`, with `run` standing in for the adapters.
    fn forwarding(tx: Sender<AiEvent>, run: impl TestRun) -> AiWorker {
        AiWorker::with_parts(
            move |event| {
                tx.send(event).ok();
            },
            |_| {},
            run,
        )
    }

    /// `drive` on a bounded thread: returns its result and what it wrote to `out`.
    fn drive_bounded<W: Write + Send + 'static>(
        input: &[u8],
        mut out: W,
        strip_controls: bool,
        make_worker: impl FnOnce(Sender<AiEvent>) -> AiWorker + Send + 'static,
    ) -> (Result<(), AiSendError>, W) {
        let input = input.to_vec();
        // A `drive` that never gets its `End` must fail a test after `WAIT`, not hang it.
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = drive(
                ProviderKind::Ollama,
                &input[..],
                &mut out,
                strip_controls,
                make_worker,
            );
            tx.send((result, out)).ok();
        });
        rx.recv_timeout(WAIT).expect("drive did not finish in time")
    }

    fn drive_with(
        input: &[u8],
        run: impl Fn(&mut dyn FnMut(AnswerChunk)) -> Result<StreamEnd, SendError>
        + Send
        + Sync
        + 'static,
    ) -> (Result<(), AiSendError>, Vec<u8>) {
        drive_bounded(input, Vec::new(), false, move |tx| {
            forwarding(tx, move |_, _, _, on_chunk| run(on_chunk))
        })
    }

    #[test]
    fn done_writes_chunks() {
        let (result, out) = drive_with(b"hi", |on_chunk| {
            on_chunk(AnswerChunk::new("a"));
            on_chunk(AnswerChunk::new("b"));
            Ok(StreamEnd::Done)
        });
        assert!(result.is_ok());
        assert_eq!(out, b"ab");
    }

    #[test]
    fn piped_output_is_unchanged() {
        let raw = "\x1b]0;pwned\x07hi\r\n";
        let (result, out) = drive_with(b"hi", move |on_chunk| {
            on_chunk(AnswerChunk::new(raw));
            Ok(StreamEnd::Done)
        });
        assert!(result.is_ok());
        assert_eq!(out, raw.as_bytes());
    }

    #[test]
    fn controls_table() {
        for (raw, kept) in [
            ("\x1b]0;pwned\x07hi\n", "]0;pwnedhi\n"),
            ("a\x1b[31mb", "a[31mb"),
            ("a\rb\tc\nd", "ab\tc\nd"),
            ("é漢😀", "é漢😀"),
            ("a\u{9b}b", "ab"),
        ] {
            assert_eq!(without_controls(raw), kept);
        }
    }

    #[test]
    fn terminal_output_is_filtered() {
        let (result, out) = drive_bounded(b"hi", Vec::new(), true, |tx| {
            forwarding(tx, |_, _, _, on_chunk| {
                on_chunk(AnswerChunk::new("\x1b]0;pwned\x07hi\n"));
                Ok(StreamEnd::Done)
            })
        });
        assert!(result.is_ok());
        assert!(!out.iter().any(|b| *b == 0x1b || *b == 0x07));
        assert!(out.ends_with(b"hi\n"));
    }

    struct Unflushable;
    impl Write for Unflushable {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn failed_flush_keeps_the_real_category() {
        let (result, _) = drive_bounded(b"hi", Unflushable, false, |tx| {
            forwarding(tx, |_, _, _, _| Err(SendError::KeyMissing))
        });
        assert!(matches!(
            result,
            Err(AiSendError::Send(SendError::KeyMissing))
        ));
    }

    struct Unwritable;
    impl Write for Unwritable {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Forwards only `End`, so the text is still pending when `drive` reads the verdict.
    fn end_only(tx: Sender<AiEvent>, end: StreamEnd) -> AiWorker {
        AiWorker::with_parts(
            move |event| {
                if matches!(event, AiEvent::End(..)) {
                    tx.send(event).ok();
                }
            },
            |_| {},
            move |_, _, _, on_chunk| {
                on_chunk(AnswerChunk::new("a"));
                Ok(end)
            },
        )
    }

    #[test]
    fn a_write_error_at_end_keeps_the_end_category_unless_done() {
        let (truncated, _) = drive_bounded(b"hi", Unwritable, false, |tx| {
            end_only(tx, StreamEnd::Truncated)
        });
        assert!(matches!(
            truncated,
            Err(AiSendError::Ended(StreamEnd::Truncated))
        ));
        let (done, _) = drive_bounded(b"hi", Unwritable, false, |tx| end_only(tx, StreamEnd::Done));
        assert!(matches!(done, Err(AiSendError::Output)));
    }

    #[test]
    fn key_missing_is_a_category() {
        let (result, _) = drive_with(b"hi", |_| Err(SendError::KeyMissing));
        let error = result.unwrap_err();
        assert!(matches!(error, AiSendError::Send(SendError::KeyMissing)));
        assert!(format!("{error:?}").contains("KeyMissing"));
    }

    #[test]
    fn truncated_is_not_success() {
        let (result, _) = drive_with(b"hi", |_| Ok(StreamEnd::Truncated));
        assert!(matches!(
            result,
            Err(AiSendError::Ended(StreamEnd::Truncated))
        ));
    }

    #[test]
    fn too_long_input_sends_nothing() {
        let big = vec![b'x'; MAX_MESSAGE_BYTES + 1];
        let (result, _) = drive_with(&big, |_| panic!("must not send"));
        assert!(matches!(result, Err(AiSendError::InputTooLong)));
    }

    #[test]
    fn too_long_input_cut_mid_char_is_too_long() {
        let mut big = vec![b'x'; MAX_MESSAGE_BYTES];
        big.extend("é".as_bytes());
        let (result, _) = drive_with(&big, |_| panic!("must not send"));
        assert!(matches!(result, Err(AiSendError::InputTooLong)));
    }

    #[test]
    fn input_of_exactly_the_maximum_is_sent() {
        let exact = vec![b'x'; MAX_MESSAGE_BYTES];
        let (result, _) = drive_with(&exact, |_| Ok(StreamEnd::Done));
        assert!(result.is_ok());
    }

    #[test]
    fn events_of_an_earlier_send_are_ignored() {
        let (result, out) = drive_bounded(b"hi", Vec::new(), false, |tx| {
            let mut worker = forwarding(tx, |_, conversation, _, on_chunk| {
                let first = conversation
                    .messages()
                    .first()
                    .is_some_and(|m| m.text.as_str() == "first");
                on_chunk(AnswerChunk::new(if first { "stale" } else { "ok" }));
                Ok(StreamEnd::Done)
            });
            // `drive` sends again: the first send's events now carry an older id.
            let first = Conversation::new(vec![Message {
                role: Role::User,
                text: MessageText::parse("first").unwrap(),
            }]);
            worker.send(ProviderKind::Ollama, first.unwrap()).unwrap();
            worker
        });
        assert!(result.is_ok());
        assert_eq!(out, b"ok");
    }

    #[test]
    fn empty_input_sends_nothing() {
        let (result, _) = drive_with(b"  \n", |_| panic!("must not send"));
        assert!(matches!(
            result,
            Err(AiSendError::Message(MessageTextError::Empty))
        ));
    }

    #[test]
    fn thread_that_panics_is_interrupted() {
        let (result, _) = drive_with(b"hi", |_| std::panic::panic_any("thread lost"));
        assert!(matches!(result, Err(AiSendError::Interrupted)));
    }

    #[test]
    fn lost_events_do_not_hang() {
        // `post` discards and the test's sender is dropped: no `End` ever arrives.
        let (result, _) = drive_bounded(b"hi", Vec::new(), false, |tx| {
            drop(tx);
            AiWorker::with_parts(
                |_| {},
                |_| {},
                |_, _, _: &CancelToken, _| Ok(StreamEnd::Done),
            )
        });
        assert!(matches!(result, Err(AiSendError::WorkerLost)));
    }
}
