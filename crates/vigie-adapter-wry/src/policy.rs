//! Décisions pures de l'adaptateur, testables sans display.

use vigie_app::ports::PageEventKind;
use vigie_domain::{PageTitle, WebUrl};
use webkit2gtk::LoadEvent;
use wry::NewWindowResponse;

/// The only non-web URI the engine reports for the interface view's initial load.
pub(crate) const BLANK_URI: &str = "about:blank";

/// `http(s)` et exactement `about:blank` ; tout le reste est refusé.
pub(crate) fn navigation_allowed(url: &str) -> bool {
    // `Url::parse` retire blancs en bord, tab/CR/LF et contrôles C0 : on refuse tout ce qui n'est pas net.
    url == BLANK_URI
        || (url == url.trim() && !url.chars().any(char::is_control) && WebUrl::parse(url).is_ok())
}

pub(crate) fn page_url(raw: &str) -> Option<WebUrl> {
    WebUrl::parse(raw).ok()
}

pub(crate) fn page_title(raw: &str) -> Option<PageTitle> {
    PageTitle::parse(raw).ok()
}

/// A raw title becomes `TitleChanged`, or `TitleCleared` when nothing is left once cleaned.
pub(crate) fn title_event(raw: Option<&str>) -> PageEventKind {
    match raw.and_then(page_title) {
        Some(title) => PageEventKind::TitleChanged(title),
        None => PageEventKind::TitleCleared,
    }
}

/// `Redirected` et `Committed` ne produisent rien : l'URL vient de `webview.uri()`.
pub(crate) fn load_event(e: LoadEvent) -> Option<PageEventKind> {
    if e == LoadEvent::Started {
        Some(PageEventKind::LoadStarted)
    } else if e == LoadEvent::Finished {
        Some(PageEventKind::LoadFinished)
    } else {
        // `LoadEvent` est `#[non_exhaustive]` et `wildcard_enum_match_arm` est interdit.
        None
    }
}

/// Toute nouvelle fenêtre est refusée ; l'URL demandée est seulement signalée.
pub(crate) fn new_window(url: &str) -> (NewWindowResponse, PageEventKind) {
    (
        NewWindowResponse::Deny,
        PageEventKind::NewWindowRequested(page_url(url)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_event_table() {
        assert_eq!(title_event(None), PageEventKind::TitleCleared);
        assert_eq!(title_event(Some("")), PageEventKind::TitleCleared);
        assert_eq!(
            title_event(Some("\u{0}\u{202e}  ")),
            PageEventKind::TitleCleared
        );
        assert_eq!(
            title_event(Some("a")),
            PageEventKind::TitleChanged(PageTitle::parse("a").unwrap())
        );
    }

    #[test]
    fn navigation_table() {
        let cases = [
            ("https://a.test/", true),
            ("http://a.test/", true),
            ("about:blank", true),
            ("about:config", false),
            ("file:///etc/passwd", false),
            ("data:text/html,x", false),
            ("javascript:alert(1)", false),
            ("blob:https://a.test/x", false),
            ("vigie://ui", false),
            ("", false),
            (" https://a.test/", false),
            ("https://a.test/\n", false),
            ("ht\ttps://a.test/", false),
            ("https://a.test/\0", false),
            ("https://a.\nte\rst/", false),
            ("\u{1}https://a.test/", false),
        ];
        for (url, expected) in cases {
            assert_eq!(navigation_allowed(url), expected, "{url:?}");
        }
    }

    #[test]
    fn new_window_always_denies() {
        let long = format!("https://a.test/{}", "a".repeat(10_000));
        let inputs = [
            "https://a.test/",
            "javascript:x",
            "about:blank",
            "file:///x",
            "",
            "\u{0}\u{202e}",
            long.as_str(),
        ];
        for input in inputs {
            let (resp, _) = new_window(input);
            assert!(matches!(resp, NewWindowResponse::Deny), "{input:?}");
        }
    }

    #[test]
    fn new_window_reports_url() {
        let (_, ev) = new_window("https://a.test/");
        assert!(matches!(ev, PageEventKind::NewWindowRequested(Some(_))));
        let (_, blocked) = new_window("javascript:x");
        assert_eq!(blocked, PageEventKind::NewWindowRequested(None));
    }

    #[test]
    fn page_url_rejects_blank_and_foreign() {
        assert!(page_url("about:blank").is_none());
        assert!(page_url("data:text/html,x").is_none());
        assert!(page_url("https://a.test/").is_some());
    }

    #[test]
    fn page_title_cleans_and_rejects_empty() {
        assert!(page_title("").is_none());
        assert!(page_title("\u{0}\u{202e}  ").is_none());
        let long = "é".repeat(10_000);
        assert!(page_title(&long).is_some());
        assert_eq!(
            page_title("a\nb").map(|t| t.as_str().to_owned()),
            Some("a b".to_owned())
        );
    }

    #[test]
    fn load_events() {
        assert_eq!(
            load_event(LoadEvent::Started),
            Some(PageEventKind::LoadStarted)
        );
        assert_eq!(
            load_event(LoadEvent::Finished),
            Some(PageEventKind::LoadFinished)
        );
        assert_eq!(load_event(LoadEvent::Redirected), None);
        assert_eq!(load_event(LoadEvent::Committed), None);
        assert_eq!(load_event(LoadEvent::__Unknown(99)), None);
    }
}
