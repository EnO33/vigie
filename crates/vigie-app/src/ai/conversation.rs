//! Conversation types shared by the LLM port and its use cases.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The person using the browser.
    User,
    /// The model.
    Assistant,
}

/// Non-empty message text; user input is trimmed, answers are kept byte for byte. `Debug` shows the length only.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageText(String);

/// Why an input is not a [`MessageText`]. No variant carries input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MessageTextError {
    /// Empty input (or only whitespace).
    #[error("message is empty")]
    Empty,
    /// Longer than [`MAX_MESSAGE_BYTES`] bytes.
    #[error("message is longer than {max} bytes")]
    TooLong {
        /// The maximum length in bytes.
        max: usize,
    },
}

/// Maximum size of one message, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 262_144;
/// Maximum number of messages in a conversation.
pub const MAX_MESSAGES: usize = 200;
/// Maximum total size of a conversation, in bytes.
pub const MAX_CONVERSATION_BYTES: usize = 1_048_576;
/// Maximum length of a model name, in bytes.
pub const MAX_MODEL_NAME_BYTES: usize = 128;

impl MessageText {
    /// Parses user input (surrounding whitespace is ignored).
    ///
    /// # Errors
    ///
    /// [`MessageTextError`] if the trimmed input is empty or too long.
    pub fn parse(raw: &str) -> Result<Self, MessageTextError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(MessageTextError::Empty);
        }
        if trimmed.len() > MAX_MESSAGE_BYTES {
            return Err(MessageTextError::TooLong {
                max: MAX_MESSAGE_BYTES,
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Wraps a model answer byte for byte (no trimming).
    ///
    /// # Errors
    ///
    /// [`MessageTextError`] if the answer is blank or longer than [`MAX_MESSAGE_BYTES`].
    pub fn from_answer(text: String) -> Result<Self, MessageTextError> {
        if text.trim().is_empty() {
            return Err(MessageTextError::Empty);
        }
        if text.len() > MAX_MESSAGE_BYTES {
            return Err(MessageTextError::TooLong {
                max: MAX_MESSAGE_BYTES,
            });
        }
        Ok(Self(text))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for MessageText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MessageText(len={})", self.0.len())
    }
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Author.
    pub role: Role,
    /// Content.
    pub text: MessageText,
}

/// Non-empty, bounded conversation that starts with the user, alternates roles and
/// ends with the user.
#[derive(Clone, PartialEq, Eq)]
pub struct Conversation(Vec<Message>);

/// Why messages are not a [`Conversation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConversationError {
    /// No message.
    #[error("conversation is empty")]
    Empty,
    /// More than [`MAX_MESSAGES`] messages.
    #[error("conversation has more than {max} messages")]
    TooManyMessages {
        /// The maximum number of messages.
        max: usize,
    },
    /// Total text over [`MAX_CONVERSATION_BYTES`] bytes.
    #[error("conversation is larger than {max} bytes")]
    TooLarge {
        /// The maximum total size in bytes.
        max: usize,
    },
    /// Roles are not `User, Assistant, User, …`.
    #[error("messages must start with the user and alternate")]
    NotAlternating,
    /// The last message is from the assistant: nothing to answer.
    #[error("last message is not from the user")]
    LastNotFromUser,
}

impl Conversation {
    /// Builds a conversation, keeping the order.
    ///
    /// # Errors
    ///
    /// [`ConversationError`] (checked in the order of its variants).
    pub fn new(messages: Vec<Message>) -> Result<Self, ConversationError> {
        if messages.is_empty() {
            return Err(ConversationError::Empty);
        }
        if messages.len() > MAX_MESSAGES {
            return Err(ConversationError::TooManyMessages { max: MAX_MESSAGES });
        }
        if total_bytes(&messages) > MAX_CONVERSATION_BYTES {
            return Err(ConversationError::TooLarge {
                max: MAX_CONVERSATION_BYTES,
            });
        }
        let expected = [Role::User, Role::Assistant].into_iter().cycle();
        if !messages
            .iter()
            .map(|m| m.role)
            .eq(expected.take(messages.len()))
        {
            return Err(ConversationError::NotAlternating);
        }
        if messages.last().map(|m| m.role) != Some(Role::User) {
            return Err(ConversationError::LastNotFromUser);
        }
        Ok(Self(messages))
    }

    /// The messages, oldest first.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.0
    }
}

impl fmt::Debug for Conversation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Conversation(messages={}, bytes={})",
            self.0.len(),
            total_bytes(&self.0)
        )
    }
}

fn total_bytes(messages: &[Message]) -> usize {
    messages
        .iter()
        .fold(0_usize, |sum, m| sum.saturating_add(m.text.0.len()))
}

/// Model identifier: 1 to 128 bytes of `[A-Za-z0-9._:/-]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelName(String);

/// Why an input is not a [`ModelName`]. No variant carries input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ModelNameError {
    /// Empty input.
    #[error("model name is empty")]
    Empty,
    /// Longer than [`MAX_MODEL_NAME_BYTES`] bytes.
    #[error("model name is longer than {max} bytes")]
    TooLong {
        /// The maximum length in bytes.
        max: usize,
    },
    /// A character outside `[A-Za-z0-9._:/-]`.
    #[error("model name contains an invalid character")]
    InvalidCharacter,
    /// An Ollama model served by ollama.com (`:cloud` / `-cloud` suffix): the conversation
    /// would leave the machine, which "Ollama" promises it never does.
    #[error("cloud models are not allowed for the local Ollama provider")]
    CloudModel,
}

impl ModelName {
    /// Default model of a provider (`docs/knowledge/llm/wire-facts.md`, ADR-0010).
    #[must_use]
    pub fn default_for(provider: super::ProviderKind) -> Self {
        use super::ProviderKind::{Anthropic, Mistral, Ollama, OpenAi};
        Self(
            match provider {
                Anthropic => "claude-haiku-5-5",
                OpenAi => "gpt-6-luna",
                Mistral => "mistral-small-2603",
                Ollama => "gemma3:4b",
            }
            .to_owned(),
        )
    }

    /// Parses a model name for a provider: [`ModelName::parse`], plus, for Ollama,
    /// the rejection of cloud models.
    ///
    /// # Errors
    ///
    /// [`ModelNameError`]; [`ModelNameError::CloudModel`] for an Ollama name ending
    /// the Ollama daemon would proxy to ollama.com (see [`is_ollama_cloud`]).
    pub fn parse_for(provider: super::ProviderKind, raw: &str) -> Result<Self, ModelNameError> {
        let name = Self::parse(raw)?;
        if provider == super::ProviderKind::Ollama && is_ollama_cloud(raw) {
            return Err(ModelNameError::CloudModel);
        }
        Ok(name)
    }

    /// Parses a model name (no trimming).
    ///
    /// # Errors
    ///
    /// [`ModelNameError`] if empty, too long or holding a forbidden character
    /// (checked in that order).
    pub fn parse(raw: &str) -> Result<Self, ModelNameError> {
        if raw.is_empty() {
            return Err(ModelNameError::Empty);
        }
        if raw.len() > MAX_MODEL_NAME_BYTES {
            return Err(ModelNameError::TooLong {
                max: MAX_MODEL_NAME_BYTES,
            });
        }
        if !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'))
        {
            return Err(ModelNameError::InvalidCharacter);
        }
        Ok(Self(raw.to_owned()))
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Mirrors Ollama's `parseSourceSuffix` (v0.40.19, `internal/modelref/modelref.go`): the tag is
/// the text after the last `:`, compared case-insensitively; `cloud`, or a `-cloud` suffix on a
/// tag without `/`, selects ollama.com.
fn is_ollama_cloud(raw: &str) -> bool {
    let Some((_, tag)) = raw.rsplit_once(':') else {
        return false;
    };
    let tag = tag.to_ascii_lowercase();
    tag == "cloud" || (!tag.contains('/') && tag.ends_with("-cloud"))
}

/// A piece of a model answer. Untrusted text: no `Display`, no rendering.
#[derive(Clone, PartialEq, Eq)]
pub struct AnswerChunk(String);

impl AnswerChunk {
    /// Wraps text received from a provider, unchanged.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The raw text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AnswerChunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AnswerChunk(len={})", self.0.len())
    }
}

/// Shared cancellation flag: clones observe the same state.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Requests cancellation.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether cancellation was requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: Role, s: &str) -> Message {
        Message {
            role,
            text: MessageText::parse(s).unwrap(),
        }
    }

    #[test]
    fn message_text_trims_and_bounds() {
        assert_eq!(MessageText::parse("  hi \n").unwrap().as_str(), "hi");
        assert_eq!(MessageText::parse(" \t"), Err(MessageTextError::Empty));
        assert!(MessageText::parse(&"a".repeat(MAX_MESSAGE_BYTES)).is_ok());
        let too_long = Err(MessageTextError::TooLong {
            max: MAX_MESSAGE_BYTES,
        });
        assert_eq!(
            MessageText::parse(&"a".repeat(MAX_MESSAGE_BYTES + 1)),
            too_long
        );
        // 2-byte char straddling the limit: byte count, not char count.
        let at_limit = "é".repeat(MAX_MESSAGE_BYTES / 2);
        assert!(MessageText::parse(&at_limit).is_ok());
        assert_eq!(MessageText::parse(&format!("{at_limit}é")), too_long);
        assert_eq!(MessageText::parse(&format!("{at_limit}a")), too_long);
    }

    #[test]
    fn conversation_rules() {
        assert_eq!(Conversation::new(vec![]), Err(ConversationError::Empty));
        let ok = vec![
            msg(Role::User, "a"),
            msg(Role::Assistant, "b"),
            msg(Role::User, "c"),
        ];
        let conv = Conversation::new(ok.clone()).unwrap();
        assert_eq!(conv.messages(), ok.as_slice());
        assert_eq!(
            Conversation::new(vec![msg(Role::User, "a"), msg(Role::Assistant, "b")]),
            Err(ConversationError::LastNotFromUser)
        );
        assert!(Conversation::new(many(MAX_MESSAGES - 1)).is_ok());
        // Exactly at the limit: size passes, then the last message is from the assistant.
        assert_eq!(
            Conversation::new(many(MAX_MESSAGES)),
            Err(ConversationError::LastNotFromUser)
        );
        assert_eq!(
            Conversation::new(many(MAX_MESSAGES + 1)),
            Err(ConversationError::TooManyMessages { max: MAX_MESSAGES })
        );
    }

    /// `n` alternating messages starting with the user.
    fn many(n: usize) -> Vec<Message> {
        (0..n)
            .map(|i| {
                msg(
                    if i % 2 == 0 {
                        Role::User
                    } else {
                        Role::Assistant
                    },
                    "a",
                )
            })
            .collect()
    }

    #[test]
    fn conversation_requires_alternation() {
        use Role::{Assistant as A, User as U};
        for roles in [vec![A, U], vec![U, U], vec![U, A, A, U]] {
            let msgs = roles.into_iter().map(|r| msg(r, "x")).collect();
            assert_eq!(
                Conversation::new(msgs),
                Err(ConversationError::NotAlternating)
            );
        }
    }

    #[test]
    fn from_answer_keeps_bytes_and_bounds() {
        let code = "  fn main() {}\n";
        assert_eq!(
            MessageText::from_answer(code.to_owned()).unwrap().as_str(),
            code
        );
        for blank in ["", " \n\t"] {
            assert_eq!(
                MessageText::from_answer(blank.to_owned()),
                Err(MessageTextError::Empty)
            );
        }
        let odd = "a\u{202E}\0";
        assert_eq!(
            MessageText::from_answer(odd.to_owned()).unwrap().as_str(),
            odd
        );
        let too_long = Err(MessageTextError::TooLong {
            max: MAX_MESSAGE_BYTES,
        });
        assert!(MessageText::from_answer("a".repeat(MAX_MESSAGE_BYTES)).is_ok());
        assert_eq!(
            MessageText::from_answer("a".repeat(MAX_MESSAGE_BYTES + 1)),
            too_long
        );
        let at_limit = "é".repeat(MAX_MESSAGE_BYTES / 2);
        assert!(MessageText::from_answer(at_limit.clone()).is_ok());
        assert_eq!(MessageText::from_answer(format!("{at_limit}é")), too_long);
    }

    #[test]
    fn conversation_total_size_limit() {
        let build = |last: usize| {
            vec![
                msg(Role::User, &"a".repeat(MAX_MESSAGE_BYTES)),
                msg(Role::Assistant, &"a".repeat(MAX_MESSAGE_BYTES)),
                msg(Role::User, &"a".repeat(MAX_MESSAGE_BYTES)),
                msg(Role::Assistant, &"a".repeat(MAX_MESSAGE_BYTES - 1)),
                msg(Role::User, &"a".repeat(last)),
            ]
        };
        assert!(Conversation::new(build(1)).is_ok());
        let over = build(2);
        assert_eq!(
            Conversation::new(over),
            Err(ConversationError::TooLarge {
                max: MAX_CONVERSATION_BYTES
            })
        );
    }

    #[test]
    fn model_name_table() {
        for ok in [
            "claude-haiku-5-5",
            "llama3.2:3b",
            "mistral-small-latest",
            "org/model_v1",
            &"a".repeat(128),
        ] {
            assert_eq!(ModelName::parse(ok).unwrap().as_str(), ok);
        }
        assert_eq!(ModelName::parse(""), Err(ModelNameError::Empty));
        assert_eq!(
            ModelName::parse(&"a".repeat(129)),
            Err(ModelNameError::TooLong { max: 128 })
        );
        for bad in ["a b", "é", "a\u{202E}", "a\0", " a"] {
            assert_eq!(
                ModelName::parse(bad),
                Err(ModelNameError::InvalidCharacter),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn defaults_parse_for_every_provider() {
        use super::super::ProviderKind::{Anthropic, Mistral, Ollama, OpenAi};
        for p in [Anthropic, OpenAi, Mistral, Ollama] {
            let d = ModelName::default_for(p);
            assert_eq!(ModelName::parse_for(p, d.as_str()), Ok(d));
        }
        assert_eq!(
            ModelName::default_for(Anthropic).as_str(),
            "claude-haiku-5-5"
        );
    }

    #[test]
    fn ollama_rejects_cloud_models_only() {
        use super::super::ProviderKind::{Ollama, OpenAi};
        for bad in [
            "gpt-oss:20b:cloud",
            "gpt-oss:120b-cloud",
            "x:cloud",
            "gpt-oss:20b:CLOUD",
            "gpt-oss:120b-Cloud",
        ] {
            assert_eq!(
                ModelName::parse_for(Ollama, bad),
                Err(ModelNameError::CloudModel),
                "{bad}"
            );
            assert!(ModelName::parse_for(OpenAi, bad).is_ok());
        }
        assert!(ModelName::parse_for(Ollama, "cloudy:3b").is_ok());
        assert!(ModelName::parse_for(Ollama, "acme/word-cloud").is_ok());
        assert_eq!(
            ModelName::parse_for(Ollama, "a b"),
            Err(ModelNameError::InvalidCharacter)
        );
    }

    proptest::proptest! {
        #[test]
        fn ok_model_names_match_charset(raw in "[A-Za-z0-9._:/ é-]{0,140}") {
            if let Ok(name) = ModelName::parse(&raw) {
                let v = name.as_str();
                proptest::prop_assert!((1..=128).contains(&v.len()));
                proptest::prop_assert!(v.chars().all(|c| c.is_ascii_alphanumeric()
                    || ".:_/-".contains(c)));
            }
        }

        #[test]
        fn conversation_ok_iff_alternating_and_bounded(roles in proptest::collection::vec(proptest::prelude::any::<bool>(), 0..210)) {
            let valid = roles.len() % 2 == 1
                && roles.len() <= MAX_MESSAGES
                && roles.iter().enumerate().all(|(i, u)| *u == (i % 2 == 0));
            let msgs = roles
                .into_iter()
                .map(|u| msg(if u { Role::User } else { Role::Assistant }, "x"))
                .collect();
            proptest::prop_assert_eq!(Conversation::new(msgs).is_ok(), valid);
        }
    }

    #[test]
    fn answer_chunk_is_unchanged() {
        let raw = "<script>alert(1)</script>";
        assert_eq!(AnswerChunk::new(raw).as_str(), raw);
    }

    #[test]
    fn debug_shows_length_not_text() {
        let w = "witness-secret-text";
        let conv = Conversation::new(vec![msg(Role::User, w)]).unwrap();
        let shown = [
            format!("{:?}", MessageText::parse(w).unwrap()),
            format!("{:?}", MessageText::from_answer(w.to_owned()).unwrap()),
            format!("{:?}", AnswerChunk::new(w)),
            format!("{conv:?}"),
        ];
        for s in shown {
            assert!(!s.contains(w), "{s}");
            assert!(s.contains(&w.len().to_string()), "{s}");
        }
    }

    #[test]
    fn cancel_token_clones_share_state() {
        let a = CancelToken::default();
        let b = a.clone();
        assert!(!a.is_cancelled());
        b.cancel();
        assert!(a.is_cancelled() && b.is_cancelled());
    }
}
