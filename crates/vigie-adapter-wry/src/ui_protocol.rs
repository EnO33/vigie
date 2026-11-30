//! Codec du protocole interface ↔ cœur (ADR-0006 §2, §3).
//!
//! Tout message venant de l'interface est hostile tant qu'il n'est pas décodé.

use serde::{Deserialize, Serialize};
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::UiCommand;
use vigie_domain::TabId;

/// Taille maximale, en octets, d'un message de l'interface.
pub const MAX_MESSAGE_LEN: usize = 256;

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
    #[serde(other)]
    Unknown,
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
        WireCommand::Unknown => Err(UiMessageError::Unknown),
    }
}

/// Produit l'appel JavaScript `vigie.render(<json>);` ; le JSON vient de `serde_json`.
///
/// # Errors
///
/// [`UiMessageError::Encode`] si la sérialisation échoue.
pub fn encode_render(rows: &[TabRow]) -> Result<String, UiMessageError> {
    let wire: Vec<WireRow<'_>> = rows
        .iter()
        .map(|row| WireRow {
            id: row.id.get(),
            label: row.label.as_str(),
            active: row.active,
            lost: row.renderer_lost,
        })
        .collect();
    let json = serde_json::to_string(&wire).map_err(|_| UiMessageError::Encode)?;
    Ok(format!("vigie.render({json});"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::tab_bar::TabLabel;
    use vigie_domain::{PageTitle, TabStrip};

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
        assert_eq!(encode_render(&[]).as_deref(), Ok("vigie.render([]);"));
    }

    #[test]
    fn render_maps_fields() {
        let out = encode_render(&[row("Hello", true, false)]).unwrap();
        let expected = format!(
            r#"vigie.render([{{"id":{},"label":"Hello","active":true,"lost":false}}]);"#,
            id(0).get()
        );
        assert_eq!(out, expected);
    }

    #[test]
    fn hostile_label_round_trips() {
        let label = "</script><img src=x onerror=alert(1)>\"\\";
        let hostile = row(label, false, true);
        let tab_id = hostile.id.get();
        let out = encode_render(&[hostile]).unwrap();
        let json = out
            .strip_prefix("vigie.render(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        let back: Vec<OwnedRow> = serde_json::from_str(json).unwrap();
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
