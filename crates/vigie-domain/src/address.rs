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
    if text.is_empty() {
        return Err(AddressError::Empty);
    }
    // 2
    if starts_with_ignore_case(text, "http://") || starts_with_ignore_case(text, "https://") {
        return page(WebUrl::parse(text)).map(Destination::Page);
    }
    // 3
    if let Some(host) = host_port_host(text) {
        let url = WebUrl::parse(&format!("https://{text}")).map_err(|_| AddressError::Malformed)?;
        return if no_credentials(&url) && host_acceptable(&url, host, true) {
            Ok(Destination::Page(url))
        } else {
            Ok(search(text))
        };
    }
    // 4 et 5
    match WebUrl::parse(text) {
        Ok(url) if no_credentials(&url) => return Ok(Destination::Page(url)),
        Ok(_) => return Err(AddressError::Malformed),
        Err(WebUrlError::ForbiddenScheme { .. }) => return Err(AddressError::ForbiddenScheme),
        Err(WebUrlError::Malformed(_)) => {
            if let Some(refusal) = refused_scheme(text) {
                return Err(refusal);
            }
        }
    }
    // 6
    if text.contains(|c: char| c.is_whitespace() || c == '\\') {
        return Ok(search(text));
    }
    // 7
    match WebUrl::parse(&format!("https://{text}")) {
        Ok(url) if no_credentials(&url) && host_acceptable(&url, raw_host(text), false) => {
            Ok(Destination::Page(url))
        }
        Ok(_) | Err(_) => Ok(search(text)),
    }
}

fn search(text: &str) -> Destination {
    Destination::Search(SearchQuery(text.to_owned()))
}

/// Règle 2 : une adresse écrite en `http(s)` ne devient jamais une recherche.
fn page(parsed: Result<WebUrl, WebUrlError>) -> Result<WebUrl, AddressError> {
    match parsed {
        Ok(url) if no_credentials(&url) => Ok(url),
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

// Défensif : l'hôte de la règle 3 exclut `@`, mais le contrôle reste peu coûteux.
fn no_credentials(url: &WebUrl) -> bool {
    let u = url.as_url();
    u.username().is_empty() && u.password().is_none_or(str::is_empty)
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Texte de l'hôte d'une saisie sans schéma : avant `/`, `?`, `#`, puis avant le port.
fn raw_host(text: &str) -> &str {
    let authority = text.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.starts_with('[') {
        return authority.split_inclusive(']').next().unwrap_or_default();
    }
    authority.split(':').next().unwrap_or_default()
}

/// Règle 3 : `hôte:port[/…|?…|#…]`. Renvoie le texte de l'hôte.
fn host_port_host(text: &str) -> Option<&str> {
    let (host, rest) = if text.starts_with('[') {
        let end = text.find(']')?;
        let (host, rest) = text.split_at(end.checked_add(1)?);
        // Règle 3 : seuls les IPv6 entre crochets.
        let inner = host.strip_prefix('[')?.strip_suffix(']')?;
        inner.parse::<std::net::Ipv6Addr>().ok()?;
        (host, rest.strip_prefix(':')?)
    } else {
        text.split_once(':')?
    };
    let forbidden = |c: char| c.is_whitespace() || ":@\\/?#".contains(c);
    if host.is_empty() || (!host.starts_with('[') && host.contains(forbidden)) {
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
                || explicit_port
                || (d.contains('.') && !d.starts_with('.') && !d.ends_with('.'))
        }
        Some(Host::Ipv6(_)) => true,
        // `url` complète `3.14` en `3.0.0.14` et lit `0127` en octal : seul le décimal à 4 nombres passe.
        Some(Host::Ipv4(_)) => {
            let parts: Vec<&str> = raw.split('.').collect();
            parts.len() == 4
                && parts.iter().all(|p| {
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
        fn classify_never_panics_and_keeps_invariants(text in "[\\PC\\t\\n\\r\\u{7}\\u{202E}]{0,2048}") {
            let input = AddressInput::new(&text).unwrap();
            match classify(&input) {
                Ok(Destination::Page(u)) => {
                    prop_assert!(matches!(u.as_url().scheme(), "http" | "https"));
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
