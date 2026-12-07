//! Moteur de recherche choisi par l'utilisateur : modèle d'URL `https` validé.

use std::fmt;

use url::form_urlencoded::byte_serialize;

use crate::address::{AddressInput, SearchQuery, has_credentials};
use crate::web_url::WebUrl;

const PLACEHOLDER: &str = "{query}";

/// Modèle d'URL `https` dont la requête contient `{query}` une seule fois.
///
/// Ne se construit que via [`SearchEngine::parse`]. The template may carry an API key: `Debug` shows none of it.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchEngine {
    base: WebUrl,
    before: String,
    after: String,
}

impl fmt::Debug for SearchEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SearchEngine(<template>)")
    }
}

/// Raisons pour lesquelles un modèle n'est pas un [`SearchEngine`].
///
/// Les messages ne recopient pas le modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SearchEngineError {
    /// Le modèle dépasse [`AddressInput::MAX_LEN`] octets.
    #[error("modèle de moteur de recherche trop long")]
    TooLong,
    /// Le modèle n'est pas une URL `http(s)` valide.
    #[error("modèle de moteur de recherche invalide")]
    Malformed,
    /// Le modèle n'est pas en `https`.
    #[error("le moteur de recherche doit être en https")]
    NotHttps,
    /// Le modèle contient des identifiants.
    #[error("le modèle ne doit pas contenir d'identifiants")]
    Credentials,
    /// `{query}` doit apparaître une fois, dans la requête de l'URL.
    #[error("{{query}} doit apparaître exactement une fois, dans la requête de l'URL")]
    Placeholder,
}

impl SearchEngine {
    /// Valide un modèle tel que `https://example.org/search?q={query}`.
    ///
    /// # Errors
    ///
    /// [`SearchEngineError`] : `TooLong`, `Malformed`, `NotHttps`, `Credentials`, puis `Placeholder`.
    pub fn parse(template: &str) -> Result<Self, SearchEngineError> {
        if template.len() > AddressInput::MAX_LEN {
            return Err(SearchEngineError::TooLong);
        }
        let base = WebUrl::parse(template).map_err(|_| SearchEngineError::Malformed)?;
        let url = base.as_url();
        if url.scheme() != "https" {
            return Err(SearchEngineError::NotHttps);
        }
        if has_credentials(&base) {
            return Err(SearchEngineError::Credentials);
        }
        // Compté sur la forme normalisée : `url` retire tab/CR/LF, `{que\try}` devient `{query}`.
        let once_everywhere = base.as_str().matches(PLACEHOLDER).count() == 1;
        let split = url.query().and_then(|q| q.split_once(PLACEHOLDER));
        match split {
            Some((before, after)) if once_everywhere => Ok(Self {
                before: before.to_owned(),
                after: after.to_owned(),
                base,
            }),
            _ => Err(SearchEngineError::Placeholder),
        }
    }

    /// URL de recherche : la requête est encodée en `application/x-www-form-urlencoded`.
    #[must_use]
    pub fn url_for(&self, query: &SearchQuery) -> WebUrl {
        let encoded: String = byte_serialize(query.as_str().as_bytes()).collect();
        self.base
            .with_query(&format!("{}{encoded}{}", self.before, self.after))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::address::{AddressInput, Destination, classify};

    fn query(text: &str) -> SearchQuery {
        let input = AddressInput::new(text).unwrap();
        match classify(&input).unwrap() {
            Destination::Search(q) => q,
            Destination::Page(u) => panic!("page inattendue : {u}"),
        }
    }

    fn engine(t: &str) -> SearchEngine {
        SearchEngine::parse(t).unwrap()
    }

    #[test]
    fn encodes_query() {
        let url = engine("https://example.org/search?q={query}")
            .url_for(&query("rust thiserror & é/#?+"));
        assert_eq!(
            url.as_str(),
            "https://example.org/search?q=rust+thiserror+%26+%C3%A9%2F%23%3F%2B"
        );
    }

    #[test]
    fn keeps_other_parameters() {
        let url = engine("https://example.org/s?a=1&q={query}&b=2").url_for(&query("x y"));
        assert_eq!(url.as_str(), "https://example.org/s?a=1&q=x+y&b=2");
    }

    #[test]
    fn rejects_invalid_templates() {
        for (t, err) in [
            ("http://example.org/?q={query}", SearchEngineError::NotHttps),
            ("HTTP://example.org/?q={query}", SearchEngineError::NotHttps),
            ("javascript:{query}", SearchEngineError::Malformed),
            ("pas une url", SearchEngineError::Malformed),
            (
                "https://u:p@example.org/?q={query}",
                SearchEngineError::Credentials,
            ),
            (
                "https://u@example.org/?q={query}",
                SearchEngineError::Credentials,
            ),
            (
                "https://:p@example.org/?q={query}",
                SearchEngineError::Credentials,
            ),
            ("https://example.org/?q=x", SearchEngineError::Placeholder),
            (
                "https://example.org/?q={query}&r={query}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://example.org/{query}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://example.org/?q=x#{query}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://example.org/?q={query}#{query}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://example.org/?q={query}&r={que\try}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://example.org/?q={query}#{que\nry}",
                SearchEngineError::Placeholder,
            ),
            (
                "https://{query}.example.org/?q=x",
                SearchEngineError::Placeholder,
            ),
        ] {
            assert_eq!(SearchEngine::parse(t), Err(err), "{t}");
        }
    }

    #[test]
    fn keeps_template_fragment() {
        let url = engine("https://example.org/?q={query}#frag").url_for(&query("x y"));
        assert_eq!(url.as_str(), "https://example.org/?q=x+y#frag");
    }

    #[test]
    fn bounds_template_length() {
        let pad = |len: usize| {
            let base = "https://example.org/?q={query}&p=";
            format!("{base}{}", "a".repeat(len - base.len()))
        };
        assert!(SearchEngine::parse(&pad(AddressInput::MAX_LEN)).is_ok());
        let long = pad(AddressInput::MAX_LEN + 1);
        let err = SearchEngine::parse(&long).unwrap_err();
        assert_eq!(err, SearchEngineError::TooLong);
        assert!(!err.to_string().contains("example.org"));
    }

    #[test]
    fn error_messages_do_not_leak_template() {
        let msg = SearchEngine::parse("https://u:SECRET@example.org/?q={query}")
            .unwrap_err()
            .to_string();
        assert!(!msg.contains("SECRET"));
    }

    #[test]
    fn debug_hides_template() {
        let e = engine("https://search.test/?key=SECRETWITNESS&q={query}");
        assert_eq!(format!("{e:?}"), "SearchEngine(<template>)");
        for out in [format!("{e:?}"), format!("{e:#?}")] {
            assert!(!out.contains("SECRETWITNESS") && !out.contains("search.test"));
        }
        let url = e.url_for(&query("x"));
        assert_eq!(url.as_str(), "https://search.test/?key=SECRETWITNESS&q=x");
    }

    #[test]
    fn hostile_query_round_trips() {
        let e = engine("https://example.org/search?q={query}");
        let text = "a {query} # & ? \u{202E} </script>\nb";
        let url = e.url_for(&query(text));
        let parsed = url::Url::parse(url.as_str()).unwrap();
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("example.org"));
        assert_eq!(parsed.path(), "/search");
        let pairs: Vec<_> = parsed.query_pairs().collect();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].1, text);
    }

    proptest! {
        #[test]
        fn url_for_keeps_scheme_host_and_query(text in "[\\PC\\t\\n\\r\\u{7}\\u{202E}]{0,512}") {
            let e = engine("https://example.org/search?q={query}");
            // Préfixe « q » + espace : l'entrée est toujours une recherche, aucun cas n'est vide.
            let input = AddressInput::new(&format!("q {text}")).unwrap();
            let Ok(Destination::Search(q)) = classify(&input) else {
                return Err(TestCaseError::fail("l'entrée devait être une recherche"));
            };
            {
                let url = e.url_for(&q);
                let parsed = url::Url::parse(url.as_str()).unwrap();
                prop_assert_eq!(parsed.scheme(), "https");
                prop_assert_eq!(parsed.host_str(), Some("example.org"));
                prop_assert_eq!(parsed.path(), "/search");
                let back: Vec<_> = parsed.query_pairs().map(|(_, v)| v.into_owned()).collect();
                prop_assert_eq!(back, vec![q.as_str().to_owned()]);
            }
        }
    }
}
