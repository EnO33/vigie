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

    /// Declarations `(property, value)` inside every `<style>` element of `html`.
    fn style_declarations(html: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for element in html.split("<style>").skip(1) {
            let body = element.split("</style>").next().unwrap_or_default();
            let mut segments = body.split("/*");
            let mut css = segments.next().unwrap_or_default().to_owned();
            for segment in segments {
                css.push_str(segment.split_once("*/").map_or("", |(_, after)| after));
            }
            // Declarations sit between `{` and `}`; selectors precede a `{`.
            for block in css.split('}') {
                let decls = block.rsplit_once('{').map_or(block, |(_, d)| d);
                for d in decls.split(';') {
                    if let Some((p, v)) = d.split_once(':') {
                        out.push((p.trim().to_owned(), v.trim().to_owned()));
                    }
                }
            }
        }
        out
    }

    fn has_unit(value: &str) -> bool {
        value
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
            .any(|t| {
                let unit = t.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                unit.len() < t.len() && ["px", "em", "rem"].contains(&unit)
            })
    }

    /// Declarations that carry a literal instead of a `var(--…)` token.
    fn literal_declarations(html: &str) -> Vec<String> {
        style_declarations(html)
            .into_iter()
            .filter(|(p, v)| {
                let l = v.to_ascii_lowercase();
                let hex = l.split('#').skip(1).any(|t| {
                    let n = t.chars().take_while(char::is_ascii_hexdigit).count();
                    matches!(n, 3 | 4 | 6 | 8)
                });
                p == "font"
                    || hex
                    || ["rgb(", "rgba(", "hsl(", "hsla("]
                        .iter()
                        .any(|f| l.contains(f))
                    || has_unit(&l)
            })
            .map(|(p, v)| format!("{p}: {v}"))
            .collect()
    }

    #[test]
    fn scanner_flags_literals() {
        for (css, bad) in [
            ("color: #222", "color: #222"),
            ("color: #FFF", "color: #FFF"),
            ("padding: 4px", "padding: 4px"),
            ("a: 1; b: 4px", "b: 4px"),
            ("padding: 4px !important", "padding: 4px !important"),
            ("width: calc(100% - 8px)", "width: calc(100% - 8px)"),
            ("margin: 1.2em", "margin: 1.2em"),
            ("color: rgba(0,0,0,.5)", "color: rgba(0,0,0,.5)"),
            ("font: inherit", "font: inherit"),
        ] {
            let html = format!("<style>p {{ {css} }}</style>");
            assert_eq!(literal_declarations(&html), vec![bad.to_owned()], "{css}");
        }
    }

    #[test]
    fn scanner_ignores_selectors_scripts_and_tokens() {
        let html = "<style>/* #222 */ #address, #add, #ai-head { color: var(--text); flex: 1; opacity: 0.6; height: 100vh; width: 100%; margin: 0; padding: calc(100% - 2 * var(--space-2)) }</style>\n<script>// #802 4px\nconst a = { color: '#222' };</script>";
        assert_eq!(literal_declarations(html), Vec::<String>::new());
    }

    const CHROME: &str = include_str!("../assets/chrome.html");

    #[test]
    fn chrome_style_has_no_literals() {
        assert_eq!(literal_declarations(CHROME), Vec::<String>::new());
    }

    #[test]
    fn every_var_in_chrome_is_a_token() {
        let known: Vec<&str> = TOKENS.entries().iter().map(|(n, _)| *n).collect();
        let mut used = 0;
        for part in CHROME.split("var(--").skip(1) {
            let name: String = part
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            assert!(known.contains(&name.as_str()), "undefined token {name}");
            used += 1;
        }
        assert!(used > 0);
    }
}
