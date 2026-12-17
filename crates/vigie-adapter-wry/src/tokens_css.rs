//! Design tokens rendered as CSS custom properties (ADR-0015 §1).

use vigie_app::design::Tokens;

/// The placeholder in `assets/chrome.html` that [`chrome_document`](crate::chrome) replaces.
pub(crate) const MARKER: &str = "/* vigie:tokens */";

/// `:root{--name:value;…}`, one declaration per token, in `Tokens::entries` order.
pub(crate) fn root_block(tokens: &Tokens) -> String {
    let declarations = tokens
        .entries()
        .iter()
        .map(|(name, value)| format!("--{name}:{value};"))
        .collect::<Vec<_>>()
        .concat();
    format!(":root{{{declarations}}}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::design::{Px, Rgb, TOKENS};

    #[test]
    fn renders_each_token_with_its_display_value() {
        let tokens = Tokens {
            text: Rgb::new(0x22, 0x22, 0x22),
            sidebar_width: Px::new(300),
            ..TOKENS
        };
        let css = root_block(&tokens);
        assert!(css.starts_with(":root{"));
        assert!(css.ends_with('}'));
        assert!(css.contains("--text:#222222;"), "{css}");
        assert!(css.contains("--sidebar-width:300px;"), "{css}");
        assert!(css.contains("--duration-fade:150ms;"), "{css}");
    }

    #[test]
    fn every_name_appears_exactly_once_in_order() {
        let css = root_block(&TOKENS);
        let mut from = 0;
        for (name, _) in TOKENS.entries() {
            let needle = format!("--{name}:");
            assert_eq!(css.matches(&needle).count(), 1, "{name}");
            let at = css.get(from..).and_then(|t| t.find(&needle));
            assert!(at.is_some(), "{name} out of order");
            from += at.unwrap_or_default() + needle.len();
        }
    }

    #[test]
    fn values_cannot_break_out_of_the_style_element() {
        let css = root_block(&TOKENS);
        assert_eq!(css.matches(';').count(), TOKENS.entries().len());
        for (_, value) in TOKENS.entries() {
            let v = value.to_string();
            for bad in [";", "}", "<", "*/"] {
                assert!(!v.contains(bad), "{v}");
            }
        }
    }
}
