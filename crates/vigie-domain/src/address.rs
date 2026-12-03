//! Classification pure de la saisie de la barre d'URL (ADR-0007 §1).
//!
//! Une saisie est une adresse, une recherche ou un refus. Aucune I/O, aucun réseau.
//! Les erreurs et les `Debug` ne contiennent jamais la saisie : elle peut porter un jeton.

use std::fmt;

use url::Host;

use crate::web_url::{WebUrl, WebUrlError};

/// Saisie brute de la barre d'URL, bornée, espaces de bord retirés.
#[derive(Clone, PartialEq, Eq)]
pub struct AddressInput(String);

/// Saisie refusée avant toute classification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressInputError {
    /// Saisie plus longue que [`AddressInput::MAX_LEN`] octets.
    #[error("saisie trop longue : {len} octets")]
    TooLong {
        /// Taille reçue, en octets.
        len: usize,
    },
}

/// Raisons pour lesquelles une saisie n'est ni une adresse ni une recherche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// Saisie vide ou faite d'espaces.
    #[error("saisie vide")]
    Empty,
    /// Schéma autre que `http`/`https` (`javascript:`, `file:`, `about:`…).
    #[error("schéma non autorisé")]
    ForbiddenScheme,
    /// Adresse écrite mais invalide, ou portant des identifiants.
    #[error("adresse invalide")]
    Malformed,
}

/// Requête de recherche non vide, produite uniquement par [`classify`].
#[derive(Clone, PartialEq, Eq)]
pub struct SearchQuery(String);

/// Résultat de la classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// Page à charger.
    Page(WebUrl),
    /// Texte à envoyer au moteur de recherche.
    Search(SearchQuery),
}

impl AddressInput {
    /// Taille maximale de la saisie, en octets, mesurée avant retrait des espaces.
    pub const MAX_LEN: usize = 8192;

    /// Borne la saisie puis retire ses espaces de bord.
    ///
    /// # Errors
    ///
    /// [`AddressInputError::TooLong`] au-delà de [`Self::MAX_LEN`] octets.
    pub fn new(text: &str) -> Result<Self, AddressInputError> {
        let len = text.len();
        if len > Self::MAX_LEN {
            return Err(AddressInputError::TooLong { len });
        }
        Ok(Self(text.trim().to_owned()))
    }
}

impl SearchQuery {
    /// Texte de la requête.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AddressInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddressInput({} octets)", self.0.len())
    }
}

impl fmt::Debug for SearchQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SearchQuery({} octets)", self.0.len())
    }
}

/// Classe la saisie selon les règles 1 à 7 de l'ADR-0007 §1, dans l'ordre.
///
/// # Errors
///
/// [`AddressError::Empty`], [`AddressError::ForbiddenScheme`] ou [`AddressError::Malformed`].
pub fn classify(input: &AddressInput) -> Result<Destination, AddressError> {
    let text = input.0.as_str();
    // 1
    if text.chars().all(is_invisible) {
        return Err(AddressError::Empty);
    }
    // 2
    if starts_with_ignore_case(text, "http://") || starts_with_ignore_case(text, "https://") {
        return accept(WebUrl::parse(text)).map(Destination::Page);
    }
    // 3
    if let Some(host) = host_port_host(text) {
        let url = WebUrl::parse(&format!("https://{text}")).map_err(|_| AddressError::Malformed)?;
        // Host check first: `10:00` is a time (`url` reads port 0), not an address.
        return if !host_acceptable(&url, host, true) {
            Ok(search(text))
        } else if refused(&url) {
            Err(AddressError::Malformed)
        } else {
            Ok(Destination::Page(url))
        };
    }
    // 4 et 5
    match WebUrl::parse(text) {
        Ok(url) => return accept(Ok(url)).map(Destination::Page),
        Err(WebUrlError::ForbiddenScheme { .. }) => return Err(AddressError::ForbiddenScheme),
        Err(WebUrlError::Malformed(_)) => {
            if let Some(refusal) = refused_scheme(text) {
                return Err(refusal);
            }
        }
    }
    // 6
    if has_blank(text) {
        return Ok(search(text));
    }
    // 7
    match WebUrl::parse(&format!("https://{text}")) {
        Ok(url) if refused(&url) => Err(AddressError::Malformed),
        Ok(url)
            if !has_username(&url)
                && host_acceptable(&url, split_host(text.trim_start_matches('/')).0, false) =>
        {
            Ok(Destination::Page(url))
        }
        Ok(_) | Err(_) => Ok(search(text)),
    }
}

fn has_blank(text: &str) -> bool {
    text.contains(|c: char| c.is_whitespace() || c == '\\')
}

fn search(text: &str) -> Destination {
    Destination::Search(SearchQuery(text.to_owned()))
}

/// Rules 2 and 4: a written address never becomes a search; credentials and port 0 refused.
fn accept(parsed: Result<WebUrl, WebUrlError>) -> Result<WebUrl, AddressError> {
    match parsed {
        Ok(url) if !refused(&url) && !has_username(&url) => Ok(url),
        Ok(_) | Err(_) => Err(AddressError::Malformed),
    }
}

/// Saisie `schéma:…` sans blanc : elle ne part jamais au moteur de recherche (ADR-0007 §1, décision 4).
fn refused_scheme(text: &str) -> Option<AddressError> {
    let (scheme, _) = text.split_once(':')?;
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    if !valid || text.contains(char::is_whitespace) {
        return None;
    }
    Some(
        if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            AddressError::Malformed
        } else {
            AddressError::ForbiddenScheme
        },
    )
}

/// Password (never sent to the search engine) or port 0 (unreachable): refused, ADR-0007 §1.
fn refused(url: &WebUrl) -> bool {
    let u = url.as_url();
    u.password().is_some() || u.port() == Some(0)
}

fn has_username(url: &WebUrl) -> bool {
    !url.as_url().username().is_empty()
}

/// `Default_Ignorable_Code_Point` of Unicode 18.0.0 (`DerivedCoreProperties-18.0.0.txt`).
const IGNORABLE: [(u32, u32); 17] = [
    (0x00AD, 0x00AD),
    (0x034F, 0x034F),
    (0x061C, 0x061C),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180B, 0x180F),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x206F),
    (0x3164, 0x3164),
    (0xFE00, 0xFE0F),
    (0xFEFF, 0xFEFF),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFF8),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0000, 0xE0FFF),
];

/// Control or ignorable character: nothing on screen.
fn is_invisible(c: char) -> bool {
    let cp = u32::from(c);
    c.is_control() || IGNORABLE.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp))
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Splits `host` / rest: IPv6 brackets included, otherwise up to the first `:`, `/`, `?` or `#`.
fn split_host(text: &str) -> (&str, &str) {
    let end = if text.starts_with('[') {
        text.find(']').map_or(text.len(), |i| i.saturating_add(1))
    } else {
        text.find([':', '/', '?', '#']).unwrap_or(text.len())
    };
    text.split_at(end)
}

/// Rule 3: `host:port[/…|?…|#…]`, no blank. Returns the host text.
fn host_port_host(text: &str) -> Option<&str> {
    if has_blank(text) {
        return None;
    }
    let (host, rest) = split_host(text);
    let rest = rest.strip_prefix(':')?;
    if let Some(inner) = host.strip_prefix('[') {
        // Rule 3: only bracketed IPv6.
        inner
            .strip_suffix(']')?
            .parse::<std::net::Ipv6Addr>()
            .ok()?;
    } else if host.is_empty() || host.contains('@') {
        return None;
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let tail = rest.get(digits..)?;
    let port_ok = (1..=5).contains(&digits);
    let tail_ok = tail.is_empty() || tail.starts_with(['/', '?', '#']);
    (port_ok && tail_ok).then_some(host)
}

/// Vérification d'hôte commune aux règles 3 et 7.
fn host_acceptable(url: &WebUrl, raw: &str, explicit_port: bool) -> bool {
    match url.as_url().host() {
        Some(Host::Domain(d)) => {
            d == "localhost"
                || (d.split('.').all(|l| !l.is_empty()) && (explicit_port || d.contains('.')))
        }
        Some(Host::Ipv6(_)) => true,
        // `url` complète `3.14` en `3.0.0.14` et lit `0127` en octal : seul le décimal à 4 nombres passe.
        Some(Host::Ipv4(_)) => {
            raw.split('.').count() == 4
                && raw.split('.').all(|p| {
                    !p.is_empty()
                        && p.bytes().all(|b| b.is_ascii_digit())
                        && (p.len() == 1 || !p.starts_with('0'))
                })
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use url::Url;

    use super::*;

    #[test]
    fn destination_debug_hides_the_page_url() {
        let url = WebUrl::parse("https://user:pw@bank.test/cb?token=SECRETWITNESS#frag").unwrap();
        let out = format!("{:?}", Destination::Page(url));
        for witness in ["SECRETWITNESS", "bank.test", "user", "pw", "frag"] {
            assert!(!out.contains(witness), "{witness} in {out}");
        }
    }

    #[derive(Debug)]
    enum Want {
        Page(&'static str),
        Search,
        Err(AddressError),
    }
    use Want::{Page, Search};

    fn run(text: &str) -> Result<Destination, AddressError> {
        classify(&AddressInput::new(text).map_err(|_| AddressError::Malformed)?)
    }

    #[test]
    fn classification_table() {
        let f = AddressError::ForbiddenScheme;
        let m = AddressError::Malformed;
        let table: Vec<(&str, Want)> = vec![
            ("https://example.com", Page("https://example.com/")),
            ("HTTP://Example.com/a", Page("http://example.com/a")),
            ("http:example.com", Page("http://example.com/")),
            ("http:10:30", Page("http://0.0.0.10:30/")),
            ("https:0127.0.0.1", Page("https://87.0.0.1/")),
            ("https://10:30", Page("https://0.0.0.10:30/")),
            ("//1.2.3.4", Page("https://1.2.3.4/")),
            ("////1.2.3.4", Page("https://1.2.3.4/")),
            ("//1.2.3.4:8080", Page("https://1.2.3.4:8080/")),
            ("//1.2.3.4:0", Want::Err(m)),
            ("//0127.0.0.1", Search),
            ("//3.14", Search),
            ("example.com", Page("https://example.com/")),
            ("example.com/chemin", Page("https://example.com/chemin")),
            ("example.com?q=1", Page("https://example.com/?q=1")),
            ("Bücher.example", Page("https://xn--bcher-kva.example/")),
            ("localhost:8080", Page("https://localhost:8080/")),
            ("example.com:443", Page("https://example.com/")),
            ("localhost:8080/x", Page("https://localhost:8080/x")),
            ("localhost", Page("https://localhost/")),
            ("127.0.0.1", Page("https://127.0.0.1/")),
            ("127.0.0.1:8080/x", Page("https://127.0.0.1:8080/x")),
            ("[::1]:8080", Page("https://[::1]:8080/")),
            ("nas:443", Page("https://nas/")),
            ("javascript:1", Page("https://javascript:1/")),
            ("tel:112", Page("https://tel:112/")),
            ("1.2.3.4", Page("https://1.2.3.4/")),
            ("  example.com  ", Page("https://example.com/")),
            ("javascript:alert(1)", Want::Err(f)),
            ("JavaScript:alert(1)", Want::Err(f)),
            ("file:///etc/passwd", Want::Err(f)),
            ("data:text/html,<b>x</b>", Want::Err(f)),
            ("vigie:", Want::Err(f)),
            ("about:blank", Want::Err(f)),
            ("mailto:a@b.c", Want::Err(f)),
            ("C:\\x", Want::Err(f)),
            ("https://", Want::Err(m)),
            ("https://exa mple.com", Want::Err(m)),
            ("http://[::1", Want::Err(m)),
            ("http:banque.test@evil.test", Want::Err(m)),
            ("https:/banque.test@evil.test", Want::Err(m)),
            ("https:////banque.test@evil.test", Want::Err(m)),
            ("https://user:mdp@h.test/", Want::Err(m)),
            ("example.com:99999", Want::Err(m)),
            ("", Want::Err(AddressError::Empty)),
            ("   ", Want::Err(AddressError::Empty)),
            ("\t\n", Want::Err(AddressError::Empty)),
            ("recette pâtes", Search),
            ("rust thiserror", Search),
            ("intranet", Search),
            ("user@host.com", Search),
            ("banque.test@evil.test", Search),
            ("//banque.test@evil.test", Search),
            (".com", Search),
            ("example.", Search),
            ("a b.com", Search),
            ("example.com?q=a b", Search),
            ("10:30", Search),
            ("3:16", Search),
            ("1.5:80", Search),
            ("3.14", Search),
            ("0127.0.0.1", Search),
            ("evil.test\\banque.test:443", Search),
            ("sms:12345", Page("https://sms:12345/")),
            ("vigie:1", Page("https://vigie:1/")),
            ("1.5", Search),
            ("127.0.0.1:8080", Page("https://127.0.0.1:8080/")),
            ("http:/\\banque.test@evil.test", Want::Err(m)),
            ("[TODO]:1", Search),
            ("[a b]:80", Search),
            ("ftp:", Want::Err(f)),
            ("ws://[x", Want::Err(f)),
            ("http:[::1", Want::Err(m)),
            ("https:", Want::Err(m)),
            ("http:%", Want::Err(m)),
            ("ftp://[::1", Want::Err(f)),
            ("http:exa mple.com", Search),
        ];
        check(table);
    }

    fn check(table: Vec<(&str, Want)>) {
        for (text, want) in table {
            let got = run(text);
            match (&want, &got) {
                (Page(url), Ok(Destination::Page(p))) => assert_eq!(p.as_str(), *url, "{text}"),
                (Search, Ok(Destination::Search(q))) => {
                    assert_eq!(q.as_str(), text.trim(), "{text}");
                }
                (Want::Err(e), Err(g)) => assert_eq!(e, g, "{text}"),
                _ => panic!("{text:?}: attendu {want:?}, obtenu {got:?}"),
            }
        }
    }

    #[test]
    fn edge_case_table() {
        let f = AddressError::ForbiddenScheme;
        let m = AddressError::Malformed;
        let table: Vec<(&str, Want)> = vec![
            ("//user:secret@evil.test", Want::Err(m)),
            ("//:secret@evil.test", Want::Err(m)),
            ("//user@evil.test", Search),
            ("example.com:443?q=a b", Want::Err(f)),
            ("localhost:3000/ ne marche pas", Want::Err(f)),
            ("[::1]:80 x", Search),
            ("example.com:0", Want::Err(m)),
            ("https://example.com:0", Want::Err(m)),
            ("http:example.com:0", Want::Err(m)),
            ("//example.com:0", Want::Err(m)),
            ("[::1]:0", Want::Err(m)),
            ("1.2.3.4:0", Want::Err(m)),
            ("nas:0", Want::Err(m)),
            ("10:00", Search),
            (":80", Search),
            ("user@example.com:80", Search),
            ("8:00", Search),
            ("12:00", Search),
            ("10:30", Search),
            ("example..com", Search),
            ("a..b.c/x", Search),
            ("example..com:443", Search),
            ("\u{1}", Want::Err(AddressError::Empty)),
            ("\u{200B}", Want::Err(AddressError::Empty)),
            ("\u{FEFF}\u{202E}", Want::Err(AddressError::Empty)),
            (" \u{E0041} ", Want::Err(AddressError::Empty)),
            ("a\u{200B}", Search),
        ];
        check(table);
    }

    #[test]
    fn length_bound() {
        assert!(AddressInput::new(&"a".repeat(8192)).is_ok());
        assert_eq!(
            AddressInput::new(&"a".repeat(8193)),
            Err(AddressInputError::TooLong { len: 8193 })
        );
    }

    #[test]
    fn nothing_leaks_in_debug_or_display() {
        let input = AddressInput::new("SECRET").unwrap();
        let Ok(Destination::Search(q)) = classify(&input) else {
            panic!("recherche attendue");
        };
        let mut out = vec![format!("{input:?}"), format!("{q:?}")];
        for e in [
            AddressError::Empty,
            AddressError::ForbiddenScheme,
            AddressError::Malformed,
        ] {
            out.push(format!("{e:?} {e}"));
        }
        let e = AddressInput::new(&"SECRET".repeat(2000)).unwrap_err();
        out.push(format!("{e:?} {e}"));
        assert!(out.iter().all(|s| !s.contains("SECRET")), "{out:?}");
        assert_eq!(out[0], "AddressInput(6 octets)");
        assert_eq!(out[1], "SearchQuery(6 octets)");
    }

    proptest! {
        #[test]
        fn classify_never_panics_and_keeps_invariants(
            text in prop_oneof![
                "[\\PC\\t\\n\\r\\u{7}\\u{202E}]{0,2048}",
                "[a-z0-9.:/@\\[\\]%?#\\\\ ]{0,64}",
            ]
        ) {
            let input = AddressInput::new(&text).unwrap();
            match classify(&input) {
                Ok(Destination::Page(u)) => {
                    prop_assert!(matches!(u.as_url().scheme(), "http" | "https"));
                    prop_assert!(u.as_url().password().is_none());
                    prop_assert!(u.as_url().port() != Some(0));
                }
                Ok(Destination::Search(q)) => {
                    prop_assert!(!q.as_str().is_empty());
                    prop_assert!(Url::parse(q.as_str()).is_err());
                    prop_assert_eq!(refused_scheme(q.as_str()), None);
                }
                Err(_) => {}
            }
        }
    }
}
