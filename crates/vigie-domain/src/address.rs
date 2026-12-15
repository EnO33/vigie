//! Pure classification of the URL bar input (ADR-0007 §1).
//!
//! An input is an address, a search or a refusal. No I/O, no network.
//! Errors and `Debug` output never contain the input: it may carry a token.

use std::borrow::Cow;
use std::fmt;

use std::net::{Ipv4Addr, Ipv6Addr};

use url::{Host, quirks};

use crate::invisible::is_invisible;
use crate::web_url::{WebUrl, WebUrlError};

/// Raw URL bar input, bounded. Leading whitespace and invisible characters are removed, trailing
/// whitespace is removed, trailing invisible characters are kept for the search query.
#[derive(Clone, PartialEq, Eq)]
pub struct AddressInput(String);

/// Input refused before any classification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressInputError {
    /// Input longer than [`AddressInput::MAX_LEN`] bytes.
    #[error("saisie trop longue : {len} octets")]
    TooLong {
        /// Received size, in bytes.
        len: usize,
    },
}

/// Reasons why an input is neither an address nor a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// Empty, whitespace-only or invisible-only input.
    #[error("saisie vide")]
    Empty,
    /// Scheme other than `http`/`https` (`javascript:`, `file:`, `about:`…).
    #[error("schéma non autorisé")]
    ForbiddenScheme,
    /// Written address that is invalid or carries credentials.
    #[error("adresse invalide")]
    Malformed,
}

/// Non-empty search query, only produced by [`classify`].
#[derive(Clone, PartialEq, Eq)]
pub struct SearchQuery(String);

/// Classification result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// Page to load.
    Page(WebUrl),
    /// Text to send to the search engine.
    Search(SearchQuery),
}

impl AddressInput {
    /// Maximum input size, in bytes, measured before trimming.
    pub const MAX_LEN: usize = 8192;

    /// Bounds the input, then trims whitespace and invisible characters at the start and only
    /// whitespace at the end: a trailing emoji variation selector or tag character is part of the query.
    ///
    /// # Errors
    ///
    /// [`AddressInputError::TooLong`] beyond [`Self::MAX_LEN`] bytes.
    pub fn new(text: &str) -> Result<Self, AddressInputError> {
        let len = text.len();
        if len > Self::MAX_LEN {
            return Err(AddressInputError::TooLong { len });
        }
        Ok(Self(
            text.trim_start_matches(edge)
                .trim_end_matches(char::is_whitespace)
                .to_owned(),
        ))
    }
}

/// Leading character dropped from the input: whitespace or invisible (a pasted BOM hides a credential URL).
fn edge(c: char) -> bool {
    c.is_whitespace() || is_invisible(c)
}

impl SearchQuery {
    /// Query text.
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

/// Classifies the input by rules 1 to 7 of ADR-0007 §1, in order.
///
/// The rules decide on the text without its trailing invisible characters (the `url` crate
/// refuses some of them in a host, which would turn an address into a search); a `Search`
/// still carries the input as stored, trailing invisibles kept. ASCII tab, LF and CR are removed
/// anywhere before every rule, as `url` does (#796).
///
/// # Errors
///
/// [`AddressError::Empty`], [`AddressError::ForbiddenScheme`], or [`AddressError::Malformed`].
pub fn classify(input: &AddressInput) -> Result<Destination, AddressError> {
    // #796: judged as url reads it, without the ASCII tab, LF and CR it drops anywhere in the input.
    let seen: Cow<'_, str> = if input.0.contains(['\t', '\n', '\r']) {
        Cow::Owned(input.0.replace(['\t', '\n', '\r'], ""))
    } else {
        Cow::Borrowed(&input.0)
    };
    match classify_core(seen.trim_end_matches(edge))? {
        Destination::Search(_) => Ok(search(&input.0)),
        page @ Destination::Page(_) => Ok(page),
    }
}

fn classify_core(text: &str) -> Result<Destination, AddressError> {
    // 1: `text` has no edge characters left: `AddressInput::new` trimmed the start, `classify` the end.
    if text.is_empty() {
        return Err(AddressError::Empty);
    }
    let spaced = text.contains(char::is_whitespace);
    let blank = spaced || text.contains('\\');
    // 2
    if starts_with_ignore_case(text, "http://") || starts_with_ignore_case(text, "https://") {
        return page(WebUrl::parse(text));
    }
    // 3
    let bare = text.trim_start_matches('/');
    // #591: a user name does not hide the host from rule 3 and the `\` check.
    let (has_user, after_user) = split_userinfo(bare);
    if let Some((raw, tail)) = host_port_host(after_user, blank) {
        let host = host_text(raw);
        let host = host.as_deref().unwrap_or_default();
        let url = WebUrl::parse(&format!("https://{bare}")).map_err(|_| AddressError::Malformed)?;
        // Host check first: `10:00` is a time (`url` reads port 0), not an address.
        // An empty user name (`@1.2.3.4:80`) is dropped by the parser but still userinfo.
        if host_acceptable(&url, host, true) {
            return if has_user {
                Err(AddressError::Malformed)
            } else {
                accept(url)
            };
        }
        // The host check fails for a trailing dot (`example.com.:80`), a short or octal IPv4
        // (`3.14:80`, `0127.0.0.1:80`) or a time (`10:00`); only a mapped host that `reads_as_host`
        // or has a label that is not all ASCII digits (`nas.:80`, `💩.:80`, `nas..:80`,
        // ADR-0007 decision 4) is `Malformed`. So is any all-numeric host with a path, query or
        // fragment (`192.168.1:8080/admin`), and any with three or more labels, empty ones
        // included (`192.168.1:8080`, `1.2.:80`, ADR-0007 #564, #573). Everything else is a search.
        // #640: `u@2130706433:80` leaks as `u@2130706433` does.
        // #791: a raw password before a short `host:port` (`u:p@10:00`) is never searched (rule 6).
        return if names_a_host(host)
            || !tail.is_empty()
            || is_numeric_address(host)
            || (has_user && reads_as_user_ipv4(host))
            || has_raw_credentials(text)
        {
            Err(AddressError::Malformed)
        } else {
            Ok(search(text))
        };
    }
    // #584: `host:port\…` (`nas:8080\admin`) is an address with a path, not a `nas:` scheme nor a search.
    // Judged before rules 4 and 5, which would call it a forbidden scheme.
    if !spaced && host_port_backslash(after_user, !has_user && !text.starts_with(['/', '\\'])) {
        return Err(AddressError::Malformed);
    }
    // #591: `\\nas\share`, `\nas:8080\x`: a UNC-like path whose first segment reads as a host is never a search.
    // #620: with whitespace, only the leading `\\host\` counts.
    if unc_like(unc_head(text, spaced)) {
        return Err(AddressError::Malformed);
    }
    // 4 et 5
    match WebUrl::parse(text) {
        Ok(url) => return accept(url),
        Err(WebUrlError::ForbiddenScheme { .. }) => return Err(AddressError::ForbiddenScheme),
        Err(WebUrlError::Malformed(_)) => {
            if let Some(refusal) = refused_scheme(text) {
                return Err(refusal);
            }
        }
    }
    // 6
    if has_raw_credentials(text) {
        return Err(AddressError::Malformed);
    }
    // #573, #579, #584: a numeric address followed by `:`, `/`, `\`, `?` or `#`, an IP literal with a `\` tail
    // or a user name is never a search (`192.168.1/admin`, `[::1]\x`, `u@[::1]/x`). A blank (whitespace) text is a query.
    if !spaced && numeric_address_with_tail(bare) {
        return Err(AddressError::Malformed);
    }
    // #620: a user name before an IP literal or `localhost` is an address too, with or without a path (`u@localhost\x`), no email address ends in one.
    // Whitespace: this block and the rest of the function both give up, skip the IDNA mapping.
    let (user_raw, user_after) = split_host(after_user);
    let user_host = if spaced { None } else { host_text(user_raw) };
    let user_host = user_host.as_deref().unwrap_or_default();
    if has_user && !spaced && (is_ip_or_localhost(user_host) || reads_as_user_ipv4(user_host)) {
        return Err(AddressError::Malformed);
    }
    if blank {
        return Ok(search(text));
    }
    // 7
    let (raw_host, _) = split_host(bare);
    let host = host_text(raw_host);
    let host = host.as_deref().unwrap_or_default();
    // A host followed by `:` reads as an address; after a slash, so does any host rule 3 would refuse (`//nas:abc`, `//1nas:abc`).
    // The host is read after `user@` (#591), `host` itself is read as written.
    let host_colon = user_after.starts_with(':')
        && if has_user || text.starts_with('/') {
            names_a_host(user_host)
        } else {
            reads_as_host(user_host)
        };
    let Ok(url) = WebUrl::parse(&format!("https://{bare}")) else {
        // A typed IP literal, or a host `url` accepts followed by `:`, that fails to parse is a bad address, never a search.
        return if is_ip_literal(host) || host_colon {
            Err(AddressError::Malformed)
        } else {
            Ok(search(text))
        };
    };
    // Rule 6 already refuses a raw password; this also covers a password read only after parsing.
    if has_password(&url) {
        Err(AddressError::Malformed)
    } else if url.has_credentials() {
        // Password excluded above: a user name only. A host followed by `:` is still an address (#591).
        if host_colon {
            Err(AddressError::Malformed)
        } else {
            Ok(search(text))
        }
    } else if !host_acceptable(&url, host, false) {
        // An IPv4 with one trailing dot (`1.2.3.4.`) reads as an address; a dotted name stays a query.
        // `//a:000000` parses (port 0) but reads as an address too.
        if host_colon || is_ip_literal(host.strip_suffix('.').unwrap_or(host)) {
            Err(AddressError::Malformed)
        } else {
            Ok(search(text))
        }
    } else if port_zero(&url) {
        Err(AddressError::Malformed)
    } else {
        Ok(Destination::Page(url))
    }
}

/// Rule 6: a `:` before the last `@` of the raw authority is a password, never searched.
///
/// The authority is read as written and again after an optional `scheme:` (`http:/u:p@h x`).
fn has_raw_credentials(text: &str) -> bool {
    authority_has_password(text)
        || split_scheme(text).is_some_and(|(_, rest)| authority_has_password(rest))
}

/// `scheme:rest`, the scheme being syntactically valid.
fn split_scheme(text: &str) -> Option<(&str, &str)> {
    text.split_once(':').filter(|(scheme, _)| is_scheme(scheme))
}

fn authority_has_password(text: &str) -> bool {
    let authority = authority(text.trim_start_matches(['/', '\\']))
        .split(char::is_whitespace)
        .next()
        .unwrap_or_default();
    authority
        .rsplit_once('@')
        .is_some_and(|(userinfo, _)| userinfo.contains(':'))
}

fn is_scheme(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

fn search(text: &str) -> Destination {
    Destination::Search(SearchQuery(text.to_owned()))
}

/// Rules 2 and 4: a written address never becomes a search; credentials and port 0 refused.
fn page(parsed: Result<WebUrl, WebUrlError>) -> Result<Destination, AddressError> {
    parsed.map_err(|_| AddressError::Malformed).and_then(accept)
}

/// A parsed address becomes a page unless it carries credentials or port 0.
fn accept(url: WebUrl) -> Result<Destination, AddressError> {
    if port_zero(&url) || url.has_credentials() {
        Err(AddressError::Malformed)
    } else {
        Ok(Destination::Page(url))
    }
}

/// `scheme:…` input without whitespace: it never goes to the search engine (ADR-0007 §1, decision 4).
fn refused_scheme(text: &str) -> Option<AddressError> {
    let (scheme, _) = split_scheme(text)?;
    if text.contains(char::is_whitespace) {
        return None;
    }
    Some(if is_http(scheme) {
        AddressError::Malformed
    } else {
        AddressError::ForbiddenScheme
    })
}

fn is_http(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

fn has_password(url: &WebUrl) -> bool {
    url.as_url().password().is_some()
}

fn port_zero(url: &WebUrl) -> bool {
    url.as_url().port() == Some(0)
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Splits `host` / rest: IPv6 brackets included, otherwise up to the first `:`, `/`, `\`, `?` or `#`.
fn split_host(text: &str) -> (&str, &str) {
    let end = if text.starts_with('[') {
        text.find(']').map_or(text.len(), |i| i.saturating_add(1))
    } else {
        text.find([':', '/', '\\', '?', '#']).unwrap_or(text.len())
    };
    text.split_at(end)
}

/// Rule 3: `host:port[/…|\…|?…|#…]`, no blank (`blank` includes `\`, which keeps a `\` tail out). Returns the host text and the tail (empty if none).
fn host_port_host(text: &str, blank: bool) -> Option<(&str, &str)> {
    if blank {
        return None;
    }
    host_port(text)
}

/// `host:port` followed by nothing or by `/`, `\`, `?` or `#`: the host text and the tail.
fn host_port(text: &str) -> Option<(&str, &str)> {
    let (host, rest) = split_host(text);
    let rest = rest.strip_prefix(':')?;
    if host.starts_with('[') {
        // Rule 3: only bracketed IPv6, no zone.
        if !is_bracketed_ipv6(host) {
            return None;
        }
    } else if host.is_empty() || host.contains('@') {
        return None;
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let tail = rest.get(digits..)?;
    let ends_port = tail.is_empty() || tail.starts_with(['/', '\\', '?', '#']);
    ((1..=5).contains(&digits) && ends_port).then_some((host, tail))
}

/// Host check shared by rules 3 and 7.
fn host_acceptable(url: &WebUrl, host: &str, explicit_port: bool) -> bool {
    match url.as_url().host() {
        Some(Host::Domain(d)) => {
            d == "localhost"
                || (d.split('.').all(|l| !l.is_empty()) && (explicit_port || d.contains('.')))
        }
        Some(Host::Ipv6(_)) => true,
        // `url` completes `3.14` to `3.0.0.14` and reads `0127` as octal: only four decimal numbers pass.
        Some(Host::Ipv4(_)) => host.parse::<Ipv4Addr>().is_ok(),
        None => false,
    }
}

/// Bracketed `Ipv6Addr`, no zone.
fn is_bracketed_ipv6(raw: &str) -> bool {
    raw.strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .is_some_and(|inner| inner.parse::<Ipv6Addr>().is_ok())
}

/// The raw host as `url` maps it (percent-decoding, IDNA/UTS 46). A bracketed host is returned unchanged.
/// The `.a` label stops `url` from reading a number as an IPv4 and completing it (`3.14`).
/// `None`: `url` refuses this host once `.a` is appended (`1.2.3.256` is `Some`: `.a` turns the IPv4 check off).
fn host_text(raw: &str) -> Option<Cow<'_, str>> {
    if raw.starts_with('[') {
        return Some(Cow::Borrowed(raw));
    }
    match Host::parse(&format!("{raw}.a")) {
        Ok(Host::Domain(d)) => d.strip_suffix(".a").map(|h| Cow::Owned(h.to_owned())),
        _ => None,
    }
}

/// Mapped host that is a decimal IPv4 (octets 0 to 255) or a bracketed IPv6, any zone id included (empty too).
/// Called from `reads_as_host` and from both rule 7 branches: nothing has range-checked the octets yet.
fn is_ip_literal(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok()
        || host
            .strip_prefix('[')
            .and_then(|r| r.strip_suffix(']'))
            .is_some_and(|inner| {
                let addr = inner.split_once('%').map_or(inner, |(addr, _)| addr);
                addr.parse::<Ipv6Addr>().is_ok()
            })
}

/// Mapped host that reads as a host or has a label that is not all ASCII digits (`nas`, `1nas`,
/// `_nas`, `💩`, `१०`). Only all-numeric hosts (times, versions) may be a search. Shared by rules 3 and 7.
fn names_a_host(host: &str) -> bool {
    reads_as_host(host) || !all_digit_labels(host)
}

/// Every dotted label is empty or made of ASCII digits.
fn all_digit_labels(host: &str) -> bool {
    host.split('.')
        .all(|l| l.bytes().all(|b| b.is_ascii_digit()))
}

/// Mapped host with three or more dotted labels (empty ones count) that is all digits or that a browser
/// reads as IPv4 (`0xC0.0xA8.1`): an address, never a query once a port, path, query or fragment
/// follows. Shared by rules 3 and 7 (ADR-0007 #564, #573, #579).
fn is_numeric_address(host: &str) -> bool {
    host.split('.').count() >= 3
        && (all_digit_labels(host) || matches!(Host::parse(host), Ok(Host::Ipv4(_))))
}

/// The authority: up to the first `/`, `\`, `?` or `#` (a browser reads `\` as `/`).
fn authority(text: &str) -> &str {
    let end = text.find(['/', '\\', '?', '#']).unwrap_or(text.len());
    text.get(..end).unwrap_or_default()
}

/// `user@` stripped from the authority (read up to the first `/`, `\`, `?` or `#`, a browser reads `\` as `/`).
/// Returns whether a user name was present, and the text from the host on.
fn split_userinfo(bare: &str) -> (bool, &str) {
    let at = authority(bare).rfind('@');
    // `@` is one byte: the host starts right after it.
    match at.and_then(|i| bare.get(i.saturating_add(1)..)) {
        Some(host) => (true, host),
        None => (false, bare),
    }
}

/// Rule 7 check on the text after its leading slashes, the host being read after the last `@`.
/// An IP literal (IPv4 or bracketed IPv6) followed by a tail is never a search when the tail has a `\`
/// (a browser reads it as `/`) or when a user name precedes it (ADR-0007 #579, #584). A numeric host of
/// three or more labels followed by something is one too; only a version-like quad with an octet above
/// 255 and a `:` tail with no path, query or fragment stays a search (`300.1.1.1:abc`, ADR-0007 #559, #579).
fn numeric_address_with_tail(bare: &str) -> bool {
    let (userinfo, rest) = split_userinfo(bare);
    let (raw, after) = split_host(rest);
    let Some(host) = host_text(raw) else {
        return false;
    };
    if host.starts_with('[') && is_ip_literal(&host) {
        // #591: a bracketed IPv6 literal is never a search, whatever follows (`[::1]x\y`, `u@[::1]x`).
        return userinfo
            || after.contains('\\')
            || !(after.is_empty() || after.starts_with([':', '/', '?', '#']));
    }
    if is_ip_literal(&host) {
        return after.starts_with([':', '/', '\\', '?', '#']) && (userinfo || after.contains('\\'));
    }
    let version_quad =
        after.starts_with(':') && !after.contains(['/', '\\', '?', '#']) && is_plain_quad(&host);
    !after.is_empty() && is_numeric_address(&host) && !version_quad
}

/// `host:port` then a tail with a `\` (a browser reads it as `/`): `Malformed` whatever the host
/// (`nas:8080\admin`, `10.1:8080\secret`, `_nas:80/a\b`). `http:80\x` and `https:443\x` keep their rule 4 result (ADR-0007 #584).
/// The `http`/`https` exemption only holds where rule 4 runs, that is without a leading `/` or `\` nor a user name (`rule4`).
fn host_port_backslash(bare: &str, rule4: bool) -> bool {
    host_port(bare).is_some_and(|(host, tail)| tail.contains('\\') && !(rule4 && is_http(host)))
}

/// #591: the text starts with `\` (after any `/`) and its first segment, read after `user@`, is a host (named or numeric)
/// or a bracketed IPv6 literal. #620: a user name with no host after it also counts.
fn unc_like(text: &str) -> bool {
    let rest = text.trim_start_matches(['/', '\\']);
    if !text
        .get(..text.len().saturating_sub(rest.len()))
        .is_some_and(|p| p.contains('\\'))
    {
        return false;
    }
    let (has_user, rest) = split_userinfo(rest);
    let (raw, _) = split_host(rest);
    // #620: a user name with no host after it fails closed (`\\nas@\share`).
    if has_user && raw.is_empty() {
        return true;
    }
    // Any mapped host, numeric or named, but a `[` must be a real IPv6 literal (`\[TODO]` is a query).
    host_text(raw).is_some_and(|h| {
        if h.starts_with('[') {
            is_ip_literal(&h)
        } else {
            !h.is_empty()
        }
    })
}

/// The part of `text` judged by `unc_like`: all of it without whitespace, else (#640) its leading run of
/// two or more `/` or `\` (one `\` at least) and the host segment after it, if that segment has no whitespace
/// and ends at a `/`, `\`, `?` or `#` (#783).
fn unc_head(text: &str, spaced: bool) -> &str {
    if !spaced {
        return text;
    }
    let rest = text.trim_start_matches(['/', '\\']);
    let run = text.len().saturating_sub(rest.len());
    let prefix = text.get(..run).unwrap_or_default();
    if prefix.chars().count() < 2 || !prefix.contains('\\') {
        return "";
    }
    rest.find(['/', '\\', '?', '#'])
        .and_then(|end| rest.get(..end))
        .filter(|host| !host.contains(char::is_whitespace))
        .and_then(|host| text.get(..run.saturating_add(host.len())))
        .unwrap_or_default()
}

/// #640: a mapped host a browser reads as IPv4, short, hex, octal or integer, that is not a version or a
/// time. The host is parsed as the browser sees it (`Host::parse` drops one trailing dot itself, so
/// `9..` stays a domain); the version or time shape is judged with that one dot off (`3.12.`).
fn reads_as_user_ipv4(host: &str) -> bool {
    matches!(Host::parse(host), Ok(Host::Ipv4(_)))
        && !is_version_or_time(host.strip_suffix('.').unwrap_or(host))
}

/// #640: one or two plain decimal labels (no leading zero) whose last one is below 16777216: the shape of
/// `python@3.12` and `meeting@9`, a search although a browser reads an IPv4.
fn is_version_or_time(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() <= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.bytes().all(|b| b.is_ascii_digit())
                && (*l == "0" || !l.starts_with('0'))
        })
        && labels
            .last()
            .and_then(|l| l.parse::<u32>().ok())
            .is_some_and(|v| v < 16_777_216)
}

/// Mapped host of exactly four non-empty ASCII-digit labels without a leading zero (the browser reads
/// those as octal). Callers exempt it only when it is not a valid IPv4 (`300.1.1.1:abc`).
fn is_plain_quad(host: &str) -> bool {
    host.split('.').count() == 4
        && host.split('.').all(|l| {
            l.bytes().all(|b| b.is_ascii_digit())
                && !l.is_empty()
                && (l == "0" || !l.starts_with('0'))
        })
}

/// IP literal or `localhost`, one trailing dot ignored.
fn is_ip_or_localhost(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    is_ip_literal(host) || host.eq_ignore_ascii_case("localhost")
}

/// Mapped host that reads as a host: IP literal, `localhost`, or a dotted name whose last label
/// starts with a letter (versions and times end in a number). One trailing dot is ignored.
fn reads_as_host(host: &str) -> bool {
    if is_ip_or_localhost(host) {
        return true;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    let mut labels = host.split('.');
    let last = labels.next_back().unwrap_or_default();
    host.contains('.') && !labels.any(str::is_empty) && starts_with_letter(last)
}

/// The label starts with a letter, tested on its Unicode form: punycode would turn every
/// non-ASCII label into `xn--…`, hiding the emoji and the non-ASCII digits (`😀`, `१०`).
fn starts_with_letter(label: &str) -> bool {
    let first = if label.starts_with("xn--") {
        quirks::domain_to_unicode(label).chars().next()
    } else {
        label.chars().next()
    };
    first.is_some_and(char::is_alphabetic)
}

#[cfg(test)]
mod tests {

    use proptest::prelude::*;
    use url::Url;

    use super::*;

    /// #796: every host rule judges the text as url reads it, without ASCII tab, LF and CR.
    #[test]
    fn tab_lf_cr_inside_a_host_do_not_hide_it() {
        let rows = [
            "1{}0.0.0.1/x",
            "192.168.1{}/admin",
            "1{}0.0.0.1",
            "u@10.0.0{}.1",
            "u@local{}host\\x",
        ]; // The issue's sixth row, `192.168{}.1.1/admin x`, reads as `192.168.1.1/admin x`: a spaced text, a search on `main` too.
        for row in rows {
            for ws in ["\t", "\n", "\r"] {
                let dirty = row.replace("{}", ws);
                let clean = row.replace("{}", "");
                let got = classify(&AddressInput::new(&dirty).unwrap());
                let want = classify(&AddressInput::new(&clean).unwrap());
                assert!(!matches!(got, Ok(Destination::Search(_))), "{dirty:?}");
                assert_eq!(got, want, "{dirty:?}");
            }
        }
    }

    #[test]
    fn search_with_a_tab_keeps_its_original_text() {
        for text in ["rust\tlang", "rust\nlang", "rust\r\nlifetimes"] {
            let input = AddressInput::new(text).unwrap();
            assert_eq!(classify(&input), Ok(search(text)), "{text:?}");
        }
    }

    /// Issue row 6: the tab-less text is a spaced text, a `Search` on `main` too; same result as without the tab.
    #[test]
    fn tab_in_a_spaced_text_is_a_search_like_the_tab_less_text() {
        let with = classify(&AddressInput::new("192.168\t.1.1/admin x").unwrap());
        let without = classify(&AddressInput::new("192.168.1.1/admin x").unwrap());
        // A `Search` keeps its original text, so compare the kind of result, not the text.
        assert!(matches!(with, Ok(Destination::Search(_))), "{with:?}");
        assert!(matches!(without, Ok(Destination::Search(_))), "{without:?}");
    }

    /// #800: words glued by a removed tab or LF are wanted: the bar judges the text the engine loads.
    #[test]
    fn removed_whitespace_glues_words_into_the_host_the_engine_loads() {
        for (text, want) in [
            ("see\nexample.com", "https://seeexample.com/"),
            ("my\tbank.com", "https://mybank.com/"),
            ("my\rbank.com", "https://mybank.com/"),
        ] {
            let got = classify(&AddressInput::new(text).unwrap());
            assert_eq!(
                got,
                Ok(Destination::Page(WebUrl::parse(want).unwrap())),
                "{text:?}"
            );
        }
        assert!(matches!(run("localhost"), Ok(Destination::Page(_))));
        assert_eq!(run("local\nhost"), run("localhost"));
    }

    /// #800: `WebUrl` drops a tab like `classify`, so the whole URL equals the tab-less one.
    #[test]
    fn web_url_reads_the_same_url_with_or_without_a_tab() {
        let with = WebUrl::parse("https://my\tbank.com/").unwrap();
        let without = WebUrl::parse("https://mybank.com/").unwrap();
        assert_eq!(with, without);
    }

    proptest! {
        // #800: a tab, LF or CR inserted anywhere changes nothing (a `Search` keeps its text: compare the kind).
        // Shapes follow the #796 cases: scheme or UNC lead, `u@`, fullwidth, hex, IPv6, port, tail with `\`.
        #[test]
        fn inserted_tab_lf_cr_change_nothing(
            host in "(https?://|//|\\\\){0,1}(u@)?([0-9０-９]{1,3}(\\.[0-9０-９]{1,3}){0,3}|0x[0-9a-f]{1,2}(\\.[0-9]{1,3}){1,3}|[a-z_][a-z0-9_]{0,5}(\\.[a-z]{1,3}){0,2}|\\[::1\\])(:[0-9]{1,5})?([/?#\\\\][a-z]{0,4}){0,1}",
            ins in proptest::collection::vec((proptest::sample::Index::arbitrary(), proptest::sample::select(vec!['\t', '\n', '\r'])), 1..4),
        ) {
            let mut dirty = host.clone();
            for (at, ws) in ins {
                // Over the char starts, so the insert lands before some char, never past the end (trimmed by `AddressInput::new`).
                let starts: Vec<usize> = dirty.char_indices().map(|(i, _)| i).collect();
                let idx = starts.get(at.index(starts.len())).copied().unwrap_or(0);
                dirty.insert(idx, ws);
            }
            let got = run(&dirty);
            let want = run(&host);
            let both_search = matches!(
                (&got, &want),
                (Ok(Destination::Search(_)), Ok(Destination::Search(_)))
            );
            prop_assert!(both_search || got == want, "{:?}: {:?} vs {:?}", dirty, got, want);
        }
    }

    #[test]
    fn real_space_inside_a_host_stays_a_search() {
        for text in ["192.168 .1.1/admin x", "192.168\u{3000}.1.1/admin x"] {
            assert!(
                matches!(
                    classify(&AddressInput::new(text).unwrap()),
                    Ok(Destination::Search(_))
                ),
                "{text:?}"
            );
        }
    }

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

    fn trim(text: &str) -> &str {
        text.trim_start_matches(edge)
            .trim_end_matches(char::is_whitespace)
    }

    fn check(table: Vec<(&str, Want)>) {
        for (text, want) in table {
            let got = run(text);
            match (&want, &got) {
                (Page(url), Ok(Destination::Page(p))) => assert_eq!(p.as_str(), *url, "{text}"),
                (Search, Ok(Destination::Search(q))) => {
                    assert_eq!(q.as_str(), trim(text), "{text}");
                }
                (Want::Err(e), Err(g)) => assert_eq!(e, g, "{text}"),
                _ => panic!("{text:?}: attendu {want:?}, obtenu {got:?}"),
            }
        }
    }

    /// ADR-0007 amendment (#805, after #796): tab, LF and CR are removed before the
    /// rules, so a password split by them is still refused; other blanks end the authority.
    #[test]
    fn credentials_with_tab_lf_cr_are_malformed_table() {
        let m = AddressError::Malformed;
        check(vec![
            ("//u:\tp@x.test", Want::Err(m)),
            ("//u:\np@x.test", Want::Err(m)),
            ("//u:\rp@x.test", Want::Err(m)),
            ("//admin:correct horse@bank.test", Search),
        ]);
    }

    /// ADR-0007 amendment (#573): rule 7 shares the #564 rule.
    #[test]
    fn numeric_address_with_tail_is_malformed_table() {
        let m = AddressError::Malformed;
        check(vec![
            ("192.168.1/admin/secret", Want::Err(m)),
            ("10.0.0/admin", Want::Err(m)),
            ("192.168.1?x", Want::Err(m)),
            ("192.168.1#x", Want::Err(m)),
            ("192.168.1:8080x", Want::Err(m)),
            ("//192.168.1:8080x", Want::Err(m)),
            ("192.168.1:123456", Want::Err(m)),
            ("//192.168.1:abc", Want::Err(m)),
            ("1.2.3.4:8080x", Want::Err(m)),
            ("192.168.001.010/private/path", Want::Err(m)),
            ("0127.0.0.1/admin", Want::Err(m)),
            ("192.168.01.1?x", Want::Err(m)),
            ("10.0.0.01#x", Want::Err(m)),
            ("192.168.001.010:abc", Want::Err(m)),
            ("010.0.0.1:abc", Want::Err(m)),
            ("//192.168.001.010:8080x", Want::Err(m)),
            ("192.168.1.256/admin", Want::Err(m)),
            ("300.1.1.1/x", Want::Err(m)),
            ("0300.0250.1.1:abc", Want::Err(m)),
            ("//0300.0250.1.1:abc", Want::Err(m)),
            ("192.168.1.0377:abc", Want::Err(m)),
            ("192.168.1.0377:abc/admin/secret", Want::Err(m)),
            ("0300.1.1.1:abc", Want::Err(m)),
            ("300.1.1.1:abc", Search),
            ("1.2.:80", Want::Err(m)),
            ("1..:80", Want::Err(m)),
            ("12.03.2026:1400", Want::Err(m)),
            ("1.2.3:4", Want::Err(m)),
            ("1。2。3:80", Want::Err(m)),
            ("1.2.3", Search),
            ("10.0.1", Search),
            ("1.2/x", Search),
            ("v1.2.3/notes", Search),
            ("12.03.2026 14:00", Search),
            // #579
            ("192.168.1\\admin", Want::Err(m)),
            ("192.168.1:8080\\admin", Want::Err(m)),
            ("1.2.3.4\\admin", Want::Err(m)),
            ("1.2.3.4:8080\\admin", Want::Err(m)),
            ("u@1.2.3.4/admin", Want::Err(m)),
            ("u@1.2.3.4:80/x", Want::Err(m)),
            ("u@1.2.3.4?x", Want::Err(m)),
            ("u@1.2.3.4:80", Want::Err(m)),
            ("u@192.168.1.1:8080", Want::Err(m)),
            ("u@192.168.1/admin", Want::Err(m)),
            ("0xC0.0xA8.1/admin", Want::Err(m)),
            ("300.1.1.1:abc/secret", Want::Err(m)),
            ("192.168.0.300:22x/home", Want::Err(m)),
            ("192.168/admin", Search),
            ("10.1/secret", Search),
            ("3232235777/admin", Search),
            ("user@host.com", Search),
            ("192.168.1／admin", Search),
            ("192.168.1：8080", Search),
            ("192.168.1 admin\\x", Search),
            ("evil.test\\banque.test", Search),
            // #630: `%` is not a host and `0a` is not a port.
            ("%:0a\\", Search),
        ]);
    }

    /// #591: local hosts that used to reach the search engine (ADR-0007 #591 amendment).
    #[test]
    fn local_hosts_are_never_searched_table() {
        let m = AddressError::Malformed;
        let rows = [
            "//http:80\\x",
            "/https:443\\secret",
            "//https:443/a\\b",
            "u@10.1:8080\\secret",
            "u@10:00\\x",
            "u@1nas.:80\\x",
            "//u@10.1:8080\\secret",
            "/u@1nas.:80\\x",
            "u@nas:8080/admin",
            "\\\\192.168.1.10\\share\\secret",
            "\\\\1.2.3.4\\x",
            "\\nas:8080\\admin",
            "\\\\u@[::1]/x",
            "/\\u@[::1]/x",
            "\\\\nas\\share",
            "[::1]x\\y",
            "u@[::1]x",
            // Review round 1.
            "\\\\127.1\\c$",
            "\\\\10.1\\share",
            "\\\\2130706433\\x",
            "u@[::1]",
            "u@[fd00::1]",
            "u@http:80\\x",
            "u@https:443\\secret",
            "u@HTTP:8080\\x",
            "u@nas:abc",
            "u@nas:8080x",
            "@1.2.3.4:80",
            // #620: a user name before an IP literal or `localhost`, an empty UNC host, a UNC host before whitespace.
            "u@192.168.1.10",
            "@192.168.1.1",
            "admin@127.0.0.1",
            "u@localhost",
            "u@localhost/x",
            "u@localhost\\x",
            "\\\\nas@\\share",
            "\\\\nas@",
            "\\\\nas\\My Documents\\x.pdf",
            "\\\\192.168.1.10\\share\\Q3 report.xlsx",
            // #620 decision 4: accepted costs, regex-like single-backslash texts.
            "\\.",
            "\\*",
            "\\$",
            "\\d",
            "\\d+",
            "\\1",
        ];
        check(rows.into_iter().map(|t| (t, Want::Err(m))).collect());
        // Kept: no leading slash, rule 4 decides.
        check(vec![
            ("http:80\\x", Page("http://0.0.0.80/x")),
            ("[::1]/x", Page("https://[::1]/x")),
            ("\\[TODO]", Search),
            ("\\[a-z]", Search),
            // #620: a single `\` before whitespace is a query, not a UNC host.
            ("\\n in python", Search),
            ("\\frac{1}{2} latex", Search),
            ("\\x y", Search),
            // No user name: an empty host after the `\` is no UNC host.
            ("\\#x", Search),
            ("\\?q", Search),
        ]);
    }

    /// #584: an IPv6 literal with a user name, a `\` after an IP literal or after `host:port` is never searched.
    #[test]
    fn backslash_and_userinfo_table() {
        let f = AddressError::ForbiddenScheme;
        let m = AddressError::Malformed;
        check(vec![
            ("u@[fd00::1]/admin", Want::Err(m)),
            ("u@[::1]:8080/x", Want::Err(m)),
            ("u@[::1]?x", Want::Err(m)),
            ("u@[::1]#x", Want::Err(m)),
            ("u@[::1]\\x", Want::Err(m)),
            ("\\\\[fe80::1%eth0]\\share", Want::Err(m)),
            ("\\\\[fe80::1%25eth0]\\share", Want::Err(m)),
            ("[::1]\\x", Want::Err(m)),
            ("1.2.3.4:80/a\\b", Want::Err(m)),
            ("1.2.3.4?a\\b", Want::Err(m)),
            ("nas:8080\\admin", Want::Err(m)),
            ("example.com:443\\x", Want::Err(m)),
            ("10.1:8080\\secret", Want::Err(m)),
            ("1nas.:80\\x", Want::Err(m)),
            ("10:00\\x", Want::Err(m)),
            // Kept: rule 4 and 5 decide these as before.
            ("https:443\\path", Page("https://0.0.1.187/path")),
            ("HTTP:8080\\x", Page("http://0.0.31.144/x")),
            ("http:80\\x", Page("http://0.0.0.80/x")),
            ("nas:8080/a\\b", Want::Err(m)),
            ("nas:8080\\a b", Want::Err(f)),
            ("u@nas:8080\\admin", Want::Err(m)),
            ("u@nas:8080/admin", Want::Err(m)),
            ("example.com\\x", Search),
            ("user@host.com", Search),
            ("a\\b", Search),
            ("1.2/x", Search),
            ("300.1.1.1:abc", Search),
            ("C:\\Users\\me", Want::Err(f)), // unchanged: ForbiddenScheme today
        ]);
    }

    /// #791: a password before a short numeric `host:port` is never searched; no password stays a search.
    #[test]
    fn password_before_short_host_port_table() {
        let m = AddressError::Malformed;
        check(vec![
            ("u:p@10:00", Want::Err(m)),
            ("u_x:p@10:0\n0", Want::Err(m)),
            ("u_x:p@10:00", Want::Err(m)),
            ("lunch:x@10:30", Want::Err(m)),
            ("a:b@3.14:80", Want::Err(m)),
            ("u:p@9:1", Want::Err(m)),
            ("//u:p@10:00", Want::Err(m)),
            ("x:@1:1", Want::Err(m)),
            ("u:@0:0", Want::Err(m)),
            ("u:p@10:00\u{200B}", Want::Err(m)),
            // Fullwidth digits skip rule 3: rule 4 already refuses them (unchanged).
            (
                "u:p@\u{FF11}\u{FF10}:\u{FF10}\u{FF10}",
                Want::Err(AddressError::ForbiddenScheme),
            ),
            ("lunch@10:00", Search),
            ("rdv@10:30", Search),
            ("@10:00", Search),
            ("10:00", Search),
            ("u@9", Search),
            ("python@3.12", Search),
        ]);
    }

    /// #640 decision 1: a user name before a host a browser reads as IPv4 is never searched, except one or
    /// two plain decimal labels below 16777216 (`python@3.12` shape). Accepted cost: `u@127.1`, `u@10.1` leak.
    /// Decision 2: a UNC-like run (two or more `/` or `\\`, one `\\` at least) then a host is an address
    /// whatever follows. Accepted cost: a search starting so with a host-shaped word is refused.
    #[test]
    fn short_ipv4_user_and_unc_whitespace_table() {
        let m = AddressError::Malformed;
        check(vec![
            ("u@10.0.1", Want::Err(m)),
            ("u@0x7f.0.0.1", Want::Err(m)),
            ("u@0177.1", Want::Err(m)),
            ("u@2130706433", Want::Err(m)),
            ("u@2130706433:80", Want::Err(m)),
            ("u@0177.1:80", Want::Err(m)),
            ("u@10.0.1:80", Want::Err(m)),
            ("u@0x7f.1:80", Want::Err(m)),
            ("u@16777216", Want::Err(m)),
            // Accepted cost (architect decision on #640, ADR-0007): semver and dotted dates
            // cannot be told apart from `u@10.0.1`, so they are refused.
            ("lodash@4.17.21", Want::Err(m)),
            ("python@3.12.1", Want::Err(m)),
            ("order@123456789", Want::Err(m)),
            ("react@18.2.0", Want::Err(m)),
            ("meeting@10.12.2024", Want::Err(m)),
            ("release@20241210", Want::Err(m)),
            ("u@16777215", Search),
            ("a@1.", Search),
            ("u@1.2.3.4.", Want::Err(m)),
            // Two trailing dots: a domain for the browser (url 2.5.9 strips one dot only), not an IPv4.
            ("@0..", Search),
            ("u@9..", Search),
            ("u@3.12..", Search),
            ("u@%39", Search),
            ("\\\\%?@\\", Search),
            ("u@10:00", Search),
            ("\\nas\\a b", Search),
            ("u@0x7f.1", Want::Err(m)),
            // #783: one trailing dot still reads as an address; these rows guard the user@IPv4 refactor.
            ("u@0x7f.1.", Want::Err(m)),
            ("u@2130706433.", Want::Err(m)),
            ("u@10.0.1.", Want::Err(m)),
            ("u@0177.1.", Want::Err(m)),
            // #783: a port after a double-dot host is Malformed (three labels, #573); without it, a search.
            ("u@9..:80", Want::Err(m)),
            ("u@2130706433..:80", Want::Err(m)),
            ("u@2130706433..", Search),
            ("u@10.0.1..", Search),
            ("meeting@10.05", Want::Err(m)),
            ("pay@1.05", Want::Err(m)),
            ("call@0700", Want::Err(m)),
            // #783: the host segment of a UNC-like run also ends at `?` or `#`.
            ("\\\\nas?a b", Want::Err(m)),
            ("\\\\nas#x y", Want::Err(m)),
            ("\\\\[::1]?a b", Want::Err(m)),
            ("\\\\nas@?a b", Want::Err(m)),
            ("\\/nas?q x", Want::Err(m)),
            // #794: url drops ASCII tab, LF and CR before parsing, so the host is judged without them.
            ("\\\\na\ts?a b", Want::Err(m)),
            ("\\\\na\ts/a b", Want::Err(m)),
            ("\\\\na\ns/a b", Want::Err(m)),
            ("\\\\na\rs#a b", Want::Err(m)),
            ("\\\\na s/a b", Search),
            ("\\nas?a b", Search),
            ("\\ foo?", Search),
            ("//nas?a b", Search),
            ("\\\\nas/My Documents/x.pdf", Want::Err(m)),
            ("\\\\192.168.1.10/share/Q3 report.xlsx", Want::Err(m)),
            ("\\\\\\nas\\My Documents\\x.pdf", Want::Err(m)),
            ("/\\nas\\My Documents\\x", Want::Err(m)),
            ("\\/nas\\My Documents", Want::Err(m)),
            // Kept: decision 1 exemption and #620 rows.
            ("standup@9", Search),
            ("node@18", Search),
            ("@2024", Search),
            ("python@3.12", Search),
            ("u@127.1", Search),
            ("u@10.1", Search),
            ("john@example.com", Search),
            ("\\ foo bar", Search),
            ("//nas/My Documents/x.pdf", Search),
        ]);
    }

    #[test]
    fn host_port_refusal_table() {
        let f = AddressError::ForbiddenScheme;
        let m = AddressError::Malformed;
        let table: Vec<(&str, Want)> = vec![
            ("//example.com:123456", Want::Err(m)),
            ("//example.com:abc", Want::Err(m)),
            ("//localhost:abc", Want::Err(m)),
            ("/localhost:abc", Want::Err(m)),
            ("Bücher.example:abc", Want::Err(m)),
            ("1.2.3.4.:abc", Want::Err(m)),
            ("1.2.3.4.:80", Want::Err(m)),
            ("example.com.:80", Want::Err(m)),
            ("[fe80::1%eth0]:80", Want::Err(m)),
            ("[fe80::1%eth0]:abc", Want::Err(m)),
            ("//[fe80::1%eth0]:80", Want::Err(m)),
            ("[fe80::1%eth0]", Want::Err(m)),
            ("example.com:abc", Want::Err(f)),
            ("v1.2:abc", Want::Err(f)),
            ("/tmp:1", Page("https://tmp:1/")),
            ("/a:1", Page("https://a:1/")),
            ("[fe80::1%]", Want::Err(m)),
            ("e.g.", Search),
            ("example.com.", Search),
        ];
        check(table);
    }

    #[test]
    fn host_port_gaps_table() {
        let f = AddressError::ForbiddenScheme;
        let m = AddressError::Malformed;
        let table: Vec<(&str, Want)> = vec![
            ("//example。com:abc", Want::Err(m)),
            ("//example．com:abc", Want::Err(m)),
            ("//example｡com:abc", Want::Err(m)),
            ("example。com:abc", Want::Err(m)),
            ("1。2。3。4:abc", Want::Err(m)),
            ("1．2．3．4:80", Page("https://1.2.3.4:80/")),
            ("1｡2｡3｡4/x", Page("https://1.2.3.4/x")),
            ("1。2。3。4", Page("https://1.2.3.4/")),
            ("//nas:abc", Want::Err(m)),
            ("//nas:123456", Want::Err(m)),
            ("/nas:abc", Want::Err(m)),
            ("//nas:8080x", Want::Err(m)),
            ("//nas.:abc", Want::Err(m)),
            ("/tmp:abc", Want::Err(m)),
            ("//a-b:abc", Want::Err(m)),
            ("//nas。:abc", Want::Err(m)),
            ("//nas．:abc", Want::Err(m)),
            ("１.２.３.４", Page("https://1.2.3.4/")),
            ("１.２.３.４:80", Page("https://1.2.3.4:80/")),
            ("１.２.３.４:abc", Want::Err(m)),
            ("１.２.３.４.", Want::Err(m)),
            ("//my_nas:abc", Want::Err(m)),
            ("//a_b:abc", Want::Err(m)),
            ("//1%2E2%2E3%2E4:abc", Want::Err(m)),
            ("1%2E2%2E3%2E4:abc", Want::Err(m)),
            ("//_nas:abc", Want::Err(m)),
            ("//10:00", Search),
            ("//１０:００", Search),
            ("１０:００", Search),
            ("10:30am", Search),
            ("120.0.6099.109", Search),
            ("300.1.1.1:abc", Search),
            ("1.2.3.4..", Search),
            ("//1nas:abc", Want::Err(m)),
            ("/1nas:abc", Want::Err(m)),
            ("1nas:abc", Search),
            ("10am:standup", Search),
            ("//xn--nas:abc", Search),
            ("//u@nas:abc", Want::Err(AddressError::Malformed)),
            ("//😀:abc", Want::Err(m)),
            ("foo.😀:abc", Search),
            ("//१०:००", Want::Err(m)),
            ("१०.१:x", Search),
            ("192.168.1:8080/admin/secret", Want::Err(m)),
            ("192.168.001.010:8080/private/path", Want::Err(m)),
            ("1.5:80/x", Want::Err(m)),
            ("10:00?x", Want::Err(m)),
            ("3.14:80#a", Want::Err(m)),
            ("10:00", Search),
            ("1.5:80", Search),
            ("3.14:80", Search),
            ("0127.0.0.1:80", Want::Err(m)),
            ("192.168.1:8080", Want::Err(m)),
            ("10.0.0:22", Want::Err(m)),
            ("192.168.001.010:8080", Want::Err(m)),
            ("1.2.3.4.5:80", Want::Err(m)),
            ("１０:00", Search),
            ("1%2E5:80", Search),
            ("//é:abc", Want::Err(m)),
            ("//ünas:abc", Want::Err(m)),
            ("//bücher:abc", Want::Err(m)),
            ("//例え:abc", Want::Err(m)),
            ("例え.jp:abc", Want::Err(m)),
            ("example.com%:abc", Search),
            ("example.com^:abc", Search),
            ("u@example.com:abc", Want::Err(AddressError::Malformed)),
            ("//u@example.com:abc", Want::Err(AddressError::Malformed)),
            (
                "admin@router.local:8080x",
                Want::Err(AddressError::Malformed),
            ),
            ("//xn--nas:abc", Search),
            ("//a!:abc", Want::Err(m)),
            ("/a=b:c", Want::Err(m)),
            ("//c++:abc", Want::Err(m)),
            ("1%2E2%2E3%2E4:80", Page("https://1.2.3.4:80/")),
            ("1%2E2%2E3%2E4", Page("https://1.2.3.4/")),
            ("nas:abc", Want::Err(f)),
            ("[::1%]:80", Want::Err(m)),
            ("[::1%]:abc", Want::Err(m)),
            ("1.2.3.4.", Want::Err(m)),
            ("1.2.3.4./x", Want::Err(m)),
            ("1.2.3.4..", Search),
            ("300.1.1.1.", Search),
            ("/nas:8080", Page("https://nas:8080/")),
        ];
        check(table);
    }

    /// Invariant for a `Search` query. ADR-0007 (#552, #564, #573): a search never shows an address.
    /// A `host:port` that is a search has every raw host label empty or made of ASCII digits (`10:00`,
    /// `1.5:80`), at most two labels and no tail, although `Url::parse` reads it as a scheme; no
    /// all-numeric host of three or more labels is followed by `:`, `/`, `?` or `#`.
    /// With no whitespace, a bracketed IPv6 host, a `host:port` whose tail holds a `\` (#633) and a
    /// leading `\` (UNC) on any host, numeric included, are never a search (#591, #640).
    /// Judged without ASCII tab, LF and CR, as `classify` reads it (#796; own strip, no call to prod;
    /// keep the character set in step with the strip in `classify`).
    fn search_is_not_a_url(q: &str) -> bool {
        let stripped: String = q.chars().filter(|c| !"\t\n\r".contains(*c)).collect();
        let core = stripped.trim_end_matches(edge);
        // Own host-shape and `u@` definitions; only the host split is shared with the classifier.
        let dots = ['.', '\u{3002}', '\u{FF0E}', '\u{FF61}'];
        let numeric = |h: &str| h.split(dots).all(|l| l.bytes().all(|b| b.is_ascii_digit()));
        let bare = core.trim_start_matches('/');
        let end = bare.find(['/', '\\', '?', '#']).unwrap_or(bare.len());
        // Own `u@` strip: the host starts after the last `@` of the authority.
        let (authority, rest) = bare.split_at(end);
        // #791: a raw `:` before the last `@` of the authority is a password, never a search (own split).
        if !core.contains(char::is_whitespace)
            && authority
                .rsplit_once('@')
                .is_some_and(|(user, _)| user.contains(':'))
        {
            return false;
        }
        let judged = format!("{}{rest}", authority.rsplit('@').next().unwrap_or_default());
        let (host, after) = split_host(&judged);
        let n = host.split(dots).count();
        let labels: Vec<&str> = host.split(dots).collect();
        let version_quad = after.starts_with(':')
            && !after.contains(['/', '\\', '?', '#'])
            && n == 4
            && labels
                .iter()
                .all(|l| !l.is_empty() && (*l == "0" || !l.starts_with('0')))
            && labels
                .iter()
                .any(|l| !l.parse::<u16>().is_ok_and(|v| v <= 255));
        // #591: no whitespace and a bracketed IPv6 host, any `host:port[/…]` whose tail has a `\` (#633), or a leading `\` on any host, numeric included.
        let unc = bare.starts_with('\\') && {
            let lead = bare.trim_start_matches('\\');
            let first = lead.split(['/', '\\', '?', '#']).next().unwrap_or_default();
            let (h, _) = split_host(first.rsplit('@').next().unwrap_or_default());
            !h.is_empty() && (is_ip_literal(h) || Host::parse(&format!("{h}.a")).is_ok())
        };
        if !core.contains(char::is_whitespace)
            && (is_bracketed_ipv6(host)
                || host_port(&judged).is_some_and(|(_, tail)| {
                    tail.starts_with(['/', '\\', '?', '#']) && tail.contains('\\')
                })
                || unc)
        {
            return false;
        }
        // #640 decision 1: `u@` before a host read as IPv4 is never a search, but one or two plain decimal labels below 2^24.
        // IPv4 judged on the mapped host as the browser parses it (`9..` is a domain); the decimal shape with
        // one trailing dot stripped (`3.12.`).
        let mapped_host = host_text(host).unwrap_or_default();
        let mapped = mapped_host.strip_suffix('.').unwrap_or(&mapped_host);
        // #783: independent of `is_version_or_time`: at most two labels, each printing back as written.
        let short_decimal = {
            let short_labels: Vec<&str> = mapped.split('.').collect();
            short_labels.len() <= 2
                && short_labels
                    .iter()
                    .all(|l| l.parse::<u32>().is_ok_and(|v| v.to_string() == *l))
                && short_labels
                    .last()
                    .and_then(|l| l.parse::<u32>().ok())
                    .is_some_and(|v| v < 1 << 24)
        };
        let user_ipv4 = authority.contains('@')
            && !core.contains(char::is_whitespace)
            && !short_decimal
            && matches!(Host::parse(&mapped_host), Ok(Host::Ipv4(_)));
        // #640 decision 2: with whitespace, a run of two or more `/` or `\` with a `\`, then a host segment without whitespace and a separator, is UNC-like.
        let lead = core.trim_start_matches(['/', '\\']);
        let run = core
            .get(..core.len().saturating_sub(lead.len()))
            .unwrap_or_default();
        let unc_blank = core.contains(char::is_whitespace)
            && run.chars().count() >= 2
            && run.contains('\\')
            && lead
                .split_once(['/', '\\', '?', '#'])
                .is_some_and(|(h, _)| {
                    let (has_user, tail) = split_userinfo(h);
                    let (raw, _) = split_host(tail);
                    !h.contains(char::is_whitespace)
                        && ((has_user && raw.is_empty())
                            || (raw.starts_with('[') && is_ip_literal(raw))
                            || host_text(raw).is_some_and(|t| !t.is_empty() && !t.starts_with('[')))
                });
        if user_ipv4 || unc_blank {
            return false;
        }
        if !core.contains(char::is_whitespace)
            && numeric(host)
            && n >= 3
            && !version_quad
            && !after.is_empty()
        {
            return false;
        }
        host_port_host(
            core.trim_start_matches('/'),
            core.contains(|c: char| c.is_whitespace() || c == '\\'),
        )
        .is_some_and(|(h, tail)| tail.is_empty() && numeric(h) && h.split(dots).count() < 3)
            || (Url::parse(core).is_err() && refused_scheme(core).is_none())
    }

    /// #630: `%:0a\\` is a search for `classify`, and the oracle must agree (fixed, repeatable pin).
    #[test]
    fn percent_host_port_with_a_backslash_is_a_search_the_oracle_accepts() {
        assert!(search_is_not_a_url("%:0a\\"));
    }

    /// #640 review round 4: a host with two trailing dots (`9..`) is a domain for the browser, not an IPv4
    /// (url 2.5.9 `ends_in_a_number` drops one trailing dot only), so a user name before it is a search,
    /// and the oracle agrees with the classifier on it.
    #[test]
    fn user_before_a_double_dot_host_is_a_search_the_oracle_accepts() {
        for text in [
            "@0..",
            "u@1..",
            "u@9..",
            "u@3.12..",
            "u@127.1..",
            "u@1.2.3.4..",
        ] {
            let input = AddressInput::new(text).unwrap();
            let Ok(Destination::Search(q)) = classify(&input) else {
                panic!("{text:?} is not a search");
            };
            assert!(search_is_not_a_url(q.as_str()), "{text:?}");
        }
    }

    /// #796: the oracle strips tab, LF and CR itself, so a tab cannot switch its host checks off.
    #[test]
    fn oracle_sees_a_host_hidden_by_tab_lf_cr() {
        for text in ["u@10.0.0\t.1", "u@10.0.0\n.1", "u@10.0.0\r.1"] {
            assert!(!search_is_not_a_url(text), "{text:?}");
        }
    }

    #[test]
    fn search_invariant_holds_with_trailing_invisibles() {
        let text = "10:00\u{200b}";
        let input = AddressInput::new(text).unwrap();
        let Ok(Destination::Search(q)) = classify(&input) else {
            panic!("{text:?} is not a search");
        };
        assert!(search_is_not_a_url(q.as_str()), "{text:?}");
    }

    /// ADR-0007 decision 4 (#547): a `host:port` with a non-numeric raw label (letter-led, emoji, `_`, digit-led or empty label) never reaches the search engine.
    #[test]
    fn letter_led_host_port_table() {
        let m = AddressError::Malformed;
        check(vec![
            ("a.:0\u{202E}", Want::Err(m)),
            ("a.:0", Want::Err(m)),
            ("a.:0/x", Want::Err(m)),
            ("nas.:8080/private/path", Want::Err(m)),
            ("javascript.:1", Want::Err(m)),
            ("file.:80", Want::Err(m)),
            ("a.1b.:80", Want::Err(m)),
            ("my.2nas.:8080/private/path", Want::Err(m)),
            ("a.-.:80", Want::Err(m)),
            ("xn--ls8h.:80", Want::Err(m)),
            ("xn--ls8h.:8080/private/path", Want::Err(m)),
            ("écran.:8080/private/path", Want::Err(m)),
            ("ñas.:80", Want::Err(m)),
            ("१०.:80", Want::Err(m)),
            ("example..com:443", Want::Err(m)),
            ("💩.:8080/private/path", Want::Err(m)),
            ("1nas.:80", Want::Err(m)),
            ("_nas.:80", Want::Err(m)),
            ("nas..:8080/x", Want::Err(m)),
            (".nas:80", Want::Err(m)),
            ("nas..com:80", Want::Err(m)),
            ("nas。。com:80", Want::Err(m)),
            ("10:00", Search),
            ("10:30", Search),
            ("3:16", Search),
            ("1.5:80", Search),
            ("3.14:80", Search),
            ("0127.0.0.1:80", Want::Err(m)),
            ("nas:8080", Page("https://nas:8080/")),
            ("127.0.0.1:8080", Page("https://127.0.0.1:8080/")),
            ("javascript:1", Page("https://javascript:1/")),
            ("nas:443", Page("https://nas/")),
        ]);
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
            ("//1.2.3.4:99999", Want::Err(m)),
            ("////1.2.3.4:99999", Want::Err(m)),
            ("//example.com:99999", Want::Err(m)),
            ("//[::1]:99999", Want::Err(m)),
            ("//nas:0", Want::Err(m)),
            ("//nas:8080", Page("https://nas:8080/")),
            ("1.2.3.4:abc", Want::Err(m)),
            ("//1.2.3.4:abc", Want::Err(m)),
            ("/1.2.3.4:abc", Want::Err(m)),
            ("[::1]:abc", Want::Err(m)),
            ("1.2.3.4:8080x", Want::Err(m)),
            // Out-of-range octets are version strings, not IP literals.
            ("120.0.6099.109", Search),
            ("10.0.19041.1234", Search),
            ("1.2.3.400", Search),
            ("1.2.3.256", Search),
            ("1.2.3.255:abc", Want::Err(m)),
            ("300.1.1.1:abc", Search),
            ("10:30am", Search),
            ("//10:30am", Search),
            ("3:16pm", Search),
            ("//10:00", Search),
            ("@1.2.3.4", Want::Err(AddressError::Malformed)), // #620: moved from Search
            ("//@1.2.3.4", Want::Err(AddressError::Malformed)), // #620: moved from Search
            ("1.2.3.4:abc def", Search),
            ("//:@1.2.3.4", Want::Err(m)),
            ("//u@nas:8080", Want::Err(AddressError::Malformed)),
            ("//u:p@nas:8080", Want::Err(m)),
            ("10:00", Search),
            (":80", Search),
            ("user@example.com:80", Want::Err(AddressError::Malformed)),
            ("8:00", Search),
            ("12:00", Search),
            ("10:30", Search),
            ("example..com", Search),
            ("a..b.c/x", Search),
            ("example..com:443", Want::Err(m)),
            ("a.:0#", Want::Err(m)),
            ("a.:0\u{7}", Want::Err(m)),
            ("\u{1}", Want::Err(AddressError::Empty)),
            ("\u{200B}", Want::Err(AddressError::Empty)),
            ("\u{FEFF}\u{202E}", Want::Err(AddressError::Empty)),
            (" \u{E0041} ", Want::Err(AddressError::Empty)),
            ("a\u{200B}", Search),
            ("\u{200B}https://admin:hunter2@bank.test", Want::Err(m)),
            ("\u{FEFF}https://admin:hunter2@bank.test foo", Want::Err(m)),
            ("\u{FEFF}//admin:hunter2@bank.test", Want::Err(m)),
            ("\u{1}//admin:hunter2@bank.test foo", Want::Err(m)),
            ("//u:p@x.test\\a", Want::Err(m)),
            ("//u:p@x.test foo", Want::Err(m)),
            ("//u:p@", Want::Err(m)),
            ("//admin:hunter2@ex<ample.com", Want::Err(m)),
            ("\\\\u:p@x.test", Want::Err(m)),
            ("//:secret@x.test a", Want::Err(m)),
            ("https://:secret@x.test", Want::Err(m)),
            ("10:30@office", Want::Err(m)),
            ("see me 10:30@office", Search),
            ("rdv@10:30", Search),
            ("http:/admin:hunter2@bank.test foo", Want::Err(m)),
            ("ftp://u:p@x.test foo", Want::Err(m)),
            ("https:\\u:p@x foo", Want::Err(m)),
            ("error: cannot borrow", Want::Err(f)),
            ("//x.test/u:p@q", Page("https://x.test/u:p@q")),
            ("x.test/a?u=user:pw@h", Page("https://x.test/a?u=user:pw@h")),
            ("lunch@10:00", Search),
            ("@10:00", Search),
            ("//10:00", Search),
            ("10:000000", Search),
            ("1.2.3.4:000000", Want::Err(m)),
            ("\u{200B} \u{200B}", Want::Err(AddressError::Empty)),
            ("\u{200B}\u{A0}\u{200B}", Want::Err(AddressError::Empty)),
            ("\u{1} \u{1}", Want::Err(AddressError::Empty)),
            ("\u{FFF9}", Want::Err(AddressError::Empty)),
            ("\u{2800}", Search),
            ("a\u{200B} b", Search),
        ];
        check(table);
    }

    #[test]
    fn trailing_invisible_never_turns_an_address_into_a_search() {
        for c in [
            '\u{200B}',
            '\u{FEFF}',
            '\u{FE0F}',
            '\u{E007F}',
            '\u{200E}',
            '\u{202E}',
        ] {
            let text = format!("example.com{c}");
            match run(&text) {
                Ok(Destination::Page(p)) => {
                    assert_eq!(p.as_str(), "https://example.com/", "{text:?}");
                }
                got => panic!("{text:?}: expected a page, got {got:?}"),
            }
        }
    }

    #[test]
    fn trailing_emoji_modifiers_stay_in_a_search() {
        let flag = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";
        let table: Vec<(&str, Want)> = vec![
            ("I \u{2764}\u{FE0F}", Search),
            (flag, Search),
            ("I \u{2764}\u{FE0F}  ", Search),
        ];
        check(table);
        assert_eq!(search_text("I \u{2764}\u{FE0F}  "), "I \u{2764}\u{FE0F}");
    }

    fn search_text(text: &str) -> String {
        match run(text) {
            Ok(Destination::Search(q)) => q.as_str().to_owned(),
            got => panic!("{text:?}: expected a search, got {got:?}"),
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
        // Rules decide on the text without trailing invisibles; only a search keeps them.
        #[test]
        fn trailing_invisibles_never_change_the_decision(
            text in "[a-z.:/@ \u{200B}\u{FE0F}\u{200E}\u{E007F}\u{2764}]{0,12}",
        ) {
            let got = run(&text);
            let core = classify_core(text.trim_matches(edge));
            match (&got, &core) {
                (Ok(Destination::Search(q)), Ok(Destination::Search(_))) => {
                    prop_assert_eq!(q.as_str(), trim(&text));
                }
                (Ok(Destination::Page(a)), Ok(Destination::Page(b))) => prop_assert_eq!(a, b),
                (Err(a), Err(b)) => prop_assert_eq!(a, b),
                _ => prop_assert!(false, "{:?} vs {:?}", got, core),
            }
        }

        // `host_text` (the `.a` trick) agrees with `url` on every host `split_host` could return.
        // Whitespace is excluded: `Url::parse` strips tab and newline, and a blank never reaches `host_text`.
        #[test]
        fn host_text_agrees_with_url(raw in "[^:/?#@\\t\\n\\r\\\\\\[\\]]{1,12}") {
            match Url::parse(&format!("https://{raw}/")).ok().and_then(|u| u.host().map(|h| h.to_owned())) {
                Some(Host::Domain(d)) => { let t = host_text(&raw); prop_assert_eq!(t.as_deref(), Some(d.as_str())); }
                Some(Host::Ipv4(ip)) => {
                    let t = host_text(&raw);
                    prop_assert_eq!(t.as_deref().map(Host::parse).and_then(Result::ok), Some(Host::Ipv4(ip)));
                }
                _ => {}
            }
        }

        #[test]
        fn devanagari_digits_after_a_slash_are_refused(d in "[०-९]{1,4}") {
            let input = AddressInput::new(&format!("//{d}:{d}")).unwrap();
            prop_assert_eq!(classify(&input), Err(AddressError::Malformed));
        }

        // Privacy: a named host, an all-numeric host with a tail, or three or more numeric labels never go to the search engine.
        // Judged on the mapped host, as `classify` does; tails include `\` and numeric hosts may carry `u@`.
        #[test]
        fn named_or_numeric_address_is_never_searched(
            host in "[0-9０-９]{1,3}(\\.[0-9０-９]{1,3}){0,3}|0?[0-9]{1,3}(\\.0?[0-9]{1,3}){0,3}|[a-z_][a-z0-9_]{0,5}|[a-zé]{1,3}[.。][a-z]{1,3}",
            port in 1u16..=65535,
            tail in "[/?#\\\\][a-z]{0,4}",
            user in "(u@)?",
            lead in "(\\\\){0,2}",
            ws_lead in proptest::sample::select(vec!["\\\\", "/\\", "\\/", "\\\\\\"]),
            ipv4 in "[0-9]{1,3}\\.[0-9]{1,3}\\.[0-9]{1,3}|0x[0-9a-f]{1,2}(\\.[0-9]{1,3}){1,3}|[0-9]{9,10}",
        ) {
            // #640: whitespace after a UNC prefix, and `u@<ipv4>` in short, hex or integer form, with or without a port.
            for blank_text in [format!("{ws_lead}{host}/a b"), format!("{ws_lead}{host}\\a b")] {
                let blank_input = AddressInput::new(&blank_text).unwrap();
                prop_assert!(!matches!(classify(&blank_input), Ok(Destination::Search(_))), "{blank_text}");
                // The oracle must flag it too, so reverting the classifier fails `search_is_not_a_url`.
                prop_assert!(!search_is_not_a_url(&blank_text), "{blank_text}");
            }
            if matches!(Host::parse(&ipv4), Ok(Host::Ipv4(_))) {
                for ip_text in [format!("u@{ipv4}"), format!("u@{ipv4}:{port}")] {
                    let ip_input = AddressInput::new(&ip_text).unwrap();
                    prop_assert!(!matches!(classify(&ip_input), Ok(Destination::Search(_))), "{ip_text}");
                    prop_assert!(!search_is_not_a_url(&ip_text), "{ip_text}");
                }
            }
            let mapped = host_text(&host).map_or_default(Cow::into_owned);
            let named = mapped.chars().any(|c| !c.is_ascii_digit() && c != '.');
            let labels: Vec<&str> = mapped.split('.').collect();
            // `300.1.1.1:abc` stays a search (ADR-0007 #559): four labels, one above 255, `:` tail without a path.
            let version_quad = is_plain_quad(&mapped) && !is_ip_literal(&mapped);
            let long = labels.len() >= 3;
            let texts = [
                format!("{user}{host}:{port}"),
                format!("{user}{host}:{port}{tail}"),
                // No port: a short or named host with a bare tail is a search (`nas/x`).
                if long && !named { format!("{user}{host}{tail}") } else { String::new() },
                format!("//{user}{host}:{port}{tail}"),
                format!("/{user}{host}:{port}{tail}"),
                format!("//{user}{host}:{port}x"),
                format!("{user}{host}:{port}/a\\b"),
            ];
            // #591: a leading `\` or `\\` (UNC-like) before a host, with or without a port.
            let unc_texts = [
                format!("{lead}{user}{host}{tail}"),
                format!("{lead}{user}{host}:{port}{tail}"),
            ];
            if !lead.is_empty() {
                for text in unc_texts {
                    let input = AddressInput::new(&text).unwrap();
                    prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))), "{text}");
                }
            }
            for text in texts.into_iter().filter(|t| !t.is_empty()) {
                let input = AddressInput::new(&text).unwrap();
                let rest = text.trim_start_matches('/');
                let tailed = rest.contains(['/', '?', '#', '\\']);
                let exempt = version_quad && !rest.contains(['/', '?', '#', '\\']);
                if named || tailed || (long && !exempt) {
                    prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))), "{text}");
                }
            }
        }

        // #584: an IP literal with a `\` anywhere in its tail or a user name before an IPv6, and a named
        // `host:port` followed by `\`, are never searched.
        #[test]
        fn backslash_and_ipv6_user_are_never_searched(
            ip in "\\[(::1|fd00::1|2001:db8::2)\\]|[0-9]{1,3}(\\.[0-9]{1,3}){3}",
            named in "[a-z]{1,6}(\\.[a-z]{1,3})?",
            user in "(u@)?",
            port in "(:[0-9]{1,5})?",
            sep in "[/?#]",
            seg in "[a-z]{0,3}",
        ) {
            let mut texts = vec![
                format!("{user}{ip}{port}\\x"),
                format!("{user}{ip}{port}{sep}{seg}\\x"),
                format!("//{user}{ip}{port}{sep}{seg}\\x"),
                format!("{named}:80\\{seg}"),
            ];
            if ip.starts_with('[') && !user.is_empty() {
                texts.push(format!("{user}{ip}{port}{sep}{seg}"));
            }
            for text in texts {
                let input = AddressInput::new(&text).unwrap();
                prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))), "{text}");
            }
        }

        #[test]
        fn leading_slashes_do_not_change_host_port_class(s in "([a-z0-9.]{1,8}|\\[::1\\]):[0-9]{1,5}") {
            let kind = |t: &str| match classify(&AddressInput::new(t).unwrap()) {
                Ok(Destination::Page(_)) => Ok("page"),
                Ok(Destination::Search(_)) => Ok("search"),
                Err(e) => Err(e),
            };
            prop_assert_eq!(kind(&format!("//{s}")), kind(&s));
        }

        #[test]
        fn label_then_bad_port_is_never_searched(l in "[a-z]{1,10}", port in "[a-z]{1,5}|[0-9]{6,8}") {
            let input = AddressInput::new(&format!("//{l}:{port}")).unwrap();
            prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))));
        }

        #[test]
        fn host_then_bad_port_is_never_searched(
            host in "[a-z]{1,8}(\\.[a-z]{1,8}){1,3}",
            port in "[a-z]{1,5}|[0-9]{6,8}",
        ) {
            let input = AddressInput::new(&format!("//{host}:{port}")).unwrap();
            prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))));
        }

        // Independent of `has_raw_credentials`: a password before a blank is never searched.
        #[test]
        fn raw_password_is_never_searched(
            text in "[\\u{FEFF}\\u{200B}\\u{1}]?([a-z]{1,5}:)?[/\\\\]{0,3}[a-z]{1,3}:[a-z]{1,3}@[a-z]{1,3}[ \\t][a-z]{1,3}"
        ) {
            let input = AddressInput::new(&text).unwrap();
            prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))), "{}", text.len());
        }

        #[test]
        fn raw_password_before_host_port_is_never_searched(
            text in "([a-z]{1,5}:)?/{0,2}[a-z]{0,3}:[a-z]{0,3}@[0-9]{1,4}(\\.[0-9]{1,3})?:[0-9]{1,5}"
        ) {
            let input = AddressInput::new(&text).unwrap();
            prop_assert!(!matches!(classify(&input), Ok(Destination::Search(_))), "{}", text.len());
        }

        #[test]
        fn classify_never_panics_and_keeps_invariants(
            text in prop_oneof![
                "[\\PC\\t\\n\\r\\u{7}\\u{202E}]{0,2048}",
                "[a-z0-9.:/@\\[\\]%?#\\\\ ]{0,64}",
                "\\\\\\\\[a-z]{1,4}[?#][a-z ]{1,6}",
                "\\\\\\\\[a-z]{1,3}[\t\n\r][a-z]{1,3}[/?#][a-z ]{1,6}",
            ]
        ) {
            let input = AddressInput::new(&text).unwrap();
            match classify(&input) {
                Ok(Destination::Page(u)) => {
                    prop_assert!(matches!(u.as_url().scheme(), "http" | "https"));
                    prop_assert!(u.as_url().password().is_none());
                    prop_assert!(u.as_url().username().is_empty());
                    prop_assert!(u.as_url().port() != Some(0));
                }
                Ok(Destination::Search(q)) => {
                    prop_assert!(!q.as_str().is_empty());
                    prop_assert!(search_is_not_a_url(q.as_str()), "{:?}", q.as_str());
                }
                Err(_) => {}
            }
        }
    }
}
