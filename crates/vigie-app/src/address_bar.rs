//! Projection de la barre d'URL pour l'interface (ADR-0007 §4).

use std::fmt;

use vigie_domain::AddressError;

/// Raison pour laquelle une saisie n'a rien chargé ; liste fermée (ADR-0007 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressNotice {
    /// Saisie vide.
    Empty,
    /// Schéma autre que `http`/`https`.
    ForbiddenScheme,
    /// Adresse invalide.
    Malformed,
    /// Recherche demandée, aucun moteur configuré.
    NoSearchEngine,
    /// Saisie au-delà de [`vigie_domain::AddressInput::MAX_LEN`] octets.
    InputTooLong,
}

impl From<AddressError> for AddressNotice {
    fn from(error: AddressError) -> Self {
        match error {
            AddressError::Empty => Self::Empty,
            AddressError::ForbiddenScheme => Self::ForbiddenScheme,
            AddressError::Malformed => Self::Malformed,
        }
    }
}

/// Displayable address: at most the caller's byte bound, plus `…` when cut.
#[derive(Clone, PartialEq, Eq)]
pub struct AddressText {
    text: String,
    truncated: bool,
}

/// Length only: an address is browsing data, and `Debug` ends up in logs.
impl fmt::Debug for AddressText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddressText(<{} bytes>)", self.text.len())
    }
}

impl AddressText {
    /// Any text, uncut. Test support only.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn from_raw(text: &str) -> Self {
        Self::from_url(text, usize::MAX)
    }

    /// Cuts `url` to `max` bytes, on a character boundary.
    ///
    /// The result can be `max + 3` bytes when a 4-byte character sits before the bound (the `…`
    /// is 3 bytes). It does not happen today: `WebUrl::as_str` is ASCII (ADR-0007 U4).
    pub(crate) fn from_url(url: &str, max: usize) -> Self {
        if url.len() <= max {
            return Self {
                text: url.to_owned(),
                truncated: false,
            };
        }
        let cut = url.floor_char_boundary(max);
        let mut text = url.get(..cut).unwrap_or_default().to_owned();
        text.push('…');
        Self {
            text,
            truncated: true,
        }
    }

    /// Texte à afficher.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// `true` if the text was cut.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// Ce que l'interface affiche dans la barre d'URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressBar {
    /// Adresse de l'onglet actif, `None` sans onglet ou sans adresse.
    pub text: Option<AddressText>,
    /// Dernier refus de saisie, jusqu'au prochain succès ou changement d'onglet.
    pub notice: Option<AddressNotice>,
}

#[cfg(test)]
mod tests {
    use vigie_domain::{AddressInput, SearchEngine, TabId, WebUrl};

    use super::*;
    use crate::browse::{BrowseError, Browser};
    use crate::ports::fake_page_engine::{EngineCall, FakePageEngine};

    #[test]
    fn from_raw_keeps_text_uncut() {
        let text = "a\u{2028}b\u{2029}c";
        assert_eq!(AddressText::from_raw(text).as_str(), text);
    }
    use crate::ports::{PageEvent, PageEventKind};
    use crate::ui_command::UiCommand;

    #[test]
    fn debug_hides_the_address() {
        let text = AddressText::from_url("https://bank.test/cb?t=SECRETWITNESS", 1000);
        let bar = AddressBar {
            text: Some(text.clone()),
            notice: None,
        };
        for out in [
            format!("{text:?}"),
            format!("{text:#?}"),
            format!("{bar:?}"),
            format!("{bar:#?}"),
        ] {
            for witness in ["SECRETWITNESS", "bank", "test"] {
                assert!(!out.contains(witness), "{witness} in {out}");
            }
            assert!(out.contains("36 bytes"), "{out}");
        }
    }

    fn input(s: &str) -> AddressInput {
        AddressInput::new(s).unwrap()
    }

    fn url(s: &str) -> WebUrl {
        WebUrl::parse(s).unwrap()
    }

    fn with_tab(engine: Option<&str>) -> (Browser, FakePageEngine, TabId) {
        let mut browser =
            Browser::new().with_search_engine(engine.map(|t| SearchEngine::parse(t).unwrap()));
        let mut fake = FakePageEngine::default();
        let tab = browser.open_blank(&mut fake).unwrap();
        fake.calls.clear();
        (browser, fake, tab)
    }

    fn url_changed(browser: &mut Browser, fake: &mut FakePageEngine, tab: TabId, raw: &str) {
        let kind = PageEventKind::UrlChanged(url(raw));
        browser
            .on_page_event(fake, PageEvent { tab, kind })
            .unwrap();
    }

    const ENGINE: &str = "https://example.org/s?q={query}";

    #[test]
    fn page_loads_in_active_tab_with_https_default() {
        for (typed, loaded) in [
            ("https://example.com", "https://example.com/"),
            ("example.com", "https://example.com/"),
        ] {
            let (mut browser, mut fake, tab) = with_tab(None);
            browser.submit_address(&mut fake, &input(typed)).unwrap();
            assert_eq!(fake.calls, vec![EngineCall::Load(tab, url(loaded))]);
        }
    }

    #[test]
    fn page_without_tab_opens_one() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        browser
            .submit_address(&mut fake, &input("example.com"))
            .unwrap();
        let tab = browser.tabs().active().map(vigie_domain::Tab::id).unwrap();
        assert_eq!(
            fake.calls,
            vec![
                EngineCall::CreateView(tab),
                EngineCall::Show(tab),
                EngineCall::Load(tab, url("https://example.com/"))
            ]
        );
    }

    #[test]
    fn search_uses_engine_url() {
        let (mut browser, mut fake, tab) = with_tab(Some(ENGINE));
        browser
            .submit_address(&mut fake, &input("recette pâtes"))
            .unwrap();
        assert_eq!(
            fake.calls,
            vec![EngineCall::Load(
                tab,
                url("https://example.org/s?q=recette+p%C3%A2tes")
            )]
        );
    }

    #[test]
    fn refusals_call_no_engine_and_set_notice() {
        let cases = [
            ("recette pâtes", None, AddressNotice::NoSearchEngine),
            (
                "javascript:alert(1)",
                Some(ENGINE),
                AddressNotice::ForbiddenScheme,
            ),
            (
                "file:///etc/passwd",
                Some(ENGINE),
                AddressNotice::ForbiddenScheme,
            ),
            (
                "data:text/html,x",
                Some(ENGINE),
                AddressNotice::ForbiddenScheme,
            ),
            ("vigie:", Some(ENGINE), AddressNotice::ForbiddenScheme),
            ("", Some(ENGINE), AddressNotice::Empty),
            ("https://", Some(ENGINE), AddressNotice::Malformed),
        ];
        for (typed, engine, notice) in cases {
            let (mut browser, mut fake, _) = with_tab(engine);
            assert_eq!(
                browser.submit_address(&mut fake, &input(typed)),
                Ok(()),
                "{typed}"
            );
            assert_eq!(fake.calls, vec![], "{typed}");
            assert_eq!(browser.address_bar().notice, Some(notice), "{typed}");
        }
    }

    #[test]
    fn notice_cleared_by_success_and_tab_changes() {
        let refuse = |b: &mut Browser, f: &mut FakePageEngine| {
            b.submit_address(f, &input("")).unwrap();
            assert_eq!(b.address_bar().notice, Some(AddressNotice::Empty));
        };
        let (mut browser, mut fake, first) = with_tab(None);
        refuse(&mut browser, &mut fake);
        browser
            .submit_address(&mut fake, &input("example.com"))
            .unwrap();
        assert_eq!(browser.address_bar().notice, None);

        refuse(&mut browser, &mut fake);
        let second = browser.open_blank(&mut fake).unwrap();
        assert_eq!(browser.address_bar().notice, None);
        refuse(&mut browser, &mut fake);
        browser.activate(&mut fake, second).unwrap();
        assert_eq!(
            browser.address_bar().notice,
            Some(AddressNotice::Empty),
            "déjà actif"
        );
        browser.activate(&mut fake, first).unwrap();
        assert_eq!(browser.address_bar().notice, None);

        refuse(&mut browser, &mut fake);
        browser.close_tab(&mut fake, first).unwrap();
        assert_eq!(browser.address_bar().notice, None);

        let third = browser.open_blank(&mut fake).unwrap();
        refuse(&mut browser, &mut fake);
        let kind = PageEventKind::ViewClosed;
        browser
            .on_page_event(&mut fake, PageEvent { tab: third, kind })
            .unwrap();
        assert_eq!(browser.address_bar().notice, None);
    }

    #[test]
    fn url_changed_keeps_notice() {
        let (mut browser, mut fake, tab) = with_tab(None);
        browser.submit_address(&mut fake, &input("")).unwrap();
        url_changed(&mut browser, &mut fake, tab, "https://example.com/");
        assert_eq!(browser.address_bar().notice, Some(AddressNotice::Empty));
    }

    #[test]
    fn url_changed_keeps_malformed_notice_on_loaded_tab() {
        let (mut browser, mut fake, tab) = with_tab(None);
        url_changed(&mut browser, &mut fake, tab, "https://example.com/");
        assert!(browser.address_bar().text.is_some());
        browser
            .submit_address(&mut fake, &input("https://"))
            .unwrap();
        url_changed(&mut browser, &mut fake, tab, "https://example.com/next");
        assert_eq!(browser.address_bar().notice, Some(AddressNotice::Malformed));
    }

    #[test]
    fn closing_inactive_tab_keeps_notice() {
        let (mut browser, mut fake, first) = with_tab(None);
        browser.open_blank(&mut fake).unwrap();
        browser.submit_address(&mut fake, &input("")).unwrap();
        browser.close_tab(&mut fake, first).unwrap();
        assert_eq!(browser.address_bar().notice, Some(AddressNotice::Empty));
    }

    #[test]
    fn engine_failure_keeps_notice_and_tabs() {
        let (mut browser, mut fake, _) = with_tab(None);
        browser.submit_address(&mut fake, &input("")).unwrap();
        let before = browser.tab_bar();
        fake.fail_next("boom");
        let result = browser.submit_address(&mut fake, &input("example.com"));
        assert!(matches!(result, Err(BrowseError::Engine(_))));
        assert_eq!(browser.address_bar().notice, Some(AddressNotice::Empty));
        assert_eq!(browser.tab_bar(), before);
    }

    #[test]
    fn engine_failure_without_tab_keeps_notice() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        browser.submit_address(&mut fake, &input("")).unwrap();
        fake.fail_call(2, "boom");
        assert!(
            browser
                .submit_address(&mut fake, &input("example.com"))
                .is_err()
        );
        assert_eq!(browser.address_bar().notice, Some(AddressNotice::Empty));
        assert_eq!(browser.tab_bar(), []);
    }

    #[test]
    fn bar_shows_active_url_in_safe_form() {
        let (mut browser, mut fake, tab) = with_tab(None);
        assert_eq!(browser.address_bar().text, None);
        url_changed(
            &mut browser,
            &mut fake,
            tab,
            "https://аpple.com/a\u{202E}<b>",
        );
        let bar = browser.address_bar();
        assert_eq!(
            bar.text.as_ref().map(AddressText::as_str),
            Some("https://xn--pple-43d.com/a%E2%80%AE%3Cb%3E")
        );
        assert!(bar.text.is_some_and(|t| !t.is_truncated()));
    }

    #[test]
    fn bar_truncates_long_url() {
        let (mut browser, mut fake, tab) = with_tab(None);
        let long = format!("https://example.com/{}", "a".repeat(20_000));
        url_changed(&mut browser, &mut fake, tab, &long);
        let bar = browser.address_bar();
        let text = bar.text.unwrap();
        assert_eq!(text.as_str().len(), 8195);
        assert!(text.as_str().ends_with('…'));
        assert!(text.is_truncated());
    }

    #[test]
    fn truncation_respects_char_boundary() {
        let raw = format!("{}é", "a".repeat(AddressInput::MAX_LEN - 1));
        let text = AddressText::from_url(&raw, AddressInput::MAX_LEN);
        assert!(text.is_truncated());
        assert_eq!(
            text.as_str().len(),
            AddressInput::MAX_LEN - 1 + '…'.len_utf8()
        );
        let exact = "a".repeat(AddressInput::MAX_LEN);
        assert!(!AddressText::from_url(&exact, AddressInput::MAX_LEN).is_truncated());
    }

    #[test]
    fn go_command_submits() {
        let (mut browser, mut fake, tab) = with_tab(None);
        browser
            .handle(&mut fake, UiCommand::Go(input("example.com")))
            .unwrap();
        assert_eq!(
            fake.calls,
            vec![EngineCall::Load(tab, url("https://example.com/"))]
        );
    }

    #[test]
    fn input_too_long_sets_notice_then_success_clears() {
        let (mut browser, mut fake, _) = with_tab(None);
        browser.input_too_long();
        assert_eq!(fake.calls, vec![]);
        assert_eq!(
            browser.address_bar().notice,
            Some(AddressNotice::InputTooLong)
        );
        browser
            .submit_address(&mut fake, &input("example.com"))
            .unwrap();
        assert_eq!(browser.address_bar().notice, None);
    }
}
