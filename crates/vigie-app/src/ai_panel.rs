//! In-memory state of the AI panel: provider choice, turns, one send at a time (ADR-0013 §2).

use crate::ai::{
    Conversation, MAX_MESSAGES, Message, MessageText, MessageTextError, ProviderKind, Role,
};
use crate::keys_view::{KeyNotice, KeyState, KeychainState, KeysView};
use crate::ports::{LlmError, SecretStoreError, StreamEnd};
use crate::send_to_model::SendError;

/// Whether an answer is being streamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing is running.
    Idle,
    /// A send to this provider is running: its assistant turn is `Streaming`.
    Sending(ProviderKind),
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
    Failed(AiNotice),
}

/// What a notice is about, as far as keys go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyScope {
    /// One provider's key.
    Provider(ProviderKind),
    /// The vault, whatever the provider; holds the vault state the notice describes.
    Vault(KeychainState),
    /// Not about keys.
    Other,
}

/// One user-facing category per failure or refusal. Vigie writes the message for each
/// (epic #704); nothing here comes from a provider or holds a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiNotice {
    /// No provider is selected.
    ChooseProvider,
    /// The provider needs a key and none is stored.
    KeyMissing(ProviderKind),
    /// The conversation is full; start a new one.
    ConversationFull,
    /// The keychain is locked or refused access.
    KeychainLocked,
    /// The keychain does not answer.
    KeychainUnavailable,
    /// The stored key cannot be read.
    KeyUnreadable(ProviderKind),
    /// The settings are invalid.
    SettingsInvalid,
    /// The provider refused the key.
    InvalidKey(ProviderKind),
    /// Quota or rate limit reached.
    QuotaOrRateLimit(ProviderKind),
    /// The provider cannot be reached.
    Unreachable(ProviderKind),
    /// The local Ollama server is not running.
    OllamaNotRunning,
    /// The provider does not know the model.
    ModelUnknown(ProviderKind),
    /// The provider rejected the request.
    Rejected(ProviderKind),
    /// The provider failed on its side.
    ProviderFailure(ProviderKind),
    /// The provider's stream was cut in the middle of an answer.
    StreamCut(ProviderKind),
    /// Vigie's sending thread stopped without a result.
    Interrupted,
    /// The provider answer could not be understood.
    MalformedAnswer(ProviderKind),
    /// The answer exceeded the size limit.
    AnswerTooLong,
    /// The model stopped before finishing.
    Truncated,
    /// The provider refused or filtered the answer.
    Refused(ProviderKind),
}

impl AiNotice {
    /// The notice a refused send stores. Only `ConversationFull`: `ChooseProvider` and
    /// `KeyMissing` are derived by `view()` and never stored by a refusal, and busy or invalid text is
    /// handled by the view. For `None`, the stored notice is kept.
    #[must_use]
    pub fn from_refusal(refusal: SendRefusal) -> Option<Self> {
        match refusal {
            SendRefusal::ConversationFull => Some(Self::ConversationFull),
            SendRefusal::NoProvider
            | SendRefusal::KeyMissing(_)
            | SendRefusal::Busy
            | SendRefusal::InvalidMessage(_) => None,
        }
    }

    /// What a notice is about, for deciding when a key change makes it stale.
    fn key_scope(self) -> KeyScope {
        match self {
            Self::KeyMissing(p) | Self::KeyUnreadable(p) | Self::InvalidKey(p) => {
                KeyScope::Provider(p)
            }
            Self::KeychainLocked => KeyScope::Vault(KeychainState::AccessDenied),
            Self::KeychainUnavailable => KeyScope::Vault(KeychainState::Unavailable),
            Self::ChooseProvider
            | Self::ConversationFull
            | Self::SettingsInvalid
            | Self::QuotaOrRateLimit(_)
            | Self::Unreachable(_)
            | Self::OllamaNotRunning
            | Self::ModelUnknown(_)
            | Self::Rejected(_)
            | Self::ProviderFailure(_)
            | Self::StreamCut(_)
            | Self::Interrupted
            | Self::MalformedAnswer(_)
            | Self::AnswerTooLong
            | Self::Truncated
            | Self::Refused(_) => KeyScope::Other,
        }
    }

    /// The notice for a failed send to `provider`.
    #[must_use]
    pub fn from_send_error(provider: ProviderKind, error: SendError) -> Self {
        match error {
            SendError::KeyMissing => Self::KeyMissing(provider),
            SendError::Keychain(e) => match e {
                SecretStoreError::AccessDenied => Self::KeychainLocked,
                SecretStoreError::Unavailable | SecretStoreError::Failed => {
                    Self::KeychainUnavailable
                }
                SecretStoreError::Malformed => Self::KeyUnreadable(provider),
            },
            SendError::Settings(_) => Self::SettingsInvalid,
            SendError::Provider(e) => match e {
                LlmError::InvalidKey => Self::InvalidKey(provider),
                LlmError::QuotaOrRateLimit => Self::QuotaOrRateLimit(provider),
                LlmError::Unreachable if provider == ProviderKind::Ollama => Self::OllamaNotRunning,
                LlmError::Unreachable => Self::Unreachable(provider),
                LlmError::ModelUnknown => Self::ModelUnknown(provider),
                LlmError::Rejected => Self::Rejected(provider),
                LlmError::ProviderFailure => Self::ProviderFailure(provider),
                LlmError::Interrupted => Self::StreamCut(provider),
                LlmError::MalformedAnswer => Self::MalformedAnswer(provider),
            },
            SendError::AnswerTooLong => Self::AnswerTooLong,
        }
    }

    /// The notice for the end of an answer from `provider`. `None` when it ended well or
    /// was cancelled.
    #[must_use]
    pub fn from_end(provider: ProviderKind, end: AnswerEnd) -> Option<Self> {
        match end {
            AnswerEnd::Finished(StreamEnd::Done | StreamEnd::Cancelled) => None,
            AnswerEnd::Finished(StreamEnd::Truncated) => Some(Self::Truncated),
            AnswerEnd::Finished(StreamEnd::Refused) => Some(Self::Refused(provider)),
            AnswerEnd::Failed(e) => Some(Self::from_send_error(provider, e)),
            AnswerEnd::Interrupted => Some(Self::Interrupted),
        }
    }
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

/// Why a message was not sent. The turns are unchanged; the stored notice changes only for
/// `ConversationFull` (see [`AiNotice::from_refusal`]).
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
    open: bool,
    notice: Option<AiNotice>,
    /// The last change to the running send's provider key since it started.
    key_change_in_send: Option<KeyNotice>,
}

/// One turn, as the view renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnView<'a> {
    /// Author.
    pub role: Role,
    /// Text as received.
    pub text: &'a str,
    /// State.
    pub state: TurnState,
}

/// What the interface renders for the AI panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiPanelView<'a> {
    /// Whether the panel is shown.
    pub open: bool,
    /// The selected provider.
    pub selected: Option<ProviderKind>,
    /// Key state of every provider, in [`ProviderKind::ALL`] order.
    pub providers: [(ProviderKind, KeyState); 4],
    /// The turns, oldest first.
    pub turns: Vec<TurnView<'a>>,
    /// Whether a send is running.
    pub sending: bool,
    /// What blocks the next send (derived), else the last refusal or failure (stored).
    pub notice: Option<AiNotice>,
    /// Whether this render redraws a rebuilt interface: the interface must not take the focus.
    pub rebuilt: bool,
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
            open: false,
            notice: None,
            key_change_in_send: None,
        }
    }

    /// Shows or hides the panel.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Whether the panel is shown.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Records that the settings could not be read.
    pub fn settings_invalid(&mut self) {
        self.notice = Some(AiNotice::SettingsInvalid);
    }

    /// What the interface renders. The notice is derived first: [`AiNotice::ChooseProvider`]
    /// without a selection, [`AiNotice::KeyMissing`] for a selected keyed provider known to
    /// have no key. Otherwise it is the stored one.
    #[must_use]
    pub fn view(&self) -> AiPanelView<'_> {
        let providers = ProviderKind::ALL.map(|provider| {
            let state = self
                .keys
                .as_ref()
                .and_then(|k| k.state(provider))
                .unwrap_or(if provider.requires_api_key() {
                    KeyState::NotConfigured
                } else {
                    KeyState::NoKeyNeeded
                });
            (provider, state)
        });
        let derived = match self.selected {
            // An invalid settings file is the reason nothing is preselected: say that first.
            None if self.notice == Some(AiNotice::SettingsInvalid) => None,
            None => Some(AiNotice::ChooseProvider),
            Some(p) => self.key_missing(p).then_some(AiNotice::KeyMissing(p)),
        };
        AiPanelView {
            open: self.open,
            selected: self.selected,
            providers,
            turns: self
                .turns
                .iter()
                .map(|t| TurnView {
                    role: t.role,
                    text: &t.text,
                    state: t.state,
                })
                .collect(),
            sending: self.running().is_some(),
            notice: derived.or(self.notice),
            rebuilt: false,
        }
    }

    /// The selected provider.
    #[must_use]
    pub fn selected(&self) -> Option<ProviderKind> {
        self.selected
    }

    /// Selects a provider (or none).
    pub fn select(&mut self, provider: Option<ProviderKind>) {
        if self.selected != provider {
            self.notice = None;
        }
        self.selected = provider;
    }

    /// Replaces the known key snapshot. Before the first one, nothing is refused for a key.
    /// A snapshot's own `notice` is ignored, so replaying one never clears anything: the
    /// shell reports a key command once through [`AiPanel::key_action`].
    ///
    /// Stale rules, for the stored notice:
    /// - a vault notice is stale when the new snapshot's vault state differs from the one it
    ///   describes (see `vault_contradicted`);
    /// - a notice about provider `p` is cleared when `p`'s row changed between two answering
    ///   snapshots;
    /// - `KeyMissing(p)` is also cleared when an answering snapshot follows one that did not
    ///   answer and `p` is configured in it.
    pub fn set_keys(&mut self, keys: KeysView) {
        let stale = match self.notice.map(AiNotice::key_scope) {
            Some(KeyScope::Provider(p)) => self.keys.as_ref().is_some_and(|old| {
                // A failing vault turns every keyed row into `NotConfigured`: that says
                // nothing about the key, so only an answering snapshot can compare.
                if keys.keychain != KeychainState::Available {
                    return false;
                }
                if old.keychain == KeychainState::Available {
                    old.state(p) != keys.state(p)
                } else {
                    matches!(self.notice, Some(AiNotice::KeyMissing(_)))
                        && keys.state(p) == Some(KeyState::Configured)
                }
            }),
            Some(KeyScope::Vault(described)) => keys.keychain != described,
            Some(KeyScope::Other) | None => false,
        };
        if stale {
            self.notice = None;
        }
        self.keys = Some(keys);
    }

    /// Whether the latest snapshot contradicts a vault notice describing `described`. With no
    /// snapshot yet, the notice is kept. The latest snapshot decides, never the order of a
    /// send's failure against it (principle 4: show what blocks the user now).
    fn vault_contradicted(&self, described: KeychainState) -> bool {
        self.keys.as_ref().is_some_and(|k| k.keychain != described)
    }

    /// Reports the outcome of a key command, once. `Saved(p)` clears a stored notice about
    /// `p`'s key; `Removed(p)` clears `InvalidKey(p)` and `KeyUnreadable(p)` (the bad key is
    /// gone) but never `KeyMissing(p)`, which stays true. A vault notice is cleared only when
    /// the latest snapshot contradicts it, whichever the action. A change to the key of the
    /// provider being sent to is remembered, so that [`AiPanel::end`] drops a stale key
    /// notice. Failed actions clear nothing and are not remembered.
    pub fn key_action(&mut self, outcome: KeyNotice) {
        let (KeyNotice::Saved(p) | KeyNotice::Removed(p)) = outcome else {
            return;
        };
        if self.running() == Some(p) {
            self.key_change_in_send = Some(outcome);
        }
        let saved = matches!(outcome, KeyNotice::Saved(_));
        let stale = match self.notice {
            // A removed key leaves `KeyMissing` true.
            Some(AiNotice::KeyMissing(q)) => saved && q == p,
            Some(AiNotice::KeyUnreadable(q) | AiNotice::InvalidKey(q)) => q == p,
            Some(AiNotice::KeychainLocked) => self.vault_contradicted(KeychainState::AccessDenied),
            Some(AiNotice::KeychainUnavailable) => {
                self.vault_contradicted(KeychainState::Unavailable)
            }
            Some(
                AiNotice::ChooseProvider
                | AiNotice::ConversationFull
                | AiNotice::SettingsInvalid
                | AiNotice::QuotaOrRateLimit(_)
                | AiNotice::Unreachable(_)
                | AiNotice::OllamaNotRunning
                | AiNotice::ModelUnknown(_)
                | AiNotice::Rejected(_)
                | AiNotice::ProviderFailure(_)
                | AiNotice::StreamCut(_)
                | AiNotice::Interrupted
                | AiNotice::MalformedAnswer(_)
                | AiNotice::AnswerTooLong
                | AiNotice::Truncated
                | AiNotice::Refused(_),
            )
            | None => false,
        };
        if stale {
            self.notice = None;
        }
    }

    fn running(&self) -> Option<ProviderKind> {
        match self.phase {
            Phase::Sending(provider) => Some(provider),
            Phase::Idle => None,
        }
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
                    && k.state(provider) == Some(KeyState::NotConfigured)
            })
    }

    /// Starts a send: adds the user turn and an empty streaming assistant turn.
    /// Returns the provider and the conversation to send (earlier exchanges that got no
    /// answer are left out).
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; the turns are unchanged, the notice may change.
    pub fn send(&mut self, text: &str) -> Result<(ProviderKind, Conversation), SendRefusal> {
        let sent = self.try_send(text);
        match &sent {
            Ok(_) => self.notice = None,
            Err(refusal) => self.notice = AiNotice::from_refusal(*refusal).or(self.notice),
        }
        sent
    }

    fn try_send(&mut self, text: &str) -> Result<(ProviderKind, Conversation), SendRefusal> {
        if self.running().is_some() {
            return Err(SendRefusal::Busy);
        }
        let provider = self.selected.ok_or(SendRefusal::NoProvider)?;
        if self.key_missing(provider) {
            return Err(SendRefusal::KeyMissing(provider));
        }
        // Every turn on screen counts, answered or not (#722 point 10).
        if self.turns.len().saturating_add(2) > MAX_MESSAGES {
            return Err(SendRefusal::ConversationFull);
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
        self.phase = Phase::Sending(provider);
        self.key_change_in_send = None;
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
        if self.running().is_none() {
            return;
        }
        if let Some(turn) = self.turns.last_mut() {
            turn.text.push_str(chunk);
        }
    }

    /// Ends the running answer. Ignored when idle.
    ///
    /// The turn always keeps the true failure. The panel notice is not stored when it is stale:
    /// `InvalidKey` or `KeyUnreadable` for this provider after a key change during the send
    /// (`KeyMissing` too after a save; a removal leaves it true), and a vault notice the latest
    /// snapshot contradicts (see [`AiPanel::set_keys`]); with no snapshot yet it is stored.
    /// Known limit: a key saved just before
    /// the send read it is indistinguishable from one saved during it (it would need a key
    /// generation shared with the AI thread), so that narrow race also drops the panel notice;
    /// the failed turn still shows its own notice.
    pub fn end(&mut self, end: AnswerEnd) {
        let Some(provider) = self.running() else {
            return;
        };
        let notice = AiNotice::from_end(provider, end);
        let state = match (end, notice) {
            (AnswerEnd::Finished(StreamEnd::Cancelled), _) => TurnState::Stopped,
            (_, None) => TurnState::Complete,
            (_, Some(notice)) => TurnState::Failed(notice),
        };
        if self.finish(state) {
            // The turn keeps the true failure; the panel does not show a key notice about a
            // key that was replaced or removed meanwhile.
            let outdated = match notice.map(AiNotice::key_scope) {
                Some(KeyScope::Provider(p)) => {
                    // Only a removal leaves `KeyMissing` true; any other change drops it.
                    p == provider
                        && match self.key_change_in_send {
                            Some(KeyNotice::Removed(_)) => {
                                !matches!(notice, Some(AiNotice::KeyMissing(_)))
                            }
                            Some(KeyNotice::Saved(_)) => true,
                            Some(
                                KeyNotice::Rejected(..)
                                | KeyNotice::KeyNotRequired(_)
                                | KeyNotice::Store(_),
                            )
                            | None => false,
                        }
                }
                Some(KeyScope::Vault(described)) => self.vault_contradicted(described),
                Some(KeyScope::Other) | None => false,
            };
            self.notice = if outdated { None } else { notice };
        }
    }

    fn finish(&mut self, state: TurnState) -> bool {
        if self.running().is_none() {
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
        let was_sending = self.running().is_some();
        self.turns.clear();
        self.phase = Phase::Idle;
        self.notice = None;
        was_sending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{ApiKeyError, MAX_MESSAGE_BYTES, MAX_MESSAGES};
    use crate::keys_view::{KeyNotice, KeyRow};
    use crate::ports::SettingsError;
    use proptest::prelude::*;
    use vigie_domain::OllamaEndpoint;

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
        assert_eq!(p.phase(), Phase::Sending(ProviderKind::Anthropic));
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
                TurnState::Failed(AiNotice::Truncated),
            ),
            (
                AnswerEnd::Finished(StreamEnd::Refused),
                TurnState::Failed(AiNotice::Refused(ProviderKind::Anthropic)),
            ),
            (
                AnswerEnd::Failed(SendError::KeyMissing),
                TurnState::Failed(AiNotice::KeyMissing(ProviderKind::Anthropic)),
            ),
            (
                AnswerEnd::Interrupted,
                TurnState::Failed(AiNotice::Interrupted),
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
    fn notice_table() {
        use AiNotice as N;
        use ProviderKind::{Anthropic as A, Ollama as O};
        let send = |p, e| AiNotice::from_end(p, AnswerEnd::Failed(e));
        let prov = |p, e| send(p, SendError::Provider(e));
        let kc = |e| send(A, SendError::Keychain(e));
        assert_eq!(AiNotice::from_refusal(SendRefusal::NoProvider), None);
        assert_eq!(AiNotice::from_refusal(SendRefusal::KeyMissing(A)), None);
        assert_eq!(
            AiNotice::from_refusal(SendRefusal::ConversationFull),
            Some(N::ConversationFull)
        );
        assert_eq!(AiNotice::from_refusal(SendRefusal::Busy), None);
        assert_eq!(send(A, SendError::KeyMissing), Some(N::KeyMissing(A)));
        assert_eq!(kc(SecretStoreError::AccessDenied), Some(N::KeychainLocked));
        assert_eq!(
            kc(SecretStoreError::Unavailable),
            Some(N::KeychainUnavailable)
        );
        assert_eq!(kc(SecretStoreError::Failed), Some(N::KeychainUnavailable));
        assert_eq!(kc(SecretStoreError::Malformed), Some(N::KeyUnreadable(A)));
        assert_eq!(
            send(
                A,
                SendError::Settings(SettingsError::InvalidOllamaEndpoint(
                    OllamaEndpoint::parse("x").unwrap_err()
                ))
            ),
            Some(N::SettingsInvalid)
        );
        assert_eq!(prov(A, LlmError::InvalidKey), Some(N::InvalidKey(A)));
        assert_eq!(
            prov(A, LlmError::QuotaOrRateLimit),
            Some(N::QuotaOrRateLimit(A))
        );
        assert_eq!(prov(A, LlmError::Unreachable), Some(N::Unreachable(A)));
        assert_eq!(prov(O, LlmError::Unreachable), Some(N::OllamaNotRunning));
        assert_eq!(prov(A, LlmError::ModelUnknown), Some(N::ModelUnknown(A)));
        assert_eq!(prov(A, LlmError::Rejected), Some(N::Rejected(A)));
        assert_eq!(
            prov(A, LlmError::ProviderFailure),
            Some(N::ProviderFailure(A))
        );
        assert_eq!(prov(A, LlmError::Interrupted), Some(N::StreamCut(A)));
        assert_eq!(
            prov(A, LlmError::MalformedAnswer),
            Some(N::MalformedAnswer(A))
        );
        assert_eq!(send(A, SendError::AnswerTooLong), Some(N::AnswerTooLong));
        assert_eq!(
            AiNotice::from_end(A, AnswerEnd::Interrupted),
            Some(N::Interrupted)
        );
        assert_eq!(
            AiNotice::from_end(A, AnswerEnd::Finished(StreamEnd::Truncated)),
            Some(N::Truncated)
        );
        assert_eq!(
            AiNotice::from_end(A, AnswerEnd::Finished(StreamEnd::Refused)),
            Some(N::Refused(A))
        );
        assert_eq!(
            AiNotice::from_end(A, AnswerEnd::Finished(StreamEnd::Done)),
            None
        );
        assert_eq!(
            AiNotice::from_end(A, AnswerEnd::Finished(StreamEnd::Cancelled)),
            None
        );
        assert!(!format!("{:?}", N::KeyMissing(A)).contains(' '));
    }

    #[test]
    fn failed_send_marks_only_assistant_turn() {
        let mut p = keyed(ProviderKind::Anthropic);
        exchange(&mut p, "q", "a");
        let before = p.turns()[..2].to_vec();
        p.send("q2").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)));
        assert_eq!(p.turns()[..2], before[..]);
        assert_eq!(
            p.turns()[3].state,
            TurnState::Failed(AiNotice::InvalidKey(ProviderKind::Anthropic))
        );
    }

    #[test]
    fn view_notice_lifecycle() {
        let mut p = keyed(ProviderKind::Anthropic);
        assert_eq!(p.view().notice, None);
        p.select(None);
        assert_eq!(p.view().notice, Some(AiNotice::ChooseProvider));
        p.send("q").unwrap_err();
        p.select(Some(ProviderKind::Anthropic));
        assert_eq!(p.view().notice, None);
        p.send("q").unwrap();
        assert_eq!(p.view().notice, None);
        assert!(p.view().sending);
        p.send("busy").unwrap_err();
        assert_eq!(p.view().notice, None);
        p.end(AnswerEnd::Finished(StreamEnd::Truncated));
        assert_eq!(p.view().notice, Some(AiNotice::Truncated));
        assert!(!p.new_conversation());
        assert_eq!(p.view().notice, None);
    }

    fn stored_quota() -> AiPanel {
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::Anthropic, KeyState::Configured)],
        ));
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(
            LlmError::QuotaOrRateLimit,
        )));
        p
    }

    #[test]
    fn refused_key_missing_keeps_stored_notice() {
        let a = ProviderKind::Anthropic;
        let mut p = stored_quota();
        p.set_keys(view(
            KeychainState::Available,
            &[(a, KeyState::NotConfigured)],
        ));
        p.send("again").unwrap_err();
        assert_eq!(p.view().notice, Some(AiNotice::KeyMissing(a)));
        p.set_keys(view(KeychainState::Available, &[(a, KeyState::Configured)]));
        assert_eq!(p.view().notice, Some(AiNotice::QuotaOrRateLimit(a)));
    }

    fn stored_invalid_key() -> AiPanel {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)));
        p
    }

    const A: ProviderKind = ProviderKind::Anthropic;

    fn notice_after(stored: AiNotice, action: KeyNotice) -> Option<AiNotice> {
        let mut p = keyed(A);
        p.notice = Some(stored);
        p.key_action(action);
        p.notice
    }

    #[test]
    fn key_action_clears_key_notices_about_that_provider() {
        for stored in [
            AiNotice::InvalidKey(A),
            AiNotice::KeyMissing(A),
            AiNotice::KeyUnreadable(A),
        ] {
            assert_eq!(notice_after(stored, KeyNotice::Saved(A)), None);
        }
        for stored in [AiNotice::InvalidKey(A), AiNotice::KeyUnreadable(A)] {
            assert_eq!(notice_after(stored, KeyNotice::Removed(A)), None);
        }
    }

    #[test]
    fn key_action_clears_vault_notices_only_when_vault_answers() {
        for (stored, state) in [
            (AiNotice::KeychainLocked, KeychainState::AccessDenied),
            (AiNotice::KeychainUnavailable, KeychainState::Unavailable),
        ] {
            // `keyed` snapshot: vault available.
            assert_eq!(notice_after(stored, KeyNotice::Saved(A)), None);
            assert_eq!(
                notice_after(stored, KeyNotice::Removed(ProviderKind::OpenAi)),
                None
            );
            let mut p = keyed(A);
            p.notice = Some(stored);
            p.set_keys(view(state, &[(A, KeyState::Configured)]));
            p.key_action(KeyNotice::Saved(A));
            assert_eq!(p.notice, Some(stored));
        }
    }

    #[test]
    fn removed_keeps_key_missing_but_clears_bad_key() {
        assert_eq!(
            notice_after(AiNotice::KeyMissing(A), KeyNotice::Removed(A)),
            Some(AiNotice::KeyMissing(A))
        );
        assert_eq!(
            notice_after(AiNotice::KeyMissing(A), KeyNotice::Saved(A)),
            None
        );
        assert_eq!(
            notice_after(AiNotice::InvalidKey(A), KeyNotice::Removed(A)),
            None
        );
        assert_eq!(
            notice_after(AiNotice::InvalidKey(A), KeyNotice::Saved(A)),
            None
        );
    }

    #[test]
    fn removed_keeps_key_missing_for_that_provider() {
        let stored = AiNotice::KeyMissing(A);
        assert_eq!(notice_after(stored, KeyNotice::Removed(A)), Some(stored));
    }

    #[test]
    fn key_action_keeps_notice_of_another_provider() {
        let stored = AiNotice::InvalidKey(A);
        assert_eq!(
            notice_after(stored, KeyNotice::Saved(ProviderKind::OpenAi)),
            Some(stored)
        );
    }

    #[test]
    fn key_action_failures_clear_nothing() {
        for action in [
            KeyNotice::KeyNotRequired(A),
            KeyNotice::Store(SecretStoreError::Failed),
            KeyNotice::Rejected(A, ApiKeyError::Empty),
        ] {
            for stored in [
                AiNotice::InvalidKey(A),
                AiNotice::KeychainLocked,
                AiNotice::KeychainUnavailable,
            ] {
                assert_eq!(notice_after(stored, action), Some(stored));
            }
        }
    }

    #[test]
    fn key_action_keeps_notice_not_about_keys() {
        let stored = AiNotice::QuotaOrRateLimit(A);
        assert_eq!(notice_after(stored, KeyNotice::Saved(A)), Some(stored));
    }

    #[test]
    fn replayed_snapshot_with_saved_notice_clears_nothing() {
        let mut p = stored_invalid_key();
        let mut k = view(KeychainState::Available, &[(A, KeyState::Configured)]);
        k.notice = Some(KeyNotice::Saved(A));
        p.set_keys(k.clone());
        p.set_keys(k);
        assert_eq!(p.view().notice, Some(AiNotice::InvalidKey(A)));
    }

    #[test]
    fn removed_key_then_shows_key_missing() {
        let mut p = stored_invalid_key();
        p.set_keys(view(
            KeychainState::Available,
            &[(A, KeyState::NotConfigured)],
        ));
        p.key_action(KeyNotice::Removed(A));
        assert_eq!(p.view().notice, Some(AiNotice::KeyMissing(A)));
    }

    #[test]
    fn set_keys_first_snapshot_is_not_a_change() {
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)));
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::Anthropic, KeyState::Configured)],
        ));
        assert_eq!(
            p.view().notice,
            Some(AiNotice::InvalidKey(ProviderKind::Anthropic))
        );
    }

    const O: ProviderKind = ProviderKind::OpenAi;

    #[test]
    fn set_keys_clears_notice_only_when_its_row_changed() {
        let mut p = stored_invalid_key();
        p.set_keys(view(
            KeychainState::Available,
            &[(A, KeyState::Configured), (O, KeyState::Configured)],
        ));
        assert_eq!(p.notice, Some(AiNotice::InvalidKey(A)));
        p.set_keys(view(
            KeychainState::Available,
            &[(A, KeyState::NotConfigured), (O, KeyState::Configured)],
        ));
        assert_eq!(p.notice, None);
    }

    #[test]
    fn saved_other_provider_keeps_invalid_key_in_shell_order() {
        let mut p = stored_invalid_key();
        p.set_keys(view(
            KeychainState::Available,
            &[(A, KeyState::Configured), (O, KeyState::Configured)],
        ));
        p.key_action(KeyNotice::Saved(O));
        assert_eq!(p.view().notice, Some(AiNotice::InvalidKey(A)));
    }

    #[test]
    fn failing_vault_snapshot_does_not_clear_key_notice() {
        let mut p = stored_invalid_key();
        p.set_keys(view(
            KeychainState::AccessDenied,
            &[(A, KeyState::NotConfigured)],
        ));
        assert_eq!(p.notice, Some(AiNotice::InvalidKey(A)));
        p.set_keys(view(KeychainState::Available, &[(A, KeyState::Configured)]));
        assert_eq!(p.notice, Some(AiNotice::InvalidKey(A)));
    }

    #[test]
    fn vault_notice_follows_the_vault_state_it_describes() {
        for (stored, same, other) in [
            (
                AiNotice::KeychainLocked,
                KeychainState::AccessDenied,
                KeychainState::Unavailable,
            ),
            (
                AiNotice::KeychainUnavailable,
                KeychainState::Unavailable,
                KeychainState::AccessDenied,
            ),
        ] {
            for first in [KeychainState::Available, same] {
                let mut p = keyed(A);
                p.set_keys(view(first, &[(A, KeyState::NotConfigured)]));
                p.notice = Some(stored);
                p.set_keys(view(same, &[(A, KeyState::NotConfigured)]));
                assert_eq!(p.notice, Some(stored));
            }
            for next in [KeychainState::Available, other] {
                let mut p = keyed(A);
                p.set_keys(view(same, &[(A, KeyState::NotConfigured)]));
                p.notice = Some(stored);
                p.set_keys(view(next, &[(A, KeyState::NotConfigured)]));
                assert_eq!(p.notice, None, "{stored:?} -> {next:?}");
            }
        }
    }

    #[test]
    fn first_snapshot_clears_a_vault_notice_it_contradicts() {
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Keychain(
            SecretStoreError::AccessDenied,
        )));
        assert_eq!(p.notice, Some(AiNotice::KeychainLocked));
        p.set_keys(view(KeychainState::Available, &[]));
        assert_eq!(p.notice, None);
    }

    #[test]
    fn key_saved_for_any_provider_during_send_makes_vault_notice_stale() {
        for (failure, expected) in [
            (SecretStoreError::AccessDenied, AiNotice::KeychainLocked),
            (SecretStoreError::Unavailable, AiNotice::KeychainUnavailable),
        ] {
            let mut p = keyed(O);
            p.send("q").unwrap();
            p.key_action(KeyNotice::Saved(A));
            p.end(AnswerEnd::Failed(SendError::Keychain(failure)));
            assert_eq!(p.turns()[1].state, TurnState::Failed(expected));
            assert_eq!(p.notice, None);
        }
    }

    fn locked_end() -> AnswerEnd {
        AnswerEnd::Failed(SendError::Keychain(SecretStoreError::AccessDenied))
    }

    #[test]
    fn send_ending_locked_with_no_snapshot_stores_the_notice() {
        let mut p = AiPanel::new(Some(O));
        p.send("q").unwrap();
        p.end(locked_end());
        assert_eq!(p.notice, Some(AiNotice::KeychainLocked));
    }

    #[test]
    fn locked_end_follows_the_latest_snapshot_not_the_send() {
        // Send starts locked, the vault is then reported available: the notice is not stored.
        let mut p = AiPanel::new(Some(O));
        p.set_keys(view(KeychainState::AccessDenied, &[]));
        p.send("q").unwrap();
        p.set_keys(view(KeychainState::Available, &[(O, KeyState::Configured)]));
        p.end(locked_end());
        assert_eq!(
            p.turns()[1].state,
            TurnState::Failed(AiNotice::KeychainLocked)
        );
        assert_eq!(p.notice, None);
    }

    #[test]
    fn saved_then_access_denied_then_locked_end_keeps_the_notice() {
        let mut p = keyed(O);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Saved(A));
        p.set_keys(view(KeychainState::AccessDenied, &[]));
        p.end(locked_end());
        assert_eq!(p.notice, Some(AiNotice::KeychainLocked));
    }

    #[test]
    fn saved_with_access_denied_keeps_vault_notice_idle_and_sending() {
        for sending in [false, true] {
            let mut p = AiPanel::new(Some(O));
            p.set_keys(view(KeychainState::AccessDenied, &[]));
            if sending {
                p.send("q").unwrap();
            }
            p.notice = Some(AiNotice::KeychainLocked);
            p.key_action(KeyNotice::Saved(A));
            assert_eq!(p.notice, Some(AiNotice::KeychainLocked));
        }
    }

    #[test]
    fn saved_during_send_drops_key_missing_at_end() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Saved(A));
        p.end(AnswerEnd::Failed(SendError::KeyMissing));
        assert_eq!(p.notice, None);
    }

    #[test]
    fn removed_during_send_keeps_key_missing_at_end() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Removed(A));
        p.end(AnswerEnd::Failed(SendError::KeyMissing));
        assert_eq!(p.notice, Some(AiNotice::KeyMissing(A)));
    }

    #[test]
    fn answering_snapshot_after_a_failing_one_clears_key_missing() {
        for failing in [KeychainState::AccessDenied, KeychainState::Unavailable] {
            let mut p = keyed(A);
            p.notice = Some(AiNotice::KeyMissing(A));
            p.set_keys(view(failing, &[(A, KeyState::NotConfigured)]));
            assert_eq!(p.notice, Some(AiNotice::KeyMissing(A)));
            let ok = view(KeychainState::Available, &[(A, KeyState::Configured)]);
            p.set_keys(ok.clone());
            assert_eq!(p.notice, None);
            // Replaying the same answering snapshot clears nothing.
            p.notice = Some(AiNotice::KeyMissing(A));
            p.set_keys(ok);
            assert_eq!(p.notice, Some(AiNotice::KeyMissing(A)));
        }
    }

    #[test]
    fn answering_snapshot_without_the_key_keeps_key_missing() {
        let mut p = keyed(A);
        p.notice = Some(AiNotice::KeyMissing(A));
        p.set_keys(view(
            KeychainState::AccessDenied,
            &[(A, KeyState::NotConfigured)],
        ));
        p.set_keys(view(
            KeychainState::Available,
            &[(A, KeyState::NotConfigured)],
        ));
        assert_eq!(p.notice, Some(AiNotice::KeyMissing(A)));
    }

    fn invalid_key_end(p: &mut AiPanel) {
        p.end(AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)));
    }

    #[test]
    fn key_change_during_send_makes_its_key_notice_stale() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Saved(A));
        invalid_key_end(&mut p);
        assert_eq!(
            p.turns()[1].state,
            TurnState::Failed(AiNotice::InvalidKey(A))
        );
        assert_eq!(p.view().notice, None);
        // The flag does not carry over to the next send.
        p.send("again").unwrap();
        invalid_key_end(&mut p);
        assert_eq!(p.view().notice, Some(AiNotice::InvalidKey(A)));
    }

    #[test]
    fn removed_during_send_also_makes_it_stale() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Removed(A));
        invalid_key_end(&mut p);
        assert_eq!(p.notice, None);
    }

    #[test]
    fn other_provider_key_change_during_send_keeps_notice() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Saved(O));
        invalid_key_end(&mut p);
        assert_eq!(p.view().notice, Some(AiNotice::InvalidKey(A)));
    }

    #[test]
    fn key_change_during_send_keeps_non_key_notice() {
        let mut p = keyed(A);
        p.send("q").unwrap();
        p.key_action(KeyNotice::Saved(A));
        p.end(AnswerEnd::Failed(SendError::Provider(
            LlmError::QuotaOrRateLimit,
        )));
        assert_eq!(p.view().notice, Some(AiNotice::QuotaOrRateLimit(A)));
    }

    fn no_openai_key() -> KeysView {
        view(
            KeychainState::Available,
            &[(ProviderKind::OpenAi, KeyState::NotConfigured)],
        )
    }

    #[test]
    fn new_panel_without_provider_asks_to_choose() {
        let mut p = AiPanel::new(None);
        assert_eq!(p.view().notice, Some(AiNotice::ChooseProvider));
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::Anthropic, KeyState::Configured)],
        ));
        p.select(Some(ProviderKind::Anthropic));
        assert_eq!(p.view().notice, None);
    }

    #[test]
    fn key_missing_notice_clears_when_key_stored_or_provider_changes() {
        let mut p = AiPanel::new(Some(ProviderKind::OpenAi));
        p.set_keys(no_openai_key());
        p.send("q").unwrap_err();
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::OpenAi, KeyState::Configured)],
        ));
        assert_eq!(p.view().notice, None);

        let mut q = AiPanel::new(Some(ProviderKind::OpenAi));
        q.set_keys(no_openai_key());
        q.send("q").unwrap_err();
        q.select(Some(ProviderKind::Ollama));
        assert_eq!(q.view().notice, None);
    }

    #[test]
    fn derived_key_missing_comes_before_stored_notice() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("q").unwrap();
        p.end(AnswerEnd::Finished(StreamEnd::Truncated));
        p.set_keys(view(
            KeychainState::Available,
            &[
                (ProviderKind::Anthropic, KeyState::Configured),
                (ProviderKind::OpenAi, KeyState::NotConfigured),
            ],
        ));
        assert_eq!(p.view().notice, Some(AiNotice::Truncated));
        p.select(Some(ProviderKind::OpenAi));
        assert_eq!(
            p.view().notice,
            Some(AiNotice::KeyMissing(ProviderKind::OpenAi))
        );
    }

    #[test]
    fn stored_key_notice_clears_only_on_changed_snapshot() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)));
        let notice = Some(AiNotice::InvalidKey(ProviderKind::Anthropic));
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::Anthropic, KeyState::Configured)],
        ));
        assert_eq!(p.view().notice, notice);
        p.set_keys(view(
            KeychainState::Available,
            &[
                (ProviderKind::Anthropic, KeyState::Configured),
                (ProviderKind::OpenAi, KeyState::Configured),
            ],
        ));
        // Only the OpenAI row changed: the Anthropic notice is still true.
        assert_eq!(p.view().notice, notice);
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::OpenAi, KeyState::Configured)],
        ));
        assert_eq!(p.view().notice, None);
    }

    #[test]
    fn stored_quota_notice_survives_keys_and_same_selection() {
        let mut p = keyed(ProviderKind::Anthropic);
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(SendError::Provider(
            LlmError::QuotaOrRateLimit,
        )));
        let notice = Some(AiNotice::QuotaOrRateLimit(ProviderKind::Anthropic));
        p.set_keys(view(KeychainState::Available, &[]));
        assert_eq!(p.view().notice, notice);
        p.select(Some(ProviderKind::Anthropic));
        assert_eq!(p.view().notice, notice);
        p.select(Some(ProviderKind::Ollama));
        assert_eq!(p.view().notice, None);
    }

    #[test]
    fn invalid_settings_notice_shows_without_a_selection_until_one_is_made() {
        let mut p = AiPanel::new(None);
        assert!(!p.is_open());
        p.set_open(true);
        assert!(p.is_open());
        p.settings_invalid();
        assert_eq!(p.view().notice, Some(AiNotice::SettingsInvalid));
        p.select(Some(ProviderKind::Ollama));
        assert_eq!(p.view().notice, None);
    }

    #[test]
    fn view_projects_providers_and_turns() {
        let mut p = AiPanel::new(Some(ProviderKind::OpenAi));
        p.set_open(true);
        p.set_keys(view(
            KeychainState::Available,
            &[(ProviderKind::OpenAi, KeyState::NotConfigured)],
        ));
        let v = p.view();
        assert!(v.open);
        assert_eq!(v.providers.map(|(k, _)| k), ProviderKind::ALL);
        assert_eq!(v.providers[3].1, KeyState::NoKeyNeeded);
        assert_eq!(v.notice, Some(AiNotice::KeyMissing(ProviderKind::OpenAi)));
        let mut q = keyed(ProviderKind::Anthropic);
        exchange(&mut q, "q", "a");
        let t = q.view().turns;
        assert_eq!((t[1].role, t[1].text), (Role::Assistant, "a"));
    }

    #[test]
    fn blank_failed_exchanges_count_toward_limit() {
        let mut p = keyed(ProviderKind::Anthropic);
        for _ in 0..MAX_MESSAGES / 2 {
            p.send("q").unwrap();
            p.end(AnswerEnd::Interrupted);
        }
        let before = p.clone();
        assert_eq!(p.send("q").unwrap_err(), SendRefusal::ConversationFull);
        assert_eq!(p.turns(), before.turns());
        assert_eq!(p.view().notice, Some(AiNotice::ConversationFull));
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
        assert_eq!(p.turns(), before.turns());
        assert_eq!(p.phase(), Phase::Idle);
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
        assert_eq!(p.turns(), before.turns());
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
        Saved(bool),
        Keys(bool),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            "[a-z ]{0,6}".prop_map(Op::Send),
            "[a-z]{0,4}".prop_map(Op::Append),
            (0_u8..8).prop_map(Op::End),
            Just(Op::Stop),
            Just(Op::New),
            any::<bool>().prop_map(Op::Saved),
            any::<bool>().prop_map(Op::Keys),
        ]
    }

    proptest! {
        #[test]
        fn invariants_hold(ops in proptest::collection::vec(op(), 0..40)) {
            let mut p = keyed(ProviderKind::Mistral);
            for o in ops {
                let sending = p.phase() == Phase::Sending(ProviderKind::Mistral);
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
                        6 => AnswerEnd::Failed(SendError::Provider(LlmError::InvalidKey)),
                        7 => AnswerEnd::Failed(SendError::Keychain(SecretStoreError::AccessDenied)),
                        0 => AnswerEnd::Finished(StreamEnd::Done),
                        1 => AnswerEnd::Finished(StreamEnd::Cancelled),
                        2 => AnswerEnd::Finished(StreamEnd::Truncated),
                        3 => AnswerEnd::Finished(StreamEnd::Refused),
                        4 => AnswerEnd::Failed(SendError::AnswerTooLong),
                        _ => AnswerEnd::Interrupted,
                    }),
                    Op::Stop => prop_assert_eq!(p.stop(), sending),
                    Op::New => prop_assert_eq!(p.new_conversation(), sending),
                    Op::Saved(removed) => {
                        let m = ProviderKind::Mistral;
                        p.key_action(if removed { KeyNotice::Removed(m) } else { KeyNotice::Saved(m) });
                        if !removed {
                            prop_assert_ne!(p.notice, Some(AiNotice::InvalidKey(m)));
                            prop_assert_ne!(p.notice, Some(AiNotice::KeyUnreadable(m)));
                            prop_assert_ne!(p.notice, Some(AiNotice::KeyMissing(m)));
                        }
                    }
                    Op::Keys(ok) => {
                        p.set_keys(view(
                        if ok { KeychainState::Available } else { KeychainState::AccessDenied },
                        &[(ProviderKind::Mistral, KeyState::Configured)],
                    ));
                        // The vault notice never describes a state the panel knows is wrong.
                        if ok {
                            prop_assert_ne!(p.notice, Some(AiNotice::KeychainLocked));
                            prop_assert_ne!(p.notice, Some(AiNotice::KeychainUnavailable));
                        } else {
                            prop_assert_ne!(p.notice, Some(AiNotice::KeychainUnavailable));
                        }
                    }
                }
                let streaming = p.turns().iter().filter(|t| t.state == TurnState::Streaming).count();
                prop_assert!(streaming <= 1);
                prop_assert_eq!(streaming == 1, p.phase() == Phase::Sending(ProviderKind::Mistral));
            }
        }
    }
}
