//! Port `LlmProvider`: streams a model answer for a conversation.

use vigie_domain::OllamaEndpoint;

use crate::ai::{AnswerChunk, ApiKey, CancelToken, Conversation, ModelName, ProviderKind};

/// What to ask a provider.
#[derive(Debug, Clone, Copy)]
pub struct LlmRequest<'a> {
    /// Which provider to call.
    pub provider: ProviderKind,
    /// Which model.
    pub model: &'a ModelName,
    /// API key; `None` for providers that need none.
    pub key: Option<&'a ApiKey>,
    /// What was said so far.
    pub conversation: &'a Conversation,
    /// Where the local Ollama server listens; `Some` only for Ollama.
    pub ollama_endpoint: Option<&'a OllamaEndpoint>,
}

/// How a stream that did not fail ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEnd {
    /// The model finished its answer.
    Done,
    /// The model stopped before finishing: the text is incomplete.
    Truncated,
    /// The provider refused or filtered the answer: the text may be partial or empty.
    Refused,
    /// The caller cancelled through the [`CancelToken`].
    Cancelled,
}

/// Provider failures. Unit variants only: nothing from the request or answer can leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LlmError {
    /// The provider refused the key.
    #[error("the provider refused the API key")]
    InvalidKey,
    /// Quota exhausted or rate limit reached.
    #[error("the provider quota or rate limit was reached")]
    QuotaOrRateLimit,
    /// The provider could not be reached.
    #[error("the provider is unreachable")]
    Unreachable,
    /// The provider does not know the model.
    #[error("the provider does not know this model")]
    ModelUnknown,
    /// The provider rejected the request.
    #[error("the provider rejected the request")]
    Rejected,
    /// The provider failed on its side.
    #[error("the provider failed")]
    ProviderFailure,
    /// The stream broke before the end.
    #[error("the answer was interrupted")]
    Interrupted,
    /// The provider answer could not be understood.
    #[error("the provider answer is malformed")]
    MalformedAnswer,
}

/// A language-model provider.
pub trait LlmProvider {
    /// Streams the answer, calling `on_chunk` for each piece, in order.
    /// Implementations check `cancel` between chunks and stop with
    /// [`StreamEnd::Cancelled`].
    ///
    /// # Errors
    ///
    /// [`LlmError`] if the provider fails.
    fn stream(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_fixed_sentences() {
        let all = [
            (LlmError::InvalidKey, "the provider refused the API key"),
            (
                LlmError::QuotaOrRateLimit,
                "the provider quota or rate limit was reached",
            ),
            (LlmError::Unreachable, "the provider is unreachable"),
            (
                LlmError::ModelUnknown,
                "the provider does not know this model",
            ),
            (LlmError::Rejected, "the provider rejected the request"),
            (LlmError::ProviderFailure, "the provider failed"),
            (LlmError::Interrupted, "the answer was interrupted"),
            (
                LlmError::MalformedAnswer,
                "the provider answer is malformed",
            ),
        ];
        for (err, text) in all {
            assert_eq!(err.to_string(), text);
            assert!(!format!("{err:?}").contains(' '));
        }
    }
}
