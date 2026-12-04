//! Chat Completions streamed, shared by `OpenAI` and Mistral (ADR-0010 §2, §6; wire facts O1-O4,
//! M1-M4). Nothing from the request or the answer is ever logged or put in an error: `OpenAI`
//! echoes a masked key in its error bodies, so an error body is never read.

use serde::{Deserialize, Serialize};
use vigie_app::ai::{AnswerChunk, CancelToken, ProviderKind, Role};
use vigie_app::ports::{LlmError, LlmRequest, StreamEnd};

use crate::http::map_status;
use crate::line_reader::{Line, LineReader};

const PATH: &str = "/v1/chat/completions";

/// Production host of a provider; `None` for a provider that does not speak this protocol.
pub(crate) fn host(provider: ProviderKind) -> Option<&'static str> {
    match provider {
        ProviderKind::OpenAi => Some("https://api.openai.com"),
        ProviderKind::Mistral => Some("https://api.mistral.ai"),
        ProviderKind::Anthropic | ProviderKind::Ollama => None,
    }
}

#[derive(Serialize)]
struct Body<'a> {
    model: &'a str,
    stream: bool,
    messages: Vec<WireMessage<'a>>,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: &'a str,
}

/// One data line. A top-level `error` marks a mid-stream error (shape not verified, O4).
#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Choice {
    delta: Option<Delta>,
}

#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
}

fn body(request: &LlmRequest<'_>) -> Result<Vec<u8>, LlmError> {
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
        model: request.model.as_str(),
        stream: true,
        messages,
    })
    .map_err(|_| LlmError::Rejected)
}

/// Streams one answer from `base` (the provider host in production).
pub(crate) fn stream(
    agent: &ureq::Agent,
    base: &str,
    request: &LlmRequest<'_>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    let key = request.key.ok_or(LlmError::InvalidKey)?;
    let payload = body(request)?;
    // A send cancelled before it starts is never sent (nor billed).
    if cancel.is_cancelled() {
        return Ok(StreamEnd::Cancelled);
    }
    let response = agent
        .post(format!("{base}{PATH}"))
        .header("authorization", format!("Bearer {}", key.expose()))
        .header("content-type", "application/json")
        .send(payload.as_slice())
        // The error is dropped unread: it may hold the URL or headers.
        .map_err(|_| LlmError::Unreachable)?;
    // The error body is not read: it may echo the key and no variant needs it (O4).
    if let Some(err) = map_status(response.status().as_u16()) {
        return Err(err);
    }
    read_events(
        LineReader::new(response.into_body().into_reader()),
        cancel,
        on_chunk,
    )
}

fn read_events<R: std::io::Read>(
    mut lines: LineReader<R>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    loop {
        let line = match lines.next_line(cancel)? {
            Line::Cancelled => return Ok(StreamEnd::Cancelled),
            Line::Eof => return Err(LlmError::Interrupted),
            Line::Text(line) => line,
        };
        // Blank lines, comments and other SSE fields are ignored.
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        if data.trim() == "[DONE]" {
            return Ok(StreamEnd::Done);
        }
        let chunk: Chunk = serde_json::from_str(data).map_err(|_| LlmError::MalformedAnswer)?;
        if chunk.error.is_some() {
            return Err(LlmError::ProviderFailure);
        }
        let text = chunk
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.delta)
            .and_then(|d| d.content);
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            on_chunk(AnswerChunk::new(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HttpLlm;
    use crate::fake_server::{Mode, Script, serve};
    use proptest::prelude::*;
    use std::time::{Duration, Instant};
    use vigie_app::ai::{ApiKey, Conversation, Message, MessageText, ModelName};
    use vigie_app::ports::LlmProvider;

    #[test]
    fn production_hosts_are_pinned() {
        assert_eq!(host(ProviderKind::OpenAi), Some("https://api.openai.com"));
        assert_eq!(host(ProviderKind::Mistral), Some("https://api.mistral.ai"));
        assert_eq!(host(ProviderKind::Anthropic), None);
        assert_eq!(host(ProviderKind::Ollama), None);
    }

    const WITNESS: &str = "sk-vigie-witness-0123456789abcdef";
    const OPENAI_OK: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/openai-stream-ok.sse");
    const MISTRAL_OK: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/mistral-stream-ok.sse");
    const PROVIDERS: [(ProviderKind, &str); 2] = [
        (ProviderKind::OpenAi, OPENAI_OK),
        (ProviderKind::Mistral, MISTRAL_OK),
    ];

    fn request_for<T>(
        provider: ProviderKind,
        key: Option<&str>,
        f: impl FnOnce(&LlmRequest<'_>) -> T,
    ) -> T {
        let model = ModelName::parse_for(provider, "model-test").unwrap();
        let key = key.map(|k| ApiKey::parse(k).unwrap());
        let conv = Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse("Say OK").unwrap(),
        }])
        .unwrap();
        f(&LlmRequest {
            provider,
            model: &model,
            key: key.as_ref(),
            conversation: &conv,
        })
    }

    fn run(
        provider: ProviderKind,
        script: Script,
        cancel: &CancelToken,
    ) -> (
        Result<StreamEnd, LlmError>,
        Vec<String>,
        crate::fake_server::Server,
    ) {
        let server = serve(script);
        let llm = HttpLlm::for_test(server.url(""));
        let mut chunks = Vec::new();
        let res = request_for(provider, Some(WITNESS), |req| {
            llm.stream(req, cancel, &mut |c| chunks.push(c.as_str().to_owned()))
        });
        (res, chunks, server)
    }

    fn sse(body: &str) -> Script {
        Script::new(200, body.as_bytes())
    }

    fn data_line(content: &str) -> String {
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":{content}}}}}]}}\n\n")
    }

    #[test]
    fn replays_fixture_and_checks_request() {
        for (provider, fixture) in PROVIDERS {
            let (res, chunks, server) = run(provider, sse(fixture), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done), "{provider:?}");
            assert_eq!(chunks.concat(), "Hello!");
            assert_eq!(chunks, ["Hello", "!"]);
            let req = server.request();
            assert_eq!(
                (req.method.as_str(), req.path.as_str()),
                ("POST", "/v1/chat/completions")
            );
            assert_eq!(
                req.header("authorization"),
                Some(format!("Bearer {WITNESS}").as_str())
            );
            assert_eq!(req.header("content-type"), Some("application/json"));
            assert_eq!(
                String::from_utf8(req.body).unwrap(),
                r#"{"model":"model-test","stream":true,"messages":[{"role":"user","content":"Say OK"}]}"#
            );
        }
    }

    #[test]
    fn status_table() {
        let table = [
            (401, LlmError::InvalidKey),
            (403, LlmError::InvalidKey),
            (402, LlmError::QuotaOrRateLimit),
            (429, LlmError::QuotaOrRateLimit),
            (404, LlmError::ModelUnknown),
            (400, LlmError::Rejected),
            (422, LlmError::Rejected),
            (500, LlmError::ProviderFailure),
            (503, LlmError::ProviderFailure),
        ];
        for (provider, _) in PROVIDERS {
            for (status, expected) in &table {
                let script = Script::new(*status, br#"{"error":{"code":"insufficient_quota"}}"#);
                let (res, chunks, _s) = run(provider, script, &CancelToken::default());
                assert_eq!(res, Err(*expected), "{provider:?} {status}");
                assert_eq!(chunks, Vec::<String>::new());
            }
        }
    }

    #[test]
    fn error_body_with_key_does_not_leak() {
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-vigie*********************cdef."}}"#;
        for (provider, _) in PROVIDERS {
            let (res, _, _s) = run(
                provider,
                Script::new(401, body.as_bytes()),
                &CancelToken::default(),
            );
            let shown = format!("{res:?}");
            for part in ["sk-vigie", "cdef", WITNESS] {
                assert!(!shown.contains(part));
            }
            let err = res.unwrap_err();
            assert!(!format!("{err}").contains("sk-vigie"));
        }
    }

    #[test]
    fn text_is_passed_verbatim() {
        let text = "<img src=x onerror=alert(1)>";
        let body = format!("{}data: [DONE]\n\n", data_line(&format!("{text:?}")));
        for (provider, _) in PROVIDERS {
            let (res, chunks, _s) = run(provider, sse(&body), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done));
            assert_eq!(chunks, [text]);
        }
    }

    #[test]
    fn empty_shapes_emit_nothing() {
        let lines = [
            r#"data: {"choices":[]}"#,
            r#"data: {"choices":[{"delta":{}}]}"#,
            r#"data: {"choices":[{"delta":{"content":null}}]}"#,
            r#"data: {"choices":[{"delta":{"content":""}}]}"#,
            r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            r#"data: {"id":"x"}"#,
            ": comment",
        ];
        let body = format!("{}\n\ndata: [DONE]\n\n", lines.join("\n\n"));
        for (provider, _) in PROVIDERS {
            let (res, chunks, _s) = run(provider, sse(&body), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done));
            assert_eq!(chunks, Vec::<String>::new());
        }
    }

    #[test]
    fn mid_stream_error_object() {
        let body = format!(
            "{}data: {{\"error\":{{\"message\":\"boom\"}}}}\n\n",
            data_line("\"a\"")
        );
        let (res, chunks, _s) = run(ProviderKind::OpenAi, sse(&body), &CancelToken::default());
        assert_eq!(chunks, ["a"]);
        assert_eq!(res, Err(LlmError::ProviderFailure));
    }

    #[test]
    fn malformed_inputs() {
        let big = format!("data: {}\n", "x".repeat(300 * 1024));
        let cases: Vec<(Vec<u8>, LlmError)> = vec![
            (
                b"data: {\"choices\":[{\"delta\":".to_vec(),
                LlmError::MalformedAnswer,
            ),
            (b"data: [DONE\n\n".to_vec(), LlmError::MalformedAnswer),
            (b"data: \xff\xfe\n".to_vec(), LlmError::MalformedAnswer),
            (big.into_bytes(), LlmError::MalformedAnswer),
            (
                b"<html><body>captive portal</body></html>".to_vec(),
                LlmError::Interrupted,
            ),
            (Vec::new(), LlmError::Interrupted),
        ];
        for (provider, _) in PROVIDERS {
            for (body, expected) in &cases {
                let (res, chunks, _s) =
                    run(provider, Script::new(200, body), &CancelToken::default());
                assert_eq!(res, Err(*expected));
                assert_eq!(chunks, Vec::<String>::new());
            }
        }
    }

    #[test]
    fn eof_without_done_is_interrupted() {
        let cut = OPENAI_OK.split("data: [DONE]").next().unwrap();
        let (res, chunks, _s) = run(ProviderKind::OpenAi, sse(cut), &CancelToken::default());
        assert_eq!(res, Err(LlmError::Interrupted));
        assert_eq!(chunks, ["Hello", "!"]);
    }

    #[test]
    fn cancel_after_first_chunk() {
        for (provider, _) in PROVIDERS {
            let chunk = data_line("\"a\"").into_bytes();
            let script = Script::chunked(200, vec![(Duration::ZERO, chunk)], Mode::Endless);
            let server = serve(script);
            let llm = HttpLlm::for_test(server.url(""));
            let cancel = CancelToken::default();
            let mut at = None;
            // Watchdog: an endless stream that never delivers must still fail fast.
            let (res, took) = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_secs(3));
                    cancel.cancel();
                });
                let res = request_for(provider, Some(WITNESS), |req| {
                    llm.stream(req, &cancel, &mut |_| {
                        cancel.cancel();
                        at = Some(Instant::now());
                    })
                });
                (res, at.map(|t| t.elapsed()))
            });
            assert_eq!(res, Ok(StreamEnd::Cancelled));
            assert!(took.unwrap() < Duration::from_millis(200));
        }
    }

    #[test]
    fn cancelled_before_send_is_never_sent() {
        let cancel = CancelToken::default();
        cancel.cancel();
        let llm = HttpLlm::for_test("http://127.0.0.1:9".to_owned());
        let res = request_for(ProviderKind::Mistral, Some(WITNESS), |req| {
            llm.stream(req, &cancel, &mut |_| {})
        });
        assert_eq!(res, Ok(StreamEnd::Cancelled));
    }

    #[test]
    fn missing_key_is_invalid_key() {
        let llm = HttpLlm::for_test("http://127.0.0.1:9".to_owned());
        for (provider, _) in PROVIDERS {
            let res = request_for(provider, None, |req| {
                llm.stream(req, &CancelToken::default(), &mut |_| {})
            });
            assert_eq!(res, Err(LlmError::InvalidKey));
        }
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let res = read_events(LineReader::new(&bytes[..]), &CancelToken::default(), &mut |_| {});
            prop_assert!(matches!(
                res,
                Ok(StreamEnd::Done) | Err(LlmError::Interrupted | LlmError::MalformedAnswer | LlmError::ProviderFailure)
            ));
        }
    }
}
