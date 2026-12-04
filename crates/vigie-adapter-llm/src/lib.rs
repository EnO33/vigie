//! LLM adapter: the shared HTTP policy, status mapping and bounded line reader that every
//! provider module builds on (ADR-0010 §1-§4). A `ureq::Error` is never formatted or logged:
//! it may hold the URL or headers, and the URL may carry a key.

mod anthropic;
pub mod http;
pub mod line_reader;

use vigie_app::ai::{AnswerChunk, CancelToken, ProviderKind};
use vigie_app::ports::{LlmError, LlmProvider, LlmRequest, StreamEnd};

#[cfg(test)]
mod fake_server;

const ANTHROPIC_BASE: &str = "https://api.anthropic.com";

/// Every provider behind one `LlmProvider`, dispatched on `request.provider`.
/// Providers whose story has not landed yet answer `Rejected`.
pub struct HttpLlm {
    anthropic_base: String,
}

impl HttpLlm {
    /// Production wiring: real provider hosts over HTTPS.
    #[must_use]
    pub fn new() -> Self {
        Self {
            anthropic_base: ANTHROPIC_BASE.to_owned(),
        }
    }

    /// Points Anthropic at a fake server, `http://127.0.0.1:<port>`.
    #[cfg(test)]
    pub(crate) fn for_test(anthropic_base: String) -> Self {
        Self { anthropic_base }
    }
}

impl Default for HttpLlm {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmProvider for HttpLlm {
    fn stream(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        match request.provider {
            ProviderKind::Anthropic => {
                // Plain HTTP only reaches here through the test constructor.
                let agent = if self.anthropic_base.starts_with("https://") {
                    http::remote_agent()?
                } else {
                    http::loopback_agent()
                };
                anthropic::stream(&agent, &self.anthropic_base, request, cancel, on_chunk)
            }
            ProviderKind::OpenAi | ProviderKind::Mistral | ProviderKind::Ollama => {
                Err(LlmError::Rejected)
            }
        }
    }
}
