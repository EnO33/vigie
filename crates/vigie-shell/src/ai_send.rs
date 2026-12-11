//! `--ai-send <provider>`: a diagnostic mode that makes one real send from the command line,
//! without a window (ADR-0010 §5, §8). Reads one user message on stdin, writes the answer to
//! stdout and the typed end category to stderr. Exit code 0 only on `Done`.

use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::mpsc::{Sender, channel};

use vigie_app::ai::{Conversation, ConversationError, MAX_MESSAGE_BYTES};
use vigie_app::ai::{Message, MessageText, MessageTextError, ProviderKind, Role};
use vigie_app::ports::StreamEnd;
use vigie_app::send_to_model::SendError;

use crate::ai::{AiEvent, AiWorker, AiWorkerError};

/// Why the mode did not end in `Done`. No variant carries text: the `Debug` form is the
/// category written to stderr.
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
    #[error(transparent)]
    Send(SendError),
    #[error("the send did not finish: {0:?}")]
    Ended(StreamEnd),
}

/// Runs the mode on the real stdin, stdout and adapters.
pub(crate) fn run(provider: ProviderKind) -> ExitCode {
    let result = drive(
        provider,
        std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        |tx| {
            AiWorker::new(move |event| {
                tx.send(event).ok();
            })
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
    make_worker: impl FnOnce(Sender<AiEvent>) -> AiWorker,
) -> Result<(), AiSendError> {
    let conversation = read_conversation(input)?;
    let (tx, rx) = channel();
    let mut worker = make_worker(tx);
    let id = worker.send(provider, conversation)?;
    // The worker holds a sender too: drop it so a thread that dies without `End` disconnects
    // the channel instead of blocking `recv` forever. Relies on `AiWorker` having no `Drop`
    // (#658 plans a cancelling one: revisit there).
    drop(worker);
    loop {
        match rx.recv().map_err(|_| AiSendError::WorkerLost)? {
            AiEvent::Chunk(from, _) | AiEvent::End(from, _) if from != id => {}
            AiEvent::Chunk(_, chunk) => out
                .write_all(chunk.as_str().as_bytes())
                .map_err(|_| AiSendError::Output)?,
            AiEvent::End(_, result) => {
                out.flush().map_err(|_| AiSendError::Output)?;
                return match result {
                    Ok(StreamEnd::Done) => Ok(()),
                    Ok(end) => Err(AiSendError::Ended(end)),
                    Err(error) => Err(AiSendError::Send(error)),
                };
            }
        }
    }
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
    use std::time::Duration;

    use vigie_app::ai::{AnswerChunk, CancelToken};

    use super::*;

    fn drive_with(
        input: &[u8],
        run: impl Fn(&mut dyn FnMut(AnswerChunk)) -> Result<StreamEnd, SendError>
        + Send
        + Sync
        + 'static,
    ) -> (Result<(), AiSendError>, Vec<u8>) {
        let mut out = Vec::new();
        let result = drive(ProviderKind::Ollama, input, &mut out, |tx| {
            AiWorker::with_parts(
                move |event| {
                    tx.send(event).ok();
                },
                |_| {},
                move |_, _, _: &CancelToken, on_chunk| run(on_chunk),
            )
        });
        (result, out)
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
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = AtomicUsize::new(0);
        let mut out = Vec::new();
        let result = drive(ProviderKind::Ollama, &b"hi"[..], &mut out, |tx| {
            let mut worker = AiWorker::with_parts(
                move |event| {
                    tx.send(event).ok();
                },
                |_| {},
                move |_, _, _: &CancelToken, on_chunk| {
                    let text = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        "stale"
                    } else {
                        "ok"
                    };
                    on_chunk(AnswerChunk::new(text));
                    Ok(StreamEnd::Done)
                },
            );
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
    fn thread_without_end_does_not_hang() {
        // The worker thread dies before it can post `End`.
        let (done_tx, done_rx) = channel();
        std::thread::spawn(move || {
            let (result, _) = drive_with(b"hi", |_| std::panic::panic_any("thread lost"));
            done_tx.send(result).ok();
        });
        let result = done_rx.recv_timeout(Duration::from_secs(5));
        assert!(matches!(result, Ok(Err(AiSendError::WorkerLost))));
    }
}
