//! Appearance vocabulary: closed enums with stable names for storage and the chrome protocol
//! (ADR-0016 §1). Pure: no I/O.

use crate::design::{Rgb, tokens};
use crate::ports::{AppearanceStoreError, ColorSchemeError};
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
    /// Not a density name.
    #[error("unknown density")]
    UnknownDensity,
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
    /// A colour scheme: the operating system's, and the CSS `color-scheme` keyword of a theme's tokens.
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

named_enum!(
    /// Interface density.
    Density, UnknownDensity,
    { Standard => "standard", Dense => "dense" }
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
    /// Whether the compact mode is on.
    pub compact: bool,
    /// Interface density.
    pub density: Density,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            accent: Accent::Blue,
            backdrop: BackdropStyle::Tint,
            card: true,
            compact: false,
            density: Density::Standard,
        }
    }
}

/// What the user can ask of the appearance settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceCommand {
    /// Show the settings section.
    Open,
    /// Hide the settings section.
    Close,
    /// Choose the theme.
    SetTheme(ThemeChoice),
    /// Choose the accent.
    SetAccent(Accent),
    /// Choose the backdrop style.
    SetBackdrop(BackdropStyle),
    /// Show pages on a card or not.
    SetCard(bool),
    /// Turn the compact mode on or off.
    SetCompact(bool),
    /// Choose the density.
    SetDensity(Density),
}

/// A fixed code the chrome turns into a message; no error text, no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceNotice {
    /// The saved choice could not be read; defaults are in use.
    StoredChoiceUnreadable,
    /// The last change could not be saved; it stays applied for this session.
    ChoiceNotSaved,
    /// The system scheme is unavailable; light is used.
    SystemSchemeUnavailable,
}

/// The resolved appearance to display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// Resolved theme.
    pub theme: Theme,
    /// Accent colour.
    pub accent: Accent,
    /// Backdrop style.
    pub backdrop: BackdropStyle,
    /// Whether pages sit on a card.
    pub card: bool,
    /// Whether the compact mode is on.
    pub compact: bool,
    /// Interface density.
    pub density: Density,
}

/// What the shell must do after an event.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppearanceEffects {
    /// Appearance to persist.
    pub save: Option<Appearance>,
    /// Resolved appearance to display, only when it changed.
    pub show: Option<Shown>,
    /// [`AppearanceSession::view`] changed (choice, open state or notice): repaint the section.
    pub repaint: bool,
}

/// What the chrome section shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppearanceView {
    /// The current choice.
    pub choice: Appearance,
    /// Whether the section is open.
    pub open: bool,
    /// The pending notice, if any.
    pub notice: Option<AppearanceNotice>,
}

/// Appearance state of one window session.
#[derive(Debug, Clone, Copy)]
pub struct AppearanceSession {
    choice: Appearance,
    scheme: ColorScheme,
    shown: Shown,
    open: bool,
    faults: Faults,
}

/// What can raise a notice, kept apart from the visible notice (ADR-0016 §6 point 6).
#[derive(Debug, Clone, Copy)]
struct Faults {
    /// The stored choice could not be read at start; cleared by the first changing `Set*`.
    unreadable: bool,
    /// The last scheme read failed.
    scheme_error: bool,
    /// The save of the current choice failed and no later save of it succeeded.
    not_saved: bool,
}

impl AppearanceSession {
    /// Starts from the stored choice (`Ok(None)`: defaults, no notice) and the system scheme
    /// (an error falls back to light). Requests nothing: read [`Self::shown`] to paint.
    #[must_use]
    pub fn new(
        loaded: Result<Option<Appearance>, AppearanceStoreError>,
        scheme: Result<ColorScheme, ColorSchemeError>,
    ) -> Self {
        let (choice, unreadable) = match loaded {
            Ok(found) => (found.unwrap_or_default(), false),
            Err(_) => (Appearance::default(), true),
        };
        let scheme_error = scheme.is_err();
        let scheme = scheme.unwrap_or(ColorScheme::Light);
        Self {
            choice,
            scheme,
            shown: resolve(choice, scheme),
            open: false,
            faults: Faults {
                unreadable,
                scheme_error,
                not_saved: false,
            },
        }
    }

    /// The resolved appearance currently displayed.
    #[must_use]
    pub const fn shown(&self) -> Shown {
        self.shown
    }

    /// The chrome section's state.
    #[must_use]
    pub const fn view(&self) -> AppearanceView {
        AppearanceView {
            choice: self.choice,
            open: self.open,
            notice: self.notice(),
        }
    }

    /// One notice at a time, none lost: a save failure first, then an unreadable store, then the
    /// scheme error (shown once the others are cleared, and only while the theme follows the
    /// system).
    const fn notice(&self) -> Option<AppearanceNotice> {
        if self.faults.not_saved {
            Some(AppearanceNotice::ChoiceNotSaved)
        } else if self.faults.unreadable {
            Some(AppearanceNotice::StoredChoiceUnreadable)
        } else if self.faults.scheme_error && matches!(self.choice.theme, ThemeChoice::System) {
            Some(AppearanceNotice::SystemSchemeUnavailable)
        } else {
            None
        }
    }

    /// Applies a user command. Sending the same `Set*` again after a failed save retries it.
    pub fn apply(&mut self, cmd: AppearanceCommand) -> AppearanceEffects {
        let before = self.view();
        match cmd {
            AppearanceCommand::Open => self.open = true,
            AppearanceCommand::Close => self.open = false,
            AppearanceCommand::SetTheme(theme) => self.choice.theme = theme,
            AppearanceCommand::SetAccent(accent) => self.choice.accent = accent,
            AppearanceCommand::SetBackdrop(backdrop) => self.choice.backdrop = backdrop,
            AppearanceCommand::SetCard(card) => self.choice.card = card,
            AppearanceCommand::SetCompact(compact) => self.choice.compact = compact,
            AppearanceCommand::SetDensity(density) => self.choice.density = density,
        }
        let changed = self.choice != before.choice;
        let retry = self.faults.not_saved
            && !matches!(cmd, AppearanceCommand::Open | AppearanceCommand::Close);
        if changed {
            self.faults.unreadable = false;
            self.faults.not_saved = false;
        }
        AppearanceEffects {
            save: (changed || retry).then_some(self.choice),
            show: self.refresh(),
            repaint: self.view() != before,
        }
    }

    /// The system scheme changed (or could not be read).
    pub fn on_scheme(
        &mut self,
        scheme: Result<ColorScheme, ColorSchemeError>,
    ) -> AppearanceEffects {
        let before = self.view();
        self.faults.scheme_error = scheme.is_err();
        self.scheme = scheme.unwrap_or(ColorScheme::Light);
        AppearanceEffects {
            save: None,
            show: self.refresh(),
            repaint: self.view() != before,
        }
    }

    /// The shell could not save `attempted`. A failure of an appearance that is no longer the
    /// current choice is ignored: the later save reports for itself.
    pub fn save_failed(&mut self, attempted: Appearance) -> AppearanceEffects {
        self.save_result(attempted, true)
    }

    /// The shell saved `saved`. Clears the notice only if it is still the current choice.
    pub fn save_succeeded(&mut self, saved: Appearance) -> AppearanceEffects {
        self.save_result(saved, false)
    }

    fn save_result(&mut self, attempted: Appearance, failed: bool) -> AppearanceEffects {
        let before = self.view();
        if attempted == self.choice {
            self.faults.not_saved = failed;
        }
        AppearanceEffects {
            save: None,
            show: None,
            repaint: self.view() != before,
        }
    }

    fn refresh(&mut self) -> Option<Shown> {
        let now = resolve(self.choice, self.scheme);
        (now != self.shown).then(|| {
            self.shown = now;
            now
        })
    }
}

const fn resolve(choice: Appearance, scheme: ColorScheme) -> Shown {
    Shown {
        theme: choice.theme.resolve(scheme),
        accent: choice.accent,
        backdrop: choice.backdrop,
        card: choice.card,
        compact: choice.compact,
        density: choice.density,
    }
}

/// What the window shows behind the views: one colour, or two stops of a vertical gradient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowBackground {
    /// The colour, or the top stop of the gradient.
    pub start: Rgb,
    /// The bottom stop of the gradient; `None` for a plain tint.
    pub end: Option<Rgb>,
}

/// `from` moved towards `to` by `delta / 2^shift`, per channel. Never leaves `[from, to]`.
const fn toward(from: u8, to: u8, shift: u32) -> u8 {
    let step = from.abs_diff(to) >> shift;
    if to >= from {
        from.saturating_add(step)
    } else {
        from.saturating_sub(step)
    }
}

const fn mix(from: Rgb, to: Rgb, shift: u32) -> Rgb {
    Rgb::new(
        toward(from.r(), to.r(), shift),
        toward(from.g(), to.g(), shift),
        toward(from.b(), to.b(), shift),
    )
}

/// The window background behind the views (ADR-0016 §5), from the theme's `sidebar_bg` and the accent.
///
/// - [`BackdropStyle::Tint`]: `sidebar_bg` moved 1/8 of the way to the accent.
/// - [`BackdropStyle::Gradient`]: from `sidebar_bg` at the top to `sidebar_bg` moved 1/4 of the
///   way to the accent at the bottom.
///
/// The chrome document is opaque over its whole area, so no text sits on this background and it has
/// no contrast pair.
#[must_use]
pub const fn window_background(
    theme: Theme,
    accent: Accent,
    backdrop: BackdropStyle,
) -> WindowBackground {
    let shown = tokens(theme, accent);
    let (base, toward) = (shown.sidebar_bg, shown.accent);
    match backdrop {
        BackdropStyle::Tint => WindowBackground {
            start: mix(base, toward, 3),
            end: None,
        },
        BackdropStyle::Gradient => WindowBackground {
            start: base,
            end: Some(mix(base, toward, 2)),
        },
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
    fn window_background_table() {
        let light = |accent, backdrop| window_background(Theme::Light, accent, backdrop);
        // Light sidebar_bg f6f5f4, Blue accent 0b57d0.
        assert_eq!(
            light(Accent::Blue, BackdropStyle::Tint),
            WindowBackground {
                start: Rgb::new(0xd9, 0xe2, 0xf0),
                end: None
            }
        );
        assert_eq!(
            light(Accent::Blue, BackdropStyle::Gradient),
            WindowBackground {
                start: Rgb::new(0xf6, 0xf5, 0xf4),
                end: Some(Rgb::new(0xbc, 0xce, 0xeb))
            }
        );
        // Dark sidebar_bg 1b1c1f, Orange accent ffa24d.
        assert_eq!(
            window_background(Theme::Dark, Accent::Orange, BackdropStyle::Tint),
            WindowBackground {
                start: Rgb::new(0x37, 0x2c, 0x24),
                end: None
            }
        );
    }

    #[test]
    fn window_background_shape_for_every_combination() {
        for &theme in Theme::ALL {
            for &accent in Accent::ALL {
                let tint = window_background(theme, accent, BackdropStyle::Tint);
                assert_eq!(tint.end, None);
                let gradient = window_background(theme, accent, BackdropStyle::Gradient);
                assert!(gradient.end.is_some_and(|end| end != gradient.start));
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

    #[test]
    fn default_has_no_compact_and_standard_density() {
        let a = Appearance::default();
        assert!(!a.compact);
        assert_eq!(a.density, Density::Standard);
    }

    #[test]
    fn density_names_and_rejections() {
        assert_eq!(Density::ALL, &[Density::Standard, Density::Dense]);
        assert_eq!(Density::parse("standard"), Ok(Density::Standard));
        assert_eq!(Density::parse("dense"), Ok(Density::Dense));
        for bad in ["Dense", " dense", "", "compact", "d\u{435}nse"] {
            assert_eq!(
                Density::parse(bad),
                Err(AppearanceParseError::UnknownDensity)
            );
        }
        assert_eq!(
            AppearanceParseError::UnknownDensity.to_string(),
            "unknown density"
        );
        assert_eq!(
            AppearanceStoreError::from(AppearanceParseError::UnknownDensity),
            AppearanceStoreError::Malformed
        );
    }

    #[test]
    fn set_compact_saves_shows_and_repaints_once() {
        let mut s = session(ColorScheme::Light);
        let cmd = AppearanceCommand::SetCompact(true);
        let e = s.apply(cmd);
        assert_eq!(e.save.map(|a| a.compact), Some(true));
        assert_eq!(e.show.map(|x| x.compact), Some(true));
        assert!(e.repaint);
        assert_eq!(s.apply(cmd), AppearanceEffects::default());
    }

    #[test]
    fn set_density_saves_shows_and_repaints_once() {
        let mut s = session(ColorScheme::Light);
        let cmd = AppearanceCommand::SetDensity(Density::Dense);
        let e = s.apply(cmd);
        assert_eq!(e.save.map(|a| a.density), Some(Density::Dense));
        assert_eq!(e.show.map(|x| x.density), Some(Density::Dense));
        assert!(e.repaint);
        assert_eq!(s.apply(cmd), AppearanceEffects::default());
    }

    #[test]
    fn set_density_clears_unreadable_notice() {
        let mut s =
            AppearanceSession::new(Err(AppearanceStoreError::Malformed), Ok(ColorScheme::Light));
        ignore(s.apply(AppearanceCommand::SetDensity(Density::Dense)));
        assert_eq!(s.view().notice, None);
    }

    proptest! {
        #[test]
        fn density_round_trips(d in proptest::sample::select(Density::ALL)) {
            prop_assert_eq!(Density::parse(d.name()), Ok(d));
        }

        #[test]
        fn set_compact_and_density_reach_the_choice(
            c in any::<bool>(),
            d in proptest::sample::select(Density::ALL),
        ) {
            let mut s = session(ColorScheme::Light);
            ignore(s.apply(AppearanceCommand::SetCompact(c)));
            ignore(s.apply(AppearanceCommand::SetDensity(d)));
            let choice = s.view().choice;
            prop_assert_eq!(choice.compact, c);
            prop_assert_eq!(choice.density, d);
            prop_assert_eq!(s.shown().compact, c);
            prop_assert_eq!(s.shown().density, d);
        }
    }

    fn session(scheme: ColorScheme) -> AppearanceSession {
        AppearanceSession::new(Ok(None), Ok(scheme))
    }

    #[test]
    fn malformed_store_uses_defaults_with_notice_and_no_save() {
        let s =
            AppearanceSession::new(Err(AppearanceStoreError::Malformed), Ok(ColorScheme::Light));
        let v = s.view();
        assert_eq!(v.choice, Appearance::default());
        assert_eq!(v.notice, Some(AppearanceNotice::StoredChoiceUnreadable));
    }

    #[test]
    fn empty_store_has_no_notice() {
        assert_eq!(session(ColorScheme::Light).view().notice, None);
    }

    #[test]
    fn set_theme_saves_and_shows_once() {
        let mut s = session(ColorScheme::Light);
        let cmd = AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark));
        let e = s.apply(cmd);
        assert_eq!(
            e.save.map(|a| a.theme),
            Some(ThemeChoice::Fixed(Theme::Dark))
        );
        assert_eq!(e.show.map(|x| x.theme), Some(Theme::Dark));
        assert_eq!(s.apply(cmd), AppearanceEffects::default());
    }

    #[test]
    fn same_resolved_theme_saves_without_show() {
        let mut s = session(ColorScheme::Light);
        let e = s.apply(AppearanceCommand::SetTheme(ThemeChoice::Fixed(
            Theme::Light,
        )));
        assert!(e.save.is_some());
        assert_eq!(e.show, None);
    }

    #[test]
    fn scheme_change_shows_only_for_system() {
        let mut s = session(ColorScheme::Light);
        let e = s.on_scheme(Ok(ColorScheme::Dark));
        assert_eq!(e.save, None);
        assert_eq!(e.show.map(|x| x.theme), Some(Theme::Dark));
        ignore(s.apply(AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Sage))));
        assert_eq!(
            s.on_scheme(Ok(ColorScheme::Light)),
            AppearanceEffects::default()
        );
    }

    #[test]
    fn scheme_error_shows_light_once_with_notice() {
        let mut s = session(ColorScheme::Dark);
        let e = s.on_scheme(Err(ColorSchemeError::Unavailable));
        assert_eq!(e.show.map(|x| x.theme), Some(Theme::Light));
        assert_eq!(s.view().notice, SCHEME_NOTICE);
        assert_eq!(
            s.on_scheme(Err(ColorSchemeError::Unavailable)),
            AppearanceEffects::default()
        );
    }

    fn ignore(_effects: AppearanceEffects) {}

    const ERR: Result<ColorScheme, ColorSchemeError> = Err(ColorSchemeError::Unavailable);

    #[test]
    fn every_scheme_error_shows_light_with_notice() {
        for err in [
            ColorSchemeError::Unavailable,
            ColorSchemeError::SettingNotFound,
            ColorSchemeError::Unsupported,
            ColorSchemeError::Timeout,
            ColorSchemeError::UnknownValue,
            ColorSchemeError::Disconnected,
        ] {
            let mut s = session(ColorScheme::Dark);
            let e = s.on_scheme(Err(err));
            assert_eq!(e.show.map(|x| x.theme), Some(Theme::Light));
            assert_eq!(s.view().notice, SCHEME_NOTICE);
        }
    }
    const SCHEME_NOTICE: Option<AppearanceNotice> = Some(AppearanceNotice::SystemSchemeUnavailable);
    const UNSAVED: Option<AppearanceNotice> = Some(AppearanceNotice::ChoiceNotSaved);

    #[test]
    fn scheme_recovery_clears_only_its_own_notice() {
        let mut s = session(ColorScheme::Dark);
        ignore(s.on_scheme(ERR));
        assert_eq!(s.view().notice, SCHEME_NOTICE);
        ignore(s.on_scheme(Ok(ColorScheme::Dark)));
        assert_eq!(s.view().notice, None);

        let a = s.view().choice;
        ignore(s.save_failed(a));
        ignore(s.on_scheme(Ok(ColorScheme::Light)));
        assert_eq!(s.view().notice, UNSAVED);
    }

    #[test]
    fn scheme_notice_survives_a_set_that_keeps_system() {
        let mut s = session(ColorScheme::Dark);
        ignore(s.on_scheme(ERR));
        ignore(s.apply(AppearanceCommand::SetAccent(Accent::Teal)));
        assert_eq!(s.view().notice, SCHEME_NOTICE);
    }

    #[test]
    fn scheme_error_and_unreadable_store_are_both_kept() {
        let mut s =
            AppearanceSession::new(Err(AppearanceStoreError::Malformed), Ok(ColorScheme::Dark));
        ignore(s.on_scheme(ERR));
        assert_eq!(
            s.view().notice,
            Some(AppearanceNotice::StoredChoiceUnreadable)
        );
        ignore(s.apply(AppearanceCommand::SetCard(false)));
        assert_eq!(s.view().notice, SCHEME_NOTICE);
    }

    #[test]
    fn scheme_error_is_reported_once_per_error() {
        let mut s = session(ColorScheme::Dark);
        ignore(s.on_scheme(ERR));
        ignore(s.apply(AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Sage))));
        assert_eq!(s.view().notice, None);
        // The same first result again: nothing new while the theme is fixed.
        assert_eq!(s.on_scheme(ERR), AppearanceEffects::default());
        // A value, then a new error: shown again once the theme follows the system.
        ignore(s.on_scheme(Ok(ColorScheme::Dark)));
        ignore(s.on_scheme(ERR));
        ignore(s.apply(AppearanceCommand::SetTheme(ThemeChoice::System)));
        assert_eq!(s.view().notice, SCHEME_NOTICE);
        // Already shown: a repeat changes nothing.
        assert_eq!(s.on_scheme(ERR), AppearanceEffects::default());
    }

    #[test]
    fn no_scheme_notice_for_a_fixed_theme_until_system_is_picked() {
        let mut s = session(ColorScheme::Dark);
        ignore(s.apply(AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark))));
        assert!(!s.on_scheme(ERR).repaint);
        assert_eq!(s.view().notice, None);
        assert!(
            s.apply(AppearanceCommand::SetTheme(ThemeChoice::System))
                .repaint
        );
        assert_eq!(s.view().notice, SCHEME_NOTICE);
    }

    #[test]
    fn same_set_after_failed_save_retries() {
        let mut s = session(ColorScheme::Light);
        let cmd = AppearanceCommand::SetCard(false);
        let a = s.apply(cmd).save;
        assert!(a.is_some());
        ignore(s.save_failed(s.view().choice));
        assert_eq!(s.apply(cmd).save, a);
        // Open and Close are not retries.
        assert_eq!(s.apply(AppearanceCommand::Open).save, None);
        // Without a failure, the same Set does nothing.
        ignore(s.save_succeeded(s.view().choice));
        assert_eq!(s.apply(cmd), AppearanceEffects::default());
    }

    #[test]
    fn later_successful_save_clears_not_saved() {
        let mut s = session(ColorScheme::Light);
        let a = s.apply(AppearanceCommand::SetCard(false)).save;
        ignore(s.save_failed(a.unwrap_or_default()));
        assert_eq!(s.view().notice, UNSAVED);
        let b = s.apply(AppearanceCommand::SetAccent(Accent::Teal)).save;
        assert_eq!(s.view().notice, None);
        let repaint = s.save_succeeded(b.unwrap_or_default()).repaint;
        assert_eq!(s.view().notice, None);
        assert!(!repaint);
    }

    #[test]
    fn stale_save_result_does_not_touch_the_notice() {
        let mut s = session(ColorScheme::Light);
        let a = s.apply(AppearanceCommand::SetCard(false)).save;
        let b = s.apply(AppearanceCommand::SetAccent(Accent::Teal)).save;
        ignore(s.save_failed(b.unwrap_or_default()));
        assert!(!s.save_succeeded(a.unwrap_or_default()).repaint);
        assert_eq!(s.view().notice, UNSAVED);
        // A stale failure is ignored too.
        ignore(s.save_succeeded(b.unwrap_or_default()));
        assert_eq!(s.view().notice, None);
        assert!(!s.save_failed(a.unwrap_or_default()).repaint);
        assert_eq!(s.view().notice, None);
        assert!(s.save_failed(b.unwrap_or_default()).repaint);
    }

    #[test]
    fn repaint_flags_every_view_change() {
        let mut s = session(ColorScheme::Light);
        assert!(s.apply(AppearanceCommand::Open).repaint);
        assert!(!s.apply(AppearanceCommand::Open).repaint);
        assert!(s.apply(AppearanceCommand::SetCard(false)).repaint);
        // Light already shown, notice appears: no `show`, but repaint.
        let e = s.on_scheme(ERR);
        assert_eq!(e.show, None);
        assert!(e.repaint);
        assert!(s.on_scheme(Ok(ColorScheme::Light)).repaint);
        assert!(s.apply(AppearanceCommand::Close).repaint);
    }

    #[test]
    fn save_failure_keeps_choice_and_flags_notice() {
        let mut s = session(ColorScheme::Light);
        ignore(s.apply(AppearanceCommand::SetCard(false)));
        ignore(s.save_failed(s.view().choice));
        let v = s.view();
        assert!(!v.choice.card);
        assert_eq!(v.notice, UNSAVED);
    }

    #[test]
    fn open_close_toggle_view_without_effects() {
        let mut s = session(ColorScheme::Light);
        assert_eq!(
            s.apply(AppearanceCommand::Open),
            AppearanceEffects {
                repaint: true,
                ..AppearanceEffects::default()
            }
        );
        assert!(s.view().open);
        ignore(s.apply(AppearanceCommand::Close));
        assert!(!s.view().open);
    }

    fn command() -> impl Strategy<Value = AppearanceCommand> {
        prop_oneof![
            Just(AppearanceCommand::Open),
            Just(AppearanceCommand::Close),
            proptest::sample::select(ThemeChoice::ALL).prop_map(AppearanceCommand::SetTheme),
            proptest::sample::select(Accent::ALL).prop_map(AppearanceCommand::SetAccent),
            proptest::sample::select(BackdropStyle::ALL).prop_map(AppearanceCommand::SetBackdrop),
            any::<bool>().prop_map(AppearanceCommand::SetCard),
            any::<bool>().prop_map(AppearanceCommand::SetCompact),
            proptest::sample::select(Density::ALL).prop_map(AppearanceCommand::SetDensity),
        ]
    }

    proptest! {
        #[test]
        fn save_only_after_a_changing_set(cmds in proptest::collection::vec(command(), 0..40)) {
            let mut s = session(ColorScheme::Light);
            for cmd in cmds {
                let before = s.view().choice;
                let e = s.apply(cmd);
                let after = s.view().choice;
                if let Some(saved) = e.save {
                    ignore(s.save_succeeded(saved));
                    prop_assert_ne!(s.view().notice, Some(AppearanceNotice::ChoiceNotSaved));
                }
                prop_assert_eq!(e.save.is_some(), before != after);
                prop_assert_eq!(e.save, (before != after).then_some(after));
                if let Some(shown) = e.show {
                    prop_assert_eq!(shown, s.shown());
                    prop_assert_eq!(shown.theme, after.theme.resolve(ColorScheme::Light));
                }
            }
        }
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
