//! HTTP policy shared by every provider (ADR-0010 §3).

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
use vigie_app::ai::CancelToken;
use vigie_app::ports::LlmError;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_BODY_TIMEOUT: Duration = Duration::from_secs(60);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// Bound on an error body kept for classification.
pub const MAX_ERROR_BODY_BYTES: u64 = 16_384;

fn builder(
    https_only: bool,
    roots: Vec<Certificate<'static>>,
) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    // Explicit provider and roots on every agent: ureq panics on a missing one.
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .root_certs(RootCerts::Specific(Arc::new(roots)))
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        // Never trust HTTP(S)_PROXY / ALL_PROXY: the key would travel through it.
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_resolve(Some(RESOLVE_TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_send_request(Some(SEND_REQUEST_TIMEOUT))
        .timeout_send_body(Some(SEND_BODY_TIMEOUT))
        .timeout_recv_response(Some(RESPONSE_TIMEOUT))
        .timeout_per_read(Some(READ_TIMEOUT))
        .timeout_per_write(Some(WRITE_TIMEOUT))
        .user_agent(format!("vigie/{}", env!("CARGO_PKG_VERSION")))
        .max_idle_connections(0)
        .max_idle_connections_per_host(0)
}

/// Agent for remote providers: HTTPS only, aws-lc-rs crypto, native root certificates.
///
/// # Errors
///
/// [`LlmError::Unreachable`] if the platform has no root certificate.
pub fn remote_agent() -> Result<Agent, LlmError> {
    // Loaded on each call: caching the roots is rejected (ADR-0010 amendment, #311).
    remote_agent_from(&rustls_native_certs::load_native_certs().certs)
}

fn remote_agent_from(certs: &[rustls::pki_types::CertificateDer<'_>]) -> Result<Agent, LlmError> {
    if certs.is_empty() {
        return Err(LlmError::Unreachable);
    }
    let roots = certs
        .iter()
        .map(|der| Certificate::from_der(der.as_ref()).to_owned())
        .collect();
    Ok(remote_agent_with(roots))
}

pub(crate) fn remote_agent_with(roots: Vec<Certificate<'static>>) -> Agent {
    Agent::new_with_config(builder(true, roots).build())
}

/// Agent for a local server (Ollama): plain HTTP allowed, same other limits.
/// It trusts no root certificate, so an `https://` URL fails instead of panicking.
#[must_use]
pub fn loopback_agent() -> Agent {
    Agent::new_with_config(builder(false, Vec::new()).build())
}

/// Maps an HTTP status; `None` for 2xx.
#[must_use]
pub fn map_status(status: u16) -> Option<LlmError> {
    match status {
        200..=299 => None,
        401 | 403 => Some(LlmError::InvalidKey),
        402 | 429 => Some(LlmError::QuotaOrRateLimit),
        404 => Some(LlmError::ModelUnknown),
        500..=599 => Some(LlmError::ProviderFailure),
        _ => Some(LlmError::Rejected),
    }
}

/// Maps a failed `call()`: no response headers arrived, so the provider was not reached.
/// Body read errors are `Interrupted`, mapped by the line reader. The error is dropped unread.
#[must_use]
pub fn map_transport(_err: &ureq::Error) -> LlmError {
    LlmError::Unreachable
}

/// Handles the result of `send()`: the cancel token is checked first, so a cancel wins over
/// a transport error or a status (ADR-0010 amendment #359 §4). `Ok(None)` means cancelled;
/// the response or error is dropped unread.
///
/// # Errors
///
/// [`LlmError::Unreachable`] when `send()` failed and the token is clear.
pub fn after_send(
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    cancel: &CancelToken,
) -> Result<Option<ureq::http::Response<ureq::Body>>, LlmError> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    sent.map(Some).map_err(|e| map_transport(&e))
}

/// Reads at most `max` bytes of an error body, for the caller to classify then drop.
pub fn read_error_body(reader: impl Read, max: u64) -> Vec<u8> {
    let mut out = Vec::new();
    // A read error just ends the body: the status already told the story.
    reader.take(max).read_to_end(&mut out).ok();
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fake_server::{Script, serve};

    pub(crate) fn dummy_roots() -> Vec<Certificate<'static>> {
        vec![Certificate::from_der(&[0_u8]).to_owned()]
    }

    fn assert_policy(agent: &Agent, https_only: bool) {
        let cfg = agent.config();
        assert_eq!(cfg.https_only(), https_only);
        assert!(cfg.proxy().is_none());
        assert_eq!(cfg.max_redirects(), 0);
        assert!(!cfg.http_status_as_error());
        assert_eq!(cfg.timeout_per_read(), Some(READ_TIMEOUT));
        assert_eq!(cfg.timeout_per_write(), Some(WRITE_TIMEOUT));
        let t = cfg.timeouts();
        assert_eq!(t.resolve, Some(RESOLVE_TIMEOUT));
        assert_eq!(t.connect, Some(CONNECT_TIMEOUT));
        assert_eq!(t.send_request, Some(SEND_REQUEST_TIMEOUT));
        assert_eq!(t.send_body, Some(SEND_BODY_TIMEOUT));
        assert_eq!(t.recv_response, Some(RESPONSE_TIMEOUT));
        assert_eq!(cfg.max_idle_connections(), 0);
        assert_eq!(cfg.max_idle_connections_per_host(), 0);
    }

    #[test]
    fn remote_agent_policy() {
        assert_policy(&remote_agent_with(dummy_roots()), true);
    }

    #[test]
    fn loopback_agent_policy() {
        assert_policy(&loopback_agent(), false);
    }

    #[test]
    fn proxy_env_is_ignored() {
        const MARK: &str = "VIGIE_PROXY_CHILD";
        if std::env::var_os(MARK).is_some() {
            assert!(std::env::var_os("HTTPS_PROXY").is_some());
            assert_policy(&remote_agent_with(dummy_roots()), true);
            assert_policy(&loopback_agent(), false);
            return;
        }
        // `set_var` is unsafe: run this test again in a child with the proxy variables set.
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "http::tests::proxy_env_is_ignored",
                "--nocapture",
            ])
            .env(MARK, "1")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("ALL_PROXY", "http://127.0.0.1:9")
            .output()
            .unwrap();
        assert!(out.status.success());
        // A filter matching nothing also exits 0: require the child really ran the test.
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("1 passed"),
            "child did not run the test"
        );
    }

    #[test]
    fn loopback_agent_rejects_https_without_panic() {
        let server = serve(Script::new(200, b""));
        let url = server.url("/").replacen("http://", "https://", 1);
        assert!(loopback_agent().get(url).call().is_err());
    }

    #[test]
    fn status_table() {
        let table = [
            (200, None),
            (301, Some(LlmError::Rejected)),
            (400, Some(LlmError::Rejected)),
            (401, Some(LlmError::InvalidKey)),
            (402, Some(LlmError::QuotaOrRateLimit)),
            (403, Some(LlmError::InvalidKey)),
            (404, Some(LlmError::ModelUnknown)),
            (409, Some(LlmError::Rejected)),
            (413, Some(LlmError::Rejected)),
            (429, Some(LlmError::QuotaOrRateLimit)),
            (500, Some(LlmError::ProviderFailure)),
            (503, Some(LlmError::ProviderFailure)),
            (529, Some(LlmError::ProviderFailure)),
        ];
        for (status, expected) in table {
            assert_eq!(map_status(status), expected, "status {status}");
        }
    }

    #[test]
    fn transport_mapping() {
        let err = ureq::Error::Timeout(ureq::Timeout::Global);
        assert_eq!(map_transport(&err), LlmError::Unreachable);
    }

    #[test]
    fn after_send_checks_the_token_first() {
        let server = serve(Script::new(401, b""));
        let resp = || loopback_agent().get(server.url("/")).call();
        let err = || Err(ureq::Error::Timeout(ureq::Timeout::Global));
        let clear = CancelToken::default();
        let set = CancelToken::default();
        set.cancel();
        assert!(matches!(after_send(resp(), &clear), Ok(Some(_))));
        assert_eq!(after_send(err(), &clear).err(), Some(LlmError::Unreachable));
        assert!(matches!(after_send(err(), &set), Ok(None)));
        // Cancel wins over a 401 too.
        assert!(matches!(after_send(resp(), &set), Ok(None)));
    }

    #[test]
    fn empty_roots_are_unreachable() {
        assert_eq!(remote_agent_from(&[]).err(), Some(LlmError::Unreachable));
    }

    #[test]
    fn one_cert_builds_an_agent() {
        let cert = rustls::pki_types::CertificateDer::from(vec![0_u8]);
        assert!(remote_agent_from(&[cert]).is_ok());
    }

    #[test]
    fn nothing_listening_is_unreachable() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let err = loopback_agent()
            .get(format!("http://127.0.0.1:{port}/"))
            .call()
            .unwrap_err();
        assert_eq!(map_transport(&err), LlmError::Unreachable);
    }

    #[test]
    fn error_body_is_bounded() {
        assert_eq!(read_error_body(&b"abcdef"[..], 3), b"abc");
        assert_eq!(read_error_body(&b"ab"[..], 3), b"ab");
    }

    #[test]
    fn agent_sends_fixed_user_agent_and_status_is_not_an_error() {
        let server = serve(Script::new(429, b"slow down"));
        let mut resp = loopback_agent().get(server.url("/x")).call().unwrap();
        assert_eq!(
            map_status(resp.status().as_u16()),
            Some(LlmError::QuotaOrRateLimit)
        );
        let body = read_error_body(resp.body_mut().as_reader(), MAX_ERROR_BODY_BYTES);
        assert_eq!(body, b"slow down");
        let req = server.request();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/x");
        let ua = req.header("user-agent").unwrap();
        assert_eq!(ua, format!("vigie/{}", env!("CARGO_PKG_VERSION")));
    }
}
