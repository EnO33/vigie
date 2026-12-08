//! Types métier de l'historique : purs, sans I/O.
//!
//! Une adresse avec identifiants ne peut pas devenir une [`HistoryUrl`] : elle n'atteint
//! donc jamais le port de persistance. Les `Debug` et les erreurs ne révèlent ni adresse
//! ni requête (cf. #130).

use std::fmt;

use crate::{AddressInput, PageTitle, WebUrl};

/// Address meant for the history: a [`WebUrl`] without `user:pass@`, bounded to
/// [`AddressInput::MAX_LEN`] bytes (measured after the removal).
///
/// The query is kept. [`HistoryUrl::from_web_url`] also keeps the fragment (it reads rows
/// already stored); a visit being recorded goes through [`VisitUrl`], which removes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HistoryUrl(WebUrl);

/// Raisons pour lesquelles une [`WebUrl`] n'est pas une [`HistoryUrl`] (sans contenu).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HistoryUrlError {
    /// Adresse plus longue que [`AddressInput::MAX_LEN`] octets après retrait des identifiants.
    #[error("adresse d'historique trop longue : {len} octets")]
    TooLong {
        /// Taille de l'adresse, en octets.
        len: usize,
    },
    /// Les identifiants n'ont pas pu être retirés.
    #[error("identifiants impossibles à retirer")]
    CredentialsNotRemovable,
}

impl HistoryUrl {
    /// Strips credentials, then bounds the size.
    ///
    /// For rows read from storage: the fragment is kept so the row stays readable and
    /// removable. A visit goes through [`VisitUrl`], which drops the fragment (#172).
    ///
    /// # Errors
    ///
    /// [`HistoryUrlError::CredentialsNotRemovable`] if stripping fails,
    /// [`HistoryUrlError::TooLong`] beyond de [`AddressInput::MAX_LEN`] octets.
    pub fn from_web_url(url: &WebUrl) -> Result<Self, HistoryUrlError> {
        Self::bounded(url.without_credentials())
    }

    fn bounded(clean: Option<WebUrl>) -> Result<Self, HistoryUrlError> {
        let clean = clean.ok_or(HistoryUrlError::CredentialsNotRemovable)?;
        let len = clean.as_str().len();
        if len > AddressInput::MAX_LEN {
            return Err(HistoryUrlError::TooLong { len });
        }
        Ok(Self(clean))
    }

    /// Forme textuelle normalisée, sans identifiants.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// [`WebUrl`] sous-jacente (sans identifiants).
    #[must_use]
    pub const fn as_web_url(&self) -> &WebUrl {
        &self.0
    }

    /// The host alone (punycode for an IDN), as [`WebUrl::host`] returns it: cut to
    /// [`WebUrl::MAX_HOST_BYTES`] bytes, and `None` when the address has no host.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        self.0.host()
    }
}

/// Address of a visit being recorded: a [`HistoryUrl`] without its fragment (PO decision,
/// #172: a fragment often carries a secret). The write methods of the history port take
/// this type, so the compiler enforces the rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VisitUrl(HistoryUrl);

impl VisitUrl {
    /// Removes credentials and fragment, then bounds the length after the removal.
    ///
    /// # Errors
    ///
    /// Same as [`HistoryUrl::from_web_url`].
    pub fn new(url: &WebUrl) -> Result<Self, HistoryUrlError> {
        HistoryUrl::bounded(url.without_credentials_and_fragment()).map(Self)
    }

    /// Normalised text, without credentials or fragment.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The underlying [`HistoryUrl`].
    #[must_use]
    pub const fn as_history_url(&self) -> &HistoryUrl {
        &self.0
    }
}

/// Identifiant opaque d'une entrée d'historique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HistoryEntryId(u64);

impl HistoryEntryId {
    /// Reconstruit un identifiant depuis son entier.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Entier sous-jacent.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Instant d'une visite : millisecondes depuis l'époque Unix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VisitTime(u64);

impl VisitTime {
    /// Construit depuis des millisecondes depuis l'époque Unix.
    #[must_use]
    pub const fn from_millis(millis: u64) -> Self {
        Self(millis)
    }

    /// Millisecondes depuis l'époque Unix.
    #[must_use]
    pub const fn as_millis(self) -> u64 {
        self.0
    }
}

/// Recherche dans l'historique : texte sans espaces de bord, vide = plus récentes.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct HistoryQuery(String);

/// Requête d'historique refusée (sans contenu).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HistoryQueryError {
    /// Requête plus longue que [`HistoryQuery::MAX_LEN`] octets.
    #[error("requête trop longue : {len} octets")]
    TooLong {
        /// Taille reçue, en octets.
        len: usize,
    },
}

impl HistoryQuery {
    /// Taille maximale, en octets, mesurée avant retrait des espaces.
    pub const MAX_LEN: usize = 512;

    /// Borne la saisie (octets bruts) puis la nettoie comme un [`PageTitle`] : caractères
    /// cachés retirés, espaces repliés, bords retirés.
    ///
    /// # Errors
    ///
    /// [`HistoryQueryError::TooLong`] au-delà de [`Self::MAX_LEN`] octets.
    pub fn new(text: &str) -> Result<Self, HistoryQueryError> {
        let len = text.len();
        if len > Self::MAX_LEN {
            return Err(HistoryQueryError::TooLong { len });
        }
        // Same rules as a title: a character no stored title can hold only causes a miss.
        // Empty after cleaning is the empty query.
        Ok(Self(
            PageTitle::parse(text).map_or_default(|t| t.as_str().to_owned()),
        ))
    }

    /// Texte recherché.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `true` : aucune recherche, donc les entrées les plus récentes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for HistoryQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HistoryQuery(..)")
    }
}

/// Une page visitée.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// Identifiant de l'entrée.
    pub id: HistoryEntryId,
    /// Adresse, sans identifiants.
    pub url: HistoryUrl,
    /// Titre de la page, s'il est connu.
    pub title: Option<PageTitle>,
    /// Dernière visite.
    pub last_visit: VisitTime,
}

impl fmt::Debug for HistoryEntry {
    // Le titre vient d'un site : il n'est jamais écrit dans les journaux.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("id", &self.id)
            .field("url", &self.url)
            .field("has_title", &self.title.is_some())
            .field("last_visit", &self.last_visit)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn as_web_url_debug_hides_the_address() {
        let h = hu("https://user:pw@bank.test/cb?token=SECRETWITNESS#frag");
        for out in [
            format!("{:?}", h.as_web_url()),
            format!("{:#?}", h.as_web_url()),
        ] {
            for witness in ["SECRETWITNESS", "bank.test", "user", "pw", "frag"] {
                assert!(!out.contains(witness), "{witness} in {out}");
            }
        }
    }

    #[test]
    fn history_url_debug_is_the_web_url_mask() {
        let h = hu("https://bank.test/cb?token=SECRETWITNESS");
        let mask = format!("{:?}", h.as_web_url());
        assert_eq!(format!("{h:?}"), format!("HistoryUrl({mask})"));
    }

    fn hu(input: &str) -> HistoryUrl {
        HistoryUrl::from_web_url(&WebUrl::parse(input).unwrap()).unwrap()
    }

    #[test]
    fn strips_credentials_keeps_the_rest() {
        for (input, want) in [
            (
                "https://user:secret@a.test/p?q=1#f",
                "https://a.test/p?q=1#f",
            ),
            ("https://:secret@a.test/", "https://a.test/"),
            ("https://user@a.test/", "https://a.test/"),
            ("http://u:p@a.test:8080/x", "http://a.test:8080/x"),
            ("https://a.test/?token=abc", "https://a.test/?token=abc"),
            ("https://a.test", "https://a.test/"),
            ("https://a.test/a@b", "https://a.test/a@b"),
            ("https://u:p@[::1]/", "https://[::1]/"),
            ("https://u%40x:p%3A@a.test/", "https://a.test/"),
            ("HTTPS://U:P@A.TEST/", "https://a.test/"),
            ("https://a.test/#u:p@x", "https://a.test/#u:p@x"),
            ("https://u:p@a.test/?u=v:w@x", "https://a.test/?u=v:w@x"),
        ] {
            assert_eq!(hu(input).as_str(), want, "{input}");
        }
    }

    #[test]
    fn idn_host_is_punycode() {
        let url = hu("https://bücher.example/");
        assert!(url.as_str().contains("xn--bcher-kva.example"));
        assert_eq!(url.host(), Some("xn--bcher-kva.example"));
        assert_eq!(url.as_web_url().as_str(), url.as_str());
    }

    fn url_of_len(len: usize, creds: &str) -> WebUrl {
        let base = format!("https://{creds}a.test/");
        let pad = len.saturating_sub(base.len().saturating_sub(creds.len()));
        WebUrl::parse(&format!("{base}{}", "p".repeat(pad))).unwrap()
    }

    #[test]
    fn visit_url_drops_fragment_and_credentials_but_keeps_query() {
        for (raw, want) in [
            ("https://a.test/p?x=1#tok", "https://a.test/p?x=1"),
            ("https://a.test/p#", "https://a.test/p"),
            ("https://u:p@a.test/p?x=1#tok", "https://a.test/p?x=1"),
        ] {
            let v = VisitUrl::new(&WebUrl::parse(raw).unwrap()).unwrap();
            assert_eq!(v.as_str(), want);
        }
    }

    #[test]
    fn visit_url_bound_is_measured_after_fragment_removal() {
        let base = url_of_len(8192, "");
        let with_frag = WebUrl::parse(&format!("{}#frag", base.as_str())).unwrap();
        assert_eq!(VisitUrl::new(&with_frag).unwrap().as_str().len(), 8192);
        assert!(HistoryUrl::from_web_url(&with_frag).is_err());
        assert_eq!(
            VisitUrl::new(&url_of_len(8193, "")),
            Err(HistoryUrlError::TooLong { len: 8193 })
        );
    }

    #[test]
    fn visit_url_debug_hides_the_address() {
        let v = VisitUrl::new(&WebUrl::parse("https://secret.test/p?q=1").unwrap()).unwrap();
        assert_eq!(format!("{v:?}"), "VisitUrl(HistoryUrl(WebUrl(<25 bytes>)))");
    }

    #[test]
    fn from_web_url_still_keeps_the_fragment() {
        assert_eq!(
            hu("https://old.test/#tok").as_str(),
            "https://old.test/#tok"
        );
    }

    proptest! {
        #[test]
        fn visit_url_never_has_a_fragment(frag in "\\PC{0,40}") {
            let raw = format!("https://a.test/p?q=1#{frag}");
            let v = VisitUrl::new(&WebUrl::parse(&raw).unwrap()).unwrap();
            prop_assert!(!v.as_str().contains('#'));
        }
    }

    #[test]
    fn length_is_bounded_after_credential_removal() {
        let ok = HistoryUrl::from_web_url(&url_of_len(8192, ""));
        assert_eq!(ok.unwrap().as_str().len(), 8192);
        assert_eq!(
            HistoryUrl::from_web_url(&url_of_len(8193, "")),
            Err(HistoryUrlError::TooLong { len: 8193 })
        );
        let with_creds = url_of_len(8192, "user:pw@");
        assert_eq!(with_creds.as_str().len(), 8200);
        assert_eq!(
            HistoryUrl::from_web_url(&with_creds)
                .unwrap()
                .as_str()
                .len(),
            8192
        );
    }

    #[test]
    fn query_is_cleaned_like_a_page_title() {
        for (raw, want) in [
            ("a\u{0}b", "ab"),
            ("\u{202E}abc", "abc"),
            ("a  b", "a b"),
            ("a\u{200B}b", "ab"),
        ] {
            assert_eq!(HistoryQuery::new(raw).unwrap().as_str(), want, "{raw:?}");
        }
        assert!(
            HistoryQuery::new("\u{200B} \u{0}\u{202E}")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            HistoryQuery::new(&format!("{}\u{0}", "a".repeat(512))),
            Err(HistoryQueryError::TooLong { len: 513 })
        );
    }

    proptest! {
        #[test]
        fn cleaned_query_is_stable_under_title_cleaning(raw in "\\PC{0,100}|[\\u{0}-\\u{2fff}]{0,100}") {
            if let Ok(q) = HistoryQuery::new(&raw) {
                let again = PageTitle::parse(q.as_str()).ok();
                prop_assert_eq!(again.as_ref().map_or("", PageTitle::as_str), q.as_str());
            }
        }
    }

    #[test]
    fn query_bounds_and_trim() {
        assert!(HistoryQuery::new(&"a".repeat(512)).is_ok());
        assert_eq!(
            HistoryQuery::new(&"a".repeat(513)),
            Err(HistoryQueryError::TooLong { len: 513 })
        );
        // Mesuré avant retrait des espaces.
        assert!(HistoryQuery::new(&format!(" {}", "a".repeat(512))).is_err());
        assert_eq!(HistoryQuery::new("  rust ").unwrap().as_str(), "rust");
        assert!(HistoryQuery::new("").unwrap().is_empty());
        assert!(HistoryQuery::new("   ").unwrap().is_empty());
        assert!(!HistoryQuery::new("x").unwrap().is_empty());
    }

    #[test]
    fn ids_and_times() {
        assert_eq!(HistoryEntryId::from_raw(7).get(), 7);
        assert_eq!(VisitTime::from_millis(42).as_millis(), 42);
        assert!(VisitTime::from_millis(1) < VisitTime::from_millis(2));
    }

    #[test]
    fn debug_and_errors_do_not_leak() {
        let url = hu("https://user:SECRET@secret.test/?q=SECRET");
        let title = PageTitle::parse("SECRET").unwrap();
        let entry = HistoryEntry {
            id: HistoryEntryId::from_raw(1),
            url: url.clone(),
            title: Some(title),
            last_visit: VisitTime::from_millis(0),
        };
        let query = HistoryQuery::new("SECRET").unwrap();
        let mut texts = vec![
            format!("{url:?}"),
            format!("{entry:?}"),
            format!("{query:?}"),
        ];
        for e in [
            HistoryUrlError::TooLong { len: 9000 },
            HistoryUrlError::CredentialsNotRemovable,
        ] {
            texts.push(format!("{e:?} {e}"));
        }
        let e = HistoryQueryError::TooLong { len: 600 };
        texts.push(format!("{e:?} {e}"));
        for t in texts {
            assert!(!t.to_lowercase().contains("secret"), "{t}");
        }
        assert_eq!(format!("{query:?}"), "HistoryQuery(..)");
        let shown = format!("{entry:?}");
        assert!(shown.starts_with("HistoryEntry"), "{shown}");
        assert!(shown.contains("has_title: true"), "{shown}");
        assert!(shown.contains("id: "), "{shown}");
        assert_eq!(
            format!("{url:?}"),
            format!("HistoryUrl(WebUrl(<{} bytes>))", url.as_str().len())
        );
    }

    proptest! {
        #[test]
        fn history_url_never_has_credentials(text in "https?://([a-z0-9%]{0,8}(:[a-z0-9%]{0,8})?@)?[\\PC]{0,100}") {
            if let Ok(web) = WebUrl::parse(&text)
                && let Ok(h) = HistoryUrl::from_web_url(&web)
            {
                let u = url::Url::parse(h.as_str()).unwrap();
                prop_assert_eq!(u.username(), "");
                prop_assert_eq!(u.password(), None);
                prop_assert!(matches!(u.scheme(), "http" | "https"));
            }
        }

        #[test]
        fn history_url_strips_generated_credentials(
            user in "[a-z]{0,8}", pw in "[a-z]{0,8}", path in "[a-z]{0,8}"
        ) {
            let web = WebUrl::parse(&format!("https://{user}:{pw}@a.test/{path}")).unwrap();
            let h = HistoryUrl::from_web_url(&web).unwrap();
            prop_assert_eq!(h.as_str(), format!("https://a.test/{path}"));
        }
    }
}
