//! In-memory state of the AI panel: provider choice, turns, one send at a time (ADR-0013 §2).

use crate::ai::{Conversation, Message, MessageText, MessageTextError, ProviderKind, Role};
use crate::keys_view::{KeyState, KeychainState, KeysView};
use crate::ports::StreamEnd;
use crate::send_to_model::SendError;

/// Whether an answer is being streamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is running.
    Idle,
    /// A send is running: its assistant turn is `Streaming`.
    Sending,
}

/// How an answer ended, when it did not complete normally or at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerEnd {
    /// The stream ended without failing.
    Finished(StreamEnd),
    /// The send failed.
    Failed(SendError),
    /// The sending thread vanished without a result.
    Interrupted,
}

/// State of one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnState {
    /// Fully received.
    Complete,
    /// Still receiving chunks.
    Streaming,
    /// Cancelled by the user.
    Stopped,
    /// Ended badly; the partial text is kept.
    Failed(AnswerEnd),
}

/// One turn shown in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// Author.
    pub role: Role,
    /// Text as received, untransformed.
    pub text: String,
    /// State.
    pub state: TurnState,
}

/// Why a message was not sent. Nothing changed in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendRefusal {
    /// No provider is selected.
    #[error("no provider selected")]
    NoProvider,
    /// An answer is already being streamed.
    #[error("an answer is already being streamed")]
    Busy,
    /// The selected provider needs a key and none is stored.
    #[error("no API key stored for this provider")]
    KeyMissing(ProviderKind),
    /// The conversation would exceed its limits.
    #[error("the conversation is full")]
    ConversationFull,
    /// The message itself is empty or too long.
    #[error(transparent)]
    InvalidMessage(MessageTextError),
}

/// State of the AI panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiPanel {
    selected: Option<ProviderKind>,
    keys: Option<KeysView>,
    turns: Vec<Turn>,
    phase: Phase,
}

impl AiPanel {
    /// A panel with no turn, `default` selected.
    #[must_use]
    pub fn new(default: Option<ProviderKind>) -> Self {
        Self {
            selected: default,
            keys: None,
            turns: Vec::new(),
            phase: Phase::Idle,
        }
    }

    /// The selected provider.
    #[must_use]
    pub fn selected(&self) -> Option<ProviderKind> {
        self.selected
    }

    /// Selects a provider (or none).
    pub fn select(&mut self, provider: Option<ProviderKind>) {
        self.selected = provider;
    }

    /// Replaces the known key snapshot. Before the first one, nothing is refused for a key.
    pub fn set_keys(&mut self, keys: KeysView) {
        self.keys = Some(keys);
    }

    /// The turns, oldest first.
    #[must_use]
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// The phase.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Refused only when the vault answered and says this keyed provider has no key
    /// (ADR-0013 §5); an unknown or unreadable vault lets the send through.
    fn key_missing(&self, provider: ProviderKind) -> bool {
        provider.requires_api_key()
            && self.keys.as_ref().is_some_and(|k| {
                k.keychain == KeychainState::Available
                    && k.rows
                        .iter()
                        .any(|r| r.provider == provider && r.state == KeyState::NotConfigured)
            })
    }

    /// Starts a send: adds the user turn and an empty streaming assistant turn.
    /// Returns the provider and the conversation to send (earlier exchanges that got no
    /// answer are left out).
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; the panel is unchanged.
    pub fn send(&mut self, text: &str) -> Result<(ProviderKind, Conversation), SendRefusal> {
        if self.phase == Phase::Sending {
            return Err(SendRefusal::Busy);
        }
        let provider = self.selected.ok_or(SendRefusal::NoProvider)?;
        if self.key_missing(provider) {
            return Err(SendRefusal::KeyMissing(provider));
        }
        let user = MessageText::parse(text).map_err(SendRefusal::InvalidMessage)?;
        let shown = user.as_str().to_owned();
        let conversation = self.context_with(user)?;
        self.turns.push(Turn {
            role: Role::User,
            text: shown,
            state: TurnState::Complete,
        });
        self.turns.push(Turn {
            role: Role::Assistant,
            text: String::new(),
            state: TurnState::Streaming,
        });
        self.phase = Phase::Sending;
        Ok((provider, conversation))
    }

    fn context_with(&self, user: MessageText) -> Result<Conversation, SendRefusal> {
        let mut messages = Vec::new();
        for pair in self.turns.chunks(2) {
            let [asked, answered] = pair else { continue };
            let answered_ok = answered.state == TurnState::Complete;
            if !answered_ok && answered.text.trim().is_empty() {
                continue;
            }
            let asked =
                MessageText::parse(&asked.text).map_err(|_| SendRefusal::ConversationFull)?;
            let answered = MessageText::from_answer(answered.text.clone())
                .map_err(|_| SendRefusal::ConversationFull)?;
            messages.push(Message {
                role: Role::User,
                text: asked,
            });
            messages.push(Message {
                role: Role::Assistant,
                text: answered,
            });
        }
        messages.push(Message {
            role: Role::User,
            text: user,
        });
        Conversation::new(messages).map_err(|_| SendRefusal::ConversationFull)
    }

    /// Appends a chunk to the streaming turn. Ignored when idle.
    pub fn append(&mut self, chunk: &str) {
        if self.phase != Phase::Sending {
            return;
        }
        if let Some(turn) = self.turns.last_mut() {
            turn.text.push_str(chunk);
        }
    }

    /// Ends the running answer. Ignored when idle.
    pub fn end(&mut self, end: AnswerEnd) {
        let state = match end {
            AnswerEnd::Finished(StreamEnd::Done) => TurnState::Complete,
            AnswerEnd::Finished(StreamEnd::Cancelled) => TurnState::Stopped,
            AnswerEnd::Finished(StreamEnd::Truncated | StreamEnd::Refused)
            | AnswerEnd::Failed(_)
            | AnswerEnd::Interrupted => TurnState::Failed(end),
        };
        self.finish(state);
    }

    fn finish(&mut self, state: TurnState) -> bool {
        if self.phase != Phase::Sending {
            return false;
        }
        if let Some(turn) = self.turns.last_mut() {
            turn.state = state;
        }
        self.phase = Phase::Idle;
        true
    }

    /// Stops the running answer, keeping its partial text. `false` when idle.
    #[must_use]
    pub fn stop(&mut self) -> bool {
        self.finish(TurnState::Stopped)
    }

    /// Clears the turns, keeps the selection. Returns whether a send was running, so the
    /// caller can cancel it.
    #[must_use]
    pub fn new_conversation(&mut self) -> bool {
        let was_sending = self.phase == Phase::Sending;
        self.turns.clear();
        self.phase = Phase::Idle;
        was_sending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{MAX_MESSAGE_BYTES, MAX_MESSAGES};
    use crate::keys_view::KeyRow;
    use proptest::prelude::*;

    fn view(keychain: KeychainState, rows: &[(ProviderKind, KeyState)]) -> KeysView {
        KeysView {
            keychain,
            rows: rows
                .iter()
                .map(|&(provider, state)| KeyRow { provider, state })
                .collect(),
            notice: None,
        }
    }

    fn keyed(kind: ProviderKind) -> AiPanel {
        let mut p = AiPanel::new(Some(kind));
        p.set_keys(view(
            KeychainState::Available,
            &[(kind, KeyState::Configured)],
        ));
        p
    }

    fn exchange(p: &mut AiPanel, q: &str, a: &str) {
        p.send(q).unwrap();
        p.append(a);
        p.end(AnswerEnd::Finished(StreamEnd::Done));
    }

    #[test]
    fn new_panel_is_empty() {
        let p = AiPanel::new(Some(ProviderKind::Ollama));
        assert_eq!(p.turns(), []);
        assert_eq!(p.phase(), Phase::Idle);
        assert_eq!(p.selected(), Some(ProviderKind::Ollama));
    }

    #[test]
    fn no_provider_refused() {
        let mut p = AiPanel::new(None);
        assert_eq!(p.send("hi").unwrap_err(), SendRefusal::NoProvider);
        assert_eq!(p.turns(), []);
    }

    #[test]
    fn missing_key_refused_when_vault_answers() {
        let mut p = AiPanel::new(Some(ProviderKind::OpenAi));
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::OpenAi, KeyState::NotConfigured)],
        ));
        assert_eq!(
            p.send("hi").unwrap_err(),
            SendRefusal::KeyMissing(ProviderKind::OpenAi)
        );
        assert_eq!(p.turns(), []);
    }

    #[test]
    fn unknown_or_unreadable_keys_let_send_through() {
        let mut fresh = AiPanel::new(Some(ProviderKind::OpenAi));
        assert!(fresh.send("no snapshot").is_ok());
        for keychain in [KeychainState::Unavailable, KeychainState::AccessDenied] {
            let mut locked = AiPanel::new(Some(ProviderKind::OpenAi));
            locked.set_keys(view(
                keychain,
                &[(ProviderKind::OpenAi, KeyState::NotConfigured)],
            ));
            assert!(locked.send("locked").is_ok());
        }
        let mut unlisted = AiPanel::new(Some(ProviderKind::OpenAi));
        unlisted.set_keys(view(KeychainState::Available, &[]));
        assert!(unlisted.send("not listed").is_ok());
    }

    #[test]
    fn ollama_never_refused_for_a_key() {
        let mut o = AiPanel::new(Some(ProviderKind::Ollama));
        o.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::Ollama, KeyState::NotConfigured)],
        ));
        assert!(o.send("hi").is_ok());
    }

    #[test]
    fn select_changes_provider() {
        let mut p = AiPanel::new(None);
        p.select(Some(ProviderKind::Mistral));
        assert_eq!(p.selected(), Some(ProviderKind::Mistral));
        p.select(None);
        assert_eq!(p.selected(), None);
    }

    #[test]
    fn answer_bytes_kept_user_text_trimmed() {
        let mut p = keyed(ProviderKind::Anthropic);
        exchange(&mut p, "  q  ", " a ");
        assert_eq!(p.turns()[0].text, "q");
        let (_, conv) = p.send("n").unwrap();
        assert_eq!(conv.messages()[0].text.as_str(), "q");
        assert_eq!(conv.messages()[1].text.as_str(), " a ");
    }

    #[test]
    fn invalid_text_refused() {
        let mut p = keyed(ProviderKind::Anthropic);
        assert_eq!(
            p.send("  ").unwrap_err(),
            SendRefusal::InvalidMessage(MessageTextError::Empty)
        );
        assert_eq!(p.turns(), []);
    }

    #[test]
    fn send_adds_turns_and_enters_sending() {
        let mut p = keyed(ProviderKind::Anthropic);
        let (kind, conv) = p.send("hello").unwrap();
        assert_eq!(kind, ProviderKind::Anthropic);
        assert_eq!(conv.messages().len(), 1);
        assert_eq!(conv.messages()[0].text.as_str(), "hello");
        assert_eq!(p.phase(), Phase::Sending);
        assert_eq!(p.turns().len(), 2);
        assert_eq!(p.turns()[0].state, TurnState::Complete);
        assert_eq!(p.turns()[1].state, TurnState::Streaming);
        assert_eq!(p.turns()[1].text, "");
    }

    #[test]
    fn busy_while_sending() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("a").unwrap();
        assert_eq!(p.send("b").unwrap_err(), SendRefusal::Busy);
        assert_eq!(p.turns().len(), 2);
    }

    #[test]
    fn third_message_carries_five() {
        let mut p = keyed(ProviderKind::Anthropic);
        exchange(&mut p, "1", "a");
        exchange(&mut p, "2", "b");
        let (_, conv) = p.send("3").unwrap();
        let got: Vec<_> = conv
            .messages()
            .iter()
            .map(|m| (m.role, m.text.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (Role::User, "1"),
                (Role::Assistant, "a"),
                (Role::User, "2"),
                (Role::Assistant, "b"),
                (Role::User, "3")
            ]
        );
    }

    #[test]
    fn append_concatenates_and_is_ignored_idle() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.append("x");
        assert_eq!(p.turns(), []);
        p.send("q").unwrap();
        p.append("a");
        p.append("b");
        assert_eq!(p.turns()[1].text, "ab");
    }

    #[test]
    fn end_maps_states() {
        let cases = [
            (AnswerEnd::Finished(StreamEnd::Done), TurnState::Complete),
            (
                AnswerEnd::Finished(StreamEnd::Cancelled),
                TurnState::Stopped,
            ),
            (
                AnswerEnd::Finished(StreamEnd::Truncated),
                TurnState::Failed(AnswerEnd::Finished(StreamEnd::Truncated)),
            ),
            (
                AnswerEnd::Finished(StreamEnd::Refused),
                TurnState::Failed(AnswerEnd::Finished(StreamEnd::Refused)),
            ),
            (
                AnswerEnd::Failed(SendError::KeyMissing),
                TurnState::Failed(AnswerEnd::Failed(SendError::KeyMissing)),
            ),
            (
                AnswerEnd::Interrupted,
                TurnState::Failed(AnswerEnd::Interrupted),
            ),
        ];
        for (end, state) in cases {
            let mut p = keyed(ProviderKind::Anthropic);
            p.send("q").unwrap();
            p.append("part");
            p.end(end);
            assert_eq!(p.turns()[1].state, state);
            assert_eq!(p.turns()[1].text, "part");
            assert_eq!(p.phase(), Phase::Idle);
        }
    }

    #[test]
    fn end_idle_ignored() {
        let mut p = keyed(ProviderKind::Anthropic);
        exchange(&mut p, "q", "a");
        p.end(AnswerEnd::Interrupted);
        assert_eq!(p.turns()[1].state, TurnState::Complete);
    }

    #[test]
    fn stop_works_once() {
        let mut p = keyed(ProviderKind::Anthropic);
        assert!(!p.stop());
        p.send("q").unwrap();
        p.append("par");
        assert!(p.stop());
        assert_eq!(p.turns()[1].state, TurnState::Stopped);
        assert_eq!(p.turns()[1].text, "par");
        assert_eq!(p.phase(), Phase::Idle);
        assert!(!p.stop());
    }

    #[test]
    fn empty_unfinished_exchange_dropped_partial_kept() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("lost").unwrap();
        p.end(AnswerEnd::Interrupted);
        p.send("kept").unwrap();
        p.append("half");
        assert!(p.stop());
        let (_, conv) = p.send("next").unwrap();
        let texts: Vec<_> = conv.messages().iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["kept", "half", "next"]);
    }

    #[test]
    fn new_conversation_resets() {
        let mut p = keyed(ProviderKind::Anthropic);
        assert!(!p.new_conversation());
        p.send("q").unwrap();
        assert!(p.new_conversation());
        assert_eq!(p.turns(), []);
        assert_eq!(p.phase(), Phase::Idle);
        assert_eq!(p.selected(), Some(ProviderKind::Anthropic));
    }

    #[test]
    fn too_many_messages_refused_unchanged() {
        let mut p = keyed(ProviderKind::Anthropic);
        for _ in 0..MAX_MESSAGES / 2 {
            exchange(&mut p, "q", "a");
        }
        let before = p.clone();
        assert_eq!(p.send("q").unwrap_err(), SendRefusal::ConversationFull);
        assert_eq!(p, before);
    }

    #[test]
    fn too_many_bytes_refused_unchanged() {
        let mut p = keyed(ProviderKind::Anthropic);
        let big = "x".repeat(MAX_MESSAGE_BYTES);
        let mut guard = 0;
        while p.send("q").is_ok() {
            p.append(&big);
            p.end(AnswerEnd::Finished(StreamEnd::Done));
            guard += 1;
            assert!(guard <= MAX_MESSAGES, "byte limit never hit");
        }
        let before = p.clone();
        assert_eq!(p.send("q").unwrap_err(), SendRefusal::ConversationFull);
        assert_eq!(p, before);
        assert!(guard < MAX_MESSAGES / 2, "refused by count, not bytes");
    }

    #[test]
    fn complete_blank_answer_is_full_not_panic() {
        let mut p = keyed(ProviderKind::Anthropic);
        exchange(&mut p, "q", "  ");
        assert_eq!(p.send("q").unwrap_err(), SendRefusal::ConversationFull);
    }

    #[test]
    fn html_stored_verbatim() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("q").unwrap();
        p.append("<script>alert(1)</script>&amp;");
        assert_eq!(p.turns()[1].text, "<script>alert(1)</script>&amp;");
    }

    #[derive(Debug, Clone)]
    enum Op {
        Send(String),
        Append(String),
        End(u8),
        Stop,
        New,
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            "[a-z ]{0,6}".prop_map(Op::Send),
            "[a-z]{0,4}".prop_map(Op::Append),
            (0_u8..6).prop_map(Op::End),
            Just(Op::Stop),
            Just(Op::New),
        ]
    }

    proptest! {
        #[test]
        fn invariants_hold(ops in proptest::collection::vec(op(), 0..40)) {
            let mut p = keyed(ProviderKind::Mistral);
            for o in ops {
                let sending = p.phase() == Phase::Sending;
                match o {
                    Op::Send(t) => {
                        if let Ok((_, c)) = p.send(&t) {
                            let m = c.messages();
                            prop_assert_eq!(m.first().map(|x| x.role), Some(Role::User));
                            prop_assert_eq!(m.last().map(|x| x.role), Some(Role::User));
                            let alternating = m.iter().enumerate().all(|(i, x)| {
                                x.role == if i % 2 == 0 { Role::User } else { Role::Assistant }
                            });
                            prop_assert!(alternating);
                        }
                    }
                    Op::Append(t) => p.append(&t),
                    Op::End(n) => p.end(match n {
                        0 => AnswerEnd::Finished(StreamEnd::Done),
                        1 => AnswerEnd::Finished(StreamEnd::Cancelled),
                        2 => AnswerEnd::Finished(StreamEnd::Truncated),
                        3 => AnswerEnd::Finished(StreamEnd::Refused),
                        4 => AnswerEnd::Failed(SendError::AnswerTooLong),
                        _ => AnswerEnd::Interrupted,
                    }),
                    Op::Stop => prop_assert_eq!(p.stop(), sending),
                    Op::New => prop_assert_eq!(p.new_conversation(), sending),
                }
                let streaming = p.turns().iter().filter(|t| t.state == TurnState::Streaming).count();
                prop_assert!(streaming <= 1);
                prop_assert_eq!(streaming == 1, p.phase() == Phase::Sending);
            }
        }
    }
}
