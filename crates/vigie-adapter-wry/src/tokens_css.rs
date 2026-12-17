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
    use crate::chrome::CHROME_HTML;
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

    /// Declarations `(property, value)` inside every `<style …>` element of `html`.
    fn style_declarations(html: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for element in html.split("<style").skip(1) {
            // Skip the tag's attributes, if any.
            let body = element.split_once('>').map_or("", |(_, b)| b);
            let body = body.split("</style>").next().unwrap_or_default();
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

    /// Closed keyword list, built from the declarations of `chrome.html`. No colour name.
    const KEYWORDS: &[&str] = &[
        "none",
        "auto",
        "solid",
        "bold",
        "normal",
        "inherit",
        "transparent",
        "currentcolor",
        "sans-serif",
        "flex",
        "column",
        "border-box",
        "pointer",
        "vertical",
        "block",
        "center",
        "ellipsis",
        "flex-end",
        "flex-start",
        "hidden",
        "left",
        "not-allowed",
        "nowrap",
        "pre-wrap",
        "stretch",
        "wrap",
        "anywhere",
    ];

    fn is_number(t: &str) -> bool {
        !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.')
    }

    /// `0`, a unitless number, `N%`, `Nvh`.
    fn is_plain_amount(t: &str) -> bool {
        is_number(
            t.strip_suffix("vh")
                .or_else(|| t.strip_suffix('%'))
                .unwrap_or(t),
        )
    }

    fn words(value: &str) -> impl Iterator<Item = &str> {
        value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
    }

    /// Whether `value` is made only of what ADR-0015 §4 allows.
    fn value_allowed(value: &str) -> bool {
        let lower = value.to_ascii_lowercase();
        // `var(--name)` is always fine; a name never holds a literal.
        let mut rest = String::new();
        let mut tail = lower.as_str();
        while let Some((head, after)) = tail.split_once("var(--") {
            rest.push_str(head);
            rest.push(' ');
            match after.split_once(')') {
                Some((name, more))
                    if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') =>
                {
                    tail = more;
                }
                _ => return false,
            }
        }
        rest.push_str(tail);
        // `calc()` operands: numbers, `%`, operators. Nothing else (no keyword, no unit).
        while let Some((head, after)) = rest.split_once("calc(") {
            let Some((inner, more)) = after.split_once(')') else {
                return false;
            };
            let ok = words(inner).all(|t| matches!(t, "+" | "-" | "*" | "/") || is_plain_amount(t))
                && !inner.contains("vh");
            if !ok {
                return false;
            }
            rest = format!("{head} {more}");
        }
        words(&rest).all(|t| t == "!important" || is_plain_amount(t) || KEYWORDS.contains(&t))
    }

    /// Declarations whose value is not on the allow-list; `font` only accepts `inherit`.
    fn literal_declarations(html: &str) -> Vec<String> {
        style_declarations(html)
            .into_iter()
            .filter(|(p, v)| {
                if p == "font" {
                    v != "inherit"
                } else {
                    !value_allowed(v)
                }
            })
            .map(|(p, v)| format!("{p}: {v}"))
            .collect()
    }

    /// Inline and script styles in the raw asset: `style=` anywhere, script style writes.
    fn style_escapes(html: &str) -> Vec<&'static str> {
        let (_, script) = html.split_once("<script").unwrap_or((html, ""));
        let mut found = Vec::new();
        if html.contains("style=") {
            found.push("style=");
        }
        for needle in [".style.", "setAttribute(\"style\"", "cssText"] {
            if script.contains(needle) {
                found.push(needle);
            }
        }
        found
    }

    #[test]
    fn scanner_flags_literals() {
        for css in [
            "color: #222",
            "color: #FFF",
            "padding: 4px",
            "padding: 4px !important",
            "width: calc(100% - 8px)",
            "width: calc(100% - auto)",
            "margin: 1.2em",
            "margin: 1rem",
            "color: rgba(0,0,0,.5)",
            "color: red",
            "color: Red",
            "color: oklch(0.5 0.1 20)",
            "color: hwb(0 0% 0%)",
            "color: color-mix(in srgb, red, blue)",
            "margin: 12pt",
            "width: 2ch",
            "transition: opacity 150ms",
            "font: 12px a",
            "font: bold sans-serif",
        ] {
            let html = format!("<style>p {{ {css} }}</style>");
            assert_eq!(literal_declarations(&html), vec![css.to_owned()], "{css}");
        }
    }

    #[test]
    fn scanner_flags_literals_in_a_style_tag_with_attributes() {
        let html = "<style media=\"all\">p { color: red }</style>";
        assert_eq!(literal_declarations(html), vec!["color: red".to_owned()]);
    }

    #[test]
    fn scanner_flags_style_escapes() {
        assert_eq!(style_escapes("<p style=\"color:red\"></p>"), vec!["style="]);
        assert_eq!(
            style_escapes("<p></p><script>el.style.color='red'</script>"),
            vec![".style."]
        );
        assert_eq!(
            style_escapes("<script>el.setAttribute(\"style\", x)</script>"),
            vec!["setAttribute(\"style\""]
        );
        assert_eq!(
            style_escapes("<p></p><script>x</script><div style=\"color:red\"></div>"),
            vec!["style="]
        );
        assert_eq!(
            style_escapes("<script>el.cssText = x</script>"),
            vec!["cssText"]
        );
        assert_eq!(
            style_escapes("<p></p><script>el.className = x</script>"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn scanner_ignores_selectors_scripts_and_tokens() {
        let html = "<style>/* #222 */ #address, #add, #ai-head { color: var(--text); flex: 1; opacity: 0.6; height: 100vh; width: 100%; margin: 0; font: inherit; border: var(--w) solid var(--b) !important; padding: calc(100% - 2 * var(--space-2)) }</style>\n<script>// #802 4px\nconst a = { color: '#222' };</script>";
        assert_eq!(literal_declarations(html), Vec::<String>::new());
    }

    #[test]
    fn chrome_style_has_no_literals() {
        assert!(
            style_declarations(CHROME_HTML).len() > 50,
            "scanner saw too few declarations"
        );
        assert_eq!(literal_declarations(CHROME_HTML), Vec::<String>::new());
    }

    #[test]
    fn chrome_has_no_inline_or_script_styles() {
        assert_eq!(style_escapes(CHROME_HTML), Vec::<&str>::new());
    }

    #[test]
    fn every_var_in_chrome_is_a_token() {
        let known: Vec<&str> = TOKENS.entries().iter().map(|(n, _)| *n).collect();
        let mut used = 0;
        for part in CHROME_HTML.split("var(--").skip(1) {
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
