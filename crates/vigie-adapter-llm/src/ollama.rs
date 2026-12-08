//! Local Ollama `/api/chat`, streamed as NDJSON (ADR-0010 §2, §7; wire facts L1-L6).
//! No key, no auth header. Nothing from the request or the answer is logged or put in an error.

use serde::Deserialize;
use vigie_app::ai::{AnswerChunk, CancelToken};
use vigie_app::ports::{LlmError, LlmRequest, StreamEnd};
use vigie_domain::OllamaEndpoint;

use crate::http::{after_send, map_status};
use crate::line_reader::{Line, LineReader};
use crate::wire::body;

/// One NDJSON line: a chunk, or `{"error": "…"}` (L5).
#[derive(Deserialize)]
struct Chunk {
    message: Option<Message>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

/// Pins the name to the local source (ADR-0010 L17-L18): Ollama answers 404 for a model that
/// is only a remote forwarder when the name carries `:local`. Already suffixed names are kept.
fn local_name(model: &str) -> String {
    let tagged_local = model
        .rsplit_once(':')
        .is_some_and(|(_, tag)| tag.eq_ignore_ascii_case("local"));
    if tagged_local {
        model.to_owned()
    } else {
        format!("{model}:local")
    }
}

/// Streams one answer from the local server at `endpoint`.
pub(crate) fn stream(
    agent: &ureq::Agent,
    endpoint: &OllamaEndpoint,
    request: &LlmRequest<'_>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    // The use case never sends a key to Ollama: a key here is a bug, and is never sent.
    if request.key.is_some() {
        return Err(LlmError::Rejected);
    }
    let payload = body(request, &local_name(request.model.as_str()), None)?;
    let response = agent
        .post(endpoint.chat_url().as_str())
        .header("content-type", "application/json")
        .send(payload.as_slice());
    let Some(response) = after_send(response, cancel)? else {
        return Ok(StreamEnd::Cancelled);
    };
    // Ollama has no key: an auth failure is a misconfiguration (a proxy), not `InvalidKey`.
    if matches!(response.status().as_u16(), 401 | 403) {
        return Err(LlmError::Rejected);
    }
    if let Some(err) = map_status(response.status().as_u16()) {
        return Err(err);
    }
    read_lines(
        LineReader::new(response.into_body().into_reader()),
        cancel,
        on_chunk,
    )
}

/// The two documented forms (L4): `model 'x' not found` and
/// `model "x" not found, try pulling it first`. Case-sensitive on purpose: the wording is fixed
/// by the server, and a looser match would take an unrelated "not found" for an unknown model.
fn names_unknown_model(error: &str) -> bool {
    let Some(rest) = error.strip_prefix("model ") else {
        return false;
    };
    let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
        return false;
    };
    rest.strip_prefix(quote)
        .and_then(|r| r.split_once(quote))
        .is_some_and(|(_, after)| after.starts_with(" not found"))
}

fn read_lines<R: std::io::Read>(
    mut lines: LineReader<R>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    loop {
        let line = match lines.next_line(cancel)? {
            Line::Cancelled => return Ok(StreamEnd::Cancelled),
            // `done: true` is the only terminator (L3).
            Line::Eof => return Err(LlmError::Interrupted),
            Line::Text(line) => line,
        };
        if line.trim().is_empty() {
            continue;
        }
        let chunk: Chunk = serde_json::from_str(line).map_err(|_| LlmError::MalformedAnswer)?;
        if let Some(error) = chunk.error {
            // Wording from `server/routes.go` (L4): the text is only classified, then dropped.
            return Err(if names_unknown_model(&error) {
                LlmError::ModelUnknown
            } else {
                LlmError::ProviderFailure
            });
        }
        if let Some(text) = chunk
            .message
            .and_then(|m| m.content)
            .filter(|t| !t.is_empty())
        {
            on_chunk(AnswerChunk::new(text));
        }
        if chunk.done {
            return Ok(if chunk.done_reason.as_deref() == Some("length") {
                StreamEnd::Truncated
            } else {
                StreamEnd::Done
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HttpLlm;
    use crate::fake_server::{Mode, Script, closed_url, serve, watchdog};
    use proptest::prelude::*;
    use std::time::{Duration, Instant};
    use vigie_app::ai::{ApiKey, Conversation, Message as ChatMessage, MessageText, ModelName};
    use vigie_app::ai::{ProviderKind, Role};
    use vigie_app::ports::LlmProvider;

    const OK: &str = include_str!("../../../docs/knowledge/llm/fixtures/ollama-chat-ok.ndjson");
    const LENGTH: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/ollama-chat-length.ndjson");
    const NOT_FOUND: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/ollama-404-unknown-model.json");
    const STREAM_ERROR: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/ollama-stream-error.ndjson");

    fn request_with<T>(key: Option<&str>, base: &str, f: impl FnOnce(&LlmRequest<'_>) -> T) -> T {
        let endpoint = OllamaEndpoint::parse(base).unwrap();
        let model = ModelName::parse_for(ProviderKind::Ollama, "gemma3:4b").unwrap();
        let key = key.map(|k| ApiKey::parse(k).unwrap());
        let conv = Conversation::new(vec![ChatMessage {
            role: Role::User,
            text: MessageText::parse("Say OK").unwrap(),
        }])
        .unwrap();
        f(&LlmRequest {
            provider: ProviderKind::Ollama,
            model: &model,
            key: key.as_ref(),
            conversation: &conv,
            ollama_endpoint: Some(&endpoint),
        })
    }

    fn run(
        script: Script,
        cancel: &CancelToken,
    ) -> (
        Result<StreamEnd, LlmError>,
        Vec<String>,
        crate::fake_server::Server,
    ) {
        let server = serve(script);
        let llm = HttpLlm::new();
        let mut chunks = Vec::new();
        let res = request_with(None, &server.url(""), |req| {
            llm.stream(req, cancel, &mut |c| chunks.push(c.as_str().to_owned()))
        });
        (res, chunks, server)
    }

    fn nd(body: &str) -> Script {
        Script::new(200, body.as_bytes())
    }

    #[test]
    fn replays_fixture_and_checks_request() {
        let (res, chunks, server) = run(nd(OK), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, ["Hello", "!"]);
        let req = server.request();
        assert_eq!(
            (req.method.as_str(), req.path.as_str()),
            ("POST", "/api/chat")
        );
        assert_eq!(req.header("authorization"), None);
        assert_eq!(
            String::from_utf8(req.body).unwrap(),
            r#"{"model":"gemma3:4b:local","stream":true,"messages":[{"role":"user","content":"Say OK"}]}"#
        );
    }

    #[test]
    fn length_ends_truncated() {
        let (res, chunks, _s) = run(nd(LENGTH), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Truncated));
        assert_eq!(chunks, ["Hello", "!"]);
    }

    #[test]
    fn other_done_reasons_end_done() {
        for reason in [
            r#","done_reason":"stop""#,
            r#","done_reason":"unload""#,
            r#","done_reason":"zzz""#,
            "",
        ] {
            let body = format!("{{\"done\":true{reason}}}\n");
            let (res, _, _s) = run(nd(&body), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done), "{reason}");
        }
    }

    #[test]
    fn auth_statuses_are_rejected() {
        for status in [401, 403] {
            let (res, chunks, _s) = run(Script::new(status, b"{}"), &CancelToken::default());
            assert_eq!(res, Err(LlmError::Rejected));
            assert_eq!(chunks.len(), 0);
        }
    }

    #[test]
    fn local_suffix_is_added_once() {
        let cases = [
            ("gemma3:4b", "gemma3:4b:local"),
            ("llama3", "llama3:local"),
            ("gemma3:local", "gemma3:local"),
            ("gemma3:LOCAL", "gemma3:LOCAL"),
            ("hf.co/org/repo:Q4_K_M", "hf.co/org/repo:Q4_K_M:local"),
            ("x:", "x::local"),
        ];
        for (input, expected) in cases {
            assert_eq!(local_name(input), expected);
        }
    }

    #[test]
    fn remote_configured_model_404_is_unknown_and_request_carries_suffix() {
        let reply = "{\"error\":\"model 'x:local' not found\"}";
        let (res, chunks, server) =
            run(Script::new(404, reply.as_bytes()), &CancelToken::default());
        assert_eq!(res, Err(LlmError::ModelUnknown));
        assert_eq!(chunks.len(), 0);
        let body = String::from_utf8(server.request().body).unwrap();
        assert!(body.contains(r#""model":"gemma3:4b:local""#));
    }

    #[test]
    fn a_key_is_rejected_without_connecting() {
        let server = serve(nd(OK));
        let llm = HttpLlm::new();
        let key = Some("sk-vigie-witness-0123456789abcdef");
        let res = request_with(key, &server.url(""), |req| {
            llm.stream(req, &CancelToken::default(), &mut |_| {})
        });
        assert_eq!(res, Err(LlmError::Rejected));
        assert!(!server.connected_within(Duration::from_millis(300)));
    }

    #[test]
    fn nothing_listening_is_unreachable() {
        let llm = HttpLlm::new();
        let started = Instant::now();
        let res = request_with(None, &closed_url(), |req| {
            llm.stream(req, &CancelToken::default(), &mut |_| {})
        });
        assert_eq!(res, Err(LlmError::Unreachable));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn unknown_model_status_and_stream_error() {
        let not_found_line = "{\"error\":\"model 'nope' not found\"}\n";
        let cases = [
            (
                Script::new(404, NOT_FOUND.as_bytes()),
                LlmError::ModelUnknown,
                0,
            ),
            (nd(not_found_line), LlmError::ModelUnknown, 0),
            (nd(STREAM_ERROR), LlmError::ProviderFailure, 1),
        ];
        for (script, expected, emitted) in cases {
            let (res, chunks, _server) = run(script, &CancelToken::default());
            assert_eq!(res, Err(expected));
            assert_eq!(chunks.len(), emitted);
        }
    }

    #[test]
    fn unknown_model_wording_table() {
        let table = [
            ("model 'nope' not found", true),
            ("model \"nope\" not found, try pulling it first", true),
            ("Model 'nope' not found", false),
            ("MODEL 'NOPE' NOT FOUND", false),
            ("model 'nope' NOT FOUND", false),
            ("template file not found", false),
            ("model runner crashed: file not found", false),
            ("model nope not found", false),
            ("", false),
        ];
        for (error, expected) in table {
            assert_eq!(names_unknown_model(error), expected, "{error}");
        }
    }

    #[test]
    fn malformed_inputs() {
        let big = format!("{}\n", "x".repeat(300 * 1024));
        let cases: Vec<(Vec<u8>, LlmError)> = vec![
            (
                br#"{"message":{"content":"a""#.to_vec(),
                LlmError::MalformedAnswer,
            ),
            (b"\xff\xfe\n".to_vec(), LlmError::MalformedAnswer),
            (big.into_bytes(), LlmError::MalformedAnswer),
            (b"[1,2]\n".to_vec(), LlmError::MalformedAnswer),
            (
                br#"{"message":{"content":"a"},"done":false}"#.to_vec(),
                LlmError::Interrupted,
            ),
            (Vec::new(), LlmError::Interrupted),
        ];
        for (body, expected) in &cases {
            let (res, _, _s) = run(Script::new(200, body), &CancelToken::default());
            assert_eq!(res, Err(*expected));
        }
    }

    #[test]
    fn text_is_passed_verbatim() {
        let text = "<img src=x onerror=alert(1)>";
        let line =
            format!("{{\"message\":{{\"content\":{text:?}}},\"done\":false}}\n{{\"done\":true}}\n");
        let (res, chunks, _s) = run(nd(&line), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, [text]);
    }

    #[test]
    fn cancel_after_first_chunk() {
        let chunk = b"{\"message\":{\"content\":\"a\"},\"done\":false}\n".to_vec();
        let server = serve(Script::chunked(
            200,
            vec![(Duration::ZERO, chunk)],
            Mode::Endless,
        ));
        let llm = HttpLlm::new();
        let cancel = CancelToken::default();
        let mut at = None;
        // Watchdog: an endless stream that never delivers must still fail fast.
        let (res, took) = watchdog(&cancel, || {
            let res = request_with(None, &server.url(""), |req| {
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

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let res = read_lines(LineReader::new(&bytes[..]), &CancelToken::default(), &mut |_| {});
            prop_assert!(matches!(
                res,
                Ok(StreamEnd::Done | StreamEnd::Truncated)
                    | Err(LlmError::Interrupted | LlmError::MalformedAnswer
                        | LlmError::ProviderFailure | LlmError::ModelUnknown)
            ));
        }
    }
}
