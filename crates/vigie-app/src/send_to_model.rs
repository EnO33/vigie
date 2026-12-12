//! Use case: send a conversation to a model.

use vigie_domain::OllamaEndpoint;

use crate::ai::{
    AnswerChunk, CancelToken, Conversation, MAX_MESSAGE_BYTES, ModelName, ProviderKind,
};
use crate::ports::{
    LlmError, LlmProvider, LlmRequest, SecretStore, SecretStoreError, Settings, SettingsError,
    StreamEnd,
};

/// Possible failures of [`send_to_model`]. No variant carries a key or any text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// The provider needs an API key and none is stored.
    #[error("no API key stored for this provider")]
    KeyMissing,
    /// The secret vault failed.
    #[error(transparent)]
    Keychain(SecretStoreError),
    /// The settings could not be read or hold an invalid value.
    #[error(transparent)]
    Settings(SettingsError),
    /// The provider failed.
    #[error(transparent)]
    Provider(LlmError),
    /// The answer exceeded [`MAX_MESSAGE_BYTES`]; the stream was cancelled.
    #[error("the answer is too long")]
    AnswerTooLong,
    /// The sending thread stopped unexpectedly.
    #[error("the send was interrupted")]
    Interrupted,
}

/// Sends `conversation` to `provider` and streams the answer to `on_chunk`.
///
/// The key is read from `store` on each call and only lives during it. The answer text is
/// bounded at [`MAX_MESSAGE_BYTES`]: a chunk that would exceed it is not delivered, `cancel`
/// is triggered and [`SendError::AnswerTooLong`] is returned.
///
/// # Errors
///
/// See [`SendError`]. The provider is not called if the model, the Ollama endpoint or the
/// key cannot be obtained.
pub fn send_to_model<S: Settings + ?Sized, K: SecretStore + ?Sized, L: LlmProvider + ?Sized>(
    provider: ProviderKind,
    conversation: &Conversation,
    settings: &S,
    store: &K,
    llm: &L,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, SendError> {
    let model = settings
        .ai_model(provider)
        .map_err(SendError::Settings)?
        .unwrap_or_else(|| ModelName::default_for(provider));
    let ollama_endpoint = if provider == ProviderKind::Ollama {
        Some(
            match settings.ollama_endpoint().map_err(SendError::Settings)? {
                Some(endpoint) => endpoint,
                None => OllamaEndpoint::parse(OllamaEndpoint::DEFAULT)
                    .map_err(|e| SendError::Settings(SettingsError::InvalidOllamaEndpoint(e)))?,
            },
        )
    } else {
        None
    };
    let key = if provider.requires_api_key() {
        Some(
            store
                .load(provider)
                .map_err(SendError::Keychain)?
                .ok_or(SendError::KeyMissing)?,
        )
    } else {
        None
    };
    let request = LlmRequest {
        provider,
        model: &model,
        key: key.as_ref(),
        conversation,
        ollama_endpoint: ollama_endpoint.as_ref(),
    };
    let mut total = 0_usize;
    let mut too_long = false;
    let end = llm.stream(&request, cancel, &mut |chunk| {
        if too_long {
            return;
        }
        match total.checked_add(chunk.as_str().len()) {
            Some(sum) if sum <= MAX_MESSAGE_BYTES => {
                total = sum;
                on_chunk(chunk);
            }
            _ => {
                too_long = true;
                cancel.cancel();
            }
        }
    });
    if too_long {
        return Err(SendError::AnswerTooLong);
    }
    end.map_err(SendError::Provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{ApiKey, Message, MessageText, Role};
    use crate::ports::fake_llm::{FakeLlmProvider, SeenRequest};
    use crate::ports::fake_secret_store::FakeSecretStore;
    use crate::ports::fake_settings::FakeSettings;
    use vigie_domain::OllamaEndpointError;

    const WITNESS: &str = "sk-witness-123";

    fn conversation() -> Conversation {
        Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse("hello").unwrap(),
        }])
        .unwrap()
    }

    fn settings() -> FakeSettings {
        FakeSettings::new(Ok(None))
    }

    fn store_with(provider: ProviderKind) -> FakeSecretStore {
        let mut s = FakeSecretStore::default();
        s.store(provider, ApiKey::parse(WITNESS).unwrap()).unwrap();
        s
    }

    fn send(
        provider: ProviderKind,
        settings: &FakeSettings,
        store: &FakeSecretStore,
        llm: &FakeLlmProvider,
        cancel: &CancelToken,
    ) -> (Result<StreamEnd, SendError>, Vec<String>) {
        let mut seen = Vec::new();
        let r = send_to_model(
            provider,
            &conversation(),
            settings,
            store,
            llm,
            cancel,
            &mut |c| seen.push(c.as_str().to_owned()),
        );
        (r, seen)
    }

    #[test]
    fn truncated_and_refused_pass_through() {
        for end in [StreamEnd::Truncated, StreamEnd::Refused] {
            let store = store_with(ProviderKind::Anthropic);
            let llm = FakeLlmProvider::new(&["a"], Ok(end));
            let (r, seen) = send(
                ProviderKind::Anthropic,
                &settings(),
                &store,
                &llm,
                &CancelToken::default(),
            );
            assert_eq!(r, Ok(end));
            assert_eq!(seen, ["a"]);
        }
    }

    #[test]
    fn happy_path_anthropic() {
        let store = store_with(ProviderKind::Anthropic);
        let llm = FakeLlmProvider::new(&["a", "b", "c"], Ok(StreamEnd::Done));
        let (r, seen) = send(
            ProviderKind::Anthropic,
            &settings(),
            &store,
            &llm,
            &CancelToken::default(),
        );
        assert_eq!(r, Ok(StreamEnd::Done));
        assert_eq!(seen, ["a", "b", "c"]);
        let req = llm.last_request().unwrap();
        assert!(req.had_key);
        assert_eq!(req.conversation, conversation());
        assert_eq!(req.model, ModelName::default_for(ProviderKind::Anthropic));
    }

    #[test]
    fn configured_model_is_used() {
        let store = store_with(ProviderKind::OpenAi);
        let llm = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        let s = settings().with_model(
            ProviderKind::OpenAi,
            Ok(Some(ModelName::parse("custom-1").unwrap())),
        );
        send(
            ProviderKind::OpenAi,
            &s,
            &store,
            &llm,
            &CancelToken::default(),
        )
        .0
        .unwrap();
        assert_eq!(llm.last_request().unwrap().model.as_str(), "custom-1");
    }

    #[test]
    fn missing_key_does_not_call_provider() {
        let llm = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
        let (r, seen) = send(
            ProviderKind::OpenAi,
            &settings(),
            &FakeSecretStore::default(),
            &llm,
            &CancelToken::default(),
        );
        assert_eq!(r, Err(SendError::KeyMissing));
        assert_eq!(seen.len(), 0);
        assert_eq!(llm.last_request(), None);
    }

    #[test]
    fn keychain_failure_does_not_call_provider() {
        let store = store_with(ProviderKind::Mistral);
        store.fail_next(SecretStoreError::AccessDenied);
        let llm = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
        let (r, _) = send(
            ProviderKind::Mistral,
            &settings(),
            &store,
            &llm,
            &CancelToken::default(),
        );
        assert_eq!(r, Err(SendError::Keychain(SecretStoreError::AccessDenied)));
        assert_eq!(llm.last_request(), None);
    }

    #[test]
    fn ollama_reads_no_key() {
        let store = FakeSecretStore::default();
        let llm = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
        let (r, _) = send(
            ProviderKind::Ollama,
            &settings(),
            &store,
            &llm,
            &CancelToken::default(),
        );
        assert_eq!(r, Ok(StreamEnd::Done));
        assert_eq!(store.loads(), 0);
        assert!(!llm.last_request().unwrap().had_key);
    }

    fn endpoint(port: u16) -> OllamaEndpoint {
        OllamaEndpoint::parse(&format!("http://127.0.0.1:{port}")).unwrap()
    }

    fn ollama_endpoint_seen(s: &FakeSettings, llm: &FakeLlmProvider) -> Option<OllamaEndpoint> {
        let seen = ollama_request_seen(s, llm);
        seen.ollama_endpoint
    }

    fn ollama_request_seen(s: &FakeSettings, llm: &FakeLlmProvider) -> SeenRequest {
        let store = FakeSecretStore::default();
        send(
            ProviderKind::Ollama,
            s,
            &store,
            llm,
            &CancelToken::default(),
        )
        .0
        .unwrap();
        llm.last_request().unwrap()
    }

    #[test]
    fn ollama_endpoint_is_read_on_each_send() {
        let llm = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        let a = settings().with_endpoint(Ok(Some(endpoint(1111))));
        assert_eq!(ollama_endpoint_seen(&a, &llm), Some(endpoint(1111)));
        let b = settings().with_endpoint(Ok(Some(endpoint(2222))));
        assert_eq!(ollama_endpoint_seen(&b, &llm), Some(endpoint(2222)));
    }

    #[test]
    fn ollama_endpoint_defaults() {
        let llm = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        let seen = ollama_endpoint_seen(&settings(), &llm);
        assert_eq!(seen, Some(endpoint(11434)));
    }

    #[test]
    fn remote_request_has_no_ollama_endpoint() {
        let store = store_with(ProviderKind::OpenAi);
        let llm = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        let s = settings().with_endpoint(Ok(Some(endpoint(1111))));
        send(
            ProviderKind::OpenAi,
            &s,
            &store,
            &llm,
            &CancelToken::default(),
        )
        .0
        .unwrap();
        assert_eq!(llm.last_request().unwrap().ollama_endpoint, None);
    }

    #[test]
    fn invalid_settings_stop_before_key_and_provider() {
        let bad_model = SettingsError::InvalidModel(crate::ai::ModelNameError::Empty);
        let bad_endpoint = SettingsError::InvalidOllamaEndpoint(OllamaEndpointError::NotUrl);
        let cases = [
            (
                ProviderKind::Anthropic,
                settings().with_model(ProviderKind::Anthropic, Err(bad_model)),
            ),
            (
                ProviderKind::Ollama,
                settings().with_endpoint(Err(bad_endpoint)),
            ),
        ];
        for (provider, s) in cases {
            let store = store_with(provider);
            let llm = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
            let (r, _) = send(provider, &s, &store, &llm, &CancelToken::default());
            assert!(matches!(r, Err(SendError::Settings(_))));
            assert_eq!(store.loads(), 0);
            assert_eq!(llm.last_request(), None);
        }
    }

    #[test]
    fn provider_error_after_a_chunk() {
        let store = store_with(ProviderKind::Anthropic);
        let llm = FakeLlmProvider::new(&["a"], Err(LlmError::QuotaOrRateLimit));
        let (r, seen) = send(
            ProviderKind::Anthropic,
            &settings(),
            &store,
            &llm,
            &CancelToken::default(),
        );
        assert_eq!(r, Err(SendError::Provider(LlmError::QuotaOrRateLimit)));
        assert_eq!(seen, ["a"]);
    }

    #[test]
    fn cancelled_before_the_call() {
        let store = store_with(ProviderKind::Anthropic);
        let llm = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
        let cancel = CancelToken::default();
        cancel.cancel();
        let (r, seen) = send(ProviderKind::Anthropic, &settings(), &store, &llm, &cancel);
        assert_eq!(r, Ok(StreamEnd::Cancelled));
        assert_eq!(seen.len(), 0);
    }

    #[test]
    fn key_is_read_on_each_send() {
        let store = store_with(ProviderKind::Anthropic);
        let llm = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        for _ in 0..2 {
            send(
                ProviderKind::Anthropic,
                &settings(),
                &store,
                &llm,
                &CancelToken::default(),
            )
            .0
            .unwrap();
        }
        assert_eq!(store.loads(), 2);
    }

    #[test]
    fn answer_over_the_limit_is_cut_and_cancelled() {
        let store = store_with(ProviderKind::Anthropic);
        let big = "x".repeat(MAX_MESSAGE_BYTES);
        let llm = FakeLlmProvider::new(&[&big, "y", "z"], Ok(StreamEnd::Done));
        let cancel = CancelToken::default();
        let (r, seen) = send(ProviderKind::Anthropic, &settings(), &store, &llm, &cancel);
        assert_eq!(r, Err(SendError::AnswerTooLong));
        assert_eq!(seen.len(), 1);
        assert!(cancel.is_cancelled());
    }

    #[test]
    fn answer_exactly_at_the_limit_is_done() {
        let store = store_with(ProviderKind::Anthropic);
        let half = "x".repeat(MAX_MESSAGE_BYTES / 2);
        let llm = FakeLlmProvider::new(&[&half, &half], Ok(StreamEnd::Done));
        let cancel = CancelToken::default();
        let (r, seen) = send(ProviderKind::Anthropic, &settings(), &store, &llm, &cancel);
        assert_eq!(r, Ok(StreamEnd::Done));
        assert_eq!(seen.len(), 2);
        assert!(!cancel.is_cancelled());
    }

    #[test]
    fn errors_never_show_the_key() {
        let all = [
            SendError::KeyMissing,
            SendError::Keychain(SecretStoreError::Failed),
            SendError::Settings(SettingsError::Malformed),
            SendError::Provider(LlmError::InvalidKey),
            SendError::AnswerTooLong,
            SendError::Interrupted,
        ];
        for e in all {
            assert!(!format!("{e} {e:?}").contains(WITNESS));
        }
    }
}
