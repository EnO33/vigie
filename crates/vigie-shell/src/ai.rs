//! AI worker: each send runs on its own `vigie-ai` thread, never on the UI thread
//! (ADR-0010 §5). Nothing here runs at startup: no keychain, no agent, no thread exists
//! before the first [`AiWorker::send`].

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::Builder;

use vigie_adapter_config::TomlSettings;
use vigie_adapter_keyring::KeyringStore;
use vigie_adapter_llm::HttpLlm;
use vigie_app::ai::{AnswerChunk, CancelToken, Conversation, ProviderKind};
use vigie_app::ports::StreamEnd;
use vigie_app::send_to_model::{SendError, send_to_model};

/// Identifies one send; later sends get larger ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SendId(u64);

impl fmt::Display for SendId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What a send tells the UI. Carries no key and no request text.
#[derive(Debug)]
pub(crate) enum AiEvent {
    /// A piece of the answer.
    Chunk(SendId, AnswerChunk),
    /// The last event of a send: exactly one per id.
    End(SendId, Result<StreamEnd, SendError>),
}

/// The worker could not start a send.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AiWorkerError {
    #[error("the AI thread could not start: {}", .0.kind())]
    Spawn(#[from] std::io::Error),
}

type Post = Arc<dyn Fn(AiEvent) + Send + Sync>;
type Log = Arc<dyn Fn(&str) + Send + Sync>;
type Run = Arc<
    dyn Fn(
            ProviderKind,
            &Conversation,
            &CancelToken,
            &mut dyn FnMut(AnswerChunk),
        ) -> Result<StreamEnd, SendError>
        + Send
        + Sync,
>;

/// `true` once the send's `End` is decided. Flipped under the lock; a chunk `post` holds the
/// lock, so no chunk follows the `End`. The `End` post itself runs after the lock is released.
type Closed = Arc<Mutex<bool>>;

struct Active {
    id: SendId,
    provider: ProviderKind,
    cancel: CancelToken,
    closed: Closed,
}

/// Holds at most one active send.
pub(crate) struct AiWorker {
    post: Post,
    log: Log,
    run: Run,
    next: u64,
    active: Option<Active>,
}

impl AiWorker {
    /// Production wiring: real keychain, settings and HTTP adapters, built per send on the
    /// worker thread. `post` may run on the worker thread and on the owner's thread, and must
    /// not panic on either: see [`AiWorker::with_parts`].
    pub(crate) fn new(post: impl Fn(AiEvent) + Send + Sync + 'static) -> Self {
        Self::with_parts(
            post,
            // No log line: the caller reports the end category itself.
            |_| {},
            run_real,
        )
    }

    /// Wires a worker from its parts; nothing runs until [`AiWorker::send`].
    ///
    /// `post` and `log` run on the worker thread, also while it unwinds from a panic in `run`
    /// (in `EndGuard::drop`), and on the owner's thread: `cancel`, `send` and `Drop` post the
    /// end through the same path. They must not panic on either thread: on the worker it is a
    /// double panic that aborts the process, and on the owner a worker dropped while the UI
    /// thread unwinds is a double panic as well.
    pub(crate) fn with_parts(
        post: impl Fn(AiEvent) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
        run: impl Fn(
            ProviderKind,
            &Conversation,
            &CancelToken,
            &mut dyn FnMut(AnswerChunk),
        ) -> Result<StreamEnd, SendError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            post: Arc::new(post),
            log: Arc::new(log),
            run: Arc::new(run),
            next: 0,
            active: None,
        }
    }

    /// Starts a send on a new `vigie-ai` thread, after cancelling the previous one.
    ///
    /// # Errors
    ///
    /// [`AiWorkerError::Spawn`] if the thread cannot start.
    pub(crate) fn send(
        &mut self,
        provider: ProviderKind,
        conversation: Conversation,
    ) -> Result<SendId, AiWorkerError> {
        self.cancel();
        self.next = self.next.saturating_add(1);
        let id = SendId(self.next);
        let cancel = CancelToken::default();
        let closed: Closed = Arc::default();
        let (post, log, run) = (
            Arc::clone(&self.post),
            Arc::clone(&self.log),
            Arc::clone(&self.run),
        );
        let (thread_cancel, thread_closed) = (cancel.clone(), Arc::clone(&closed));
        Builder::new().name("vigie-ai".into()).spawn(move || {
            // Ends the send when the thread finishes or unwinds from a panic in `run`.
            let mut end = EndGuard {
                closed: Arc::clone(&thread_closed),
                post: Arc::clone(&post),
                log,
                id,
                provider,
                result: None,
            };
            end.result = Some(run(provider, &conversation, &thread_cancel, &mut |chunk| {
                let done = thread_closed.lock().unwrap_or_else(PoisonError::into_inner);
                if !*done {
                    post(AiEvent::Chunk(id, chunk));
                }
            }));
        })?;
        self.active = Some(Active {
            id,
            provider,
            cancel,
            closed,
        });
        Ok(id)
    }

    /// Cancels the active send, if any, and drops every later chunk of that send. Posts
    /// `End(Ok(Cancelled))` unless the thread already decided the `End`: then the thread posts
    /// its own, possibly after events of a later send (consumers filter by id).
    pub(crate) fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            active.cancel.cancel();
            finish(
                &active.closed,
                &self.post,
                &self.log,
                active.id,
                active.provider,
                Ok(StreamEnd::Cancelled),
            );
        }
    }
}

/// Posts the `End` of a thread's send on drop: the run's result, or `Interrupted` if the run
/// never returned (panic), so every id gets exactly one `End`.
struct EndGuard {
    closed: Closed,
    post: Post,
    log: Log,
    id: SendId,
    provider: ProviderKind,
    result: Option<Result<StreamEnd, SendError>>,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        let result = self.result.take().unwrap_or(Err(SendError::Interrupted));
        finish(
            &self.closed,
            &self.post,
            &self.log,
            self.id,
            self.provider,
            result,
        );
    }
}

/// Cancels the active send, so no thread outlives its worker unnoticed.
impl Drop for AiWorker {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Posts the `End` of a send unless one was already posted. The lock is held only to flip the
/// flag, so `cancel` never waits behind `log` or `post` of an `End`.
///
/// shortcut: a `Chunk` is still posted under the lock (it keeps events after `End` out), so
/// `cancel` can wait for one blocked chunk `post`; upgrade if a `post` can block.
fn finish(
    closed: &Closed,
    post: &Post,
    log: &Log,
    id: SendId,
    provider: ProviderKind,
    result: Result<StreamEnd, SendError>,
) {
    {
        let mut done = closed.lock().unwrap_or_else(PoisonError::into_inner);
        if *done {
            return;
        }
        *done = true;
    }
    log(&end_line(provider, id, &result));
    post(AiEvent::End(id, result));
}

/// The log line for the end of a send: provider, id and category only. Never text, key or
/// raw error.
fn end_line(provider: ProviderKind, id: SendId, result: &Result<StreamEnd, SendError>) -> String {
    let category = match result {
        Ok(end) => format!("{end:?}"),
        // `SendError` is `Copy`, so it cannot hold a `String`: its `Debug` form has no text.
        Err(error) => format!("{error:?}"),
    };
    format!("ai send {id} ({provider:?}) ended: {category}")
}

/// Builds the real adapters on the calling (worker) thread and sends.
fn run_real(
    provider: ProviderKind,
    conversation: &Conversation,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, SendError> {
    let settings = TomlSettings::from_env();
    send_to_model(
        provider,
        conversation,
        &settings,
        &KeyringStore::new(),
        &HttpLlm::new(),
        cancel,
        on_chunk,
    )
}

/// The `run` bound of [`AiWorker::with_parts`], shared by the test helpers.
#[cfg(test)]
pub(crate) trait TestRun:
    Fn(
        ProviderKind,
        &Conversation,
        &CancelToken,
        &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, SendError>
    + Send
    + Sync
    + 'static
{
}
#[cfg(test)]
impl<F> TestRun for F where
    F: Fn(
            ProviderKind,
            &Conversation,
            &CancelToken,
            &mut dyn FnMut(AnswerChunk),
        ) -> Result<StreamEnd, SendError>
        + Send
        + Sync
        + 'static
{
}

/// How long a test waits for an event before it fails instead of hanging.
#[cfg(test)]
pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::{Duration, Instant};

    use vigie_app::ai::{ApiKey, Message, MessageText, ModelName, Role};
    use vigie_app::ports::{
        LlmError, LlmProvider, LlmRequest, SecretStore, SecretStoreError, Settings, SettingsError,
    };
    use vigie_domain::OllamaEndpoint;

    use super::*;

    fn conversation(text: &str) -> Conversation {
        Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse(text).unwrap(),
        }])
        .unwrap()
    }

    /// A worker whose events land in a channel; `run` stands in for the adapters.
    fn worker(run: impl TestRun) -> (AiWorker, Receiver<(String, AiEvent)>, Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let (log_tx, log_rx) = mpsc::channel();
        let log_tx = Mutex::new(log_tx);
        let w = AiWorker::with_parts(
            move |event| {
                let name = thread::current().name().unwrap_or_default().to_owned();
                tx.lock().unwrap().send((name, event)).ok();
            },
            move |line| {
                log_tx.lock().unwrap().send(line.to_owned()).ok();
            },
            run,
        );
        (w, rx, log_rx)
    }

    fn forever(
        _: ProviderKind,
        _: &Conversation,
        cancel: &CancelToken,
        _: &mut dyn FnMut(AnswerChunk),
    ) -> StreamEnd {
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        StreamEnd::Cancelled
    }

    #[test]
    fn chunks_then_done_from_the_ai_thread() {
        let (mut w, rx, _) = worker(|_, _, _, on_chunk| {
            for c in ["a", "b", "c"] {
                on_chunk(AnswerChunk::new(c));
            }
            Ok(StreamEnd::Done)
        });
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let mut texts = Vec::new();
        loop {
            let (thread, event) = rx.recv_timeout(WAIT).unwrap();
            assert_eq!(thread, "vigie-ai");
            match event {
                AiEvent::Chunk(got, chunk) => {
                    assert_eq!(got, id);
                    texts.push(chunk.as_str().to_owned());
                }
                AiEvent::End(got, end) => {
                    assert_eq!(got, id);
                    assert_eq!(end, Ok(StreamEnd::Done));
                    break;
                }
            }
        }
        assert_eq!(texts, ["a", "b", "c"]);
    }

    #[test]
    fn cancel_ends_at_once_and_nothing_follows() {
        // M5 measures what the user sees: `cancel()` posts `End(Cancelled)` synchronously, so the
        // conversation ends at once. When the background thread exits is not timed here.
        use std::io::Write;
        let mut latencies = Vec::new();
        for _ in 0..10 {
            let (mut w, rx, _) = worker(|p, c, k, o| Ok(forever(p, c, k, o)));
            let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
            let started = Instant::now();
            w.cancel();
            let (_, event) = rx.recv_timeout(WAIT).unwrap();
            latencies.push(started.elapsed());
            assert!(matches!(event, AiEvent::End(got, Ok(StreamEnd::Cancelled)) if got == id));
            // The thread notices the token and returns: its own End must be dropped.
            assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        }
        // read by measure-llm.sh (M5): one line per cancellation, so the script sees the tail
        for latency in &latencies {
            writeln!(
                std::io::stderr(),
                "cancel-latency-ms={}",
                latency.as_secs_f64() * 1000.0
            )
            .ok();
        }
        latencies.sort();
        let median = latencies.get(latencies.len() / 2).copied().unwrap();
        assert!(median < Duration::from_millis(200));
    }

    #[test]
    fn production_worker_starts_nothing_before_a_send() {
        // No keychain, no agent, no thread until `send`: building, cancelling and dropping
        // touch neither `run` (which owns the keychain and the agent), `log` nor `post`.
        let touched = Arc::new(AtomicUsize::new(0));
        let counter = |from: &Arc<AtomicUsize>| {
            let own = Arc::clone(from);
            move || {
                own.fetch_add(1, Ordering::SeqCst);
            }
        };
        let (on_post, on_log, on_run) = (counter(&touched), counter(&touched), counter(&touched));
        let mut w = AiWorker::with_parts(
            move |_| on_post(),
            move |_| on_log(),
            move |_, _, _, _| {
                on_run();
                Ok(StreamEnd::Done)
            },
        );
        w.cancel();
        drop(w);
        // shortcut: blind to an eager keychain or agent build inside `AiWorker::new` itself (only
        // seen through the `with_parts` seam), and the 100 ms sleep is a lower bound on a loaded
        // runner (a false pass is possible, a false fail is not); rework if either bites.
        // An eager thread would need a moment to reach `run`.
        thread::sleep(Duration::from_millis(100));
        assert_eq!(touched.load(Ordering::SeqCst), 0);

        // The real wiring posts nothing either.
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut real = AiWorker::new(move |event| {
            tx.lock().unwrap().send(event).ok();
        });
        real.cancel();
        drop(real);
        thread::sleep(Duration::from_millis(100));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn dropping_the_worker_cancels_the_send() {
        let (mut w, rx, _) = worker(|p, c, k, o| Ok(forever(p, c, k, o)));
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        drop(w);
        let (_, event) = rx.recv_timeout(WAIT).unwrap();
        assert!(matches!(event, AiEvent::End(got, Ok(StreamEnd::Cancelled)) if got == id));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_panicking_run_still_ends_the_send() {
        let (mut w, rx, _) = worker(|_, _, _, _| std::panic::panic_any("run lost"));
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let (_, event) = rx.recv_timeout(WAIT).unwrap();
        assert!(matches!(event, AiEvent::End(got, Err(SendError::Interrupted)) if got == id));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn cancel_does_not_wait_for_a_blocked_post() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let (entered_tx, entered_rx) = mpsc::channel();
        let entered_tx = Mutex::new(entered_tx);
        let mut w = AiWorker::with_parts(
            move |_| {
                entered_tx.lock().unwrap().send(()).ok();
                release_rx.lock().unwrap().recv_timeout(WAIT).ok();
            },
            |_| {},
            |_, _, _, _| Ok(StreamEnd::Done),
        );
        w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        // The thread's `End` post is now blocked.
        entered_rx.recv_timeout(WAIT).unwrap();
        let started = Instant::now();
        w.cancel();
        assert!(started.elapsed() < Duration::from_millis(500));
        release_tx.send(()).unwrap();
    }

    #[test]
    fn cancel_without_send_is_silent() {
        let (mut w, rx, _) = worker(|p, c, k, o| Ok(forever(p, c, k, o)));
        w.cancel();
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn a_second_send_cancels_the_first() {
        let (mut w, rx, _) = worker(|provider, c, cancel, on_chunk| {
            if provider == ProviderKind::Ollama {
                Ok(forever(provider, c, cancel, on_chunk))
            } else {
                on_chunk(AnswerChunk::new("x"));
                Ok(StreamEnd::Done)
            }
        });
        let first = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let second = w.send(ProviderKind::Mistral, conversation("hi")).unwrap();
        assert_ne!(first, second);
        let events: Vec<_> = (0..3).map(|_| rx.recv_timeout(WAIT).unwrap().1).collect();
        assert!(matches!(&events[0], AiEvent::End(id, Ok(StreamEnd::Cancelled)) if *id == first));
        assert!(matches!(&events[1], AiEvent::Chunk(id, _) if *id == second));
        assert!(matches!(&events[2], AiEvent::End(id, Ok(StreamEnd::Done)) if *id == second));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn send_does_not_block_the_caller() {
        let (mut w, _rx, _) = worker(|_, _, _, _| {
            thread::sleep(Duration::from_secs(5));
            Ok(StreamEnd::Done)
        });
        let started = Instant::now();
        w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    struct WitnessStore;
    impl SecretStore for WitnessStore {
        fn store(&mut self, _: ProviderKind, _: ApiKey) -> Result<(), SecretStoreError> {
            Ok(())
        }
        fn load(&self, _: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
            Ok(ApiKey::parse("sk-witness-key").ok())
        }
        fn delete(&mut self, _: ProviderKind) -> Result<(), SecretStoreError> {
            Ok(())
        }
    }

    struct NoSettings;
    impl Settings for NoSettings {
        fn search_engine(&self) -> Result<Option<vigie_domain::SearchEngine>, SettingsError> {
            Ok(None)
        }
        fn history_enabled(&self) -> Result<bool, SettingsError> {
            Ok(true)
        }
        fn ai_model(&self, _: ProviderKind) -> Result<Option<ModelName>, SettingsError> {
            Ok(None)
        }
        fn ollama_endpoint(&self) -> Result<Option<OllamaEndpoint>, SettingsError> {
            Ok(None)
        }
        fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError> {
            Ok(None)
        }
    }

    struct Refusing;
    impl LlmProvider for Refusing {
        fn stream(
            &self,
            _: &LlmRequest<'_>,
            _: &CancelToken,
            _: &mut dyn FnMut(AnswerChunk),
        ) -> Result<StreamEnd, LlmError> {
            Err(LlmError::InvalidKey)
        }
    }

    #[test]
    fn logs_and_events_never_hold_the_key_or_the_prompt() {
        let (mut w, rx, log_rx) = worker(|provider, conversation, cancel, on_chunk| {
            send_to_model(
                provider,
                conversation,
                &NoSettings,
                &WitnessStore,
                &Refusing,
                cancel,
                on_chunk,
            )
        });
        let id = w
            .send(ProviderKind::Anthropic, conversation("witness-prompt"))
            .unwrap();
        let (_, event) = rx.recv_timeout(WAIT).unwrap();
        let line = log_rx.recv_timeout(WAIT).unwrap();
        assert!(matches!(&event, AiEvent::End(got, Err(_)) if *got == id));
        assert!(line.contains("InvalidKey"), "{line}");
        for shown in [line, format!("{event:?}")] {
            assert!(!shown.contains("witness"), "{shown}");
        }
    }
}
