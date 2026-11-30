//! Codec du protocole interface ↔ cœur (ADR-0006 §2, §3).
//!
//! Tout message venant de l'interface est hostile tant qu'il n'est pas décodé.

use serde::{Deserialize, Serialize};
use vigie_app::address_bar::{AddressBar, AddressNotice, AddressText};
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::UiCommand;
use vigie_domain::{AddressInput, AddressInputError, TabId};

/// Taille maximale, en octets, d'un message de l'interface : une saisie de
/// [`AddressInput::MAX_LEN`] octets, tous échappés en `\u00XX`, tient dans la borne.
pub const MAX_MESSAGE_LEN: usize = 65_536;

/// Échec de décodage ou d'encodage ; ne contient jamais le message brut.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UiMessageError {
    /// Message plus long que [`MAX_MESSAGE_LEN`].
    #[error("message de {len} octets, maximum {MAX_MESSAGE_LEN}")]
    TooLong {
        /// Longueur reçue, en octets.
        len: usize,
    },
    /// Message qui n'est pas du JSON de la forme attendue.
    #[error("message mal formé")]
    Malformed,
    /// Commande inconnue.
    #[error("commande inconnue")]
    Unknown,
    /// Saisie de la barre d'URL plus longue que [`AddressInput::MAX_LEN`].
    #[error("saisie trop longue")]
    InputTooLong,
    /// Échec de sérialisation du rendu.
    #[error("échec d'encodage du rendu")]
    Encode,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum WireCommand {
    Activate {
        tab: u64,
    },
    Close {
        tab: u64,
    },
    Reload {
        tab: u64,
    },
    NewTab {},
    Go {
        text: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireNotice {
    Empty,
    ForbiddenScheme,
    Malformed,
    NoSearchEngine,
    InputTooLong,
}

impl From<AddressNotice> for WireNotice {
    fn from(notice: AddressNotice) -> Self {
        match notice {
            AddressNotice::Empty => Self::Empty,
            AddressNotice::ForbiddenScheme => Self::ForbiddenScheme,
            AddressNotice::Malformed => Self::Malformed,
            AddressNotice::NoSearchEngine => Self::NoSearchEngine,
            AddressNotice::InputTooLong => Self::InputTooLong,
        }
    }
}

#[derive(Serialize)]
struct WireRender<'a> {
    tabs: Vec<WireRow<'a>>,
    address: Option<&'a str>,
    truncated: bool,
    notice: Option<WireNotice>,
}

#[derive(Serialize)]
struct WireRow<'a> {
    id: u64,
    label: &'a str,
    active: bool,
    lost: bool,
}

/// Décode un message de l'interface.
///
/// # Errors
///
/// [`UiMessageError::TooLong`] avant toute analyse si `raw` dépasse [`MAX_MESSAGE_LEN`] ;
/// [`UiMessageError::InputTooLong`] pour une saisie `go` au-delà de [`AddressInput::MAX_LEN`] ;
/// [`UiMessageError::Unknown`] pour une commande inconnue ;
/// [`UiMessageError::Malformed`] pour tout le reste.
pub fn decode(raw: &str) -> Result<UiCommand, UiMessageError> {
    if raw.len() > MAX_MESSAGE_LEN {
        return Err(UiMessageError::TooLong { len: raw.len() });
    }
    let wire: WireCommand = serde_json::from_str(raw).map_err(|_| UiMessageError::Malformed)?;
    match wire {
        WireCommand::Activate { tab } => Ok(UiCommand::Activate(TabId::from_raw(tab))),
        WireCommand::Close { tab } => Ok(UiCommand::Close(TabId::from_raw(tab))),
        WireCommand::Reload { tab } => Ok(UiCommand::Reload(TabId::from_raw(tab))),
        WireCommand::NewTab {} => Ok(UiCommand::NewTab),
        WireCommand::Go { text } => match AddressInput::new(&text) {
            Ok(input) => Ok(UiCommand::Go(input)),
            Err(AddressInputError::TooLong { .. }) => Err(UiMessageError::InputTooLong),
        },
        WireCommand::Unknown => Err(UiMessageError::Unknown),
    }
}

/// Produit l'appel JavaScript `vigie.render(<json>);` ; le JSON vient de `serde_json`.
///
/// # Errors
///
/// [`UiMessageError::Encode`] si la sérialisation échoue.
pub fn encode_render(rows: &[TabRow], bar: &AddressBar) -> Result<String, UiMessageError> {
    let wire = WireRender {
        tabs: rows
            .iter()
            .map(|row| WireRow {
                id: row.id.get(),
                label: row.label.as_str(),
                active: row.active,
                lost: row.renderer_lost,
            })
            .collect(),
        address: bar.text.as_ref().map(AddressText::as_str),
        truncated: bar.truncated,
        notice: bar.notice.map(WireNotice::from),
    };
    let json = serde_json::to_string(&wire).map_err(|_| UiMessageError::Encode)?;
    Ok(format!("vigie.render({json});"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::address_bar::AddressNotice;
    use vigie_app::browse::Browser;
    use vigie_app::ports::{
        HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind,
    };
    use vigie_app::tab_bar::TabLabel;
    use vigie_domain::{AddressInput, PageTitle, TabStrip, WebUrl};

    fn id(n: u64) -> TabId {
        TabId::from_raw(n)
    }

    #[test]
    fn valid_messages_decode() {
        let cases = [
            (r#"{"cmd":"activate","tab":3}"#, UiCommand::Activate(id(3))),
            (r#"{"cmd":"close","tab":4}"#, UiCommand::Close(id(4))),
            (r#"{"cmd":"reload","tab":5}"#, UiCommand::Reload(id(5))),
            (r#"{"cmd":"new_tab"}"#, UiCommand::NewTab),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Ok(expected), "{raw}");
        }
    }

    #[test]
    fn malformed_messages_are_rejected() {
        let cases = [
            "",
            "{",
            "null",
            "[]",
            r#"{"cmd":"activate"}"#,
            r#"{"cmd":"activate","tab":-1}"#,
            r#"{"cmd":"activate","tab":"3"}"#,
            r#"{"cmd":"activate","tab":1e3}"#,
        ];
        for raw in cases {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn unknown_commands_are_rejected() {
        let cases = [
            (r#"{"cmd":"eval","js":"alert(1)"}"#, UiMessageError::Unknown),
            (r#"{"cmd":"NEW_TAB"}"#, UiMessageError::Unknown),
            (
                r#"{"cmd":"activate","tab":3,"x":1}"#,
                UiMessageError::Malformed,
            ),
            (r#"{"cmd":"new_tab","x":1}"#, UiMessageError::Malformed),
            (
                r#"{"cmd":"new_tab","js":"alert(1)"}"#,
                UiMessageError::Malformed,
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Err(expected), "{raw}");
        }
    }

    #[test]
    fn too_long_is_rejected_before_parsing() {
        let padded = format!(r#"{{"cmd":"new_tab"{}}}"#, " ".repeat(MAX_MESSAGE_LEN));
        assert_eq!(
            decode(&padded),
            Err(UiMessageError::TooLong { len: padded.len() })
        );
        let at_limit = format!(r#"{{"cmd":"new_tab"{}}}"#, " ".repeat(MAX_MESSAGE_LEN - 17));
        assert_eq!(at_limit.len(), MAX_MESSAGE_LEN);
        assert_eq!(decode(&at_limit), Ok(UiCommand::NewTab));
        let deep = "[".repeat(1 << 20);
        assert_eq!(decode(&deep), Err(UiMessageError::TooLong { len: 1 << 20 }));
    }

    #[test]
    fn errors_never_echo_input() {
        let secret = "SECRET-INPUT";
        let errors = [
            decode(&format!("{{{secret}")),
            decode(&format!(r#"{{"cmd":"{secret}"}}"#)),
            decode(&secret.repeat(100)),
        ];
        for err in errors {
            let shown = err.map(|_| ()).unwrap_err().to_string();
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    fn go(text: &str) -> String {
        format!(
            r#"{{"cmd":"go","text":{}}}"#,
            serde_json::to_string(text).unwrap()
        )
    }

    #[test]
    fn go_decodes() {
        let expected = UiCommand::Go(AddressInput::new("example.com").unwrap());
        assert_eq!(decode(r#"{"cmd":"go","text":"example.com"}"#), Ok(expected));
        assert!(matches!(decode(&go("")), Ok(UiCommand::Go(_))));
    }

    #[test]
    fn go_malformed() {
        for raw in [
            r#"{"cmd":"go"}"#,
            r#"{"cmd":"go","text":3}"#,
            r#"{"cmd":"go","text":null}"#,
            r#"{"cmd":"go","text":"a","x":1}"#,
        ] {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn go_length_limits() {
        assert_eq!(
            decode(&go(&"a".repeat(8193))),
            Err(UiMessageError::InputTooLong)
        );
        let escaped = go(&"\u{1}".repeat(8192));
        assert!(escaped.len() > 49_000 && escaped.len() <= MAX_MESSAGE_LEN);
        assert!(matches!(decode(&escaped), Ok(UiCommand::Go(_))));
    }

    #[test]
    fn go_errors_never_echo_input() {
        let long = format!("SECRET{}", "a".repeat(8200));
        for raw in [
            go(&long),
            r#"{"cmd":"go","text":SECRET}"#.to_owned(),
            r#"{"cmd":"go","text":"a","SECRET":1}"#.to_owned(),
        ] {
            let shown = decode(&raw).map(|_| ()).unwrap_err().to_string();
            assert!(!shown.contains("SECRET"), "{shown}");
        }
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedRender {
        tabs: Vec<OwnedRow>,
        address: Option<String>,
        truncated: bool,
        notice: Option<String>,
    }

    fn render_back(rows: &[TabRow], bar: &AddressBar) -> OwnedRender {
        let out = encode_render(rows, bar).unwrap();
        let json = out
            .strip_prefix("vigie.render(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        serde_json::from_str(json).unwrap()
    }

    struct Fake;

    impl PageEngine for Fake {
        fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn load(&mut self, _: TabId, _: &WebUrl) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn set_page_area(&mut self, _: PageArea) -> Result<(), PageEngineError> {
            Ok(())
        }
    }

    /// Barre réelle d'un onglet dont l'URL est `url` (`AddressText` n'a pas de constructeur public).
    fn bar_at(url: &str) -> AddressBar {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let tab = browser.open_blank(&mut engine).unwrap();
        let kind = PageEventKind::UrlChanged(WebUrl::parse(url).unwrap());
        browser
            .on_page_event(&mut engine, PageEvent { tab, kind })
            .unwrap();
        browser.address_bar()
    }

    fn bar(notice: Option<AddressNotice>) -> AddressBar {
        AddressBar {
            text: None,
            truncated: false,
            notice,
        }
    }

    #[test]
    fn address_bar_round_trips() {
        let mut with = bar_at("https://a.test/?q=%22%3C/script%3E");
        with.notice = Some(AddressNotice::Malformed);
        let full = render_back(&[], &with);
        assert_eq!(
            full.address.as_deref(),
            Some("https://a.test/?q=%22%3C/script%3E")
        );
        assert!(!full.truncated);
        assert_eq!(full.notice.as_deref(), Some("malformed"));
        let none = render_back(&[], &bar(None));
        assert_eq!(
            (none.address, none.truncated, none.notice),
            (None, false, None)
        );
    }

    #[test]
    fn truncated_flag_is_rendered() {
        let long = format!("https://a.test/{}", "a".repeat(AddressInput::MAX_LEN));
        let bar = bar_at(&long);
        assert!(bar.truncated);
        let back = render_back(&[], &bar);
        assert!(back.truncated);
        assert!(back.address.is_some_and(|a| a.ends_with('…')));
    }

    #[test]
    fn notice_codes_are_closed() {
        let cases = [
            (AddressNotice::Empty, "empty"),
            (AddressNotice::ForbiddenScheme, "forbidden_scheme"),
            (AddressNotice::Malformed, "malformed"),
            (AddressNotice::NoSearchEngine, "no_search_engine"),
            (AddressNotice::InputTooLong, "input_too_long"),
        ];
        for (notice, code) in cases {
            let back = render_back(&[], &bar(Some(notice)));
            assert_eq!(back.notice.as_deref(), Some(code));
        }
    }

    fn row(label: &str, active: bool, lost: bool) -> TabRow {
        let mut strip = TabStrip::new();
        let tab_id = strip.open_blank().unwrap();
        strip
            .set_title(tab_id, PageTitle::parse(label).unwrap())
            .unwrap();
        TabRow {
            id: tab_id,
            label: TabLabel::from(strip.tabs().first().unwrap()),
            active,
            renderer_lost: lost,
        }
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedRow {
        id: u64,
        label: String,
        active: bool,
        lost: bool,
    }

    #[test]
    fn empty_list_renders_empty_array() {
        assert_eq!(
            encode_render(&[], &bar(None)).as_deref(),
            Ok(r#"vigie.render({"tabs":[],"address":null,"truncated":false,"notice":null});"#)
        );
    }

    #[test]
    fn render_maps_fields() {
        let out = encode_render(&[row("Hello", true, false)], &bar(None)).unwrap();
        let expected = format!(
            r#"vigie.render({{"tabs":[{{"id":{},"label":"Hello","active":true,"lost":false}}],"address":null,"truncated":false,"notice":null}});"#,
            id(0).get()
        );
        assert_eq!(out, expected);
    }

    #[test]
    fn hostile_label_round_trips() {
        let label = "</script><img src=x onerror=alert(1)>\"\\";
        let hostile = row(label, false, true);
        let tab_id = hostile.id.get();
        let back = render_back(&[hostile], &bar(None)).tabs;
        assert_eq!(
            back,
            [OwnedRow {
                id: tab_id,
                label: label.to_owned(),
                active: false,
                lost: true
            }]
        );
    }

    // `PageTitle` normalise U+2028/U+2029 en espace : un `TabLabel` n'en contient jamais.
    // On consigne donc le comportement brut de serde_json, pour #87 question 4.
    #[test]
    fn serde_json_does_not_escape_line_separators() {
        let json = serde_json::to_string("a\u{2028}b\u{2029}c").unwrap();
        assert_eq!(json, "\"a\u{2028}b\u{2029}c\"");
    }
}
