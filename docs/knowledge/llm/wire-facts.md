# LLM wire facts (story #233, epic #230, ADR-0010)

Established on **2026-12-02**. Every fact has a source or is marked **not verified**. Fixtures
are in `fixtures/`. Rule for the adapter stories: a body is read only to pick an `LlmError`
variant (ADR-0010 §6); nothing here asks to keep or show a body.

Legend: *live* = a request sent from the factory machine on 2026-12-02 with a **witness key**
(`sk-vigie-witness-<16 hex>`, random, never a real key). Recorded: status, header names, body.

## 0. Key echo (criterion 2)

One request per host with the witness as credential. **Bodies only** were searched; header values were searched for OpenAI alone and not for Anthropic or Mistral. Bodies searched for the whole witness,
its prefix, its random part and its last 4 characters.

| Host | Status | Echo in the body? |
|---|---|---|
| `api.anthropic.com` | 401 | **Body: no.** Body `invalid x-api-key`. Header values: **not verified** (only header names were recorded). |
| `api.mistral.ai` | 401 | **Body: no.** Body `Invalid API Key`. Header values: **not verified**. |
| `api.openai.com` | 401 | **Yes, masked.** `Incorrect API key provided: sk-vigie*********************791f.` The first 8 characters and the last 4 of the key come back. The same text is also returned **base64-encoded in the response header `x-error-json`**. The whole witness never appears. |

Confirmed on three OpenAI requests (`/v1/chat/completions` with valid and invalid JSON, and
`/v1/models`). Consequence: an OpenAI error body or header must never be logged or shown.
ADR-0010 §6 already forbids it, so the design does not change. The `x-error-json` header is a
second reason not to dump response headers. The recorded OpenAI fixture
`openai-401-invalid-key.json` contains the masked witness on purpose: it proves the echo.

Header names only. Anthropic: `date content-type content-length server-timing cache-control
request-id x-should-retry server cf-cache-status x-robots-tag content-security-policy cf-ray`.
OpenAI: `date content-type content-length cf-ray cf-cache-status server
strict-transport-security access-control-expose-headers x-content-type-options x-error-json
x-openai-authorization-error x-openai-ide-error-code x-openai-internal-caller x-request-id
set-cookie alt-svc`. Mistral: `date content-type mistral-correlation-id x-kong-request-id
access-control-allow-origin x-kong-response-latency set-cookie cf-cache-status
strict-transport-security x-content-type-options server cf-ray alt-svc`.

Limit: with a fake key only the authentication error can be observed. Statuses for unknown
model, quota, too large and server error below come from documentation, not from live calls.

## 1. Anthropic

| # | Fact | Source |
|---|---|---|
| A1 | `anthropic-version: 2026-10-21` is still the value on the versioning page ("you must send an `anthropic-version` request header. For example, `anthropic-version: 2026-10-21`"). Criterion 6 met. | https://platform.claude.com/docs/en/api/versioning, read 2026-12-02 |
| A2 | `POST https://api.anthropic.com/v1/messages`, header `x-api-key`. Live: no key gives 401 `authentication_error` "x-api-key header is required"; a bad key gives 401 `authentication_error` "invalid x-api-key". Body `{"type":"error","error":{"type","message"},"request_id"}`. | live; fixtures `anthropic-401-*.json` |
| A3 | Streamed answer: named SSE events `message_start`, `content_block_start`, `ping`, `content_block_delta` (`delta.type = text_delta`, `delta.text`), `content_block_stop`, `message_delta`, `message_stop`. New event types may be added: ignore unknown ones. Terminator: `message_stop`. | https://platform.claude.com/docs/en/build-with-claude/streaming; fixture `anthropic-stream-ok.sse`; fixtures `anthropic-stream-max-tokens.sse` and `anthropic-stream-refusal.sse` are copies of it with only `stop_reason` changed (`max_tokens`, `refusal`) |
| A4 | Mid-stream error: after a 200, an `event: error` with `{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}`. | same page, "Error events"; fixture `anthropic-stream-error-event.sse` |
| A5 | HTTP errors: 400 `invalid_request_error`, 401 `authentication_error`, 402 `billing_error`, 403 `permission_error`, 404 `not_found_error`, 413 `request_too_large`, 429 `rate_limit_error`, 500 `api_error`, 504 `timeout_error`, 529 `overloaded_error`. An `x-should-retry` header exists. | https://platform.claude.com/docs/en/api/errors |
| A6 | **Quota (criterion 7).** An organization or workspace spend limit gives a **400** with the generic `invalid_request_error` (limits on the Claude Code workspace can give 429). The page gives no `error.type` or code for it, only the message differs. The usage-tier monthly spend cap is a **429** `rate_limit_error` with `error.details.error_code = "enforced_spend_limit_reached"`. So `error.type` alone cannot tell the 400 spend limit from any other malformed request. **Decision: the 400 maps to `Rejected`.** Matching the message text is rejected (the page says not to). The 429 maps to `QuotaOrRateLimit`; telling the cap from a rate limit is not needed. | https://platform.claude.com/docs/en/api/errors |
| A7 | Default model `claude-haiku-5-5` (ADR-0010 L10, models page "fastest"). Not re-read today beyond ADR-0010. | ADR-0010 |

## 2. OpenAI (Chat Completions)

| # | Fact | Source |
|---|---|---|
| O1 | `POST https://api.openai.com/v1/chat/completions`, `Authorization: Bearer <key>`. Live: no key gives 401 "You didn't provide an API key…"; a bad key gives 401 `{"error":{"message","type":"invalid_request_error","param":null,"code":"invalid_api_key"}}` (on `/v1/chat/completions` a bad key also adds `"status":401`; the no-key body has no `status` field; `/v1/models` with a bad key has no `status` either; re-checked live 2026-12-02). The content type varies (`application/json` or `text/plain`): never rely on it. | live; fixtures `openai-401-no-key.json` and `openai-401-invalid-key.json`, both recorded on `/v1/chat/completions` (the invalid-key one is the one with `status`) |
| O2 | Streaming: `"stream": true`, `data: {chunk}` lines, chunk `object = "chat.completion.chunk"`, text in `choices[].delta.content`, last chunk has `finish_reason`, then `data: [DONE]`. With `stream_options.include_usage` an extra chunk with empty `choices` precedes `[DONE]` (we do not set it). The fixture follows the documented schema; its text and ids are invented (the page has no verbatim transcript). | https://developers.openai.com/api/reference/resources/chat; fixture `openai-stream-ok.sse`. Derived fixtures, copied from it with only the reason or refusal field changed: `openai-stream-length.sse` (`finish_reason` `length`), `openai-stream-content-filter.sse` (`content_filter`), `openai-stream-refusal.sse` (`delta.refusal` replaces `delta.content`) |
| O3 | Documented API errors: 400 invalid `service_tier`; 401 invalid authentication, incorrect key, not in an organization, IP not authorized; 403 country not supported; 429 `credit_balance_exhausted`, rate limit, `slow_down`, `organization_spend_limit_exceeded`, `project_spend_limit_exceeded`, `organization_usage_limit_exceeded`; 500; 503 `service_unavailable_error` / `server_is_overloaded`. "For billing-related errors, inspect `error.code`. The broader `error.type` can still be `insufficient_quota`." So quota is a **429**, mapped to `QuotaOrRateLimit` by status. | https://developers.openai.com/api/docs/guides/error-codes |
| O4 | Unknown model (status and body), request too large (status and body), permission refused on a model (403 body), 5xx body shape, and the **mid-stream error shape**: **not verified** (the error-codes page lists none and a fake key cannot reach those paths). Suggested adapter rule, on top of ADR-0010 §6 (401/403 `InvalidKey`, 402/429 `QuotaOrRateLimit`, which stay unchanged): 404 `ModelUnknown`, statuses not mapped by §6 `Rejected`, 5xx `ProviderFailure`, a stream that ends without `[DONE]` `MalformedAnswer`. A data line whose JSON has a top-level `error` should be treated as `ProviderFailure` (defensive, shape not verified). | — |
| O5 | Default model **`gpt-6-luna`**: "most efficient model for focused, high-volume tasks", $0.10 input and $0.50 output per 1M tokens, and its endpoints list includes Chat Completions `v1/chat/completions`. The models page says the latest models are "available via the Responses API", the model page still lists Chat Completions. "Chat Completions supports function calling only with `reasoning_effort` set to `none`" (we send no tools). Whether `gpt-6-luna` streams plain text on Chat Completions with no extra parameter: not verified live (needs a real key). | https://developers.openai.com/api/docs/models and `/api/docs/models/gpt-6-luna`, read 2026-12-02 |

## 3. Mistral

| # | Fact | Source |
|---|---|---|
| M1 | Host **`https://api.mistral.ai`**, `POST /v1/chat/completions`, auth **`Authorization: Bearer <key>`** (HTTP bearer scheme in the spec). Live: no credential gives 401 "Missing or unsupported credentials", a bad bearer gives 401 "Invalid API Key". Auth errors are `{"detail":"<string>"}`. | https://docs.mistral.ai/openapi.yaml (`servers`, `securitySchemes`); live; fixtures `mistral-401-*.json` |
| M2 | Request fields `model`, `messages` (`role`, `content`), `stream` (default false). | same spec, `ChatCompletionRequest` |
| M3 | Streaming: data-only SSE of `CompletionChunk` (`id`, `model`, `choices[].delta`, optional `usage`), ending with `data: [DONE]`. The fixture follows the schema; its text and ids are invented. | spec `CompletionChunk`; https://docs.mistral.ai/api/endpoint/chat. Derived fixtures, copied from `mistral-stream-ok.sse` with only `finish_reason` changed: `mistral-stream-length.sse` (`length`), `mistral-stream-error.sse` (`error`) |
| M4 | The only documented non-200 on chat is **422** `{"detail":[{…ValidationError…}]}`. Statuses and bodies for permission, quota or rate limit (429), unknown model, too large, 5xx, and the **mid-stream error shape**: **not verified** (not in the spec, and a fake key reaches only 401). Same adapter rule as O4. Unknown model = 404 is **assumed** (not sourced). `detail` is a string on auth errors and an array on 422: read it as untyped JSON, never format it. | spec |
| M5 | Default model **`mistral-small-2603`** (Mistral Small 4, 26.03), a pinned snapshot. Aliases: `mistral-small-latest`, `mistral-small-4-0-26-03`. Not in the deprecation table of the models overview. A `-latest` alias would change silently, so the pinned ID is chosen. Price: not verified. | https://docs.mistral.ai/getting-started/models/models_overview/ and https://docs.mistral.ai/models/model-cards/mistral-small-4-0-26-03, read 2026-12-02 |

## 4. Ollama

Source at tag `v0.40.19`, commit `8ae8acb81afba9c3c67adf08190964eb7d1207ef` (published
2026-11-26, the latest release on 2026-12-02). Paths are in https://github.com/ollama/ollama at
that commit.

Fixtures `ollama-chat-ok.ndjson`, `ollama-404-unknown-model.json` and `ollama-stream-error.ndjson` are **built from the source structs, not recorded** from a running server. `ollama-chat-length.ndjson` is derived from `ollama-chat-ok.ndjson` with the final `done_reason` changed from `"stop"` to `"length"`.

| # | Fact | Source |
|---|---|---|
| L1 | Default listen address **`http://127.0.0.1:11434`**. Criterion 4 met; ADR-0010 §7 default stands. With `OLLAMA_HOST=http://host` and no port the default port becomes 80. | `envconfig/config.go` l. 20-60 (`defaultPort := "11434"`, `host, port = "127.0.0.1", defaultPort`) |
| L2 | `POST /api/chat` streams by default: NDJSON (`Content-Type: application/x-ndjson`) unless `stream` is explicitly `false`. | `server/routes.go` `streamResponse` l. 2635-2636 (local path; l. 3171-3175 is the remote-model branch); `api/types.go` (`Stream *bool`) |
| L3 | Each chunk is a `ChatResponse`: `model`, `created_at`, `message.{role,content,thinking?}`, `done`, and on the last one `done_reason` plus metrics. `done_reason` is `"stop"` or `"length"` (also `"unload"` / `"load"` for empty requests; an internal connection-closed value exists). **The end of the stream is `"done": true`**, there is no terminator line. A stream that closes without `done:true` is incomplete. | `api/types.go` l. 646-668; `server/routes.go` l. 3391-3403; `llm/server.go` l. 255-270 |
| L4 | Unknown model: **404** `{"error":"model 'nope' not found"}` (the scheduler path says `model "nope" not found, try pulling it first`). Invalid model name: 400. Model without chat capability: 400 `"<model>" does not support chat`. | `server/routes.go` l. 3100-3110, 3119, 3261, 3674 |
| L5 | The error shape is always `{"error": "<string>"}`. Mid-stream error: once a response has been written, the error is sent as one more NDJSON line `{"error":"…"}` and the stream stops, with **no** `done:true`. Before any content it is a normal JSON error with a status (500 by default). The error text in `fixtures/ollama-stream-error.ndjson` is illustrative, the shape is from the source. | `server/routes.go` l. 2635-2665, 3476-3485, 3581-3583 |
| L6 | For a **local** model: no API key, no quota, no rate limit, so `InvalidKey` and `QuotaOrRateLimit` cannot happen. This does **not** hold for cloud models, see L8. Queue full gives 503 (`ErrMaxQueue`), a client cancel gives 499. A refused connection is `Unreachable`. Request too large on `/api/chat`: **not verified** (the 32 MiB `MaxBytesReader` at l. 962 belongs to `SystemOneHandler`). | `server/routes.go` l. 3660-3676 |
| L7 | Default model **`gemma3:4b`**: the official library lists `gemma3` ("the current, most capable model that runs on a single GPU", sizes 270m 1b 4b 12b 27b, updated 1 month ago) and the tag `gemma3:4b` exists. Not a thinking model. The user must have pulled it (`ollama pull gemma3:4b`), otherwise L4 applies. Size on disk and speed: not verified. | https://ollama.com/library, https://ollama.com/library/gemma3/tags, read 2026-12-02 |
| L8 | **Cloud and remote models leave the machine.** `ChatHandler` parses the model name; a `:cloud` suffix (`"gpt-oss:20b:cloud"` gives `modelSourceCloud`) makes `/api/chat` proxy the request to `https://ollama.com:443` (`proxyCloudJSONRequest`). A local model whose config has `RemoteHost`/`RemoteModel` is forwarded to that remote host. So a model name such as `x:cloud` passes a loopback `OllamaEndpoint` check, yet the conversation goes to ollama.com. Errors as far as the source shows: 401 `{"error":"unauthorized","signin_url":…}` when not signed in; 403 when cloud is disabled; 403 `remote model is unavailable` (remote model, cloud disabled); 400 `this server cannot run this remote model`; 502 `{"error":…}` when the upstream cannot be reached; other statuses are copied from ollama.com (`c.Status(resp.StatusCode)`), their bodies and any balance or quota error: **not verified**. **Recommendation for #236/#241:** reject the `:cloud` suffix (and a model that Ollama reports as remote) in `ModelName` for the Ollama provider, or flag it for the architect: it contradicts the privacy premise of ADR-0010 §7 (VISION rank 1). | `server/model_resolver.go` l. 27-36 (parse, `"gpt-oss:20b:cloud" -> modelSourceCloud`); `server/routes.go` l. 3080-3089 (cloud proxy), l. 3118-3160 (remote model, 403/400); `server/cloud_proxy.go` l. 29 (default base URL), l. 181-183 (403 disabled), l. 228 (502), l. 246 (status copied), l. 389-405 (401 `unauthorized`) |
