//! AI providers and API keys (BYOK).

use std::fmt;

mod conversation;

pub use conversation::{
    AnswerChunk, CancelToken, Conversation, ConversationError, MAX_CONVERSATION_BYTES,
    MAX_MESSAGE_BYTES, MAX_MESSAGES, MAX_MODEL_NAME_BYTES, Message, MessageText, MessageTextError,
    ModelName, ModelNameError, Role,
};

/// Supported AI providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    /// Anthropic API (key required).
    Anthropic,
    /// `OpenAI` API (key required).
    OpenAi,
    /// Mistral API (key required).
    Mistral,
    /// Local model through Ollama: nothing leaves the machine, no key.
    Ollama,
}

impl ProviderKind {
    /// Every provider, in display order.
    pub const ALL: [Self; 4] = [Self::Anthropic, Self::OpenAi, Self::Mistral, Self::Ollama];

    /// Stable lowercase name: keychain user name, UI protocol, `--ai-send`.
    /// Changing one orphans the keys already stored under it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Mistral => "mistral",
            Self::Ollama => "ollama",
        }
    }

    /// Inverse of [`Self::name`]; exact match only.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Whether the provider requires an API key.
    #[must_use]
    pub const fn requires_api_key(self) -> bool {
        match self {
            Self::Anthropic | Self::OpenAi | Self::Mistral => true,
            Self::Ollama => false,
        }
    }
}

/// API key. Never displayed: `Debug` is masked and `Display` does not exist.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

/// Why an input is not an [`ApiKey`]. No variant carries any part of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApiKeyError {
    /// Empty input (or only whitespace).
    #[error("API key is empty")]
    Empty,
    /// Longer than [`ApiKey::MAX_LEN`] bytes.
    #[error("API key is longer than {max} bytes")]
    TooLong {
        /// The maximum length in bytes.
        max: usize,
    },
    /// Whitespace inside the key: probably an incomplete copy-paste.
    #[error("API key contains whitespace")]
    ContainsWhitespace,
    /// A character outside printable ASCII (`'!'..='~'`).
    #[error("API key contains an invalid character")]
    InvalidCharacter,
}

impl ApiKey {
    /// Maximum length in bytes, after trimming.
    pub const MAX_LEN: usize = 1_024;

    /// Whether `raw`, once trimmed, is longer than [`Self::MAX_LEN`] bytes.
    #[must_use]
    pub fn exceeds_max(raw: &str) -> bool {
        raw.trim().len() > Self::MAX_LEN
    }

    /// Parses user input (surrounding whitespace is ignored).
    ///
    /// # Errors
    ///
    /// [`ApiKeyError`] if the input is empty, too long, contains whitespace or
    /// contains a character outside `'!'..='~'` (checked in that order).
    pub fn parse(raw: &str) -> Result<Self, ApiKeyError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ApiKeyError::Empty);
        }
        if Self::exceeds_max(trimmed) {
            return Err(ApiKeyError::TooLong { max: Self::MAX_LEN });
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(ApiKeyError::ContainsWhitespace);
        }
        if !trimmed.chars().all(|c| c.is_ascii_graphic()) {
            return Err(ApiKeyError::InvalidCharacter);
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// Clear-text value, to use only when calling the provider.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_provider_needs_no_key() {
        assert!(ProviderKind::Anthropic.requires_api_key());
        assert!(ProviderKind::OpenAi.requires_api_key());
        assert!(ProviderKind::Mistral.requires_api_key());
        assert!(!ProviderKind::Ollama.requires_api_key());
    }

    #[test]
    fn all_lists_every_variant_once() {
        // Exhaustive match, no wildcard: a new variant fails to compile here until indexed.
        // shortcut: a new variant must still be appended to ALL by hand; upgrade to a macro if variants churn.
        for (position, kind) in ProviderKind::ALL.into_iter().enumerate() {
            let index = match kind {
                ProviderKind::Anthropic => 0,
                ProviderKind::OpenAi => 1,
                ProviderKind::Mistral => 2,
                ProviderKind::Ollama => 3,
            };
            assert_eq!(index, position);
        }
        let mut names = ProviderKind::ALL.map(ProviderKind::name);
        names.sort_unstable();
        names.windows(2).for_each(|w| assert_ne!(w[0], w[1]));
    }

    #[test]
    fn names_are_the_stored_ones() {
        let names: Vec<_> = ProviderKind::ALL.map(ProviderKind::name).to_vec();
        assert_eq!(names, ["anthropic", "openai", "mistral", "ollama"]);
    }

    #[test]
    fn name_round_trips_for_every_variant() {
        for kind in ProviderKind::ALL {
            assert_eq!(ProviderKind::from_name(kind.name()), Some(kind));
        }
    }

    proptest::proptest! {
        #[test]
        fn from_name_refuses_any_other_string(raw in ".*") {
            proptest::prop_assume!(ProviderKind::ALL.iter().all(|k| k.name() != raw));
            proptest::prop_assert_eq!(ProviderKind::from_name(&raw), None);
        }
    }

    fn parsed(raw: &str) -> Result<String, ApiKeyError> {
        ApiKey::parse(raw).map(|k| k.expose().to_owned())
    }

    #[test]
    fn parses_and_trims_key() {
        assert_eq!(parsed("  sk-a \n"), Ok("sk-a".to_owned()));
    }

    #[test]
    fn rejects_bad_keys() {
        assert_eq!(parsed(""), Err(ApiKeyError::Empty));
        assert_eq!(parsed("sk a"), Err(ApiKeyError::ContainsWhitespace));
        assert_eq!(
            parsed(&"a".repeat(1_025)),
            Err(ApiKeyError::TooLong { max: 1_024 })
        );
        assert!(parsed(&"a".repeat(1_024)).is_ok());
        for raw in ["sk-\u{202E}x", "sk-\u{0}x", "sk-é"] {
            assert_eq!(parsed(raw), Err(ApiKeyError::InvalidCharacter), "{raw:?}");
        }
    }

    #[test]
    fn errors_never_leak_the_input() {
        let witness = "sk-vigie-witness-";
        for raw in [
            format!("{witness} x"),
            format!("{witness}é"),
            format!("{witness}{}", "a".repeat(1_024)),
        ] {
            let err = ApiKey::parse(&raw).unwrap_err();
            let shown = format!("{err} {err:?}");
            assert!(!shown.contains(witness), "{shown}");
        }
    }

    proptest::proptest! {
        #[test]
        fn ok_keys_are_printable_ascii_within_limit(raw in proptest::prelude::any::<String>()) {
            if let Ok(key) = ApiKey::parse(&raw) {
                let v = key.expose();
                proptest::prop_assert!((1..=ApiKey::MAX_LEN).contains(&v.len()));
                proptest::prop_assert!(v.chars().all(|c| ('!'..='~').contains(&c)));
            }
        }
    }

    #[test]
    fn exceeds_max_is_the_one_length_rule() {
        let at = "a".repeat(ApiKey::MAX_LEN);
        let over = "a".repeat(ApiKey::MAX_LEN + 1);
        assert!(!ApiKey::exceeds_max(&format!(" {at} ")));
        assert!(ApiKey::exceeds_max(&over));
        assert!(ApiKey::parse(&at).is_ok());
        assert_eq!(
            ApiKey::parse(&over),
            Err(ApiKeyError::TooLong {
                max: ApiKey::MAX_LEN
            })
        );
    }

    #[test]
    fn debug_never_leaks_the_secret() {
        let key = ApiKey::parse("sk-secret").unwrap();
        let shown = format!("{key:?}");
        assert_eq!(shown, "ApiKey(***)");
        assert!(!shown.contains("sk-secret"));
    }
}
