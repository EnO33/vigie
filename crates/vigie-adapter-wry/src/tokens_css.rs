//! Design tokens rendered as CSS custom properties (ADR-0015 §1).

use vigie_app::appearance::{Accent, Density, Theme};
use vigie_app::design::{TARGET_MIN, Tokens, spacing, tokens};

/// The placeholder in `assets/chrome.html` that [`chrome_document`](crate::chrome) replaces.
pub(crate) const MARKER: &str = "/* vigie:tokens */";

/// `:root{--name:value;…color-scheme:<scheme>;}`, one declaration per token, in `Tokens::entries`
/// order, with the `color-scheme` of those tokens (ADR-0016 amendment 4). Rendered with Light +
/// Blue, it is what the page shows before any class is set.
pub(crate) fn root_block(tokens: &Tokens) -> String {
    let declarations = declarations(tokens.entries());
    format!(
        ":root{{{declarations}color-scheme:{};}}",
        tokens.scheme.name()
    )
}

/// `--name:value;` for each pair, concatenated.
fn declarations<V: std::fmt::Display>(
    pairs: impl IntoIterator<Item = (&'static str, V)>,
) -> String {
    pairs
        .into_iter()
        .map(|(name, value)| format!("--{name}:{value};"))
        .collect::<Vec<_>>()
        .concat()
}

/// One `:root.theme-<t>` block per theme (`color-scheme` and the colours that do not depend on
/// the accent), then one `:root.theme-<t>.accent-<a>` block per theme × accent (`--accent`).
/// Names come from the closed enums, so nothing here can break out of the style element.
pub(crate) fn class_blocks() -> String {
    let themes = Theme::ALL.iter().map(|theme| {
        let t = tokens(*theme, Accent::Blue);
        let colours = declarations(t.theme_colours());
        format!(
            ":root.theme-{}{{color-scheme:{};{colours}}}",
            theme.name(),
            t.scheme.name()
        )
    });
    let accents = Theme::ALL.iter().flat_map(|theme| {
        Accent::ALL.iter().map(move |accent| {
            format!(
                ":root.theme-{}.accent-{}{{--accent:{};}}",
                theme.name(),
                accent.name(),
                tokens(*theme, *accent).accent
            )
        })
    });
    themes.chain(accents).collect()
}

/// `:root{--target-min:24px;}` then one `:root.density-<name>{--space-1..4}` per density of
/// `Density::ALL` but the default, from `spacing(<density>)`. The plain `:root` keeps the
/// Standard spacing; each block carries spacing only (ADR-0017 §5).
pub(crate) fn density_blocks() -> String {
    let blocks = Density::ALL
        .iter()
        .filter(|d| **d != Density::Standard)
        .fold(String::new(), |css, d| {
            let s = spacing(*d);
            let spaces = declarations([
                ("space-1", s.space_1),
                ("space-2", s.space_2),
                ("space-3", s.space_3),
                ("space-4", s.space_4),
            ]);
            css + &format!(":root.density-{}{{{spaces}}}", d.name())
        });
    format!(":root{{--target-min:{TARGET_MIN};}}{blocks}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::CHROME_HTML;
    use vigie_app::appearance::{Accent, Theme};
    use vigie_app::design::{
        ContrastPair, Px, Requirement, Rgb, TOKENS, TokenValue, contrast_pairs, text_requirement,
        tokens,
    };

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
    fn root_block_renders_the_scheme_of_its_tokens() {
        let css = root_block(&tokens(Theme::Dark, Accent::Blue));
        assert!(css.contains("color-scheme:dark;"), "{css}");
        assert!(!css.contains("color-scheme:light"), "{css}");
    }

    const TAGS: [&str; 4] = ["button", "input", "select", "textarea"];

    /// Every rule whose selector targets a form control (by tag, or by the id of one in the
    /// body) paints its background with `--control`, nothing else (ADR-0016 §2).
    #[test]
    fn controls_take_their_face_from_the_control_token() {
        let body = CHROME_HTML.split("</style>").last().unwrap_or_default();
        let ids: Vec<&str> = body
            .split('<')
            .filter(|t| TAGS.iter().any(|tag| t.starts_with(tag)))
            .filter_map(|t| t.split_once("id=\"")?.1.split('"').next())
            .collect();
        let classes = control_classes(CHROME_HTML);
        let targets = |selector: &str| selector_targets_control(selector, &ids, &classes);
        let rules = style_rules(CHROME_HTML);
        let mut faces = 0;
        for (selector, decls) in rules.iter().filter(|(s, _)| targets(s)) {
            // The pressed state (story #995) is the one declared exception to the control face.
            let face = if selector.starts_with("button:active") {
                "var(--user-turn)"
            } else {
                "var(--control)"
            };
            for (p, v) in decls.iter().filter(|(p, _)| p.starts_with("background")) {
                assert_eq!((p.as_str(), v.as_str()), ("background", face), "{selector}");
                faces += 1;
            }
        }
        assert!(faces >= 1, "no control rule sets a background");
        assert!(
            ids.contains(&"address") && ids.contains(&"ai-provider"),
            "{ids:?}"
        );
        assert!(targets("#ai-provider") && targets("button.tab") && !targets("#tabs li"));
    }

    /// Classes the script gives to controls: the lowercase (hyphens allowed) literals of the
    /// lines that build buttons (`button(..., "remove")`, `className = "entry"`).
    fn control_classes(html: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for line in html
            .lines()
            .filter(|l| l.contains("button(") || l.contains("entry.className"))
        {
            let mut parts = line.split('"');
            parts.next();
            found.extend(
                parts
                    .step_by(2)
                    .filter(|w| {
                        !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                    })
                    .map(str::to_owned),
            );
        }
        found
    }

    /// Whether the last compound of any comma-separated selector is a control tag, the id of a
    /// control, or a class a control carries.
    fn selector_targets_control(selector: &str, ids: &[&str], classes: &[String]) -> bool {
        selector.split(',').any(|s| {
            let last = s.split_whitespace().last().unwrap_or_default();
            let name = last.split([':', '.', '[']).next().unwrap_or_default();
            TAGS.contains(&name)
                || name.strip_prefix('#').is_some_and(|n| ids.contains(&n))
                || (name.is_empty()
                    && last
                        .strip_prefix('.')
                        .and_then(|c| c.split([':', '.', '[']).next())
                        .is_some_and(|c| classes.iter().any(|k| k == c)))
        })
    }

    #[test]
    fn class_only_selectors_of_control_classes_are_targets() {
        let classes = control_classes(CHROME_HTML);
        assert!(classes.iter().any(|c| c == "remove"), "{classes:?}");
        let hit = |s: &str| selector_targets_control(s, &[], &classes);
        assert!(hit(".remove") && hit("#keys-rows .remove:hover"));
        assert!(!hit(".text") && !hit("#ai-turns .user"));
    }

    #[test]
    fn dense_block_declares_only_the_four_space_properties() {
        let css = density_blocks();
        assert_eq!(
            css,
            ":root{--target-min:24px;}:root.density-dense{--space-1:1px;--space-2:2px;--space-3:4px;--space-4:6px;}"
        );
        let body = css
            .split_once(":root.density-dense{")
            .and_then(|(_, b)| b.strip_suffix('}'))
            .expect("dense block");
        let names: Vec<&str> = body
            .split(';')
            .filter(|d| !d.is_empty())
            .filter_map(|d| d.split_once(':').map(|(n, _)| n))
            .collect();
        assert_eq!(names, ["--space-1", "--space-2", "--space-3", "--space-4"]);
        assert_no_break_out(&css);
    }

    #[test]
    fn every_non_default_density_has_a_block() {
        let css = density_blocks();
        for d in Density::ALL.iter().filter(|d| **d != Density::Standard) {
            assert!(
                css.contains(&format!(":root.density-{}{{", d.name())),
                "no block for {}: {css}",
                d.name()
            );
        }
    }

    /// `button.tab` and `button.entry` set `min-width: 0` (they shrink inside the sidebar), which
    /// overrides the `--target-min` floor: the fixed sidebar must never be narrower than it.
    #[test]
    fn sidebar_is_not_narrower_than_the_target_floor() {
        assert!(TOKENS.sidebar_width >= TARGET_MIN);
    }

    #[test]
    fn default_tokens_render_the_pinned_block() {
        // Pre-#934 block with `--focus` renamed `--accent` and `--indicator-width` added.
        assert_eq!(
            root_block(&TOKENS),
            r#":root{--sidebar-bg:#f6f5f4;--surface:#ffffff;--text:#222222;--text-muted:#4a4a4a;--danger:#8a1c1c;--border:#6b6b6b;--accent:#0b57d0;--user-turn:#e8eefc;--control:#ffffff;--font-family:"Vigie Inter", var(--font-family-fallback);--font-family-fallback:sans-serif;--font-size-base:14px;--font-size-small:13px;--font-size-xsmall:12px;--font-weight-regular:400;--font-weight-bold:700;--status-line:1.2em;--prompt-min-height:4em;--space-1:2px;--space-2:4px;--space-3:6px;--space-4:8px;--border-width:1px;--focus-ring-width:2px;--focus-ring-offset:1px;--indicator-width:3px;--radius-control:4px;--sidebar-width:300px;--card-margin:12px;--elevation-flat:none;--duration-fade:150ms;--duration-slide:200ms;--easing-standard:ease-out;color-scheme:light;}"#
        );
    }

    /// The `{…}` bodies of the class blocks, with their selectors.
    fn blocks() -> Vec<(String, String)> {
        class_blocks()
            .split('}')
            .filter(|b| !b.is_empty())
            .map(|b| {
                let (sel, body) = b.split_once('{').expect("block");
                (sel.to_owned(), body.to_owned())
            })
            .collect()
    }

    #[test]
    fn four_theme_blocks_and_twenty_accent_blocks() {
        let blocks = blocks();
        assert_eq!(blocks.len(), 24);
        for theme in Theme::ALL {
            let sel = format!(":root.theme-{}", theme.name());
            let body = &blocks
                .iter()
                .find(|(s, _)| *s == sel)
                .expect("theme block")
                .1;
            let t = tokens(*theme, Accent::Blue);
            for (name, value) in t.entries() {
                let decl = format!("--{name}:{value};");
                let is_colour = matches!(value, TokenValue::Colour(_));
                let expected = usize::from(is_colour && name != "accent");
                assert_eq!(body.matches(&decl).count(), expected, "{sel} {name}");
            }
            assert_eq!(body.matches("--accent").count(), 0, "{sel}");
            assert_eq!(body.matches("color-scheme:").count(), 1, "{sel}");
            for accent in Accent::ALL {
                let accent_sel = format!(":root.theme-{}.accent-{}", theme.name(), accent.name());
                let accent_body = &blocks
                    .iter()
                    .find(|(s, _)| *s == accent_sel)
                    .expect("accent block")
                    .1;
                assert_eq!(
                    *accent_body,
                    format!("--accent:{};", tokens(*theme, *accent).accent)
                );
            }
        }
    }

    #[test]
    fn each_theme_block_declares_its_colour_scheme() {
        let blocks = blocks();
        for theme in Theme::ALL {
            let sel = format!(":root.theme-{}", theme.name());
            let body = &blocks
                .iter()
                .find(|(s, _)| *s == sel)
                .expect("theme block")
                .1;
            let scheme = tokens(*theme, Accent::Blue).scheme.name();
            assert!(
                body.starts_with(&format!("color-scheme:{scheme};")),
                "{sel}"
            );
        }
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
        let root = root_block(&TOKENS);
        assert_eq!(root.matches(';').count(), TOKENS.entries().len() + 1);
        assert_no_break_out(&root);
        for (_, value) in TOKENS.entries() {
            let v = value.to_string();
            for bad in [";", "}", "<", "*/"] {
                assert!(!v.contains(bad), "{v}");
            }
        }
        // Per theme: scheme + its colours; per theme × accent: 1 declaration.
        let classes = class_blocks();
        let colours = tokens(Theme::ALL[0], Accent::Blue).theme_colours().len();
        let expected = Theme::ALL.len() * (1 + colours) + Theme::ALL.len() * Accent::ALL.len();
        assert_eq!(classes.matches(';').count(), expected);
        assert_no_break_out(&classes);
    }

    fn breaks_out(css: &str) -> bool {
        css.contains('<')
            || css.contains("*/")
            || css.matches('{').count() != css.matches('}').count()
    }

    fn assert_no_break_out(css: &str) {
        assert!(!breaks_out(css), "{css}");
    }

    #[test]
    fn break_out_check_rejects_a_mutated_block() {
        for bad in ["a{x:</style>;}", "a{x:1;*/}", "a{x:1;"] {
            assert!(breaks_out(bad), "{bad}");
        }
    }

    /// Rules `(selector, [(property, value)])` of every `<style>` element of `html`, comments
    /// removed.
    fn style_rules(html: &str) -> Vec<(String, Vec<(String, String)>)> {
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
                let (selector, decls) = block.rsplit_once('{').unwrap_or(("", block));
                let decls: Vec<(String, String)> = decls
                    .split(';')
                    .filter_map(|d| d.split_once(':'))
                    .map(|(p, v)| (p.trim().to_ascii_lowercase(), v.trim().to_owned()))
                    .collect();
                out.push((selector.trim().to_owned(), decls));
            }
        }
        out
    }

    /// Declarations `(property, value)` inside every `<style>` element of `html`.
    fn style_declarations(html: &str) -> Vec<(String, String)> {
        style_rules(html).into_iter().flat_map(|(_, d)| d).collect()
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
        "inset",
        "base-select",
    ];

    fn is_number(t: &str) -> bool {
        t.chars().any(|c| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_digit() || c == '.')
            && t.matches('.').count() <= 1
    }

    /// `calc()` operand: a number or `N%`.
    fn is_calc_amount(t: &str) -> bool {
        is_number(t.strip_suffix('%').unwrap_or(t))
    }

    /// Outside `calc()`: a calc amount or `Nvh`.
    fn is_plain_amount(t: &str) -> bool {
        t.strip_suffix("vh")
            .map_or_else(|| is_calc_amount(t), is_number)
    }

    /// The token name at the start of what follows a `var(--`.
    fn var_name(after: &str) -> &str {
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(after.len());
        after.split_at(end).0
    }

    /// What follows each `var(--` in `text`, matched in any case; the tails keep their case.
    fn var_tails(text: &str) -> Vec<&str> {
        text.to_ascii_lowercase()
            .match_indices("var(--")
            .filter_map(|(i, m)| text.get(i.saturating_add(m.len())..))
            .collect()
    }

    fn words(value: &str) -> impl Iterator<Item = &str> {
        value
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
    }

    /// Whether `value` is made only of what ADR-0015 §4 allows.
    fn value_allowed(value: &str) -> bool {
        // `var(--name)` is always fine; a name never holds a literal. Names stay in raw case:
        // custom properties are case-sensitive and tokens are lowercase.
        let mut rest = String::new();
        let mut tail = value;
        while let Some(i) = tail.to_ascii_lowercase().find("var(--") {
            let (Some(head), Some(after)) = (tail.get(..i), tail.get(i.saturating_add(6)..)) else {
                return false;
            };
            rest.push_str(&head.to_ascii_lowercase());
            rest.push(' ');
            let name = var_name(after);
            match after
                .strip_prefix(name)
                .and_then(|r| r.strip_prefix(')'))
                .filter(|_| !name.is_empty() && !name.contains(|c: char| c.is_ascii_uppercase()))
            {
                Some(more) => tail = more,
                None => return false,
            }
        }
        rest.push_str(&tail.to_ascii_lowercase());
        // `calc()` operands: numbers, `%`, operators. Nothing else (no keyword, no unit).
        while let Some((head, after)) = rest.split_once("calc(") {
            let Some((inner, more)) = after.split_once(')') else {
                return false;
            };
            let ok = words(inner).all(|t| matches!(t, "+" | "-" | "*" | "/") || is_calc_amount(t));
            if !ok {
                return false;
            }
            rest = format!("{head} {more}");
        }
        words(&rest).all(|t| t == "!important" || is_plain_amount(t) || KEYWORDS.contains(&t))
    }

    /// Declarations whose value is not on the allow-list; `font` only accepts `inherit`.
    fn literal_declarations(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (selector, decls) in style_rules(html) {
            // The head holds another `{`: a nested block, never allowed.
            if selector.contains('{') {
                out.push(format!("{{: {selector}"));
            }
            for (p, v) in decls {
                let bad = if p == "font" {
                    v != "inherit"
                } else {
                    !value_allowed(&v)
                };
                if bad {
                    out.push(format!("{p}: {v}"));
                }
            }
        }
        out
    }

    /// Whether `html` holds exactly one `<style>` element, written with the exact bytes
    /// `<style>` and `</style>`.
    fn one_style_element(html: &str) -> bool {
        let lower = html.to_ascii_lowercase();
        lower.matches("<style").count() == 1
            && lower.matches("</style").count() == 1
            && html.matches("<style>").count() == 1
            && html.matches("</style>").count() == 1
            && html.find("<style>") < html.find("</style>")
    }

    /// Whether every `setAttribute` / `toggleAttribute` of `script` is called with a literal
    /// name that starts with `aria-` or is `role`.
    fn attribute_names_ok(script: &str) -> bool {
        ["setAttribute", "toggleAttribute"].iter().all(|api| {
            script.split(api).skip(1).all(|rest| {
                let Some(rest) = rest.trim_start().strip_prefix('(') else {
                    return false;
                };
                let rest = rest.trim_start();
                let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                    return false;
                };
                let literal = rest.get(1..).unwrap_or_default();
                let literal = literal.split(quote).next().unwrap_or_default();
                let name_ok = literal.starts_with("aria-") || literal == "role";
                // The literal must be the whole argument, not the start of an expression.
                let after = rest.get(1..).unwrap_or_default();
                let after = after.split_once(quote).map_or("", |(_, a)| a.trim_start());
                name_ok && after.starts_with([',', ')'])
            })
        })
    }

    /// A missing `<script data-vigie>` marker, inline and script styles in the raw asset, a style element that is not unique, and
    /// attribute writes that are not ARIA.
    fn style_escapes(html: &str) -> Vec<&'static str> {
        let lower = html.to_ascii_lowercase();
        // One cut for both scans: `lower` and `html` have the same byte offsets.
        let cut = lower
            .find("<script")
            .map_or(html.len(), |i| i.saturating_add("<script".len()));
        let script_lower = lower.get(cut..).unwrap_or("");
        let script = html.get(cut..).unwrap_or("");
        let mut found = Vec::new();
        if !html.contains("<script data-vigie>") {
            found.push("script marker missing");
        }
        if !one_style_element(html) {
            found.push("style element");
        }
        let inline = lower
            .split("style")
            .skip(1)
            .any(|after| after.trim_start().starts_with('='));
        if inline {
            found.push("style=");
        }
        if script_lower.contains("style") {
            found.push("style in script");
        }
        if !attribute_names_ok(script) {
            found.push("attribute name");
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
            "height: 50%vh",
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

    /// A document with one style element and the given script body.
    fn doc(body: &str, script: &str) -> String {
        format!("<style>p {{ margin: 0 }}</style>{body}<script data-vigie>{script}</script>")
    }

    #[test]
    fn scanner_flags_style_escapes() {
        assert_eq!(
            style_escapes(&doc("", "el.className = x")),
            Vec::<&str>::new()
        );
        assert_eq!(
            style_escapes(&doc("<p style=\"color:red\"></p>", "")),
            vec!["style="]
        );
        // Markup `style=` after the script: the scan runs to the end of the asset.
        assert!(style_escapes("<style>p{margin:0}</style><script data-vigie>x</script><div style=\"color:red\"></div>").contains(&"style="));
        for markup in ["<p STYLE=\"x\">", "<p style = \"x\">", "<p style\n=\"x\">"] {
            assert_eq!(style_escapes(&doc(markup, "")), vec!["style="], "{markup}");
        }
        for script in [
            "el.Style.color = x",
            "el.style = x",
            "Object.assign(el.style, x)",
            "el.setAttribute('style', x)",
            "el.STYLE",
        ] {
            assert!(
                style_escapes(&doc("", script)).contains(&"style in script"),
                "{script}"
            );
        }
    }

    #[test]
    fn scanner_requires_exactly_one_plain_style_element() {
        let css = "p { margin: 0 }";
        for html in [
            format!("<STYLE>{css}</STYLE>"),
            format!("<style media=\"all\">{css}</style>"),
            format!("<style>{css}</style><style>{css}</style>"),
            format!("<style>{css}"),
            format!("<style>{css}</STYLE>"),
            format!("<style>{css}</style ><p>"),
            format!("</style><style>{css}"),
            String::new(),
        ] {
            assert!(style_escapes(&html).contains(&"style element"), "{html}");
        }
        assert!(!style_escapes(&format!("<style>{css}</style>")).contains(&"style element"));
    }

    #[test]
    fn scanner_restricts_attribute_names_to_aria_and_role() {
        for script in [
            "b.setAttribute(\"aria-label\", x)",
            "b.setAttribute( 'role', x)",
            "b.toggleAttribute(\"aria-hidden\")",
            "b.setAttribute (\"aria-busy\", \"true\")",
        ] {
            assert_eq!(
                style_escapes(&doc("", script)),
                Vec::<&str>::new(),
                "{script}"
            );
        }
        for script in [
            "b.setAttribute(\"onclick\", x)",
            "b.setAttribute(\"href\", x)",
            "b.setAttribute(name, x)",
            "b.setAttribute.call(el, \"role\", x)",
            "b.setAttribute.apply(el, [x])",
            "b.setAttribute",
            "b.setAttribute(\"roles\", x)",
            "b.setAttribute(`role`, x)",
            "b.toggleAttribute(name)",
            "b.setAttribute(\"aria-x\"&&\"onclick\", f)",
            "b.setAttribute(\"role\"&&\"sty\"+\"le\", \"color:red\")",
            "b.setAttribute(\"role\"+n, x)",
            "b.setAttribute(\"aria-label\", x); b.setAttribute(n, x)",
        ] {
            assert_eq!(
                style_escapes(&doc("", script)),
                vec!["attribute name"],
                "{script}"
            );
        }
    }

    #[test]
    fn scanner_flags_font_case_nesting_and_bad_numbers() {
        for css in [
            "p { Font: 150% sans-serif }",
            "p { FONT: 12px a }",
            "#a { color: red; &:hover { margin: 0 } }",
            "#a { margin: 0; &:hover { margin: 0 } }",
            "p { margin: . }",
            "p { margin: .. }",
            "p { margin: 1.2.3 }",
        ] {
            let html = format!("<style>{css}</style>");
            assert!(!literal_declarations(&html).is_empty(), "{css}");
        }
        assert_eq!(
            literal_declarations("<style>p { a: 1; b: 4px }</style>"),
            vec!["b: 4px".to_owned()]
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
    fn chrome_active_row_draws_the_accent_indicator() {
        let bar = style_declarations(CHROME_HTML).into_iter().any(|(p, v)| {
            p == "box-shadow" && v.contains("var(--indicator-width)") && v.contains("var(--accent)")
        });
        assert!(bar);
    }

    #[test]
    fn chrome_rows_leave_room_for_the_indicator() {
        let room = style_declarations(CHROME_HTML)
            .into_iter()
            .any(|(p, v)| p == "padding-left" && v.contains("var(--indicator-width)"));
        assert!(room);
    }

    #[test]
    fn every_var_in_chrome_is_a_token() {
        // `--target-min` is declared by `density_blocks`, not by a `Tokens` field.
        let known: Vec<&str> = TOKENS
            .entries()
            .iter()
            .map(|(n, _)| *n)
            .chain(["target-min"])
            .collect();
        let mut used = 0;
        for part in var_tails(CHROME_HTML) {
            let name = var_name(part);
            assert!(known.contains(&name), "undefined token {name}");
            used += 1;
        }
        assert!(used > 0);
    }

    /// Colour tokens of `tokens` named by `var(--…)` in `value`.
    fn colour_vars(tokens: &Tokens, value: &str) -> Vec<&'static str> {
        let entries = tokens.entries();
        var_tails(value)
            .into_iter()
            .filter_map(|part| {
                let name = var_name(part);
                entries.iter().find_map(|(n, v)| match v {
                    TokenValue::Colour(_) if *n == name => Some(*n),
                    TokenValue::Colour(_)
                    | TokenValue::Px(_)
                    | TokenValue::Em(_)
                    | TokenValue::Millis(_)
                    | TokenValue::Weight(_)
                    | TokenValue::Keyword(_) => None,
                })
            })
            .collect()
    }

    /// Foregrounds, backgrounds and failures of the cross-product rule (ADR-0015 amendment 1).
    /// Returns `(foregrounds, backgrounds, failures)`.
    fn pair_failures(
        html: &str,
        tokens: &Tokens,
        text: Requirement,
        pairs: &[ContrastPair],
    ) -> (usize, usize, Vec<String>) {
        let mut fg: Vec<(&str, Requirement)> = Vec::new();
        let mut bg: Vec<&str> = Vec::new();
        let mut failures = Vec::new();
        for (prop, value) in style_declarations(html) {
            let vars = colour_vars(tokens, &value);
            let lower = value.to_ascii_lowercase();
            if prop.starts_with("background") && lower.contains("currentcolor") {
                failures.push(format!("{prop}: {value} (unclassified colour)"));
            }
            if prop == "background" || prop == "background-color" {
                if lower.contains("gradient(") || lower.contains("url(") {
                    failures.push(format!("{prop}: {value} (unclassified image)"));
                }
                bg.extend(vars);
            } else if prop.starts_with("background-") {
                failures.extend(vars.iter().map(|v| format!("{prop}: --{v} (unclassified)")));
            } else {
                let need = if prop == "color" {
                    text
                } else {
                    Requirement::NonText
                };
                for v in vars {
                    match fg.iter_mut().find(|(n, _)| *n == v) {
                        Some((_, r)) if r.minimum() < need.minimum() => *r = need,
                        Some(_) => {}
                        None => fg.push((v, need)),
                    }
                }
            }
        }
        bg.sort_unstable();
        bg.dedup();
        for (f, need) in &fg {
            for b in &bg {
                // By token name, not colour: tokens sharing a value must each be declared.
                let name = format!("{f} on {b}");
                let declared = pairs
                    .iter()
                    .any(|p| p.name() == name && p.requirement().minimum() >= need.minimum());
                if !declared {
                    failures.push(format!("--{f} on --{b} needs {need:?}"));
                }
            }
        }
        (fg.len(), bg.len(), failures)
    }

    /// Failures of `html` against `pairs`, with the light theme's tokens and normal text.
    fn failures_with(html: &str, pairs: &[ContrastPair]) -> Vec<String> {
        pair_failures(html, &TOKENS, Requirement::NormalText, pairs).2
    }

    fn failures_of(css: &str) -> Vec<String> {
        pair_failures(
            &format!("<style>{css}</style>"),
            &TOKENS,
            Requirement::NormalText,
            &contrast_pairs(Theme::Light, Accent::Blue),
        )
        .2
    }

    #[test]
    fn undeclared_text_pair_fails_naming_both_tokens() {
        let pairs = [ContrastPair::new(
            "text on surface",
            TOKENS.text,
            TOKENS.surface,
            Requirement::NormalText,
        )];
        let html = "<style>.x { color: var(--danger) } .y { background: var(--user-turn) }</style>";
        let failures = failures_with(html, &pairs);
        assert_eq!(
            failures,
            vec!["--danger on --user-turn needs NormalText".to_owned()]
        );
    }

    #[test]
    fn outline_needs_a_non_text_pair_and_ignores_non_colour_vars() {
        let pairs = [ContrastPair::new(
            "accent on surface",
            TOKENS.accent,
            TOKENS.surface,
            Requirement::NonText,
        )];
        let html = "<style>a { outline: var(--focus-ring-width) solid var(--accent); border-radius: var(--radius-control) } b { background: var(--user-turn) }</style>";
        assert_eq!(
            failures_with(html, &pairs),
            vec!["--accent on --user-turn needs NonText".to_owned()]
        );
    }

    #[test]
    fn too_low_a_requirement_fails() {
        let pairs = [ContrastPair::new(
            "danger on surface",
            TOKENS.danger,
            TOKENS.surface,
            Requirement::NonText,
        )];
        let html = "<style>a { color: var(--danger); background: var(--surface) }</style>";
        assert_eq!(
            failures_with(html, &pairs),
            vec!["--danger on --surface needs NormalText".to_owned()]
        );
    }

    #[test]
    fn strictest_requirement_wins_across_properties() {
        let pairs = [ContrastPair::new(
            "border on surface",
            TOKENS.border,
            TOKENS.surface,
            Requirement::NonText,
        )];
        // Both orders: "last wins" or "never upgrade" merges must each fail one of them.
        for html in [
            "<style>a { color: var(--border); border: 1 solid var(--border); background: var(--surface) }</style>",
            "<style>a { border: 1 solid var(--border); color: var(--border); background: var(--surface) }</style>",
        ] {
            assert_eq!(
                failures_with(html, &pairs),
                vec!["--border on --surface needs NormalText".to_owned()],
                "{html}"
            );
        }
    }

    #[test]
    fn background_gradient_url_and_currentcolor_fail_closed() {
        for css in [
            "a { background: linear-gradient(var(--surface), var(--text)) }",
            "a { background-color: URL(x) }",
            "a { background: var(--surface) Radial-Gradient(red, blue) }",
            "a { background-image: CurrentColor }",
            "a { background-size: currentcolor }",
        ] {
            assert!(!failures_of(css).is_empty(), "{css}");
        }
    }

    #[test]
    fn scanner_sees_var_in_any_case() {
        let t = tokens(Theme::Light, Accent::Blue);
        let names = colour_vars(&t, "VAR(--danger) Var(--text)");
        assert_eq!(names, ["danger", "text"]);
        assert_eq!(
            literal_declarations("<style>a{color:VAR(--danger)}</style>"),
            Vec::<String>::new()
        );
        assert_eq!(
            literal_declarations("<style>a{color:VAR(--danger) #222}</style>").len(),
            1
        );
    }

    #[test]
    fn var_names_are_lowercase_and_non_empty() {
        for v in ["var(--Text)", "VAR(--Text)", "var(--)", "var(--text"] {
            assert!(!value_allowed(v), "{v}");
        }
        assert!(value_allowed("var(--text)"));
    }

    #[test]
    fn style_escapes_scans_from_the_first_script_in_any_case() {
        let html = "<style>a{}</style><SCRIPT>el.setAttribute(\"onclick\", x)</SCRIPT><script data-vigie>ok</script>";
        assert!(style_escapes(html).contains(&"attribute name"));
    }

    #[test]
    fn style_escapes_fails_closed_without_the_script_marker() {
        assert!(
            style_escapes("<html><style>a{}</style></html>").contains(&"script marker missing")
        );
        assert!(
            style_escapes("<style>a{}</style><script>x</script>")
                .contains(&"script marker missing")
        );
    }

    #[test]
    fn other_foreground_properties_and_unclassified_backgrounds_fail() {
        let shadow = pair_failures(
            "<style>a { box-shadow: 0 0 0 2 var(--danger) } b { background: var(--user-turn) }</style>",
            &TOKENS,
            Requirement::NormalText,
            &[],
        );
        assert_eq!(
            shadow.2,
            vec!["--danger on --user-turn needs NonText".to_owned()]
        );
        assert_eq!(
            failures_of("a { background-image: linear-gradient(var(--surface), var(--text)) }")
                .len(),
            2
        );
        assert_eq!(failures_of("a { background: currentColor }").len(), 1);
    }

    #[test]
    fn missing_declaration_is_not_hidden_by_a_token_with_the_same_colour() {
        // Light: `surface` and `control` are both #ffffff.
        let t = tokens(Theme::Light, Accent::Blue);
        assert_eq!(t.surface, t.control);
        let pairs = [ContrastPair::new(
            "text on surface",
            t.text,
            t.surface,
            Requirement::NormalText,
        )];
        let html = "<style>a { color: var(--text); background: var(--control) }</style>";
        assert_eq!(
            pair_failures(html, &t, Requirement::NormalText, &pairs).2,
            vec!["--text on --control needs NormalText".to_owned()]
        );
    }

    #[test]
    fn declared_pairs_pass() {
        assert_eq!(
            failures_of("a { color: var(--text) } b { background: var(--surface) }"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn every_pair_the_chrome_draws_is_declared_in_every_theme_and_accent() {
        for theme in Theme::ALL {
            for accent in Accent::ALL {
                let t = tokens(*theme, *accent);
                let (fg, bg, failures) = pair_failures(
                    CHROME_HTML,
                    &t,
                    text_requirement(*theme),
                    &contrast_pairs(*theme, *accent),
                );
                assert!(
                    fg > 0 && bg > 0,
                    "vacuous: {fg} foregrounds, {bg} backgrounds"
                );
                assert_eq!(failures, Vec::<String>::new(), "{theme:?} {accent:?}");
            }
        }
    }

    #[test]
    fn high_contrast_pairs_declared_as_normal_text_fail() {
        let t = tokens(Theme::HighContrast, Accent::Blue);
        let pairs = [ContrastPair::new(
            "text on surface",
            t.text,
            t.surface,
            Requirement::NormalText,
        )];
        let html = "<style>a { color: var(--text); background: var(--surface) }</style>";
        assert_eq!(
            pair_failures(html, &t, text_requirement(Theme::HighContrast), &pairs).2,
            vec!["--text on --surface needs EnhancedText".to_owned()]
        );
    }
}
