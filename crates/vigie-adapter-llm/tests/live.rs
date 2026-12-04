//! Opt-in live tests: they run only when their key variable is set.

use vigie_adapter_llm::HttpLlm;
use vigie_app::ai::{
    ApiKey, CancelToken, Conversation, Message, MessageText, ModelName, ProviderKind, Role,
};
use vigie_app::ports::{LlmProvider, LlmRequest, StreamEnd};
use vigie_domain::OllamaEndpoint;

#[test]
fn live_anthropic() {
    let Ok(raw) = std::env::var("VIGIE_LIVE_ANTHROPIC_KEY") else {
        return;
    };
    let key = ApiKey::parse(&raw).unwrap();
    let model = ModelName::default_for(ProviderKind::Anthropic);
    let conversation = Conversation::new(vec![Message {
        role: Role::User,
        text: MessageText::parse("Say OK").unwrap(),
    }])
    .unwrap();
    let request = LlmRequest {
        provider: ProviderKind::Anthropic,
        model: &model,
        key: Some(&key),
        conversation: &conversation,
    };
    let mut answer = String::new();
    let end = HttpLlm::new(OllamaEndpoint::parse(OllamaEndpoint::DEFAULT).unwrap())
        .stream(&request, &CancelToken::default(), &mut |c| {
            answer.push_str(c.as_str());
        })
        .unwrap();
    assert_eq!(end, StreamEnd::Done);
    assert_ne!(answer, "");
}

// A macro, not a function: the `unwrap` allowance applies inside `#[test]` bodies only.
macro_rules! live_chat {
    ($provider:expr, $variable:expr) => {{
        let provider = $provider;
        let Ok(raw) = std::env::var($variable) else {
            return;
        };
        let key = ApiKey::parse(&raw).unwrap();
        let model = ModelName::default_for(provider);
        let conversation = Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse("Say OK").unwrap(),
        }])
        .unwrap();
        let request = LlmRequest {
            provider,
            model: &model,
            key: Some(&key),
            conversation: &conversation,
        };
        let mut answer = String::new();
        let end = HttpLlm::new(OllamaEndpoint::parse(OllamaEndpoint::DEFAULT).unwrap())
            .stream(&request, &CancelToken::default(), &mut |c| {
                answer.push_str(c.as_str());
            })
            .unwrap();
        assert_eq!(end, StreamEnd::Done);
        assert_ne!(answer, "");
    }};
}

#[test]
fn live_openai() {
    live_chat!(ProviderKind::OpenAi, "VIGIE_LIVE_OPENAI_KEY");
}

#[test]
fn live_mistral() {
    live_chat!(ProviderKind::Mistral, "VIGIE_LIVE_MISTRAL_KEY");
}
