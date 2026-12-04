//! In-memory `LlmProvider` for tests.

use std::cell::RefCell;

use vigie_domain::OllamaEndpoint;

use crate::ai::{AnswerChunk, CancelToken, Conversation, ModelName, ProviderKind};
use crate::ports::llm::{LlmError, LlmProvider, LlmRequest, StreamEnd};

/// What the fake saw in its last request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeenRequest {
    pub provider: ProviderKind,
    pub model: ModelName,
    pub had_key: bool,
    pub conversation: Conversation,
    pub ollama_endpoint: Option<OllamaEndpoint>,
}

/// Streams programmed chunks, then the programmed end.
pub(crate) struct FakeLlmProvider {
    chunks: Vec<AnswerChunk>,
    end: Result<StreamEnd, LlmError>,
    last: RefCell<Option<SeenRequest>>,
}

impl FakeLlmProvider {
    pub(crate) fn new(chunks: &[&str], end: Result<StreamEnd, LlmError>) -> Self {
        Self {
            chunks: chunks.iter().map(|c| AnswerChunk::new(*c)).collect(),
            end,
            last: RefCell::new(None),
        }
    }

    pub(crate) fn last_request(&self) -> Option<SeenRequest> {
        self.last.borrow().clone()
    }
}

impl LlmProvider for FakeLlmProvider {
    fn stream(
        &self,
        request: &LlmRequest<'_>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        *self.last.borrow_mut() = Some(SeenRequest {
            provider: request.provider,
            model: request.model.clone(),
            had_key: request.key.is_some(),
            conversation: request.conversation.clone(),
            ollama_endpoint: request.ollama_endpoint.cloned(),
        });
        for chunk in &self.chunks {
            if cancel.is_cancelled() {
                return Ok(StreamEnd::Cancelled);
            }
            on_chunk(chunk.clone());
        }
        // The token may have been cancelled during the last chunk, or before a stream with none.
        if cancel.is_cancelled() {
            return Ok(StreamEnd::Cancelled);
        }
        self.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{ApiKey, Message, MessageText, Role};

    fn conversation() -> Conversation {
        Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse("hello").unwrap(),
        }])
        .unwrap()
    }

    fn model() -> ModelName {
        ModelName::parse("m-1").unwrap()
    }

    fn run(
        fake: &FakeLlmProvider,
        cancel: &CancelToken,
        key: Option<&ApiKey>,
        mut on: impl FnMut(AnswerChunk),
    ) -> Result<StreamEnd, LlmError> {
        let (model, conv) = (model(), conversation());
        let request = LlmRequest {
            provider: ProviderKind::Mistral,
            model: &model,
            key,
            conversation: &conv,
            ollama_endpoint: None,
        };
        fake.stream(&request, cancel, &mut on)
    }

    #[test]
    fn streams_in_order_then_ends() {
        let fake = FakeLlmProvider::new(&["a", "b", "c"], Ok(StreamEnd::Done));
        let mut seen = Vec::new();
        let end = run(&fake, &CancelToken::default(), None, |c| {
            seen.push(c.as_str().to_owned());
        });
        assert_eq!(end, Ok(StreamEnd::Done));
        assert_eq!(seen, ["a", "b", "c"]);
    }

    #[test]
    fn stops_when_cancelled_between_chunks() {
        let fake = FakeLlmProvider::new(&["a", "b", "c"], Ok(StreamEnd::Done));
        let cancel = CancelToken::default();
        let mut count = 0;
        let end = run(&fake, &cancel, None, |_| {
            count += 1;
            cancel.cancel();
        });
        assert_eq!(count, 1);
        assert_eq!(end, Ok(StreamEnd::Cancelled));
    }

    #[test]
    fn cancelled_during_last_chunk_or_with_no_chunks() {
        let fake = FakeLlmProvider::new(&["a"], Ok(StreamEnd::Done));
        let cancel = CancelToken::default();
        assert_eq!(
            run(&fake, &cancel, None, |_| cancel.cancel()),
            Ok(StreamEnd::Cancelled)
        );
        let empty = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        let early = CancelToken::default();
        early.cancel();
        assert_eq!(run(&empty, &early, None, |_| {}), Ok(StreamEnd::Cancelled));
    }

    #[test]
    fn returns_programmed_error_after_chunks() {
        let fake = FakeLlmProvider::new(&["a"], Err(LlmError::Interrupted));
        let mut count = 0;
        let end = run(&fake, &CancelToken::default(), None, |_| count += 1);
        assert_eq!((count, end), (1, Err(LlmError::Interrupted)));
    }

    #[test]
    fn records_last_request() {
        let fake = FakeLlmProvider::new(&[], Ok(StreamEnd::Done));
        assert_eq!(fake.last_request(), None);
        let key = ApiKey::parse("sk-x").unwrap();
        run(&fake, &CancelToken::default(), Some(&key), |_| {}).unwrap();
        let seen = fake.last_request().unwrap();
        assert_eq!(seen.provider, ProviderKind::Mistral);
        assert_eq!(seen.model.as_str(), "m-1");
        assert!(seen.had_key);
        assert_eq!(seen.conversation, conversation());
    }
}
