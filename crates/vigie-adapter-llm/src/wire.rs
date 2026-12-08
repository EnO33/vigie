//! The request body every provider sends: model, stream flag and the conversation, plus
//! `max_tokens` where the provider requires it (Anthropic).

use serde::Serialize;
use vigie_app::ai::Role;
use vigie_app::ports::{LlmError, LlmRequest};

/// Field order is the wire order; `max_tokens` is left out when `None`.
#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    stream: bool,
    messages: Vec<WireMessage<'a>>,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: &'a str,
}

/// JSON body of a streamed chat request. `model` is passed apart from `request.model` because
/// Ollama rewrites the name.
pub(crate) fn body(
    request: &LlmRequest<'_>,
    model: &str,
    max_tokens: Option<u32>,
) -> Result<Vec<u8>, LlmError> {
    let messages = request
        .conversation
        .messages()
        .iter()
        .map(|m| WireMessage {
            role: match m.role {
                Role::User => "user",
                Role::Assistant => "assistant",
            },
            content: m.text.as_str(),
        })
        .collect();
    serde_json::to_vec(&Body {
        model,
        max_tokens,
        stream: true,
        messages,
    })
    .map_err(|_| LlmError::Rejected)
}
