//! The AI conversation as the loop runs it: panel commands drive the [`AiPanel`] and the
//! [`AiWorker`], worker events drive the panel and the view. Decided here, drawn by the caller,
//! so it runs without a window. No conversation text is logged.

use vigie_app::ai_panel::{AiPanel, AnswerEnd, Phase};
use vigie_app::ui_command::{AiCommand, UiCommand};

use crate::ai::{AiEvent, AiWorker, AiWorkerError, SendId};
use crate::events::ShellEvent;

/// What the caller draws after an AI event.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AiStep {
    /// Render the whole panel.
    Render,
    /// Append this text to the streaming turn.
    Append(String),
    /// Nothing changed on screen.
    Nothing,
}

/// Splits the AI events off and decides them; anything else comes back for the next step.
/// The worker is built by `make_worker` on the first send only. Opening, closing and the key
/// wiring of the panel are not decided here.
pub(crate) fn ai_step(
    panel: &mut AiPanel,
    worker: &mut Option<AiWorker>,
    make_worker: impl FnOnce() -> AiWorker,
    event: ShellEvent,
) -> Result<AiStep, ShellEvent> {
    Ok(match event {
        ShellEvent::Ui(Ok(UiCommand::Ai(command))) => match command {
            AiCommand::Send(text) => match panel.send(text.as_str()) {
                Ok((provider, conversation)) => {
                    let started = worker
                        .get_or_insert_with(make_worker)
                        .send(provider, conversation);
                    on_started(panel, &started, &crate::report);
                    AiStep::Render
                }
                // The refusal's notice is in the panel; no worker, no thread, no connection.
                Err(_) => AiStep::Render,
            },
            AiCommand::Stop => {
                // A cancel that finds the end already decided leaves the turn to that end, so
                // a complete answer is not marked stopped.
                if worker.as_mut().is_none_or(AiWorker::cancel) {
                    let _was_running: bool = panel.stop();
                }
                AiStep::Render
            }
            AiCommand::NewConversation => {
                // Cancel first: the turns go only once the send cannot reach them.
                if let Some(worker) = worker {
                    let _posted: bool = worker.cancel();
                    // The cleared conversation has no reader for a queued end or its text.
                    worker.forget();
                }
                let _was_sending: bool = panel.new_conversation();
                AiStep::Render
            }
            AiCommand::Select(provider) => {
                panel.select(Some(provider));
                AiStep::Render
            }
            AiCommand::Open | AiCommand::Close | AiCommand::Toggle => AiStep::Nothing,
        },
        // A notification from the view: nothing to decide, nothing to draw.
        ShellEvent::Ui(Ok(
            UiCommand::AiPanelShown | UiCommand::InterfaceShown | UiCommand::Conceal,
        )) => AiStep::Nothing,
        ShellEvent::Ai(AiEvent::Ready(id)) => match take_active(panel, worker.as_ref(), id) {
            Some(text) => {
                panel.append(&text);
                AiStep::Append(text)
            }
            None => AiStep::Nothing,
        },
        ShellEvent::Ai(AiEvent::End(id, end)) => {
            match worker.as_mut().filter(|w| w.is_active(id)) {
                Some(w) => {
                    // The text still in the mailbox comes before the end.
                    if let Some(text) = take_active(panel, Some(w), id) {
                        panel.append(&text);
                    }
                    w.handled(id);
                    panel.end(end);
                    AiStep::Render
                }
                None => AiStep::Nothing,
            }
        }
        other @ (ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown) => return Err(other),
    })
}

/// A send that could not start ends the turn as interrupted and is reported; the browser goes on.
fn on_started(
    panel: &mut AiPanel,
    started: &Result<SendId, AiWorkerError>,
    report: &dyn Fn(&dyn std::fmt::Display),
) {
    if let Err(error) = started {
        report(error);
        panel.end(AnswerEnd::Interrupted);
    }
}

/// The text pending for `id`, only while the panel is waiting for an answer: a send that
/// outlives its conversation (new conversation after its end was decided) is drained and dropped.
fn take_active(panel: &AiPanel, worker: Option<&AiWorker>, id: SendId) -> Option<String> {
    let text = worker?.take(id)?;
    (panel.phase() != Phase::Idle).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use vigie_app::ai::{AnswerChunk, MessageText, ProviderKind};
    use vigie_app::ai_panel::TurnState;
    use vigie_app::ports::StreamEnd;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    type Events = Receiver<AiEvent>;

    fn ui(command: AiCommand) -> ShellEvent {
        ShellEvent::Ui(Ok(UiCommand::Ai(command)))
    }

    fn send(text: &str) -> ShellEvent {
        ui(AiCommand::Send(MessageText::parse(text).unwrap()))
    }

    /// A panel and a lazily built worker whose events land in a channel; its run emits
    /// `chunks`, then either ends with `Done` or waits for the cancel.
    struct Fixture {
        panel: AiPanel,
        worker: Option<AiWorker>,
        chunks: &'static [&'static str],
        finish: bool,
        tx: mpsc::Sender<AiEvent>,
        built: Cell<u32>,
        events: Events,
    }

    impl Fixture {
        fn new(chunks: &'static [&'static str], finish: bool) -> Self {
            let (tx, events) = mpsc::channel();
            Self {
                panel: AiPanel::new(Some(ProviderKind::Ollama)),
                worker: None,
                chunks,
                finish,
                tx,
                built: Cell::new(0),
                events,
            }
        }

        fn step(&mut self, event: ShellEvent) -> AiStep {
            let (chunks, finish) = (self.chunks, self.finish);
            let tx = self.tx.clone();
            let built = &self.built;
            let make = || {
                built.set(built.get().saturating_add(1));
                AiWorker::with_parts(
                    move |posted| {
                        tx.send(posted).ok();
                    },
                    |_| {},
                    move |_, _, cancel, on_chunk| {
                        for chunk in chunks {
                            on_chunk(AnswerChunk::new(*chunk));
                        }
                        while !finish && !cancel.is_cancelled() {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Ok(if finish {
                            StreamEnd::Done
                        } else {
                            StreamEnd::Cancelled
                        })
                    },
                )
            };
            ai_step(&mut self.panel, &mut self.worker, make, event).unwrap()
        }

        fn next(&self) -> AiEvent {
            self.events.recv_timeout(WAIT).unwrap()
        }

        fn last_turn(&self) -> (String, TurnState) {
            let turn = self.panel.turns().last().unwrap();
            (turn.text.clone(), turn.state)
        }
    }

    #[test]
    fn the_panel_shown_notification_changes_nothing() {
        let mut panel = AiPanel::new(None);
        let before = panel.view().open;
        let mut worker = None;
        let step = ai_step(
            &mut panel,
            &mut worker,
            no_worker,
            ShellEvent::Ui(Ok(UiCommand::AiPanelShown)),
        );
        assert!(matches!(step, Ok(AiStep::Nothing)));
        assert_eq!(panel.view().open, before);
        assert!(worker.is_none());
    }

    #[test]
    fn the_interface_shown_notification_changes_nothing() {
        let mut panel = AiPanel::new(None);
        let before = panel.view().open;
        let mut worker = None;
        let step = ai_step(
            &mut panel,
            &mut worker,
            no_worker,
            ShellEvent::Ui(Ok(UiCommand::InterfaceShown)),
        );
        assert!(matches!(step, Ok(AiStep::Nothing)));
        assert_eq!(panel.view().open, before);
        assert!(worker.is_none());
    }

    #[test]
    fn opening_the_panel_builds_no_worker() {
        let mut panel = AiPanel::new(None);
        let mut worker = None;
        let built = Cell::new(false);
        let step = ai_step(
            &mut panel,
            &mut worker,
            || {
                built.set(true);
                no_worker()
            },
            ui(AiCommand::Open),
        );
        assert!(matches!(step, Ok(AiStep::Nothing)));
        assert!(!built.get());
        assert!(worker.is_none());
    }

    #[test]
    fn nothing_is_built_before_a_send() {
        let mut f = Fixture::new(&[], false);
        assert_eq!(f.step(ui(AiCommand::Stop)), AiStep::Render);
        assert_eq!(f.step(ui(AiCommand::NewConversation)), AiStep::Render);
        assert!(f.worker.is_none());
        assert_eq!(f.built.get(), 0);
    }

    #[test]
    fn an_accepted_send_starts_the_worker_and_renders_both_turns() {
        let mut f = Fixture::new(&[], false);
        assert_eq!(f.step(send("hi")), AiStep::Render);
        assert!(f.worker.is_some());
        assert_eq!(f.panel.turns().len(), 2);
        assert_eq!(f.last_turn().1, TurnState::Streaming);
    }

    #[test]
    fn a_refusal_starts_nothing() {
        let mut f = Fixture::new(&[], false);
        f.panel.select(None);
        assert_eq!(f.step(send("hi")), AiStep::Render);
        assert!(f.worker.is_none(), "no worker, so no thread");
        assert_eq!(f.built.get(), 0);
        assert_eq!(f.panel.turns(), []);
    }

    #[test]
    fn ready_appends_the_text_once() {
        let mut f = Fixture::new(&["ab"], false);
        f.step(send("hi"));
        let ready = f.next();
        assert!(matches!(ready, AiEvent::Ready(_)));
        assert_eq!(f.step(ShellEvent::Ai(ready)), AiStep::Append("ab".into()));
        assert_eq!(f.last_turn().0, "ab");
    }

    #[test]
    fn a_stale_id_changes_nothing() {
        let mut f = Fixture::new(&["a"], false);
        f.step(send("hi"));
        let AiEvent::Ready(id) = f.next() else {
            panic!("ready first")
        };
        f.step(ui(AiCommand::Stop));
        f.step(send("again"));
        assert_eq!(f.step(ShellEvent::Ai(AiEvent::Ready(id))), AiStep::Nothing);
        let end = AiEvent::End(id, AnswerEnd::Finished(StreamEnd::Done));
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Nothing);
        assert_eq!(f.last_turn().1, TurnState::Streaming);
    }

    #[test]
    fn the_end_drains_the_text_then_maps_the_outcome() {
        let mut f = Fixture::new(&["tail"], true);
        f.step(send("hi"));
        let _ready = f.next();
        let end = f.next();
        assert!(matches!(end, AiEvent::End(..)));
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Render);
        assert_eq!(f.last_turn(), ("tail".to_owned(), TurnState::Complete));
    }

    #[test]
    fn a_failed_end_keeps_the_notice() {
        let mut f = Fixture::new(&["x"], false);
        f.step(send("hi"));
        let AiEvent::Ready(id) = f.next() else {
            panic!("ready first")
        };
        let end = AiEvent::End(id, AnswerEnd::Interrupted);
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Render);
        assert!(matches!(f.last_turn().1, TurnState::Failed(_)));
    }

    #[test]
    fn stop_shows_the_turn_stopped_at_once() {
        let mut f = Fixture::new(&["part"], false);
        f.step(send("hi"));
        let ready = f.next();
        f.step(ShellEvent::Ai(ready));
        assert_eq!(f.step(ui(AiCommand::Stop)), AiStep::Render);
        assert_eq!(f.last_turn(), ("part".to_owned(), TurnState::Stopped));
        assert_eq!(f.panel.phase(), Phase::Idle);
    }

    #[test]
    fn stop_after_the_end_was_decided_completes_the_turn() {
        let mut f = Fixture::new(&["tail"], true);
        f.step(send("hi"));
        // The thread has decided its end, which sits in the queue, unhandled.
        let ready = f.next();
        let end = f.next();
        assert!(matches!(
            end,
            AiEvent::End(_, AnswerEnd::Finished(StreamEnd::Done))
        ));
        assert!(matches!(ready, AiEvent::Ready(_)));
        f.step(ui(AiCommand::Stop));
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Render);
        assert_eq!(f.last_turn(), ("tail".to_owned(), TurnState::Complete));
    }

    #[test]
    fn a_new_conversation_cancels_the_send_before_clearing() {
        let mut f = Fixture::new(&["x"], false);
        f.step(send("hi"));
        let _ready = f.next();
        assert_eq!(f.step(ui(AiCommand::NewConversation)), AiStep::Render);
        // `cancel` posted the end of the cancelled send.
        assert!(matches!(
            f.next(),
            AiEvent::End(_, AnswerEnd::Finished(StreamEnd::Cancelled))
        ));
        assert_eq!(f.panel.turns(), []);
        assert_eq!(f.panel.phase(), Phase::Idle);
    }

    #[test]
    fn a_spawn_failure_ends_the_turn_interrupted() {
        let mut p = AiPanel::new(Some(ProviderKind::Ollama));
        p.send("hi").unwrap();
        let reported = std::cell::RefCell::new(Vec::new());
        on_started(
            &mut p,
            &Err(AiWorkerError::Spawn(std::io::Error::other("no thread"))),
            &|m| reported.borrow_mut().push(m.to_string()),
        );
        assert_eq!(reported.borrow().len(), 1);
        assert!(
            reported.borrow()[0].contains("could not start"),
            "{:?}",
            reported.borrow()
        );
        assert_eq!(p.phase(), Phase::Idle);
        assert!(matches!(
            p.turns().last().map(|t| t.state),
            Some(TurnState::Failed(_))
        ));
    }

    #[test]
    fn a_handled_end_leaves_no_active_send() {
        let mut f = Fixture::new(&[], true);
        f.step(send("hi"));
        let AiEvent::End(id, _) = f.next() else {
            panic!("end first, nothing was chunked")
        };
        let end = AiEvent::End(id, AnswerEnd::Finished(StreamEnd::Done));
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Render);
        assert!(!f.worker.as_ref().unwrap().is_active(id));
    }

    #[test]
    fn an_end_queued_before_a_new_conversation_renders_nothing() {
        let mut f = Fixture::new(&["a"], true);
        f.step(send("hi"));
        let _ready = f.next();
        let end = f.next(); // decided and queued, not yet handled
        f.step(ui(AiCommand::NewConversation));
        assert_eq!(f.step(ShellEvent::Ai(end)), AiStep::Nothing);
    }

    #[test]
    fn close_leaves_the_send_running() {
        let mut f = Fixture::new(&["x"], false);
        f.step(send("hi"));
        let _ready = f.next();
        assert_eq!(f.step(ui(AiCommand::Close)), AiStep::Nothing);
        assert_eq!(f.panel.phase(), Phase::Sending(ProviderKind::Ollama));
        assert!(f.worker.as_ref().is_some());
        assert!(f.events.recv_timeout(Duration::from_millis(100)).is_err());
    }

    /// A worker factory for steps that must not build one: the run is never reached.
    fn no_worker() -> AiWorker {
        AiWorker::with_parts(|_| {}, |_| {}, |_, _, _, _| Ok(StreamEnd::Done))
    }

    #[test]
    fn other_events_come_back() {
        let mut p = AiPanel::new(Some(ProviderKind::Ollama));
        let got = ai_step(&mut p, &mut None, no_worker, ShellEvent::Shutdown);
        assert!(matches!(got, Err(ShellEvent::Shutdown)));
        let other = ai_step(&mut p, &mut None, no_worker, ShellEvent::KeysStopped);
        assert!(matches!(other, Err(ShellEvent::KeysStopped)));
    }
}
