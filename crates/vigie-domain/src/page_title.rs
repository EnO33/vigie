//! Cleaned, bounded page title: it comes from a hostile site.

use std::fmt;

/// Page title: no control character, normalised whitespace, at most
/// [`PageTitle::MAX_CHARS`] characters.
///
/// Only built through [`PageTitle::parse`].
///
/// Every `Default_Ignorable_Code_Point` (UCD 18.0.0) is **removed**, plus
/// `U+FFF9..=U+FFFB`. This covers bidi controls (spoofing), zero-width and Tag characters,
/// variation selectors and fillers (a model reads them, the user does not see them).
/// Accepted cost: ideographic variation sequences fall back to the base ideograph.
///
/// Four points are kept in context only (a character is *visible* if it is kept, is not
/// whitespace and is not one of these four):
/// - `U+FE0E` / `U+FE0F`: only right after a visible character;
/// - `U+200C` / `U+200D`: only between a visible character (or a kept `FE0E`/`FE0F`) and a
///   following visible character, never repeated.
///
/// Residual risk: `Pay\u{200D}Pal` still displays as "`PayPal`" (needed for Persian and emoji).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PageTitle(String);

/// Reasons why an input is not a [`PageTitle`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageTitleError {
    /// Title empty after cleaning.
    #[error("titre vide après nettoyage")]
    Empty,
}

/// `Default_Ignorable_Code_Point`, `DerivedCoreProperties.txt` of UCD 18.0.0.
const DEFAULT_IGNORABLE: &[(char, char)] = &[
    ('\u{00AD}', '\u{00AD}'),
    ('\u{034F}', '\u{034F}'),
    ('\u{061C}', '\u{061C}'),
    ('\u{115F}', '\u{1160}'),
    ('\u{17B4}', '\u{17B5}'),
    ('\u{180B}', '\u{180F}'),
    ('\u{200B}', '\u{200F}'),
    ('\u{202A}', '\u{202E}'),
    ('\u{2060}', '\u{206F}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{FE00}', '\u{FE0F}'),
    ('\u{FEFF}', '\u{FEFF}'),
    ('\u{FFA0}', '\u{FFA0}'),
    ('\u{FFF0}', '\u{FFF8}'),
    ('\u{1BCA0}', '\u{1BCA3}'),
    ('\u{1D173}', '\u{1D17A}'),
    ('\u{E0000}', '\u{E0FFF}'),
];

fn is_hidden(c: char) -> bool {
    c.is_control()
        || ('\u{FFF9}'..='\u{FFFB}').contains(&c)
        || DEFAULT_IGNORABLE
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&c))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Boundary,
    Visible,
    Selector,
    Joiner,
}

impl PageTitle {
    /// Maximum length, in `char`.
    pub const MAX_CHARS: usize = 512;

    /// Cleans and bounds a raw title.
    ///
    /// Whitespace runs become one space; hidden characters are removed (see the type docs);
    /// a single lazy pass stops once [`Self::MAX_CHARS`] `char` are produced.
    ///
    /// # Errors
    ///
    /// [`PageTitleError::Empty`] if nothing remains.
    pub fn parse(raw: &str) -> Result<Self, PageTitleError> {
        let mut out = String::new();
        let mut n = 0usize;
        let mut last = Last::Boundary;
        let mut space = false;
        let mut joiner: Option<char> = None;
        for c in raw.chars() {
            if n >= Self::MAX_CHARS {
                break;
            }
            if c.is_whitespace() {
                space = true;
                joiner = None;
                last = Last::Boundary;
            } else if matches!(c, '\u{FE0E}' | '\u{FE0F}') {
                if last == Last::Visible {
                    out.push(c);
                    n = n.saturating_add(1);
                    last = Last::Selector;
                }
            } else if matches!(c, '\u{200C}' | '\u{200D}') {
                if matches!(last, Last::Visible | Last::Selector) {
                    joiner = Some(c);
                    last = Last::Joiner;
                }
            } else if !is_hidden(c) {
                let sep = space && n > 0;
                let cost = 1_usize
                    .saturating_add(usize::from(sep))
                    .saturating_add(usize::from(joiner.is_some()));
                if n.saturating_add(cost) > Self::MAX_CHARS {
                    break;
                }
                if sep {
                    out.push(' ');
                }
                out.extend(joiner.take());
                out.push(c);
                n = n.saturating_add(cost);
                space = false;
                last = Last::Visible;
            }
        }
        if out.is_empty() {
            return Err(PageTitleError::Empty);
        }
        Ok(Self(out))
    }

    /// Cleaned text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PageTitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn cleans_controls_and_spaces() {
        let t = PageTitle::parse("  Exemple\u{0007}  de   page\n");
        assert_eq!(t.as_ref().map(PageTitle::as_str), Ok("Exemple de page"));
        assert_eq!(t.map(|t| t.to_string()), Ok("Exemple de page".to_owned()));
    }

    #[test]
    fn newline_separates_words() {
        let t = PageTitle::parse("a\nb\tc");
        assert_eq!(t.as_ref().map(PageTitle::as_str), Ok("a b c"));
    }

    #[test]
    fn empty_after_cleaning() {
        for raw in ["", "   ", "\u{0000}\u{001b}", "\u{202E}"] {
            assert_eq!(PageTitle::parse(raw), Err(PageTitleError::Empty), "{raw:?}");
        }
    }

    #[test]
    fn truncates_by_chars() {
        let raw = "é".repeat(600);
        let t = PageTitle::parse(&raw);
        assert_eq!(
            t.map(|t| t.as_str().chars().count()),
            Ok(PageTitle::MAX_CHARS)
        );
    }

    #[test]
    fn truncation_does_not_leave_trailing_space() {
        let raw = format!("{} b", "a".repeat(PageTitle::MAX_CHARS - 1));
        let t = PageTitle::parse(&raw);
        assert_eq!(
            t.as_ref().map(|t| t.as_str().chars().count()),
            Ok(PageTitle::MAX_CHARS - 1)
        );
    }

    #[test]
    fn bidi_override_is_removed() {
        let t = PageTitle::parse("abc\u{202E}def");
        assert_eq!(t.as_ref().map(PageTitle::as_str), Ok("abcdef"));
    }

    fn ok(raw: &str) -> Option<String> {
        PageTitle::parse(raw).ok().map(|t| t.as_str().to_owned())
    }

    #[test]
    fn hidden_format_families_are_removed() {
        for (raw, want) in [
            ("Banque\u{E0069}\u{E0067}\u{E0020}", "Banque"),
            ("Pay\u{200B}Pal", "PayPal"),
            ("a\u{FEFF}\u{2060}b", "ab"),
            ("a\u{00AD}b", "ab"),
            ("x\u{FFF9}y", "xy"),
            ("x\u{E0100}\u{E0101}", "x"),
        ] {
            assert_eq!(ok(raw).as_deref(), Some(want), "{raw:?}");
        }
    }

    #[test]
    fn only_invisible_is_empty() {
        for raw in [
            "\u{E0041}",
            "\u{200B}",
            "\u{FE00}",
            "\u{034F}",
            "\u{3164}",
            "\u{115F}\u{1160}",
            "\u{FFA0}",
            "\u{1D173}",
            "\u{1BCA0}",
            "\u{200D}",
            "\u{200C}",
            "\u{FE0F}",
        ] {
            assert_eq!(PageTitle::parse(raw), Err(PageTitleError::Empty), "{raw:?}");
        }
    }

    #[test]
    fn joiner_next_to_space_is_dropped() {
        assert_eq!(ok("a \u{200D}b").as_deref(), Some("a b"));
        assert_eq!(ok("a\u{200D} b").as_deref(), Some("a b"));
        assert_eq!(ok("a\u{200D}\u{200D}b").as_deref(), Some("a\u{200D}b"));
        assert_eq!(ok("a\u{200D}").as_deref(), Some("a"));
    }

    #[test]
    fn contextual_points_are_kept() {
        for raw in [
            "a\u{200D}b\u{200C}c",
            "👨\u{200D}👩\u{200D}👧",
            "🏳\u{FE0F}\u{200D}🌈",
        ] {
            assert_eq!(ok(raw).as_deref(), Some(raw));
        }
        assert_eq!(ok("a\u{FE0F}\u{FE0F}").as_deref(), Some("a\u{FE0F}"));
    }

    #[test]
    fn huge_input_is_truncated_at_max_chars() {
        let big = "ab ".repeat(4 * 1024 * 1024);
        assert_eq!(
            PageTitle::parse(&big).map(|t| t.as_str().chars().count()),
            Ok(PageTitle::MAX_CHARS)
        );
        let raw = format!("{} b", "a".repeat(PageTitle::MAX_CHARS - 1));
        assert_eq!(ok(&raw), Some("a".repeat(PageTitle::MAX_CHARS - 1)));
    }

    // Written independently of the production table.
    const REFERENCE: &[(u32, u32)] = &[
        (0xAD, 0xAD),
        (0x34F, 0x34F),
        (0x61C, 0x61C),
        (0x115F, 0x1160),
        (0x17B4, 0x17B5),
        (0x180B, 0x180F),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x206F),
        (0x3164, 0x3164),
        (0xFE00, 0xFE0F),
        (0xFEFF, 0xFEFF),
        (0xFFA0, 0xFFA0),
        (0xFFF0, 0xFFF8),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0000, 0xE0FFF),
    ];

    #[test]
    fn table_matches_ucd_18() {
        let got: Vec<(u32, u32)> = DEFAULT_IGNORABLE
            .iter()
            .map(|&(a, b)| (u32::from(a), u32::from(b)))
            .collect();
        assert_eq!(got, REFERENCE);
    }

    fn alphabet() -> Vec<char> {
        let mut v: Vec<char> = "aZ0é 😀🏳".chars().collect();
        v.extend(['\n', '\t', '\u{0}', '\u{a0}', '\u{3000}']);
        for &(lo, hi) in REFERENCE {
            v.extend([lo, hi].into_iter().filter_map(char::from_u32));
        }
        v.extend([
            '\u{FFF9}', '\u{FFFB}', '\u{200C}', '\u{200D}', '\u{FE0E}', '\u{FE0F}',
        ]);
        v
    }

    fn is_joiner(c: char) -> bool {
        matches!(c, '\u{200C}' | '\u{200D}')
    }

    fn is_selector(c: char) -> bool {
        matches!(c, '\u{FE0E}' | '\u{FE0F}')
    }

    fn is_ignorable(c: char) -> bool {
        let u = u32::from(c);
        REFERENCE.iter().any(|&(lo, hi)| (lo..=hi).contains(&u)) || (0xFFF9..=0xFFFB).contains(&u)
    }

    proptest! {
        #[test]
        fn output_obeys_the_rules(
            chars in prop::collection::vec(prop::sample::select(alphabet()), 0..700)
        ) {
            let raw: String = chars.into_iter().collect();
            if let Ok(t) = PageTitle::parse(&raw) {
                let s = t.as_str();
                let cs: Vec<char> = s.chars().collect();
                prop_assert!(cs.len() <= PageTitle::MAX_CHARS);
                prop_assert_eq!(s, s.trim());
                for (i, &c) in cs.iter().enumerate() {
                    prop_assert!(!c.is_control());
                    if !is_ignorable(c) {
                        continue;
                    }
                    prop_assert!(is_joiner(c) || is_selector(c), "{:?}", s);
                    let prev = i.checked_sub(1).and_then(|j| cs.get(j)).copied();
                    let next = cs.get(i.saturating_add(1)).copied();
                    let visible = |x: char| !x.is_whitespace() && !is_joiner(x) && !is_selector(x);
                    let prev_ok = if is_selector(c) {
                        prev.is_some_and(visible)
                    } else {
                        prev.is_some_and(|p| visible(p) || is_selector(p))
                    };
                    prop_assert!(prev_ok, "{:?}", s);
                    if is_joiner(c) {
                        prop_assert!(next.is_some_and(visible), "{:?}", s);
                    }
                }
                prop_assert_eq!(PageTitle::parse(s), Ok(t.clone()));
            }
        }
    }
}
