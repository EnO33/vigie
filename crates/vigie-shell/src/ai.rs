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
use vigie_app::ai_panel::AnswerEnd;
use vigie_app::ports::StreamEnd;
use vigie_app::send_to_model::{SendError, send_to_model};

/// Identifies one send; later sends get larger ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SendId(u64);

#[cfg(test)]
impl SendId {
    /// An id no worker handed out, for tests that route events without a worker.
    pub(crate) const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

impl fmt::Display for SendId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What a send tells the UI. Carries no key, no request text and no answer text: the text
/// waits in the send's mailbox until [`AiWorker::take`].
#[derive(Debug)]
pub(crate) enum AiEvent {
    /// Text is pending: at most one outstanding per send, until the next `take`.
    Ready(SendId),
    /// The last event of a send: exactly one per id.
    End(SendId, AnswerEnd),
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

/// Per-send hand-over of the answer text. No `post` ever runs under its lock.
#[derive(Default)]
struct Mailbox {
    /// The send's `End` is decided: later chunks are dropped.
    closed: bool,
    /// Text not yet taken by the UI.
    pending: String,
    /// A `Ready` is outstanding: posted and not yet followed by a `take`.
    notified: bool,
}

type Shared = Arc<Mutex<Mailbox>>;

fn lock(mailbox: &Shared) -> std::sync::MutexGuard<'_, Mailbox> {
    mailbox.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds `text`; `true` if the caller must post a `Ready` (none outstanding, send still open,
/// text not empty).
fn deposit(mailbox: &Shared, text: &str) -> bool {
    let mut mail = lock(mailbox);
    if mail.closed || text.is_empty() {
        return false;
    }
    mail.pending.push_str(text);
    !std::mem::replace(&mut mail.notified, true)
}

/// Takes the pending text and clears the outstanding notification.
fn drain(mailbox: &Shared) -> Option<String> {
    let mut mail = lock(mailbox);
    mail.notified = false;
    Some(std::mem::take(&mut mail.pending)).filter(|text| !text.is_empty())
}

struct Active {
    id: SendId,
    provider: ProviderKind,
    cancel: CancelToken,
    mailbox: Shared,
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
    /// worker thread. `post` and `log` may run on the worker thread and on the owner's thread,
    /// and must not panic on either: see [`AiWorker::with_parts`]. `log` gets the end category
    /// line of each send, never conversation text.
    pub(crate) fn new(
        post: impl Fn(AiEvent) + Send + Sync + 'static,
        log: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self::with_parts(post, log, run_real)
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
        let mailbox = Shared::default();
        let (post, log, run) = (
            Arc::clone(&self.post),
            Arc::clone(&self.log),
            Arc::clone(&self.run),
        );
        let (thread_cancel, thread_mailbox) = (cancel.clone(), Arc::clone(&mailbox));
        Builder::new().name("vigie-ai".into()).spawn(move || {
            // Ends the send when the thread finishes or unwinds from a panic in `run`.
            let mut end = EndGuard {
                mailbox: Arc::clone(&thread_mailbox),
                post: Arc::clone(&post),
                log,
                id,
                provider,
                result: None,
            };
            end.result = Some(run(provider, &conversation, &thread_cancel, &mut |chunk| {
                // Posted after the lock is released: a blocked `post` never stalls `cancel`.
                if deposit(&thread_mailbox, chunk.as_str()) {
                    post(AiEvent::Ready(id));
                }
            }));
        })?;
        self.active = Some(Active {
            id,
            provider,
            cancel,
            mailbox,
        });
        Ok(id)
    }

    /// Whether `id` is the active send: its `End` is not yet handled (see [`AiWorker::handled`]).
    pub(crate) fn is_active(&self, id: SendId) -> bool {
        self.active.as_ref().is_some_and(|a| a.id == id)
    }

    /// Marks the `End` of `id` as handled: the send is no longer active. Other ids are ignored.
    pub(crate) fn handled(&mut self, id: SendId) {
        if self.is_active(id) {
            self.active = None;
        }
    }

    /// Forgets the active send whatever its state: its end, if still queued, is then stale.
    pub(crate) fn forget(&mut self) {
        self.active = None;
    }

    /// Drains the text pending for `id`. `None` if `id` is not the active send, was cancelled,
    /// or has nothing pending. A later chunk posts a new `Ready`.
    pub(crate) fn take(&self, id: SendId) -> Option<String> {
        let active = self.active.as_ref().filter(|a| a.id == id)?;
        drain(&active.mailbox)
    }

    /// Cancels the active send, if any: every later chunk is dropped. Posts
    /// `End(Finished(Cancelled))` unless the thread already decided the `End`: then the thread
    /// posts its own, possibly after events of a later send (consumers filter by id).
    ///
    /// Returns `true` if it posted the end; the send is then no longer active. `false`: nothing
    /// was active, or the thread had already decided its end, which is queued with its real
    /// outcome; that send stays active, so its remaining text can still be taken.
    pub(crate) fn cancel(&mut self) -> bool {
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        active.cancel.cancel();
        let posted = finish(
            &active.mailbox,
            &self.post,
            &self.log,
            active.id,
            active.provider,
            AnswerEnd::Finished(StreamEnd::Cancelled),
        );
        if posted {
            self.active = None;
        }
        posted
    }
}

/// Posts the `End` of a thread's send on drop: the run's result, or `Interrupted` if the run
/// never returned (panic), so every id gets exactly one `End`.
struct EndGuard {
    mailbox: Shared,
    post: Post,
    log: Log,
    id: SendId,
    provider: ProviderKind,
    result: Option<Result<StreamEnd, SendError>>,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        let outcome = match self.result.take() {
            Some(Ok(end)) => AnswerEnd::Finished(end),
            Some(Err(error)) => AnswerEnd::Failed(error),
            None => AnswerEnd::Interrupted,
        };
        finish(
            &self.mailbox,
            &self.post,
            &self.log,
            self.id,
            self.provider,
            outcome,
        );
    }
}

/// Cancels the active send, so no thread outlives its worker unnoticed.
impl Drop for AiWorker {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Posts the `End` of a send unless one was already posted; `true` if it posted. The lock is held only to flip the
/// flag, so nothing waits behind `log` or `post`.
fn finish(
    mailbox: &Shared,
    post: &Post,
    log: &Log,
    id: SendId,
    provider: ProviderKind,
    outcome: AnswerEnd,
) -> bool {
    {
        let mut mail = lock(mailbox);
        if mail.closed {
            return false;
        }
        mail.closed = true;
    }
    log(&end_line(provider, id, &outcome));
    post(AiEvent::End(id, outcome));
    true
}

/// The log line for the end of a send: provider, id and category only. Never text, key or
/// raw error.
fn end_line(provider: ProviderKind, id: SendId, outcome: &AnswerEnd) -> String {
    let category = match outcome {
        AnswerEnd::Finished(end) => format!("{end:?}"),
        // `SendError` is `Copy`, so it cannot hold a `String`: its `Debug` form has no text.
        AnswerEnd::Failed(error) => format!("{error:?}"),
        AnswerEnd::Interrupted => "Interrupted".to_owned(),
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

    /// Collects events up to and including the `End` of `id`.
    fn until_end(rx: &Receiver<(String, AiEvent)>) -> Vec<AiEvent> {
        let mut seen = Vec::new();
        loop {
            let (thread, event) = rx.recv_timeout(WAIT).unwrap();
            assert_eq!(thread, "vigie-ai");
            let end = matches!(event, AiEvent::End(..));
            seen.push(event);
            if end {
                return seen;
            }
        }
    }

    #[test]
    fn chunks_coalesce_into_one_ready() {
        let (mut w, rx, _) = worker(|_, _, _, on_chunk| {
            for c in ["a", "b", "c"] {
                on_chunk(AnswerChunk::new(c));
            }
            Ok(StreamEnd::Done)
        });
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let seen = until_end(&rx);
        assert!(
            matches!(seen.as_slice(),
            [AiEvent::Ready(a), AiEvent::End(b, AnswerEnd::Finished(StreamEnd::Done))]
            if *a == id && *b == id),
            "{seen:?}"
        );
        assert_eq!(w.take(id).as_deref(), Some("abc"));
        assert_eq!(w.take(id), None);
    }

    #[test]
    fn a_drain_allows_a_new_ready() {
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let gate_rx = Mutex::new(gate_rx);
        let (mut w, rx, _) = worker(move |_, _, _, on_chunk| {
            on_chunk(AnswerChunk::new("a"));
            gate_rx.lock().unwrap().recv_timeout(WAIT).unwrap();
            on_chunk(AnswerChunk::new("b"));
            Ok(StreamEnd::Done)
        });
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        assert!(matches!(rx.recv_timeout(WAIT).unwrap().1, AiEvent::Ready(got) if got == id));
        assert_eq!(w.take(id).as_deref(), Some("a"));
        gate_tx.send(()).unwrap();
        assert!(matches!(rx.recv_timeout(WAIT).unwrap().1, AiEvent::Ready(got) if got == id));
        assert!(matches!(rx.recv_timeout(WAIT).unwrap().1, AiEvent::End(..)));
        assert_eq!(w.take(id).as_deref(), Some("b"));
    }

    #[test]
    fn any_interleaving_keeps_the_text_and_one_ready() {
        // Every chunk/drain sequence of length 10: bit set = drain, else chunk.
        for pattern in 0_u32..1 << 10 {
            let mailbox = Shared::default();
            let (mut sent, mut taken, mut outstanding) = (String::new(), String::new(), 0_u32);
            for step in 0..10 {
                if pattern >> step & 1 == 1 {
                    outstanding = 0;
                    taken.extend(drain(&mailbox));
                } else {
                    let text = step.to_string();
                    sent.push_str(&text);
                    outstanding += u32::from(deposit(&mailbox, &text));
                }
                assert!(outstanding <= 1, "pattern {pattern:b}");
                // Never zero notifications while text is pending.
                assert!(lock(&mailbox).pending.is_empty() || lock(&mailbox).notified);
            }
            taken.extend(drain(&mailbox));
            assert_eq!(taken, sent, "pattern {pattern:b}");
        }
    }

    #[test]
    fn cancel_discards_pending_and_stale_ids_take_nothing() {
        let (mut w, rx, _) = worker(|p, c, k, o| {
            o(AnswerChunk::new("a"));
            Ok(forever(p, c, k, o))
        });
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap().1,
            AiEvent::Ready(_)
        ));
        w.cancel();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap().1,
            AiEvent::End(got, AnswerEnd::Finished(StreamEnd::Cancelled)) if got == id
        ));
        assert_eq!(w.take(id), None);
    }

    #[test]
    fn cancel_reports_whether_it_posted_the_end() {
        let (mut w, rx, _) = worker(|p, c, k, o| Ok(forever(p, c, k, o)));
        assert!(!w.cancel(), "nothing active");
        w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        assert!(w.cancel());
        assert!(matches!(rx.recv_timeout(WAIT).unwrap().1, AiEvent::End(..)));
    }

    #[test]
    fn cancel_after_the_end_was_decided_keeps_the_text_takeable() {
        let (mut w, rx, _) = worker(|_, _, _, on_chunk| {
            on_chunk(AnswerChunk::new("tail"));
            Ok(StreamEnd::Done)
        });
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let seen = until_end(&rx);
        assert!(matches!(
            seen.last(),
            Some(AiEvent::End(_, AnswerEnd::Finished(StreamEnd::Done)))
        ));
        assert!(!w.cancel());
        assert_eq!(w.take(id).as_deref(), Some("tail"));
    }

    #[test]
    fn a_second_send_makes_the_first_id_stale() {
        let (mut w, _rx, _) = worker(|_, _, _, on_chunk| {
            on_chunk(AnswerChunk::new("a"));
            Ok(StreamEnd::Done)
        });
        let first = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        assert_eq!(w.take(first), None);
    }

    /// A worker whose first chunk `post` blocks until released; returns once it is blocked.
    fn blocked_on_ready() -> (AiWorker, mpsc::Sender<()>) {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let (entered_tx, entered_rx) = mpsc::channel();
        let entered_tx = Mutex::new(entered_tx);
        let mut w = AiWorker::with_parts(
            move |event| {
                if matches!(event, AiEvent::Ready(_)) {
                    entered_tx.lock().unwrap().send(()).ok();
                    release_rx.lock().unwrap().recv_timeout(WAIT).ok();
                }
            },
            |_| {},
            |_, _, _, on_chunk| {
                on_chunk(AnswerChunk::new("a"));
                Ok(StreamEnd::Done)
            },
        );
        w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        entered_rx.recv_timeout(WAIT).unwrap();
        (w, release_tx)
    }

    /// Runs `action` on its own thread and requires it to return while `post` is still blocked.
    /// No timing: the release is sent only after the action reported completion; `WAIT` is a
    /// safety net against a hang.
    fn returns_while_blocked(
        w: AiWorker,
        release: &mpsc::Sender<()>,
        action: impl FnOnce(AiWorker) + Send + 'static,
    ) {
        let (done_tx, done_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            action(w);
            done_tx.send(()).ok();
        });
        done_rx.recv_timeout(WAIT).unwrap();
        release.send(()).unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn cancel_does_not_wait_for_a_blocked_ready_post() {
        let (w, release) = blocked_on_ready();
        returns_while_blocked(w, &release, |mut w| {
            let _posted: bool = w.cancel();
        });
    }

    #[test]
    fn drop_does_not_wait_for_a_blocked_ready_post() {
        let (w, release) = blocked_on_ready();
        returns_while_blocked(w, &release, drop);
    }

    #[test]
    fn an_empty_chunk_posts_nothing() {
        let mailbox = Shared::default();
        assert!(!deposit(&mailbox, ""));
        assert!(!lock(&mailbox).notified);
        assert!(deposit(&mailbox, "a"));
        assert!(!deposit(&mailbox, ""));
        assert_eq!(drain(&mailbox).as_deref(), Some("a"));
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
            assert!(
                matches!(event, AiEvent::End(got, AnswerEnd::Finished(StreamEnd::Cancelled)) if got == id)
            );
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
        let mut real = AiWorker::new(
            move |event| {
                tx.lock().unwrap().send(event).ok();
            },
            |_| {},
        );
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
        assert!(
            matches!(event, AiEvent::End(got, AnswerEnd::Finished(StreamEnd::Cancelled)) if got == id)
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_panicking_run_still_ends_the_send() {
        let (mut w, rx, _) = worker(|_, _, _, _| std::panic::panic_any("run lost"));
        let id = w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        let (_, event) = rx.recv_timeout(WAIT).unwrap();
        assert!(matches!(event, AiEvent::End(got, AnswerEnd::Interrupted) if got == id));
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
        returns_while_blocked(w, &release_tx, |mut w| {
            let _posted: bool = w.cancel();
        });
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
        assert!(
            matches!(&events[0], AiEvent::End(id, AnswerEnd::Finished(StreamEnd::Cancelled)) if *id == first)
        );
        assert!(matches!(&events[1], AiEvent::Ready(id) if *id == second));
        assert!(
            matches!(&events[2], AiEvent::End(id, AnswerEnd::Finished(StreamEnd::Done)) if *id == second)
        );
        assert_eq!(w.take(second).as_deref(), Some("x"));
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn send_does_not_block_the_caller() {
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let (w, _rx, _) = worker(move |_, _, _, _| {
            release_rx.lock().unwrap().recv_timeout(WAIT).ok();
            Ok(StreamEnd::Done)
        });
        // `run` stays blocked until released, so `send` returning proves it does not wait.
        returns_while_blocked(w, &release_tx, |mut w| {
            w.send(ProviderKind::Ollama, conversation("hi")).unwrap();
        });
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
        assert!(matches!(&event, AiEvent::End(got, AnswerEnd::Failed(_)) if *got == id));
        assert!(line.contains("InvalidKey"), "{line}");
        for shown in [line, format!("{event:?}")] {
            assert!(!shown.contains("witness"), "{shown}");
        }
    }
}
