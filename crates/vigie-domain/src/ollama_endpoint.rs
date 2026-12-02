//! Address of the local Ollama server: loopback only.

use std::fmt;

use url::{Host, Url};

/// Base URL of the local Ollama server.
///
/// Only built through [`OllamaEndpoint::parse`]: the host is always a loopback address,
/// the scheme is `http`, and there are no credentials, path, query or fragment.
/// `localhost` is rewritten to `127.0.0.1` so no name resolution is ever involved.
/// IPv4-mapped IPv6 addresses (`[::ffff:127.0.0.1]`) are rejected: they are not loopback
/// for `Ipv6Addr::is_loopback`, and accepting them would add a second spelling for no gain.
/// Decimal and hex IPv4 forms are normalised by `url` before the loopback check.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OllamaEndpoint(Url);

/// Why an input is not an [`OllamaEndpoint`]. Variants never carry the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OllamaEndpointError {
    /// Not a syntactically valid URL.
    #[error("not a valid URL")]
    NotUrl,
    /// Scheme other than `http`.
    #[error("the endpoint must use http")]
    NotHttp,
    /// Host is not a loopback address.
    #[error("the endpoint must be a loopback address")]
    NotLoopback,
    /// The URL carries a user name or password.
    #[error("the endpoint must not contain credentials")]
    HasCredentials,
    /// The URL carries a path, query or fragment.
    #[error("the endpoint must not contain a path, query or fragment")]
    HasPathOrQuery,
}

impl OllamaEndpoint {
    /// Provisional default; the port is unconfirmed until the wire facts story.
    pub const DEFAULT: &'static str = "http://127.0.0.1:11434";

    /// Parses an endpoint (surrounding whitespace ignored).
    ///
    /// # Errors
    ///
    /// See [`OllamaEndpointError`]; checks run in the order of its variants.
    pub fn parse(input: &str) -> Result<Self, OllamaEndpointError> {
        let mut url = Url::parse(input.trim()).map_err(|_| OllamaEndpointError::NotUrl)?;
        if url.scheme() != "http" {
            return Err(OllamaEndpointError::NotHttp);
        }
        let loopback = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain("localhost")) => {
                url.set_host(Some("127.0.0.1"))
                    .map_err(|_| OllamaEndpointError::NotLoopback)?;
                true
            }
            _ => false,
        };
        if !loopback {
            return Err(OllamaEndpointError::NotLoopback);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(OllamaEndpointError::HasCredentials);
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(OllamaEndpointError::HasPathOrQuery);
        }
        Ok(Self(url))
    }

    /// `<endpoint>/api/chat`.
    #[must_use]
    pub fn chat_url(&self) -> Url {
        let mut url = self.0.clone();
        url.set_path("/api/chat");
        url
    }

    /// Normalised textual form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for OllamaEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn accepts_loopback_and_builds_chat_url() {
        for input in [
            "http://127.0.0.1:11434",
            "http://127.1.2.3:8080/",
            "http://[::1]:11434",
            OllamaEndpoint::DEFAULT,
        ] {
            let endpoint = OllamaEndpoint::parse(input).unwrap();
            assert!(endpoint.chat_url().path().ends_with("/api/chat"), "{input}");
        }
        assert_eq!(
            OllamaEndpoint::parse(OllamaEndpoint::DEFAULT)
                .unwrap()
                .chat_url()
                .as_str(),
            "http://127.0.0.1:11434/api/chat"
        );
    }

    #[test]
    fn localhost_becomes_127_0_0_1() {
        for input in ["http://localhost:11434", "http://LOCALHOST:11434"] {
            let endpoint = OllamaEndpoint::parse(input).unwrap();
            assert_eq!(endpoint.as_str(), "http://127.0.0.1:11434/", "{input}");
        }
    }

    #[test]
    fn rejects_cases() {
        use OllamaEndpointError::*;
        let cases = [
            ("http://192.168.1.10:11434", NotLoopback),
            ("http://example.org:11434", NotLoopback),
            ("http://0.0.0.0:11434", NotLoopback),
            ("http://[::]:11434", NotLoopback),
            ("http://127.0.0.1.nip.io", NotLoopback),
            ("http://localhost.example.org", NotLoopback),
            ("http://[::ffff:127.0.0.1]", NotLoopback),
            ("https://127.0.0.1:11434", NotHttp),
            ("ftp://127.0.0.1", NotHttp),
            ("file:///tmp/x", NotHttp),
            ("http://user:pass@127.0.0.1:11434", HasCredentials),
            ("http://127.0.0.1:11434/v1", HasPathOrQuery),
            ("http://127.0.0.1:11434/?a=b", HasPathOrQuery),
            ("http://127.0.0.1:11434/#x", HasPathOrQuery),
            ("http://127.0.0.1:11434/?", HasPathOrQuery),
            ("not a url", NotUrl),
            ("", NotUrl),
        ];
        for (input, expected) in cases {
            assert_eq!(OllamaEndpoint::parse(input), Err(expected), "{input}");
        }
        let long = "a".repeat(10_000);
        assert_eq!(OllamaEndpoint::parse(&long), Err(NotUrl));
    }

    #[test]
    fn numeric_ipv4_forms_stay_loopback_only() {
        assert_eq!(
            OllamaEndpoint::parse("http://2130706433").unwrap().as_str(),
            "http://127.0.0.1/"
        );
        assert_eq!(
            OllamaEndpoint::parse("http://0x7f.1").unwrap().as_str(),
            "http://127.0.0.1/"
        );
        assert_eq!(
            OllamaEndpoint::parse("http://3232235786"),
            Err(OllamaEndpointError::NotLoopback)
        );
    }

    #[test]
    fn errors_do_not_leak_input() {
        let secret = "http://user:s3cr3tpass@example.org/x";
        let err = OllamaEndpoint::parse(secret).unwrap_err();
        for text in [format!("{err}"), format!("{err:?}")] {
            assert!(
                !text.contains("s3cr3t") && !text.contains("example"),
                "{text}"
            );
        }
    }

    proptest! {
        #[test]
        fn accepted_hosts_are_loopback(input in "\\PC{0,60}") {
            if let Ok(endpoint) = OllamaEndpoint::parse(&input) {
                let url = endpoint.chat_url();
                let loopback = match url.host() {
                    Some(Host::Ipv4(ip)) => ip.is_loopback(),
                    Some(Host::Ipv6(ip)) => ip.is_loopback(),
                    _ => false,
                };
                prop_assert!(loopback);
            }
        }

        #[test]
        fn any_loopback_v4_is_accepted(a in 0u8..=255, b in 0u8..=255, c in 0u8..=255) {
            let input = format!("http://127.{a}.{b}.{c}:1");
            prop_assert!(OllamaEndpoint::parse(&input).is_ok());
        }
    }
}
