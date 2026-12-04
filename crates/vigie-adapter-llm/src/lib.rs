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
    /// Replaces every provider host; only tests set it.
    test_base: Option<String>,
    /// Loopback address from the settings; the type rules out any other host.
    ollama: OllamaEndpoint,
}

impl HttpLlm {
    /// Production wiring: real provider hosts over HTTPS.
    #[must_use]
    pub fn new(ollama: OllamaEndpoint) -> Self {
        Self {
            transport: Transport::Remote,
            test_base: None,
            ollama,
        }
    }

    /// Points the providers at a fake server, `http://127.0.0.1:<port>`.
    #[cfg(test)]
    pub(crate) fn for_test(base: String) -> Self {
        Self {
            transport: Transport::Loopback,
            ollama: OllamaEndpoint::parse(&base).unwrap(),
            test_base: Some(base),
        }
    }

    fn agent(&self) -> Result<ureq::Agent, LlmError> {
        self.agent_with(http::remote_agent)
    }

    /// `remote` builds the HTTPS-only agent; tests inject it to skip the native certificates.
    fn agent_with(
        &self,
        remote: impl FnOnce() -> Result<ureq::Agent, LlmError>,
    ) -> Result<ureq::Agent, LlmError> {
        match self.transport {
            Transport::Remote => remote(),
            #[cfg(test)]
            Transport::Loopback => Ok(http::loopback_agent()),
        }
    }

    /// Host a remote provider is sent to.
    fn base(&self, provider: ProviderKind) -> &str {
        self.test_base.as_deref().unwrap_or(match provider {
            ProviderKind::Anthropic => ANTHROPIC_BASE,
            ProviderKind::OpenAi => OPENAI_BASE,
            ProviderKind::Mistral => MISTRAL_BASE,
            // Never reached: Ollama goes to its configured loopback endpoint.
            ProviderKind::Ollama => "",
        })
    }

    fn chat(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        chat_completions::stream(
            &self.agent()?,
            self.base(request.provider),
            request,
            cancel,
            on_chunk,
        )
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
                self.base(ProviderKind::Anthropic),
                request,
                cancel,
                on_chunk,
            ),
            ProviderKind::OpenAi | ProviderKind::Mistral => self.chat(request, cancel, on_chunk),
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

    /// Cancels 100 ms after the send starts, while the fake server is still silent.
    fn cancelled_midway(script: impl Fn() -> Script) {
        for provider in PROVIDERS {
            let server = serve(script());
            let llm = HttpLlm::for_test(server.url(""));
            let cancel = CancelToken::default();
            let key = (provider != ProviderKind::Ollama).then_some(KEY);
            let res = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(100));
                    cancel.cancel();
                });
                send(&llm, provider, key, &cancel)
            });
            assert_eq!(res, Ok(StreamEnd::Cancelled), "{provider:?}");
        }
    }

    #[test]
    fn cancel_while_waiting_for_headers() {
        cancelled_midway(|| Script::new(200, b"").head_after(Duration::from_secs(1)));
    }

    #[test]
    fn cancel_then_close_without_answer_is_not_unreachable() {
        cancelled_midway(|| Script::new(200, b"").hang_up_after(Duration::from_millis(300)));
    }

    #[test]
    fn cancel_wins_over_a_401() {
        cancelled_midway(|| Script::new(401, b"{}").head_after(Duration::from_millis(300)));
    }

    #[test]
    fn hang_up_without_cancel_is_unreachable() {
        let server = serve(Script::new(200, b"").hang_up_after(Duration::ZERO));
        let llm = HttpLlm::for_test(server.url(""));
        let res = send(&llm, ProviderKind::Ollama, None, &CancelToken::default());
        assert_eq!(res, Err(LlmError::Unreachable));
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
    fn remote_transport_uses_the_https_only_agent() {
        let endpoint = OllamaEndpoint::parse(OllamaEndpoint::DEFAULT).unwrap();
        let remote = || Ok(http::remote_agent_with(http::tests::dummy_roots()));
        let agent = HttpLlm::new(endpoint).agent_with(remote).unwrap();
        assert!(agent.config().https_only());
        let loopback = HttpLlm::for_test("http://127.0.0.1:9".to_owned());
        let local = loopback.agent_with(|| Err(LlmError::Unreachable)).unwrap();
        assert!(!local.config().https_only());
    }

    #[test]
    fn production_hosts_are_pinned() {
        let llm = HttpLlm::new(OllamaEndpoint::parse(OllamaEndpoint::DEFAULT).unwrap());
        assert_eq!(
            llm.base(ProviderKind::Anthropic),
            "https://api.anthropic.com"
        );
        assert_eq!(llm.base(ProviderKind::OpenAi), "https://api.openai.com");
        assert_eq!(llm.base(ProviderKind::Mistral), "https://api.mistral.ai");
    }
}
