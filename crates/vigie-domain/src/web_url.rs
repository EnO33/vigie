//! Adresse web validée (« parse, don't validate »).

use std::fmt;

use url::Url;

/// URL navigable : schéma `http` ou `https` uniquement.
///
/// Ne se construit que via [`WebUrl::parse`] : une valeur existante est toujours valide.
/// Pour ces schémas, la crate `url` garantit la présence d'un hôte non vide.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WebUrl(Url);

/// Raisons pour lesquelles une saisie n'est pas une [`WebUrl`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebUrlError {
    /// La saisie n'est pas une URL syntaxiquement valide.
    #[error("URL invalide : {0}")]
    Malformed(#[from] url::ParseError),
    /// Schéma non autorisé (`file:`, `javascript:`, `data:`…).
    #[error("schéma non autorisé : {scheme}")]
    ForbiddenScheme {
        /// Schéma refusé, tel que normalisé par l'analyseur.
        scheme: String,
    },
}

impl WebUrl {
    /// Analyse une saisie (espaces de bord ignorés).
    ///
    /// # Errors
    ///
    /// [`WebUrlError::Malformed`] si la saisie n'est pas une URL,
    /// [`WebUrlError::ForbiddenScheme`] si son schéma n'est ni `http` ni `https`.
    pub fn parse(input: &str) -> Result<Self, WebUrlError> {
        let url = Url::parse(input.trim())?;
        match url.scheme() {
            "http" | "https" => Ok(Self(url)),
            other => Err(WebUrlError::ForbiddenScheme {
                scheme: other.to_owned(),
            }),
        }
    }

    /// Forme textuelle normalisée.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// `Url` sous-jacente, pour les contrôles du module `address`.
    pub(crate) fn as_url(&self) -> &Url {
        &self.0
    }

    /// Même adresse avec la requête remplacée.
    ///
    /// `set_query` ne touche ni au schéma ni à l'hôte : l'invariant de `WebUrl` est conservé.
    pub(crate) fn with_query(&self, query: &str) -> Self {
        let mut url = self.0.clone();
        url.set_query(Some(query));
        Self(url)
    }

    /// Whether the address carries a user name or a password.
    pub(crate) fn has_credentials(&self) -> bool {
        url_has_credentials(&self.0)
    }

    /// Même adresse sans `user:pass@`, `None` si l'analyseur refuse (impossible avec un hôte).
    pub(crate) fn without_credentials(&self) -> Option<Self> {
        let mut url = self.0.clone();
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        Some(Self(url))
    }

    /// Same address without its fragment.
    pub(crate) fn without_fragment(&self) -> Self {
        let mut url = self.0.clone();
        url.set_fragment(None);
        Self(url)
    }

    /// True when both addresses share scheme, host and port (`Url::origin` equality).
    #[must_use]
    pub fn same_origin(&self, other: &Self) -> bool {
        self.0.origin() == other.0.origin()
    }

    /// Longest host [`WebUrl::host`] returns (RFC 1035 limit for a resolvable name).
    pub const MAX_HOST_BYTES: usize = 253;

    /// Hôte seul : sans schéma, identifiants, port, chemin, requête ni fragment.
    ///
    /// Un hôte IDN est rendu en punycode. `url` ne borne pas la longueur de l'hôte :
    /// il est coupé à [`WebUrl::MAX_HOST_BYTES`] (sans marque), seul un hôte qui ne
    /// peut pas se résoudre est donc coupé. `None` n'arrive pas pour `http`/`https`.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        let host = self.0.host_str()?;
        host.get(..host.floor_char_boundary(Self::MAX_HOST_BYTES))
    }
}

/// Length only: a URL may carry a token, and `Debug` ends up in logs.
impl fmt::Debug for WebUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WebUrl(<{} bytes>)", self.as_str().len())
    }
}

impl fmt::Display for WebUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The one definition of "carries credentials", also used on the `url::Url` of `OllamaEndpoint`.
pub(crate) fn url_has_credentials(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_credentials_table() {
        for (text, want) in [
            ("https://u@example.org/", true),
            ("https://:p@example.org/", true),
            ("https://u:p@example.org/", true),
            ("https://example.org/", false),
        ] {
            assert_eq!(
                WebUrl::parse(text).unwrap().has_credentials(),
                want,
                "{text}"
            );
        }
    }

    #[test]
    fn accepts_https_and_normalizes() {
        let url = WebUrl::parse("  https://Example.com  ").unwrap();
        assert_eq!(url.as_str(), "https://example.com/");
        assert_eq!(url.to_string(), "https://example.com/");
    }

    #[test]
    fn accepts_http() {
        assert_eq!(
            WebUrl::parse("http://localhost:8080/a").unwrap().as_str(),
            "http://localhost:8080/a"
        );
    }

    #[test]
    fn rejects_dangerous_schemes() {
        for (input, scheme) in [
            ("javascript:alert(1)", "javascript"),
            ("file:///etc/passwd", "file"),
            ("data:text/html,<b>x</b>", "data"),
        ] {
            assert_eq!(
                WebUrl::parse(input),
                Err(WebUrlError::ForbiddenScheme {
                    scheme: scheme.to_owned()
                }),
                "{input}"
            );
        }
    }

    #[test]
    fn host_drops_everything_but_the_host() {
        for (input, host) in [
            ("https://banque.test@evil.test/x?y#z", "evil.test"),
            ("https://user:secret@h.test:8443/p", "h.test"),
            ("https://Bücher.example/", "xn--bcher-kva.example"),
            ("http://[::1]:8080/", "[::1]"),
        ] {
            assert_eq!(WebUrl::parse(input).unwrap().host(), Some(host), "{input}");
        }
    }

    #[test]
    fn host_is_cut_at_the_dns_limit() {
        let long = vec!["a"; 300].join(".");
        let url = WebUrl::parse(&format!("https://{long}/")).unwrap();
        let host = url.host().unwrap();
        assert_eq!(host.len(), WebUrl::MAX_HOST_BYTES);
        assert!(long.starts_with(host));
    }

    #[test]
    fn host_of_exactly_the_limit_is_whole() {
        let label = "a".repeat(63);
        let full = format!("{label}.{label}.{label}.{}", "a".repeat(61));
        assert_eq!(full.len(), WebUrl::MAX_HOST_BYTES);
        let url = WebUrl::parse(&format!("https://{full}/")).unwrap();
        assert_eq!(url.host(), Some(full.as_str()));
    }

    proptest::proptest! {
        #[test]
        fn host_never_exceeds_the_limit(labels in 1usize..400, len in 1usize..64) {
            let host = vec!["a".repeat(len); labels].join(".");
            let url = WebUrl::parse(&format!("https://{host}/")).unwrap();
            proptest::prop_assert!(url.host().map_or(0, str::len) <= WebUrl::MAX_HOST_BYTES);
        }
    }

    #[test]
    fn same_origin_compares_scheme_host_and_port() {
        let base = WebUrl::parse("https://a.test/x").unwrap();
        for (other, expected) in [
            ("https://a.test/y?q#f", true),
            ("https://A.test:443/", true),
            ("http://a.test/x", false),
            ("https://a.test:8443/x", false),
            ("https://b.test/x", false),
            ("https://u:p@a.test/x", true),
        ] {
            let o = WebUrl::parse(other).unwrap();
            assert_eq!(base.same_origin(&o), expected, "{other}");
        }
        let puny = WebUrl::parse("https://xn--bcher-kva.example/").unwrap();
        let uni = WebUrl::parse("https://bücher.example/").unwrap();
        assert!(puny.same_origin(&uni));
    }

    #[test]
    fn debug_hides_the_address() {
        let url = WebUrl::parse("https://user:pw@bank.test/cb?token=SECRETWITNESS#frag").unwrap();
        assert_eq!(format!("{url:?}"), "WebUrl(<53 bytes>)");
        for out in [format!("{url:?}"), format!("{url:#?}")] {
            for witness in ["SECRETWITNESS", "bank.test", "user", "pw", "frag"] {
                assert!(!out.contains(witness), "{witness} in {out}");
            }
        }
        assert_eq!(
            url.to_string(),
            "https://user:pw@bank.test/cb?token=SECRETWITNESS#frag"
        );
    }

    proptest::proptest! {
        #[test]
        fn debug_never_contains_the_host_or_the_query(
            host in "[a-z]{12,20}\\.test",
            path in "[a-z]{12,20}",
            key in "[a-z]{12,20}",
            value in "[A-Za-z0-9]{12,24}",
        ) {
            let url = WebUrl::parse(&format!("https://{host}/{path}?{key}={value}")).unwrap();
            for out in [format!("{url:?}"), format!("{url:#?}")] {
                for secret in [&host, &path, &key, &value] {
                    proptest::prop_assert!(!out.contains(secret.as_str()));
                }
            }
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(
            WebUrl::parse("pas une url"),
            Err(WebUrlError::Malformed(_))
        ));
    }
}
