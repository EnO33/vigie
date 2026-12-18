//! Appearance vocabulary: closed enums with stable names for storage and the chrome protocol
//! (ADR-0016 §1). Pure: no I/O.

use thiserror::Error;

/// A name that is not part of the vocabulary. Carries no part of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AppearanceParseError {
    /// Not a theme name.
    #[error("unknown theme")]
    UnknownTheme,
    /// Not an accent name.
    #[error("unknown accent")]
    UnknownAccent,
    /// Not a backdrop style name.
    #[error("unknown backdrop style")]
    UnknownBackdrop,
}

/// Declares a closed enum with `ALL`, `name` and exact-match `parse`.
macro_rules! named_enum {
    ($(#[$meta:meta])* $ty:ident, $err:ident, { $($variant:ident => $name:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $ty {
            $(
                #[doc = $name]
                $variant
            ),+
        }

        impl $ty {
            /// Every value, in display order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Stable lowercase name.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }

            /// Exact-match parse of [`Self::name`].
            ///
            /// # Errors
            /// [`AppearanceParseError::$err`] for any other string.
            pub fn parse(input: &str) -> Result<Self, AppearanceParseError> {
                match input {
                    $($name => Ok(Self::$variant),)+
                    _ => Err(AppearanceParseError::$err),
                }
            }
        }
    };
}

named_enum!(
    /// A concrete colour theme.
    Theme, UnknownTheme,
    { Light => "light", Dark => "dark", HighContrast => "high-contrast", Sage => "sage" }
);

named_enum!(
    /// The operating system's colour scheme.
    ColorScheme, UnknownTheme,
    { Light => "light", Dark => "dark" }
);

named_enum!(
    /// Accent colour.
    Accent, UnknownAccent,
    { Blue => "blue", Teal => "teal", Violet => "violet", Magenta => "magenta", Orange => "orange" }
);

named_enum!(
    /// Backdrop style.
    BackdropStyle, UnknownBackdrop,
    { Tint => "tint", Gradient => "gradient" }
);

/// Follow the system scheme, or a fixed theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeChoice {
    /// Follow the system scheme.
    System,
    /// Always this theme.
    Fixed(Theme),
}

impl ThemeChoice {
    /// Every value, in display order.
    pub const ALL: &'static [Self] = &[
        Self::System,
        Self::Fixed(Theme::Light),
        Self::Fixed(Theme::Dark),
        Self::Fixed(Theme::HighContrast),
        Self::Fixed(Theme::Sage),
    ];

    /// Stable lowercase name (`system` or the theme's name).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Fixed(Theme::Light) => "light",
            Self::Fixed(Theme::Dark) => "dark",
            Self::Fixed(Theme::HighContrast) => "high-contrast",
            Self::Fixed(Theme::Sage) => "sage",
        }
    }

    /// Exact-match parse of [`Self::name`].
    ///
    /// # Errors
    /// [`AppearanceParseError::UnknownTheme`] for any other string.
    pub fn parse(input: &str) -> Result<Self, AppearanceParseError> {
        if input == "system" {
            return Ok(Self::System);
        }
        Theme::parse(input).map(Self::Fixed)
    }

    /// The theme to display given the system scheme.
    #[must_use]
    pub const fn resolve(self, scheme: ColorScheme) -> Theme {
        match (self, scheme) {
            (Self::Fixed(theme), _) => theme,
            (Self::System, ColorScheme::Light) => Theme::Light,
            (Self::System, ColorScheme::Dark) => Theme::Dark,
        }
    }
}

/// The user's appearance settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Appearance {
    /// Theme selection.
    pub theme: ThemeChoice,
    /// Accent colour.
    pub accent: Accent,
    /// Backdrop style.
    pub backdrop: BackdropStyle,
    /// Whether pages sit on a card.
    pub card: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            accent: Accent::Blue,
            backdrop: BackdropStyle::Tint,
            card: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn system_follows_scheme_fixed_ignores_it() {
        assert_eq!(ThemeChoice::System.resolve(ColorScheme::Dark), Theme::Dark);
        assert_eq!(
            ThemeChoice::System.resolve(ColorScheme::Light),
            Theme::Light
        );
        for &t in Theme::ALL {
            for &s in ColorScheme::ALL {
                assert_eq!(ThemeChoice::Fixed(t).resolve(s), t);
            }
        }
    }

    #[test]
    fn names_round_trip() {
        for &v in ThemeChoice::ALL {
            assert_eq!(ThemeChoice::parse(v.name()), Ok(v));
        }
        for &v in Theme::ALL {
            assert_eq!(Theme::parse(v.name()), Ok(v));
        }
        for &v in Accent::ALL {
            assert_eq!(Accent::parse(v.name()), Ok(v));
        }
        for &v in BackdropStyle::ALL {
            assert_eq!(BackdropStyle::parse(v.name()), Ok(v));
        }
    }

    #[test]
    fn adversarial_inputs_fail_without_echo() {
        let long = "a".repeat(10 * 1024);
        let bad = [
            "",
            "Dark",
            " dark",
            "dark\n",
            "darkx",
            "d\u{430}rk",
            long.as_str(),
        ];
        for input in bad {
            let errs = [
                ThemeChoice::parse(input).map(drop).unwrap_err(),
                Theme::parse(input).map(drop).unwrap_err(),
            ];
            assert!(
                errs.iter()
                    .all(|e| *e == AppearanceParseError::UnknownTheme)
            );
            assert_eq!(
                Accent::parse(input),
                Err(AppearanceParseError::UnknownAccent)
            );
            assert_eq!(
                BackdropStyle::parse(input),
                Err(AppearanceParseError::UnknownBackdrop)
            );
            for e in [
                AppearanceParseError::UnknownTheme,
                AppearanceParseError::UnknownAccent,
                AppearanceParseError::UnknownBackdrop,
            ] {
                let msg = e.to_string();
                assert!(input.is_empty() || !msg.contains(input));
            }
        }
    }

    #[test]
    fn system_is_not_a_theme() {
        assert_eq!(
            Theme::parse("system"),
            Err(AppearanceParseError::UnknownTheme)
        );
    }

    #[test]
    fn default_appearance() {
        let a = Appearance::default();
        assert_eq!(a.theme, ThemeChoice::System);
        assert_eq!(a.accent, Accent::Blue);
        assert_eq!(a.backdrop, BackdropStyle::Tint);
        assert!(a.card);
    }

    proptest! {
        #[test]
        fn unknown_strings_fail(s in ".*") {
            let theme = ThemeChoice::ALL.iter().any(|v| v.name() == s);
            prop_assert_eq!(ThemeChoice::parse(&s).is_ok(), theme);
            let accent = Accent::ALL.iter().any(|v| v.name() == s);
            prop_assert_eq!(Accent::parse(&s).is_ok(), accent);
            let backdrop = BackdropStyle::ALL.iter().any(|v| v.name() == s);
            prop_assert_eq!(BackdropStyle::parse(&s).is_ok(), backdrop);
        }
    }
}
