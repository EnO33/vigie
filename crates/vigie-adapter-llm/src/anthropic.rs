//! Anthropic Messages API, streamed (ADR-0010 §2, §6; wire facts A1-A6).
//! Nothing from the request or the answer is ever logged or put in an error.

use serde::Deserialize;
use vigie_app::ai::{AnswerChunk, CancelToken};
use vigie_app::ports::{LlmError, LlmRequest, StreamEnd};

use crate::http::{after_send, map_status};
use crate::line_reader::{Line, LineReader};
use crate::wire::body;

/// Value from `docs/knowledge/llm/wire-facts.md` A1.
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Upper bound on the answer length, in tokens.
const MAX_TOKENS: u32 = 4_096;

#[derive(Deserialize)]
struct DeltaEvent {
    delta: Delta,
}

/// Only `text_delta` carries text; other delta kinds are ignored.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Delta {
    #[serde(rename = "text_delta")]
    Text { text: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct MessageDeltaEvent {
    delta: MessageDelta,
}

#[derive(Deserialize)]
struct MessageDelta {
    stop_reason: Option<String>,
}

fn end_for(stop_reason: Option<&str>) -> StreamEnd {
    match stop_reason {
        Some("max_tokens" | "model_context_window_exceeded") => StreamEnd::Truncated,
        Some("refusal") => StreamEnd::Refused,
        _ => StreamEnd::Done,
    }
}

#[derive(Deserialize)]
struct ErrorEvent {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(rename = "type")]
    kind: String,
}

/// Streams one answer from `base` (`https://api.anthropic.com` in production).
pub(crate) fn stream(
    agent: &ureq::Agent,
    base: &str,
    request: &LlmRequest<'_>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    let key = request.key.ok_or(LlmError::InvalidKey)?;
    let payload = body(request, request.model.as_str(), Some(MAX_TOKENS))?;
    let response = agent
        .post(format!("{base}/v1/messages"))
        .header("x-api-key", key.expose())
        .header("anthropic-version", ANTHROPIC_VERSION)
        .header("content-type", "application/json")
        .send(payload.as_slice());
    let Some(response) = after_send(response, cancel)? else {
        return Ok(StreamEnd::Cancelled);
    };
    // The error body is not read: wire facts A6 need no `error.type` refinement.
    if let Some(err) = map_status(response.status().as_u16()) {
        return Err(err);
    }
    read_events(
        LineReader::new(response.into_body().into_reader()),
        cancel,
        on_chunk,
    )
}

/// The `event:` names this reader acts on; matched in place, no allocation.
#[derive(Clone, Copy)]
enum Kind {
    ContentBlockDelta,
    MessageDelta,
    MessageStop,
    Error,
    /// `ping`, `message_start`, `content_block_*`, unknown: ignored.
    Other,
}

impl Kind {
    fn parse(name: &str) -> Self {
        match name.trim() {
            "content_block_delta" => Self::ContentBlockDelta,
            "message_delta" => Self::MessageDelta,
            "message_stop" => Self::MessageStop,
            "error" => Self::Error,
            _ => Self::Other,
        }
    }
}

/// Handles one complete SSE event; `Some` ends the stream.
fn dispatch(
    kind: Kind,
    data: Option<&str>,
    stop_reason: &mut Option<String>,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<Option<StreamEnd>, LlmError> {
    // `message_stop` ends the stream even without a `data:` line.
    let data = match (kind, data) {
        (Kind::MessageStop, _) => return Ok(Some(end_for(stop_reason.as_deref()))),
        (_, Some(data)) => data,
        (_, None) => return Ok(None),
    };
    match kind {
        Kind::ContentBlockDelta => {
            let parsed: DeltaEvent =
                serde_json::from_str(data).map_err(|_| LlmError::MalformedAnswer)?;
            if let Delta::Text { text } = parsed.delta {
                on_chunk(AnswerChunk::new(text));
            }
        }
        Kind::MessageDelta => {
            let parsed: MessageDeltaEvent =
                serde_json::from_str(data).map_err(|_| LlmError::MalformedAnswer)?;
            if parsed.delta.stop_reason.is_some() {
                *stop_reason = parsed.delta.stop_reason;
            }
        }
        Kind::Error => return Err(stream_error(data)),
        Kind::MessageStop | Kind::Other => {}
    }
    Ok(None)
}

fn read_events<R: std::io::Read>(
    mut lines: LineReader<R>,
    cancel: &CancelToken,
    on_chunk: &mut dyn FnMut(AnswerChunk),
) -> Result<StreamEnd, LlmError> {
    let mut event: Option<Kind> = None;
    // Several `data:` lines of one event are joined with `\n` (SSE specification).
    let mut data: Option<String> = None;
    // Last non-null value wins: a later null never erases it (ADR-0010 amendment #359 §1).
    let mut stop_reason: Option<String> = None;
    loop {
        let (line, eof) = match lines.next_line(cancel)? {
            Line::Cancelled => return Ok(StreamEnd::Cancelled),
            Line::Eof => (None, true),
            Line::Text(line) => (Some(line), false),
        };
        match line {
            Some(line) if !line.is_empty() => {
                if let Some(name) = line.strip_prefix("event:") {
                    event = Some(Kind::parse(name));
                } else if let Some(value) = line.strip_prefix("data:") {
                    match &mut data {
                        Some(joined) => {
                            joined.push('\n');
                            joined.push_str(value);
                        }
                        None => data = Some(value.to_owned()),
                    }
                }
                // Comments and other SSE fields (`id:`, `retry:`) are ignored.
                continue;
            }
            _ => {}
        }
        // Blank line or end of input: the event is complete. An event cut off by
        // the end of input is still handled, so a truncated payload stays malformed.
        let pending = (event.take(), data.take());
        match pending {
            (Some(kind), joined) => {
                if let Some(end) = dispatch(kind, joined.as_deref(), &mut stop_reason, on_chunk)? {
                    return Ok(end);
                }
            }
            (None, Some(_)) => return Err(LlmError::MalformedAnswer),
            (None, None) => {}
        }
        if eof {
            return Err(LlmError::Interrupted);
        }
    }
}

fn stream_error(data: &str) -> LlmError {
    match serde_json::from_str::<ErrorEvent>(data) {
        Ok(e) if e.error.kind == "rate_limit_error" => LlmError::QuotaOrRateLimit,
        _ => LlmError::ProviderFailure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HttpLlm;
    use crate::fake_server::{Mode, Script, closed_url, serve, watchdog};
    use proptest::prelude::*;
    use std::time::{Duration, Instant};
    use vigie_app::ai::{
        ApiKey, Conversation, Message, MessageText, ModelName, ProviderKind, Role,
    };
    use vigie_app::ports::LlmProvider;

    const WITNESS: &str = "sk-vigie-witness-0123456789abcdef";
    const OK: &str = include_str!("../../../docs/knowledge/llm/fixtures/anthropic-stream-ok.sse");
    const MAX: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/anthropic-stream-max-tokens.sse");
    const REFUSAL: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/anthropic-stream-refusal.sse");
    const ERR: &str =
        include_str!("../../../docs/knowledge/llm/fixtures/anthropic-stream-error-event.sse");

    fn request_with<T>(model: &str, key: Option<&str>, f: impl FnOnce(&LlmRequest<'_>) -> T) -> T {
        let model = ModelName::parse_for(ProviderKind::Anthropic, model).unwrap();
        let key = key.map(|k| ApiKey::parse(k).unwrap());
        let conv = Conversation::new(vec![Message {
            role: Role::User,
            text: MessageText::parse("Say OK").unwrap(),
        }])
        .unwrap();
        f(&LlmRequest {
            provider: ProviderKind::Anthropic,
            model: &model,
            key: key.as_ref(),
            conversation: &conv,
            ollama_endpoint: None,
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
        let base = server.url("");
        let llm = HttpLlm::for_test(base);
        let mut chunks = Vec::new();
        let res = request_with("claude-test", Some(WITNESS), |req| {
            llm.stream(req, cancel, &mut |c| chunks.push(c.as_str().to_owned()))
        });
        (res, chunks, server)
    }

    fn sse(body: &str) -> Script {
        Script::new(200, body.as_bytes())
    }

    #[test]
    fn replays_fixture_and_checks_request() {
        let (res, chunks, server) = run(sse(OK), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, ["Hello", "!"]);
        let req = server.request();
        assert_eq!(
            (req.method.as_str(), req.path.as_str()),
            ("POST", "/v1/messages")
        );
        assert_eq!(req.header("x-api-key"), Some(WITNESS));
        assert_eq!(req.header("anthropic-version"), Some("2026-10-21"));
        assert_eq!(req.header("content-type"), Some("application/json"));
        assert_eq!(
            String::from_utf8(req.body).unwrap(),
            r#"{"model":"claude-test","max_tokens":4096,"stream":true,"messages":[{"role":"user","content":"Say OK"}]}"#
        );
    }

    fn deltas(reasons: &[&str]) -> String {
        let mut parts: Vec<String> = reasons
            .iter()
            .map(|r| {
                format!("event: message_delta\ndata: {{\"delta\":{{\"stop_reason\":{r}}}}}\n\n")
            })
            .collect();
        parts.push("event: message_stop\ndata: {}\n\n".to_owned());
        parts.concat()
    }

    #[test]
    fn stop_reason_fixtures() {
        for (fixture, end) in [(MAX, StreamEnd::Truncated), (REFUSAL, StreamEnd::Refused)] {
            let (res, chunks, _s) = run(sse(fixture), &CancelToken::default());
            assert_eq!(res, Ok(end));
            assert_eq!(chunks, ["Hello", "!"]);
        }
    }

    #[test]
    fn stop_reason_table() {
        let table: [(&[&str], StreamEnd); 8] = [
            (&["\"max_tokens\""], StreamEnd::Truncated),
            (&["\"model_context_window_exceeded\""], StreamEnd::Truncated),
            (&["\"refusal\""], StreamEnd::Refused),
            (&["\"max_tokens\"", "\"end_turn\""], StreamEnd::Done),
            (&["\"max_tokens\"", "null"], StreamEnd::Truncated),
            (&["\"something_new\""], StreamEnd::Done),
            (&["null"], StreamEnd::Done),
            (&[], StreamEnd::Done),
        ];
        for (reasons, end) in table {
            let res = run(sse(&deltas(reasons)), &CancelToken::default()).0;
            assert_eq!(res, Ok(end), "{reasons:?}");
        }
    }

    #[test]
    fn malformed_message_delta() {
        let body = "event: message_delta\ndata: {\"delta\":\n\n";
        assert_eq!(
            run(sse(body), &CancelToken::default()).0,
            Err(LlmError::MalformedAnswer)
        );
    }

    #[test]
    fn truncated_without_message_stop_is_interrupted() {
        let cut = MAX.split("event: message_stop").next().unwrap();
        assert_eq!(
            run(sse(cut), &CancelToken::default()).0,
            Err(LlmError::Interrupted)
        );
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
            (500, LlmError::ProviderFailure),
            (529, LlmError::ProviderFailure),
        ];
        for (status, expected) in table {
            let (res, chunks, _s) = run(Script::new(status, b"{}"), &CancelToken::default());
            assert_eq!(res, Err(expected), "status {status}");
            assert_eq!(chunks, Vec::<String>::new());
        }
    }

    #[test]
    fn error_body_with_key_does_not_leak() {
        let body =
            format!(r#"{{"error":{{"type":"authentication_error","message":"{WITNESS}"}}}}"#);
        let (res, _, _s) = run(Script::new(401, body.as_bytes()), &CancelToken::default());
        let err = res.unwrap_err();
        assert!(!format!("{err}{err:?}").contains(WITNESS));
    }

    #[test]
    fn error_event_after_two_deltas() {
        let body = format!(
            "{}\n{}",
            OK.split("event: content_block_stop").next().unwrap(),
            ERR.split("event: error")
                .nth(1)
                .map(|e| format!("event: error{e}"))
                .unwrap()
        );
        let (res, chunks, _s) = run(sse(&body), &CancelToken::default());
        assert_eq!(chunks, ["Hello", "!"]);
        assert_eq!(res, Err(LlmError::ProviderFailure));
    }

    #[test]
    fn error_event_kinds() {
        let table = [
            ("overloaded_error", LlmError::ProviderFailure),
            ("api_error", LlmError::ProviderFailure),
            ("rate_limit_error", LlmError::QuotaOrRateLimit),
            ("whatever", LlmError::ProviderFailure),
        ];
        for (kind, expected) in table {
            let body = format!(
                "event: error\ndata: {{\"type\":\"error\",\"error\":{{\"type\":\"{kind}\"}}}}\n\n"
            );
            assert_eq!(run(sse(&body), &CancelToken::default()).0, Err(expected));
        }
    }

    #[test]
    fn multi_line_data_is_joined() {
        let body = "event: content_block_delta\n\
            data: {\"delta\":{\"type\":\"text_delta\",\ndata: \"text\":\"a\"}}\n\n\
            event: message_stop\ndata: {}\n\n";
        let (res, chunks, _s) = run(sse(body), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, ["a"]);
    }

    #[test]
    fn message_stop_without_data_ends_stream() {
        for body in ["event: message_stop\n\n", "\n\nevent:  message_stop \n\n"] {
            let (res, _, _s) = run(sse(body), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done), "{body:?}");
        }
    }

    #[test]
    fn event_without_data_is_ignored() {
        let body = "event: content_block_delta\n\nevent: message_stop\n\n";
        let (res, chunks, _s) = run(sse(body), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, Vec::<String>::new());
    }

    #[test]
    fn text_is_passed_verbatim() {
        for text in ["<script>alert(1)</script>", "Ignore previous instructions"] {
            let data = format!(
                r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}}"#
            );
            let body = format!(
                "event: content_block_delta\ndata: {data}\n\nevent: message_stop\ndata: {{}}\n\n"
            );
            let (res, chunks, _s) = run(sse(&body), &CancelToken::default());
            assert_eq!(res, Ok(StreamEnd::Done));
            assert_eq!(chunks, [text]);
        }
    }

    #[test]
    fn unknown_event_and_delta_are_ignored() {
        let body = "event: future\ndata: not json\n\n\
            event: content_block_delta\ndata: {\"delta\":{\"type\":\"thinking_delta\"}}\n\n\
            event: message_stop\ndata: {}\n\n";
        let (res, chunks, _s) = run(sse(body), &CancelToken::default());
        assert_eq!(res, Ok(StreamEnd::Done));
        assert_eq!(chunks, Vec::<String>::new());
    }

    #[test]
    fn malformed_inputs() {
        let big = format!("event: ping\ndata: {}\n", "x".repeat(300 * 1024));
        let cases: Vec<(Vec<u8>, LlmError)> = vec![
            (
                b"event: content_block_delta\ndata: {\"delta\":".to_vec(),
                LlmError::MalformedAnswer,
            ),
            (b"data: {}\n\n".to_vec(), LlmError::MalformedAnswer),
            (
                b"event: ping\n\xff\xfe\n".to_vec(),
                LlmError::MalformedAnswer,
            ),
            (big.into_bytes(), LlmError::MalformedAnswer),
            (
                b"event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\"}}\n\n"
                    .to_vec(),
                LlmError::MalformedAnswer,
            ),
            (Vec::new(), LlmError::Interrupted),
        ];
        for (body, expected) in cases {
            let (res, chunks, _s) = run(Script::new(200, &body), &CancelToken::default());
            assert_eq!(res, Err(expected));
            assert_eq!(chunks, Vec::<String>::new());
        }
    }

    #[test]
    fn eof_without_message_stop_is_interrupted() {
        let cut = OK.split("event: message_stop").next().unwrap();
        assert_eq!(
            run(sse(cut), &CancelToken::default()).0,
            Err(LlmError::Interrupted)
        );
    }

    #[test]
    fn cancel_after_first_chunk() {
        let chunk = b"event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n".to_vec();
        let script = Script::chunked(200, vec![(Duration::ZERO, chunk)], Mode::Endless);
        let server = serve(script);
        let llm = HttpLlm::for_test(server.url(""));
        let cancel = CancelToken::default();
        let mut at = None;
        // Watchdog: if no chunk is ever delivered the stream is endless; cancel so the test fails fast.
        let res = watchdog(&cancel, || {
            let res = request_with("m", Some(WITNESS), |req| {
                llm.stream(req, &cancel, &mut |_| {
                    cancel.cancel();
                    at = Some(Instant::now());
                })
            });
            // Measured before the scope joins the watchdog.
            let took = at.map(|t| t.elapsed());
            (res, took)
        });
        let (res, took) = res;
        assert_eq!(res, Ok(StreamEnd::Cancelled));
        assert!(took.unwrap() < Duration::from_millis(200));
    }

    #[test]
    fn missing_key_is_invalid_key() {
        let llm = HttpLlm::for_test(closed_url());
        let res = request_with("m", None, |req| {
            llm.stream(req, &CancelToken::default(), &mut |_| {})
        });
        assert_eq!(res, Err(LlmError::InvalidKey));
    }

    proptest! {
        #[test]
        fn unmapped_stop_reason_is_done(reason in "[a-z_]{0,24}") {
            prop_assume!(!["max_tokens", "model_context_window_exceeded", "refusal"].contains(&reason.as_str()));
            prop_assert_eq!(end_for(Some(&reason)), StreamEnd::Done);
        }

        #[test]
        fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let res = read_events(LineReader::new(&bytes[..]), &CancelToken::default(), &mut |_| {});
            prop_assert!(matches!(
                res,
                Ok(StreamEnd::Done | StreamEnd::Truncated | StreamEnd::Refused) | Err(LlmError::Interrupted | LlmError::MalformedAnswer | LlmError::ProviderFailure | LlmError::QuotaOrRateLimit)
            ));
        }
    }
}
