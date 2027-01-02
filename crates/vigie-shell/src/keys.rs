//! Keychain worker: runs the "AI keys" commands off the UI thread (ADR-0009 §5).
//!
//! A keychain call may block on an unlock prompt, so the thread owns the store and answers
//! through the event loop. It holds no key: only the command it is running.

use std::sync::mpsc::{self, Sender};
use std::thread::{Builder, JoinHandle};

use tao::event_loop::EventLoopProxy;
use vigie_app::ai::{ApiKey, ProviderKind};
use vigie_app::keys_view::{KeyNotice, KeysView, run_key_command};
use vigie_app::ports::{SecretStore, SecretStoreError};
use vigie_app::ui_command::KeyCommand;

use crate::events::{KeysGeneration, ShellEvent};

/// Why the worker could not start or take a command.
#[derive(Debug, thiserror::Error)]
pub(crate) enum KeysWorkerError {
    /// The OS refused the thread.
    #[error("keychain worker thread: {}", .0.kind())]
    Spawn(#[from] std::io::Error),
    /// The worker has stopped; carries the command it did not take, so it is not copied on
    /// every send. `KeyCommand`'s `Debug` masks the key.
    #[error("keychain worker stopped")]
    Stopped(KeyCommand),
}

/// Handle on the `vigie-keys` thread. Dropping it stops the thread once its command is done.
pub(crate) struct KeysWorker {
    commands: Sender<(Option<KeysGeneration>, KeyCommand)>,
    _handle: JoinHandle<()>,
}

impl KeysWorker {
    /// Queues a command; returns at once.
    ///
    /// # Errors
    ///
    /// [`KeysWorkerError::Stopped`] with the command itself if the thread has ended.
    #[cfg(test)]
    pub(crate) fn send(
        &self,
        generation: KeysGeneration,
        command: KeyCommand,
    ) -> Result<(), KeysWorkerError> {
        self.post(Some(generation), command)
    }

    /// `route` is the opening of the view the answer belongs to; `None` is the AI panel's.
    fn post(
        &self,
        route: Option<KeysGeneration>,
        command: KeyCommand,
    ) -> Result<(), KeysWorkerError> {
        self.commands
            .send((route, command))
            .map_err(|mpsc::SendError((_, command))| KeysWorkerError::Stopped(command))
    }

    /// Stops the worker and waits for it (tests only: the shell never waits on a prompt).
    #[cfg(test)]
    fn join(self) -> bool {
        let Self {
            commands,
            _handle: handle,
        } = self;
        drop(commands);
        handle.join().is_ok()
    }
}

/// Starts the worker; each result reaches the UI thread as [`ShellEvent::Keys`].
///
/// # Errors
///
/// [`KeysWorkerError::Spawn`] if the thread cannot start.
pub(crate) fn spawn_keys_worker<S: SecretStore + Send + 'static>(
    store: S,
    proxy: EventLoopProxy<ShellEvent>,
) -> Result<KeysWorker, KeysWorkerError> {
    spawn_with(store, move |event| proxy.send_event(event).is_ok())
}

/// Keeps the worker, or logs one line (no path, no key) and runs without the keys view.
pub(crate) fn worker_or_unavailable(
    spawned: Result<KeysWorker, KeysWorkerError>,
    mut log: impl FnMut(&dyn std::fmt::Display),
) -> Option<KeysWorker> {
    spawned
        .inspect_err(|error| {
            log(&format!("{error}: AI keys view in degraded mode"));
        })
        .ok()
}

/// Vault whose every call fails: what the keys view shows when no worker runs.
struct NoVault;

impl SecretStore for NoVault {
    fn store(&mut self, _: ProviderKind, _: ApiKey) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
    fn load(&self, _: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
    fn delete(&mut self, _: ProviderKind) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
}

/// The answer of a vault that fails every call, logged like a worker answer.
pub(crate) fn unavailable(
    command: KeyCommand,
    log: &mut impl FnMut(&dyn std::fmt::Display),
) -> Option<KeysView> {
    let view = run_key_command(&mut NoVault, command)?;
    if let Some(notice) = &view.notice {
        log(&format!("keys: {}", notice_kind(notice)));
    }
    Some(view)
}

/// Sends `command` to the worker. With no worker, or one that has stopped, the worker is
/// dropped (`None`, so later commands do not try again) and the view answers at once, from a
/// vault that fails every call: the unavailable view, notices included. `Some(view)` is to be
/// rendered now; `None` means the worker will answer.
pub(crate) fn dispatch(
    worker: &mut Option<KeysWorker>,
    generation: KeysGeneration,
    command: KeyCommand,
    log: impl FnMut(&dyn std::fmt::Display),
) -> Option<KeysView> {
    route(worker, Some(generation), command, log)
}

/// [`dispatch`] for the AI panel's own key request: its answer comes back as
/// [`ShellEvent::PanelKeys`], never into the "AI keys" view.
pub(crate) fn dispatch_panel(
    worker: &mut Option<KeysWorker>,
    log: impl FnMut(&dyn std::fmt::Display),
) -> Option<KeysView> {
    route(worker, None, KeyCommand::Open, log)
}

fn route(
    worker: &mut Option<KeysWorker>,
    route: Option<KeysGeneration>,
    command: KeyCommand,
    mut log: impl FnMut(&dyn std::fmt::Display),
) -> Option<KeysView> {
    let Some(live) = worker.as_ref() else {
        return unavailable(command, &mut log);
    };
    match live.post(route, command) {
        Ok(()) => None,
        Err(error) => {
            log(&error);
            *worker = None;
            match error {
                KeysWorkerError::Stopped(back) => unavailable(back, &mut log),
                KeysWorkerError::Spawn(_) => None,
            }
        }
    }
}

/// Posts [`ShellEvent::KeysStopped`] when the thread ends, however it ends, so a command still
/// queued does not leave the view waiting for an answer. A panic only unwinds in the test
/// profile: the release profile aborts.
struct StopNotice<'a, D: Fn(ShellEvent) -> bool>(&'a D);

impl<D: Fn(ShellEvent) -> bool> Drop for StopNotice<'_, D> {
    fn drop(&mut self) {
        (self.0)(ShellEvent::KeysStopped);
    }
}

/// `deliver` hands an event to the UI and returns `false` once the UI is gone. A tao proxy
/// cannot be built without a display, so tests pass a channel here.
fn spawn_with<S: SecretStore + Send + 'static>(
    mut store: S,
    deliver: impl Fn(ShellEvent) -> bool + Send + 'static,
) -> Result<KeysWorker, KeysWorkerError> {
    let (commands, inbox) = mpsc::channel::<(Option<KeysGeneration>, KeyCommand)>();
    let handle = Builder::new().name("vigie-keys".into()).spawn(move || {
        let _stop = StopNotice(&deliver);
        for (route, command) in inbox {
            let Some(view) = run_key_command(&mut store, command) else {
                continue;
            };
            if let Some(notice) = &view.notice {
                crate::report(&format!("keys: {}", notice_kind(notice)));
            }
            let event = match route {
                Some(generation) => ShellEvent::Keys(generation, view),
                None => ShellEvent::PanelKeys(view),
            };
            if !deliver(event) {
                break;
            }
        }
    })?;
    Ok(KeysWorker {
        commands,
        _handle: handle,
    })
}

/// The kind of a notice, never its provider or content.
fn notice_kind(notice: &KeyNotice) -> &'static str {
    match notice {
        KeyNotice::Saved(_) => "saved",
        KeyNotice::Removed(_) => "removed",
        KeyNotice::Rejected(..) => "rejected",
        KeyNotice::KeyNotRequired(_) => "key not required",
        KeyNotice::Store(_) => "keychain failure",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::mpsc::Receiver;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use vigie_app::keys_view::{KeyState, KeychainState};
    use vigie_app::ui_command::ApiKeyInput;

    use super::*;

    type Gate = Arc<Mutex<Receiver<()>>>;
    type Shared = Arc<Mutex<HashMap<ProviderKind, String>>>;

    /// Store whose `store` can wait on a barrier (a simulated unlock prompt).
    struct TestStore {
        keys: Shared,
        gate: Option<Gate>,
    }

    impl SecretStore for TestStore {
        fn store(&mut self, provider: ProviderKind, key: ApiKey) -> Result<(), SecretStoreError> {
            if let Some(gate) = &self.gate {
                let released = gate.lock().is_ok_and(|g| g.recv_timeout(WAIT).is_ok());
                if !released {
                    return Err(SecretStoreError::Failed);
                }
            }
            let mut keys = self.keys.lock().map_err(|_| SecretStoreError::Failed)?;
            keys.insert(provider, key.expose().to_owned());
            Ok(())
        }
        fn load(&self, provider: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
            let keys = self.keys.lock().map_err(|_| SecretStoreError::Failed)?;
            keys.get(&provider)
                .map(|k| ApiKey::parse(k).map_err(|_| SecretStoreError::Malformed))
                .transpose()
        }
        fn delete(&mut self, provider: ProviderKind) -> Result<(), SecretStoreError> {
            let mut keys = self.keys.lock().map_err(|_| SecretStoreError::Failed)?;
            keys.remove(&provider);
            Ok(())
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    /// Forwards the views the worker answers with; the stop notice is not an answer.
    fn answers(tx: Sender<KeysView>) -> impl Fn(ShellEvent) -> bool + Send {
        move |event| match event {
            ShellEvent::Keys(_, view) => tx.send(view).is_ok(),
            ShellEvent::Page(_)
            | ShellEvent::Ui(_)
            | ShellEvent::PanelKeys(_)
            | ShellEvent::RevealChord
            | ShellEvent::ChromeFocus(_)
            | ShellEvent::Pointer(_)
            | ShellEvent::PageInput
            | ShellEvent::KeysStopped
            | ShellEvent::ChromeLost
            | ShellEvent::ChromeReloadDue(_)
            | ShellEvent::Ai(_)
            | ShellEvent::Scheme(_)
            | ShellEvent::Shutdown => true,
        }
    }

    fn g() -> KeysGeneration {
        KeysGeneration::default()
    }

    /// Spawns a worker on `store`; returns it with the receiver of its answers.
    fn start(store: impl SecretStore + Send + 'static) -> (KeysWorker, Receiver<KeysView>) {
        let (tx, rx) = channel();
        (spawn_with(store, answers(tx)).unwrap(), rx)
    }

    /// A [`TestStore`] with its shared map.
    fn test_store(gate: Option<Gate>) -> (TestStore, Shared) {
        let keys = Shared::default();
        let store = TestStore {
            keys: Arc::clone(&keys),
            gate,
        };
        (store, keys)
    }

    fn set(provider: ProviderKind) -> KeyCommand {
        KeyCommand::Set(provider, ApiKeyInput::new("sk-vigie-witness".into()))
    }

    #[test]
    fn set_then_remove_arrive_in_order_and_empty_the_store() {
        let (store, keys) = test_store(None);
        let (worker, rx) = start(store);
        worker.send(g(), set(ProviderKind::OpenAi)).unwrap();
        worker
            .send(g(), KeyCommand::Remove(ProviderKind::OpenAi))
            .unwrap();
        let first = rx.recv_timeout(WAIT).unwrap();
        let second = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(first.notice, Some(KeyNotice::Saved(ProviderKind::OpenAi)));
        assert_eq!(
            second.notice,
            Some(KeyNotice::Removed(ProviderKind::OpenAi))
        );
        assert_eq!(second.keychain, KeychainState::Available);
        assert!(
            first
                .rows
                .iter()
                .any(|r| r.provider == ProviderKind::OpenAi && r.state == KeyState::Configured)
        );
        assert!(keys.lock().unwrap().is_empty());
        assert!(worker.join());
    }

    #[test]
    fn send_does_not_wait_for_a_blocked_store() {
        let (release, gate) = channel();
        let (store, keys) = test_store(Some(Arc::new(Mutex::new(gate))));
        let (worker, rx) = start(store);
        worker.send(g(), set(ProviderKind::Mistral)).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(keys.lock().unwrap().is_empty());
        release.send(()).unwrap();
        let view = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(view.notice, Some(KeyNotice::Saved(ProviderKind::Mistral)));
        assert!(worker.join());
    }

    #[test]
    fn close_produces_no_view_and_open_lists_the_providers() {
        let (worker, rx) = start(test_store(None).0);
        worker.send(g(), KeyCommand::Close).unwrap();
        worker.send(g(), KeyCommand::Open).unwrap();
        let view = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(view.notice, None);
        assert_eq!(view.rows.len(), 4);
        assert!(worker.join());
    }

    #[test]
    fn a_stopped_error_hands_the_command_back_and_never_shows_the_key() {
        let err = KeysWorkerError::Stopped(set(ProviderKind::Mistral));
        let (display, debug) = (format!("{err}"), format!("{err:?}"));
        assert_eq!(display, "keychain worker stopped");
        assert!(!display.contains("sk-vigie-witness"));
        assert!(!debug.contains("sk-vigie-witness"), "{debug}");
    }

    #[test]
    fn worker_stops_when_the_ui_is_gone() {
        let (worker, rx) = start(test_store(None).0);
        drop(rx);
        worker.send(g(), KeyCommand::Open).unwrap();
        // The thread ends by itself; a later send reports it.
        let deadline = std::time::Instant::now() + WAIT;
        while worker.send(g(), KeyCommand::Open).is_ok() {
            assert!(std::time::Instant::now() < deadline, "worker did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        let Err(KeysWorkerError::Stopped(back)) = worker.send(g(), set(ProviderKind::Mistral))
        else {
            panic!("worker still running");
        };
        assert_eq!(back, set(ProviderKind::Mistral));
        assert!(worker.join());
    }

    /// Counts every keychain call.
    struct Counting(Arc<std::sync::atomic::AtomicUsize>);

    impl SecretStore for Counting {
        fn store(&mut self, _: ProviderKind, _: ApiKey) -> Result<(), SecretStoreError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn load(&self, _: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(None)
        }
        fn delete(&mut self, _: ProviderKind) -> Result<(), SecretStoreError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn the_keychain_is_not_queried_before_the_first_open() {
        use std::sync::atomic::Ordering::SeqCst;
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (worker, rx) = start(Counting(Arc::clone(&calls)));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(calls.load(SeqCst), 0);
        worker.send(g(), KeyCommand::Open).unwrap();
        rx.recv_timeout(WAIT).unwrap();
        assert!(calls.load(SeqCst) > 0);
        assert!(worker.join());
    }

    /// Body run in a child process with a dead session bus (see the test below).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "child body of no_session_bus_shows_the_keychain_unavailable"]
    fn dead_bus_child() {
        let (worker, rx) = start(vigie_adapter_keyring::KeyringStore::new());
        worker.send(g(), KeyCommand::Open).unwrap();
        let view = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(view.keychain, KeychainState::Unavailable);
        assert!(worker.join());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_session_bus_shows_the_keychain_unavailable() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "keys::tests::dead_bus_child", "--ignored"])
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/vigie-bus",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "child ran no test: {stdout}");
    }

    #[test]
    fn a_spawn_failure_logs_one_clean_line_and_yields_no_worker() {
        let mut lines = Vec::new();
        let failed = Err(KeysWorkerError::Spawn(std::io::Error::other(
            "/secret/path",
        )));
        assert!(worker_or_unavailable(failed, |m| lines.push(m.to_string())).is_none());
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].contains("/secret/path"));
        assert!(lines[0].contains("other error"));
    }

    #[test]
    fn the_unavailable_view_says_the_keychain_is_unavailable() {
        let view = dispatch(&mut None, g(), KeyCommand::Open, |_| {}).unwrap();
        assert_eq!(view.keychain, KeychainState::Unavailable);
        assert_eq!(view.rows.len(), ProviderKind::ALL.len());
        assert_eq!(view.notice, None);
    }

    #[test]
    fn without_a_worker_a_command_shows_its_notice() {
        let view = dispatch(&mut None, g(), set(ProviderKind::OpenAi), |_| {}).unwrap();
        assert_eq!(
            view.notice,
            Some(KeyNotice::Store(SecretStoreError::Unavailable))
        );
    }

    #[test]
    fn a_stopped_worker_is_dropped_and_the_next_command_does_not_send() {
        let (worker, rx) = start(test_store(None).0);
        drop(rx);
        worker.send(g(), KeyCommand::Open).unwrap();
        let deadline = std::time::Instant::now() + WAIT;
        while worker.send(g(), KeyCommand::Open).is_ok() {
            assert!(std::time::Instant::now() < deadline, "worker did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut worker = Some(worker);
        let mut lines = 0;
        let view = dispatch(&mut worker, g(), KeyCommand::Open, |_| lines += 1).unwrap();
        assert_eq!(view.keychain, KeychainState::Unavailable);
        assert!(worker.is_none());
        assert_eq!(lines, 1);
        let again = dispatch(&mut worker, g(), KeyCommand::Open, |_| lines += 1).unwrap();
        assert_eq!(again.keychain, KeychainState::Unavailable);
        assert_eq!(lines, 1);
    }

    #[test]
    fn without_a_worker_remove_shows_the_unavailable_notice() {
        let mut lines = Vec::new();
        let view = dispatch(
            &mut None,
            g(),
            KeyCommand::Remove(ProviderKind::OpenAi),
            |m| lines.push(m.to_string()),
        )
        .unwrap();
        assert_eq!(
            view.notice,
            Some(KeyNotice::Store(SecretStoreError::Unavailable))
        );
        assert_eq!(lines, ["keys: keychain failure"]);
    }

    /// Store that dies on the first `store` call.
    struct Panicking;

    impl SecretStore for Panicking {
        fn store(&mut self, _: ProviderKind, _: ApiKey) -> Result<(), SecretStoreError> {
            std::hint::black_box(None::<()>).unwrap();
            Ok(())
        }
        fn load(&self, _: ProviderKind) -> Result<Option<ApiKey>, SecretStoreError> {
            Ok(None)
        }
        fn delete(&mut self, _: ProviderKind) -> Result<(), SecretStoreError> {
            Ok(())
        }
    }

    #[test]
    fn a_thread_that_dies_with_a_queued_command_posts_one_stop_event() {
        let (tx, rx) = channel();
        let worker = spawn_with(Panicking, move |event| tx.send(event).is_ok()).unwrap();
        worker.send(g(), set(ProviderKind::OpenAi)).unwrap();
        worker.send(g(), KeyCommand::Open).unwrap();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            ShellEvent::KeysStopped
        ));
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(100)),
            // The thread's closure (and its sender) is gone by now: no second event.
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert!(!worker.join());
    }

    #[test]
    fn the_panel_request_answers_on_its_own_route() {
        let (tx, rx) = channel();
        let worker = spawn_with(Counting(Arc::default()), move |event| {
            tx.send(event).is_ok()
        })
        .unwrap();
        worker.post(None, KeyCommand::Open).unwrap();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            ShellEvent::PanelKeys(_)
        ));
        worker.send(g(), KeyCommand::Open).unwrap();
        assert!(matches!(
            rx.recv_timeout(WAIT).unwrap(),
            ShellEvent::Keys(..)
        ));
    }

    #[test]
    fn an_answer_carries_the_generation_of_its_command() {
        let later = g().next();
        let (tx, rx) = channel();
        let worker = spawn_with(Counting(Arc::default()), move |event| match event {
            ShellEvent::Keys(generation, _) => tx.send(generation).is_ok(),
            ShellEvent::Page(_)
            | ShellEvent::Ui(_)
            | ShellEvent::PanelKeys(_)
            | ShellEvent::RevealChord
            | ShellEvent::ChromeFocus(_)
            | ShellEvent::Pointer(_)
            | ShellEvent::PageInput
            | ShellEvent::KeysStopped
            | ShellEvent::ChromeLost
            | ShellEvent::ChromeReloadDue(_)
            | ShellEvent::Ai(_)
            | ShellEvent::Scheme(_)
            | ShellEvent::Shutdown => true,
        })
        .unwrap();
        worker.send(later, KeyCommand::Open).unwrap();
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), later);
        assert_ne!(later, g());
        assert!(worker.join());
    }

    #[test]
    fn a_live_worker_answers_later() {
        let (worker, _rx) = start(test_store(None).0);
        let mut worker = Some(worker);
        assert!(dispatch(&mut worker, g(), KeyCommand::Open, |_| {}).is_none());
        assert!(worker.is_some());
    }

    #[test]
    fn notice_kinds_are_fixed_words_without_provider() {
        let kind = |n| notice_kind(&n);
        assert_eq!(kind(KeyNotice::Saved(ProviderKind::OpenAi)), "saved");
        assert_eq!(kind(KeyNotice::Removed(ProviderKind::OpenAi)), "removed");
        assert_eq!(
            kind(KeyNotice::KeyNotRequired(ProviderKind::Ollama)),
            "key not required"
        );
        assert_eq!(
            kind(KeyNotice::Store(SecretStoreError::Unavailable)),
            "keychain failure"
        );
    }

    #[test]
    fn no_vault_refuses_every_call() {
        let mut vault = NoVault;
        let key = ApiKey::parse("sk-vigie-witness").expect("valid key");
        assert_eq!(
            vault.store(ProviderKind::Anthropic, key),
            Err(SecretStoreError::Unavailable)
        );
        assert_eq!(
            vault.delete(ProviderKind::Anthropic),
            Err(SecretStoreError::Unavailable)
        );
    }
}
