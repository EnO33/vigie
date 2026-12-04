//! LLM adapter: the shared HTTP policy, status mapping and bounded line reader that every
//! provider module builds on (ADR-0010 §1-§4). A `ureq::Error` is never formatted or logged:
//! it may hold the URL or headers, and the URL may carry a key.

mod anthropic;
mod chat_completions;
pub mod http;
pub mod line_reader;
mod ollama;

use vigie_app::ai::{AnswerChunk, CancelToken, ProviderKind};
use vigie_app::ports::{LlmError, LlmProvider, LlmRequest, StreamEnd};
use vigie_domain::OllamaEndpoint;

#[cfg(test)]
mod fake_server;

const ANTHROPIC_BASE: &str = "https://api.anthropic.com";
const OPENAI_BASE: &str = "https://api.openai.com";
const MISTRAL_BASE: &str = "https://api.mistral.ai";

/// Which agent the remote providers use. Only the test constructor can pick `Loopback`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transport {
    Remote,
    #[cfg(test)]
    Loopback,
}

/// Every provider behind one `LlmProvider`, dispatched on `request.provider`.
pub struct HttpLlm {
    transport: Transport,
    anthropic_base: String,
    /// Replaces the `OpenAI` and Mistral hosts; only tests set it.
    chat_base: Option<String>,
    /// Loopback address from the settings; the type rules out any other host.
    ollama: OllamaEndpoint,
}

impl HttpLlm {
    /// Production wiring: real provider hosts over HTTPS.
    #[must_use]
    pub fn new(ollama: OllamaEndpoint) -> Self {
        Self {
            transport: Transport::Remote,
            anthropic_base: ANTHROPIC_BASE.to_owned(),
            chat_base: None,
            ollama,
        }
    }

    /// Points the providers at a fake server, `http://127.0.0.1:<port>`.
    #[cfg(test)]
    pub(crate) fn for_test(base: String) -> Self {
        Self {
            transport: Transport::Loopback,
            chat_base: Some(base.clone()),
            ollama: OllamaEndpoint::parse(&base).unwrap(),
            anthropic_base: base,
        }
    }

    fn agent(&self) -> Result<ureq::Agent, LlmError> {
        match self.transport {
            Transport::Remote => http::remote_agent(),
            #[cfg(test)]
            Transport::Loopback => Ok(http::loopback_agent()),
        }
    }

    fn chat(
        &self,
        default_base: &'static str,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        let base = self.chat_base.as_deref().unwrap_or(default_base);
        chat_completions::stream(&self.agent()?, base, request, cancel, on_chunk)
    }
}

impl LlmProvider for HttpLlm {
    fn stream(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        // A cancelled send takes back the user's action: nothing leaves the machine, and
        // cancel wins over a missing key or an unloadable certificate store.
        if cancel.is_cancelled() {
            return Ok(StreamEnd::Cancelled);
        }
        match request.provider {
            ProviderKind::Anthropic => anthropic::stream(
                &self.agent()?,
                &self.anthropic_base,
                request,
                cancel,
                on_chunk,
            ),
            ProviderKind::OpenAi => self.chat(OPENAI_BASE, request, cancel, on_chunk),
            ProviderKind::Mistral => self.chat(MISTRAL_BASE, request, cancel, on_chunk),
            ProviderKind::Ollama => ollama::stream(
                &http::loopback_agent(),
                &self.ollama,
                request,
                cancel,
                on_chunk,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_server::{Script, serve};
    use std::time::Duration;
    use vigie_app::ai::{ApiKey, Conversation, Message, MessageText, ModelName, Role};

    const KEY: &str = "sk-vigie-witness-0123456789abcdef";
    const PROVIDERS: [ProviderKind; 4] = [
        ProviderKind::Anthropic,
        ProviderKind::OpenAi,
        ProviderKind::Mistral,
        ProviderKind::Ollama,
    ];

    fn inputs(
        provider: ProviderKind,
        key: Option<&str>,
    ) -> (ModelName, Option<ApiKey>, Conversation) {
        let model = ModelName::parse_for(provider, "some-model").unwrap();
        let key = key.map(|k| ApiKey::parse(k).unwrap());
        let text = MessageText::parse("hi").unwrap();
        let conv = Conversation::new(vec![Message {
            role: Role::User,
            text,
        }])
        .unwrap();
        (model, key, conv)
    }

    fn send(
        llm: &HttpLlm,
        provider: ProviderKind,
        key: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<StreamEnd, LlmError> {
        let (model, key, conv) = inputs(provider, key);
        let req = LlmRequest {
            provider,
            model: &model,
            key: key.as_ref(),
            conversation: &conv,
        };
        llm.stream(&req, cancel, &mut |_| {})
    }

    #[test]
    fn cancelled_send_never_connects() {
        for provider in PROVIDERS {
            let server = serve(Script::new(200, b"data: [DONE]\n\n"));
            let llm = HttpLlm::for_test(server.url(""));
            let cancel = CancelToken::default();
            cancel.cancel();
            let key = (provider != ProviderKind::Ollama).then_some(KEY);
            let res = send(&llm, provider, key, &cancel);
            assert_eq!(res, Ok(StreamEnd::Cancelled), "{provider:?}");
            assert!(
                !server.connected_within(Duration::from_millis(200)),
                "{provider:?}"
            );
        }
    }

    #[test]
    fn cancel_wins_over_a_missing_key() {
        let llm = HttpLlm::for_test("http://127.0.0.1:9".to_owned());
        let cancel = CancelToken::default();
        cancel.cancel();
        for provider in [
            ProviderKind::Anthropic,
            ProviderKind::OpenAi,
            ProviderKind::Mistral,
        ] {
            assert_eq!(
                send(&llm, provider, None, &cancel),
                Ok(StreamEnd::Cancelled)
            );
        }
    }

    #[test]
    fn only_the_test_constructor_is_loopback() {
        let endpoint = OllamaEndpoint::parse(OllamaEndpoint::DEFAULT).unwrap();
        assert_eq!(HttpLlm::new(endpoint).transport, Transport::Remote);
        assert_eq!(
            HttpLlm::for_test("http://127.0.0.1:9".to_owned()).transport,
            Transport::Loopback
        );
    }

    #[test]
    fn production_hosts_are_pinned() {
        assert_eq!(ANTHROPIC_BASE, "https://api.anthropic.com");
        assert_eq!(OPENAI_BASE, "https://api.openai.com");
        assert_eq!(MISTRAL_BASE, "https://api.mistral.ai");
    }
}
