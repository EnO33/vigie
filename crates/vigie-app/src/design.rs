//! Design-system value types and WCAG 2.2 contrast functions (ADR-0015 §1, §3).

use std::fmt;

use crate::appearance::{Accent, ColorScheme, Density, Theme};
use crate::layout::CHROME_WIDTH;

/// Opaque sRGB colour, no alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    r: u8,
    g: u8,
    b: u8,
}

impl Rgb {
    /// Builds a colour from its channels.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Red channel.
    #[must_use]
    pub const fn r(self) -> u8 {
        self.r
    }

    /// Green channel.
    #[must_use]
    pub const fn g(self) -> u8 {
        self.g
    }

    /// Blue channel.
    #[must_use]
    pub const fn b(self) -> u8 {
        self.b
    }
}

impl fmt::Display for Rgb {
    /// `#rrggbb`, lowercase.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// A length in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Px(u32);

impl Px {
    /// Wraps the raw value; every `u32` is a valid length.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// The raw value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A duration in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Millis(u32);

impl Millis {
    /// Wraps the raw value; every `u32` is a valid duration.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// The raw value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A CSS font weight, from 1 to 1000.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontWeight(u16);

impl FontWeight {
    /// Builds a weight, checked when the call is compiled.
    ///
    /// ```
    /// # use vigie_app::design::FontWeight;
    /// assert_eq!(FontWeight::checked::<1>().get(), 1);
    /// assert_eq!(FontWeight::checked::<1000>().get(), 1000);
    /// ```
    ///
    /// ```compile_fail
    /// # use vigie_app::design::FontWeight;
    /// let _ = FontWeight::checked::<0>();
    /// ```
    ///
    /// ```compile_fail
    /// # use vigie_app::design::FontWeight;
    /// let _ = FontWeight::checked::<1001>();
    /// ```
    ///
    /// ```compile_fail
    /// # use vigie_app::design::FontWeight;
    /// let _ = FontWeight::checked::<65535>();
    /// ```
    #[must_use]
    pub const fn checked<const W: u16>() -> Self {
        const { assert!(W >= 1 && W <= 1000, "CSS font-weight is 1 to 1000") };
        Self(W)
    }

    /// The raw value.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

macro_rules! css_unit {
    ($name:ident, $suffix:literal) => {
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!("{}", $suffix), self.0)
            }
        }
    };
}
css_unit!(Px, "px");
css_unit!(Millis, "ms");
css_unit!(FontWeight, "");

/// A length in tenths of an `em`, so `Em::tenths(12)` is `1.2em`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Em(u32);

impl Em {
    /// Wraps a length in tenths of an `em`.
    #[must_use]
    pub const fn tenths(value: u32) -> Self {
        Self(value)
    }
}

impl fmt::Display for Em {
    /// `1.2em`, or `4em` when the tenth is zero.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.0 / 10, self.0 % 10) {
            (whole, 0) => write!(f, "{whole}em"),
            (whole, tenth) => write!(f, "{whole}.{tenth}em"),
        }
    }
}

/// The CSS text of one design token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenValue {
    /// A colour.
    Colour(Rgb),
    /// A length in pixels.
    Px(Px),
    /// A length in `em`.
    Em(Em),
    /// A duration.
    Millis(Millis),
    /// A font weight.
    Weight(FontWeight),
    /// A CSS keyword such as `sans-serif`, `none` or `ease-out`.
    Keyword(&'static str),
}

impl fmt::Display for TokenValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Colour(v) => v.fmt(f),
            Self::Px(v) => v.fmt(f),
            Self::Em(v) => v.fmt(f),
            Self::Millis(v) => v.fmt(f),
            Self::Weight(v) => v.fmt(f),
            Self::Keyword(v) => f.write_str(v),
        }
    }
}

/// Every design token, with today's values (read from `chrome.html`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tokens {
    // Colour.
    /// `--sidebar-bg`.
    pub sidebar_bg: Rgb,
    /// `--surface`.
    pub surface: Rgb,
    /// `--text`.
    pub text: Rgb,
    /// `--text-muted`.
    pub text_muted: Rgb,
    /// `--danger`.
    pub danger: Rgb,
    /// `--border`.
    pub border: Rgb,
    /// `--accent`: the focus ring and the active-tab indicator.
    pub accent: Rgb,
    /// `--user-turn`.
    pub user_turn: Rgb,
    /// `--control`: the face of buttons, inputs, selects and textareas.
    pub control: Rgb,
    /// The `color-scheme` the engine draws its own parts in (popups, scrollbars). Not a CSS token.
    pub scheme: ColorScheme,
    // Typography.
    /// `--font-family`: the bundled private family, then [`Self::font_family_fallback`].
    pub font_family: &'static str,
    /// `--font-family-fallback`.
    pub font_family_fallback: &'static str,
    /// `--font-size-base`.
    pub font_size_base: Px,
    /// `--font-size-small`.
    pub font_size_small: Px,
    /// `--font-size-xsmall`.
    pub font_size_xsmall: Px,
    /// `--font-weight-regular`.
    pub font_weight_regular: FontWeight,
    /// `--font-weight-bold`.
    pub font_weight_bold: FontWeight,
    /// `--status-line`.
    pub status_line: Em,
    /// `--prompt-min-height`.
    pub prompt_min_height: Em,
    // Spacing.
    /// `--space-1`.
    pub space_1: Px,
    /// `--space-2`.
    pub space_2: Px,
    /// `--space-3`.
    pub space_3: Px,
    /// `--space-4`.
    pub space_4: Px,
    /// `--border-width`.
    pub border_width: Px,
    /// `--focus-ring-width`.
    pub focus_ring_width: Px,
    /// `--focus-ring-offset`.
    pub focus_ring_offset: Px,
    /// `--indicator-width`: the active-tab indicator.
    pub indicator_width: Px,
    // Radius.
    /// `--radius-control`.
    pub radius_control: Px,
    // Layout.
    /// `--sidebar-width`.
    pub sidebar_width: Px,
    /// `--card-margin`: inset of the page area, see [`crate::layout::layout`].
    pub card_margin: Px,
    // Elevation.
    /// `--elevation-flat`.
    pub elevation_flat: &'static str,
    // Motion (ADR-0014 C4), used by nothing yet.
    /// `--duration-fade`.
    pub duration_fade: Millis,
    /// `--duration-slide`.
    pub duration_slide: Millis,
    /// `--easing-standard`.
    pub easing_standard: &'static str,
}

/// The design tokens.
pub const TOKENS: Tokens = Tokens {
    sidebar_bg: LIGHT.sidebar_bg,
    surface: LIGHT.surface,
    text: LIGHT.text,
    text_muted: LIGHT.text_muted,
    danger: LIGHT.danger,
    border: LIGHT.border,
    accent: accent_colour(Accent::Blue, Theme::Light),
    user_turn: LIGHT.user_turn,
    control: LIGHT.control,
    scheme: LIGHT.scheme,
    font_family: "\"Vigie Inter\", var(--font-family-fallback)",
    font_family_fallback: "sans-serif",
    font_size_base: Px::new(14),
    font_size_small: Px::new(13),
    font_size_xsmall: Px::new(12),
    font_weight_regular: FontWeight::checked::<400>(),
    font_weight_bold: FontWeight::checked::<700>(),
    status_line: Em::tenths(12),
    prompt_min_height: Em::tenths(40),
    space_1: Px::new(2),
    space_2: Px::new(4),
    space_3: Px::new(6),
    space_4: Px::new(8),
    border_width: Px::new(1),
    focus_ring_width: Px::new(2),
    focus_ring_offset: Px::new(1),
    indicator_width: Px::new(3),
    radius_control: Px::new(4),
    sidebar_width: Px::new(CHROME_WIDTH),
    card_margin: Px::new(12),
    elevation_flat: "none",
    duration_fade: Millis::new(150),
    duration_slide: Millis::new(200),
    easing_standard: "ease-out",
};

impl Tokens {
    /// The colours that do not depend on the accent, as (CSS name without `--`, colour). The
    /// accent is left out by construction: it has its own field and no entry here.
    #[must_use]
    pub const fn theme_colours(&self) -> [(&'static str, Rgb); 8] {
        [
            ("sidebar-bg", self.sidebar_bg),
            ("surface", self.surface),
            ("text", self.text),
            ("text-muted", self.text_muted),
            ("danger", self.danger),
            ("border", self.border),
            ("user-turn", self.user_turn),
            ("control", self.control),
        ]
    }

    /// Every token as (CSS name without `--`, value), for the adapter to emit.
    #[must_use]
    pub const fn entries(&self) -> [(&'static str, TokenValue); 33] {
        use TokenValue::{Colour, Em, Keyword, Millis, Px, Weight};
        [
            ("sidebar-bg", Colour(self.sidebar_bg)),
            ("surface", Colour(self.surface)),
            ("text", Colour(self.text)),
            ("text-muted", Colour(self.text_muted)),
            ("danger", Colour(self.danger)),
            ("border", Colour(self.border)),
            ("accent", Colour(self.accent)),
            ("user-turn", Colour(self.user_turn)),
            ("control", Colour(self.control)),
            ("font-family", Keyword(self.font_family)),
            ("font-family-fallback", Keyword(self.font_family_fallback)),
            ("font-size-base", Px(self.font_size_base)),
            ("font-size-small", Px(self.font_size_small)),
            ("font-size-xsmall", Px(self.font_size_xsmall)),
            ("font-weight-regular", Weight(self.font_weight_regular)),
            ("font-weight-bold", Weight(self.font_weight_bold)),
            ("status-line", Em(self.status_line)),
            ("prompt-min-height", Em(self.prompt_min_height)),
            ("space-1", Px(self.space_1)),
            ("space-2", Px(self.space_2)),
            ("space-3", Px(self.space_3)),
            ("space-4", Px(self.space_4)),
            ("border-width", Px(self.border_width)),
            ("focus-ring-width", Px(self.focus_ring_width)),
            ("focus-ring-offset", Px(self.focus_ring_offset)),
            ("indicator-width", Px(self.indicator_width)),
            ("radius-control", Px(self.radius_control)),
            ("sidebar-width", Px(self.sidebar_width)),
            ("card-margin", Px(self.card_margin)),
            ("elevation-flat", Keyword(self.elevation_flat)),
            ("duration-fade", Millis(self.duration_fade)),
            ("duration-slide", Millis(self.duration_slide)),
            ("easing-standard", Keyword(self.easing_standard)),
        ]
    }
}

/// The colours of one theme; everything else in [`Tokens`] is shared.
struct Palette {
    sidebar_bg: Rgb,
    surface: Rgb,
    text: Rgb,
    text_muted: Rgb,
    danger: Rgb,
    border: Rgb,
    user_turn: Rgb,
    control: Rgb,
    scheme: ColorScheme,
}

const LIGHT: Palette = Palette {
    sidebar_bg: Rgb::new(0xf6, 0xf5, 0xf4),
    surface: Rgb::new(0xff, 0xff, 0xff),
    text: Rgb::new(0x22, 0x22, 0x22),
    text_muted: Rgb::new(0x4a, 0x4a, 0x4a),
    danger: Rgb::new(0x8a, 0x1c, 0x1c),
    border: Rgb::new(0x6b, 0x6b, 0x6b),
    user_turn: Rgb::new(0xe8, 0xee, 0xfc),
    control: Rgb::new(0xff, 0xff, 0xff),
    scheme: ColorScheme::Light,
};

const DARK: Palette = Palette {
    sidebar_bg: Rgb::new(0x1b, 0x1c, 0x1f),
    surface: Rgb::new(0x23, 0x24, 0x28),
    text: Rgb::new(0xec, 0xec, 0xee),
    text_muted: Rgb::new(0xb4, 0xb6, 0xbd),
    danger: Rgb::new(0xff, 0x9b, 0x9b),
    border: Rgb::new(0x8a, 0x8d, 0x96),
    user_turn: Rgb::new(0x2d, 0x35, 0x50),
    control: Rgb::new(0x2c, 0x2d, 0x32),
    scheme: ColorScheme::Dark,
};

const HIGH_CONTRAST: Palette = Palette {
    sidebar_bg: Rgb::new(0x00, 0x00, 0x00),
    surface: Rgb::new(0x00, 0x00, 0x00),
    text: Rgb::new(0xff, 0xff, 0xff),
    text_muted: Rgb::new(0xd0, 0xd0, 0xd0),
    danger: Rgb::new(0xff, 0x9a, 0x9a),
    border: Rgb::new(0xff, 0xff, 0xff),
    user_turn: Rgb::new(0x1c, 0x1c, 0x1c),
    control: Rgb::new(0x00, 0x00, 0x00),
    scheme: ColorScheme::Dark,
};

const SAGE: Palette = Palette {
    sidebar_bg: Rgb::new(0xdf, 0xe6, 0xdc),
    surface: Rgb::new(0xf8, 0xfa, 0xf6),
    text: Rgb::new(0x1f, 0x2a, 0x1f),
    text_muted: Rgb::new(0x43, 0x50, 0x43),
    danger: Rgb::new(0x8a, 0x1c, 0x1c),
    border: Rgb::new(0x5f, 0x6d, 0x5f),
    user_turn: Rgb::new(0xe3, 0xec, 0xd9),
    control: Rgb::new(0xff, 0xff, 0xff),
    scheme: ColorScheme::Light,
};

const fn palette_of(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Light => &LIGHT,
        Theme::Dark => &DARK,
        Theme::HighContrast => &HIGH_CONTRAST,
        Theme::Sage => &SAGE,
    }
}

/// The accent colour in a theme: one per theme, so it reaches 3:1 on every background of that theme.
#[must_use]
pub const fn accent_colour(accent: Accent, theme: Theme) -> Rgb {
    // Light and Sage share the dark-on-light colours. Dark and HighContrast share the
    // light-on-dark ones, except Blue, which differs between them.
    match (accent, theme) {
        (Accent::Blue, Theme::Light | Theme::Sage) => Rgb::new(0x0b, 0x57, 0xd0),
        (Accent::Blue, Theme::Dark) => Rgb::new(0x7f, 0xb0, 0xff),
        (Accent::Blue, Theme::HighContrast) => Rgb::new(0x6c, 0xb6, 0xff),
        (Accent::Teal, Theme::Light | Theme::Sage) => Rgb::new(0x00, 0x69, 0x5c),
        (Accent::Teal, Theme::Dark | Theme::HighContrast) => Rgb::new(0x4f, 0xd1, 0xc0),
        (Accent::Violet, Theme::Light | Theme::Sage) => Rgb::new(0x5b, 0x34, 0xb8),
        (Accent::Violet, Theme::Dark | Theme::HighContrast) => Rgb::new(0xb6, 0x9c, 0xff),
        (Accent::Magenta, Theme::Light | Theme::Sage) => Rgb::new(0xb0, 0x17, 0x6f),
        (Accent::Magenta, Theme::Dark | Theme::HighContrast) => Rgb::new(0xff, 0x8a, 0xcb),
        (Accent::Orange, Theme::Light | Theme::Sage) => Rgb::new(0xa3, 0x3e, 0x00),
        (Accent::Orange, Theme::Dark | Theme::HighContrast) => Rgb::new(0xff, 0xa2, 0x4d),
    }
}

/// Minimum size of a pointer target, WCAG 2.2 SC 2.5.8 (Target Size, Minimum): 24 by 24 CSS px.
pub const TARGET_MIN: Px = Px::new(24);

/// The four spacing steps of a density.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spacing {
    /// `--space-1`.
    pub space_1: Px,
    /// `--space-2`.
    pub space_2: Px,
    /// `--space-3`.
    pub space_3: Px,
    /// `--space-4`.
    pub space_4: Px,
}

/// The spacing values of a density. `Standard` is today's `TOKENS`.
///
/// `Dense` shrinks every step; in `chrome.html` this tightens the tab rows
/// (`li` padding = `space_1`, `#tabs li` left padding = `space_4`, row gap = `space_2`)
/// and every form, header and list that uses `--space-1..4`.
#[must_use]
pub const fn spacing(density: Density) -> Spacing {
    match density {
        Density::Standard => Spacing {
            space_1: TOKENS.space_1,
            space_2: TOKENS.space_2,
            space_3: TOKENS.space_3,
            space_4: TOKENS.space_4,
        },
        Density::Dense => Spacing {
            space_1: Px::new(1),
            space_2: Px::new(2),
            space_3: Px::new(4),
            space_4: Px::new(6),
        },
    }
}

/// The design tokens of a theme and an accent.
#[must_use]
pub const fn tokens(theme: Theme, accent: Accent) -> Tokens {
    let p = palette_of(theme);
    Tokens {
        sidebar_bg: p.sidebar_bg,
        surface: p.surface,
        text: p.text,
        text_muted: p.text_muted,
        danger: p.danger,
        border: p.border,
        accent: accent_colour(accent, theme),
        user_turn: p.user_turn,
        control: p.control,
        scheme: p.scheme,
        ..TOKENS
    }
}

/// Foreground/background pairs the interface may draw, in `theme`. The list is a cross product
/// on purpose (ADR-0015 amendment 1), so a pair such as `border on user-turn` is not unused.
///
/// Not declared, on purpose (ADR-0015 §3): disabled controls (inactive, SC 1.4.3);
/// active-tab background against the sidebar (1.09:1: the state is
/// carried by the bold weight and the accent indicator bar, declared below).
///
/// In [`Theme::HighContrast`] text pairs need 7:1 (SC 1.4.6). `accent on surface` is the
/// active-tab indicator pair.
#[must_use]
pub fn contrast_pairs(theme: Theme, accent: Accent) -> Vec<ContrastPair> {
    pairs_of(&tokens(theme, accent), text_requirement(theme))
}

/// What text pairs must reach in `theme`: 7:1 in high contrast, 4.5:1 elsewhere.
#[must_use]
pub const fn text_requirement(theme: Theme) -> Requirement {
    match theme {
        Theme::HighContrast => Requirement::EnhancedText,
        Theme::Light | Theme::Dark | Theme::Sage => Requirement::NormalText,
    }
}

/// The pairs drawn with `t`, text pairs held to `text`.
fn pairs_of(t: &Tokens, text: Requirement) -> Vec<ContrastPair> {
    let ui = Requirement::NonText;
    let on = ContrastPair::new;
    vec![
        on("text on sidebar-bg", t.text, t.sidebar_bg, text),
        on("text on surface", t.text, t.surface, text),
        on("text on user-turn", t.text, t.user_turn, text),
        on("text on control", t.text, t.control, text),
        on("danger on sidebar-bg", t.danger, t.sidebar_bg, text),
        on("danger on surface", t.danger, t.surface, text),
        on("danger on user-turn", t.danger, t.user_turn, text),
        on("danger on control", t.danger, t.control, text),
        on("text-muted on surface", t.text_muted, t.surface, text),
        on("text-muted on sidebar-bg", t.text_muted, t.sidebar_bg, text),
        on("text-muted on user-turn", t.text_muted, t.user_turn, text),
        on("text-muted on control", t.text_muted, t.control, text),
        on("accent on sidebar-bg", t.accent, t.sidebar_bg, ui),
        on("accent on surface", t.accent, t.surface, ui),
        on("accent on user-turn", t.accent, t.user_turn, ui),
        on("accent on control", t.accent, t.control, ui),
        on("border on surface", t.border, t.surface, ui),
        on("border on sidebar-bg", t.border, t.sidebar_bg, ui),
        on("border on user-turn", t.border, t.user_turn, ui),
        on("border on control", t.border, t.control, ui),
    ]
}

/// A WCAG contrast ratio, between 1 and 21; only built by [`contrast_ratio`] and [`Requirement::minimum`].
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct ContrastRatio(f64);

impl ContrastRatio {
    /// The ratio, `n` in `n:1`.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// What a colour pair must reach (WCAG 2.2 SC 1.4.3, 1.4.6 and 1.4.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// Text under 18 pt (or 14 pt bold): 4.5:1.
    NormalText,
    /// Larger text: 3:1.
    LargeText,
    /// Interface components and graphics: 3:1.
    NonText,
    /// Text at the AAA level: 7:1 (SC 1.4.6).
    EnhancedText,
}

impl Requirement {
    /// Minimum contrast ratio.
    #[must_use]
    pub const fn minimum(self) -> ContrastRatio {
        match self {
            Self::EnhancedText => ContrastRatio(7.0),
            Self::NormalText => ContrastRatio(4.5),
            Self::LargeText | Self::NonText => ContrastRatio(3.0),
        }
    }
}

/// Relative luminance per the WCAG 2.2 glossary (sRGB threshold 0.04045).
fn relative_luminance(colour: Rgb) -> f64 {
    let linear = |v: u8| {
        let c = f64::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(colour.r) + 0.7152 * linear(colour.g) + 0.0722 * linear(colour.b)
}

/// Contrast ratio of two colours, in either order.
#[must_use]
pub fn contrast_ratio(a: Rgb, b: Rgb) -> ContrastRatio {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    ContrastRatio((la.max(lb) + 0.05) / (la.min(lb) + 0.05))
}

/// A named foreground/background pair and the contrast it must reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContrastPair {
    name: &'static str,
    foreground: Rgb,
    background: Rgb,
    requirement: Requirement,
}

/// Rounds down to 2 decimals so a failing ratio never prints as the minimum.
fn floor_2dp(ratio: f64) -> f64 {
    (ratio * 100.0).floor() / 100.0
}

/// A pair that does not reach its requirement.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum ContrastError {
    /// Ratio under the minimum.
    #[error("{name}: contrast {:.2}:1 below {}:1", floor_2dp(.ratio.get()), .minimum.get())]
    TooLow {
        /// Name of the failing pair.
        name: &'static str,
        /// Ratio reached.
        ratio: ContrastRatio,
        /// Ratio required.
        minimum: ContrastRatio,
    },
}

impl ContrastPair {
    /// The foreground colour.
    #[must_use]
    pub const fn foreground(&self) -> Rgb {
        self.foreground
    }

    /// The background colour.
    #[must_use]
    pub const fn background(&self) -> Rgb {
        self.background
    }

    /// The pair's name, `"<foreground token> on <background token>"`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What the pair must reach.
    #[must_use]
    pub const fn requirement(&self) -> Requirement {
        self.requirement
    }

    /// Names a pair and what it must reach.
    #[must_use]
    pub const fn new(
        name: &'static str,
        foreground: Rgb,
        background: Rgb,
        requirement: Requirement,
    ) -> Self {
        Self {
            name,
            foreground,
            background,
            requirement,
        }
    }

    /// # Errors
    /// [`ContrastError::TooLow`] when the ratio is under the requirement's minimum.
    pub fn check(&self) -> Result<(), ContrastError> {
        let ratio = contrast_ratio(self.foreground, self.background);
        let minimum = self.requirement.minimum();
        if ratio >= minimum {
            Ok(())
        } else {
            Err(ContrastError::TooLow {
                name: self.name,
                ratio,
                minimum,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_themes_draw_engine_parts_dark() {
        for (theme, scheme) in [
            (Theme::Light, ColorScheme::Light),
            (Theme::Dark, ColorScheme::Dark),
            (Theme::HighContrast, ColorScheme::Dark),
            (Theme::Sage, ColorScheme::Light),
        ] {
            assert_eq!(tokens(theme, Accent::Blue).scheme, scheme, "{theme:?}");
        }
    }

    #[test]
    fn theme_colours_are_every_colour_but_the_accent() {
        let t = tokens(Theme::Dark, Accent::Teal);
        let theme: Vec<_> = t.theme_colours().iter().map(|(n, _)| *n).collect();
        let colours: Vec<_> = t
            .entries()
            .iter()
            .filter(|(_, v)| matches!(v, TokenValue::Colour(_)))
            .map(|(n, _)| *n)
            .collect();
        assert!(colours.contains(&"accent") && !theme.contains(&"accent"));
        assert_eq!(theme.len() + 1, colours.len());
        assert!(theme.iter().all(|n| colours.contains(n)));
    }

    const BLACK: Rgb = Rgb::new(0, 0, 0);
    const WHITE: Rgb = Rgb::new(255, 255, 255);

    fn hex(v: u32) -> Rgb {
        let [_, r, g, b] = v.to_be_bytes();
        Rgb::new(r, g, b)
    }

    fn rounded(a: u32, b: u32) -> f64 {
        (contrast_ratio(hex(a), hex(b)).get() * 100.0).round() / 100.0
    }

    #[test]
    fn black_white_is_21_either_order() {
        assert!((contrast_ratio(BLACK, WHITE).get() - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(WHITE, BLACK).get() - 21.0).abs() < 1e-9);
    }

    #[test]
    fn same_colour_is_one() {
        assert!((contrast_ratio(WHITE, WHITE).get() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn adr_values() {
        assert!((rounded(0x22_2222, 0xf6_f5f4) - 14.61).abs() < 1e-9);
        assert!((rounded(0x6b_6b6b, 0xf6_f5f4) - 4.89).abs() < 1e-9);
        assert!((rounded(0x0b_57d0, 0xff_ffff) - 6.39).abs() < 1e-9);
    }

    #[test]
    fn luminance_threshold_both_sides() {
        let grey = |v: u8| relative_luminance(Rgb::new(v, v, v));
        let linear = |v: f64| v / 255.0 / 12.92;
        let power = |v: f64| ((v / 255.0 + 0.055) / 1.055).powf(2.4);
        assert!((grey(10) - linear(10.0)).abs() < 1e-12);
        assert!((grey(11) - power(11.0)).abs() < 1e-12);
        // No 8-bit channel lies between the 0.03928 and 0.04045 thresholds
        // (10.02/255 and 10.31/255), so no `Rgb` can tell them apart.
    }

    fn pair(fg: u32, req: Requirement) -> ContrastPair {
        ContrastPair::new("p", hex(fg), WHITE, req)
    }

    #[test]
    fn normal_text_boundary() {
        // #767676 on white is 4.54:1, #777777 is 4.48:1.
        assert_eq!(pair(0x76_7676, Requirement::NormalText).check(), Ok(()));
        match pair(0x77_7777, Requirement::NormalText).check() {
            Err(ContrastError::TooLow {
                name,
                ratio,
                minimum,
            }) => {
                assert_eq!(name, "p");
                assert!(ratio.get() < 4.5);
                assert!((minimum.get() - 4.5).abs() < f64::EPSILON);
            }
            Ok(()) => panic!("expected TooLow"),
        }
    }

    #[test]
    fn three_to_one_boundary() {
        // #949494 on white is 3.03:1, #959595 is 2.99:1.
        for req in [Requirement::LargeText, Requirement::NonText] {
            assert_eq!(pair(0x94_9494, req).check(), Ok(()));
            assert!(matches!(
                pair(0x95_9595, req).check(),
                Err(ContrastError::TooLow { .. })
            ));
        }
    }

    #[test]
    fn error_message() {
        let err = pair(0x77_7777, Requirement::NormalText)
            .check()
            .unwrap_err();
        assert_eq!(err.to_string(), "p: contrast 4.47:1 below 4.5:1");
    }

    #[test]
    fn error_message_rounds_down_near_minimum() {
        // #1b8577 on white is 4.4987:1, which would round up to 4.50.
        let err = pair(0x1b_8577, Requirement::NormalText)
            .check()
            .unwrap_err();
        assert_eq!(err.to_string(), "p: contrast 4.49:1 below 4.5:1");
    }

    #[test]
    fn display_is_lowercase_hex() {
        assert_eq!(Rgb::new(0x0b, 0x57, 0xd0).to_string(), "#0b57d0");
        assert_eq!(Rgb::new(0xAB, 0, 1).to_string(), "#ab0001");
    }

    #[test]
    fn channel_accessors_return_each_channel() {
        let c = Rgb::new(0x0b, 0x57, 0xd0);
        assert_eq!((c.r(), c.g(), c.b()), (0x0b, 0x57, 0xd0));
    }

    #[test]
    fn near_white_just_above_one() {
        let r = contrast_ratio(WHITE, Rgb::new(254, 254, 254)).get();
        assert!(r > 1.0 && r < 1.01);
    }

    #[test]
    fn scalars_round_trip() {
        assert_eq!(Px::new(3).get(), 3);
        assert_eq!(Millis::new(150).get(), 150);
        assert_eq!(FontWeight::checked::<600>().get(), 600);
    }

    #[test]
    fn all_declared_pairs_pass() {
        for theme in Theme::ALL {
            for accent in Accent::ALL {
                for pair in contrast_pairs(*theme, *accent) {
                    assert_eq!(pair.check(), Ok(()), "{} {}", theme.name(), accent.name());
                }
            }
        }
    }

    #[test]
    fn light_tokens_are_the_default_tokens() {
        assert_eq!(tokens(Theme::Light, Accent::Blue), TOKENS);
    }

    #[test]
    fn high_contrast_text_pairs_need_7_to_1() {
        let pairs = contrast_pairs(Theme::HighContrast, Accent::Blue);
        let texts: Vec<_> = pairs
            .iter()
            .filter(|p| {
                ["text on", "danger on", "text-muted on"]
                    .iter()
                    .any(|prefix| p.name().starts_with(prefix))
            })
            .collect();
        assert_ne!(texts.len(), 0);
        for pair in texts {
            assert_eq!(pair.requirement(), Requirement::EnhancedText);
            assert_eq!(pair.check(), Ok(()));
        }
    }

    #[test]
    fn enhanced_text_boundary() {
        let check = |grey: u8| {
            ContrastPair::new(
                "p",
                Rgb::new(grey, grey, grey),
                WHITE,
                Requirement::EnhancedText,
            )
            .check()
        };
        assert_eq!(check(0x59), Ok(()));
        assert!(check(0x5a).is_err());
    }

    #[test]
    fn identical_text_and_surface_fail_naming_the_pair() {
        let t = Tokens {
            text: TOKENS.surface,
            ..TOKENS
        };
        let pairs = pairs_of(&t, Requirement::NormalText);
        let pair = pairs
            .iter()
            .find(|p| p.name() == "text on surface")
            .expect("pair derived");
        assert!(matches!(
            pair.check(),
            Err(ContrastError::TooLow {
                name: "text on surface",
                ..
            })
        ));
    }

    #[test]
    fn accent_equal_to_sidebar_fails_naming_the_indicator_pair() {
        let t = Tokens {
            accent: TOKENS.sidebar_bg,
            ..TOKENS
        };
        let failed: Vec<_> = pairs_of(&t, Requirement::NormalText)
            .iter()
            .filter_map(|p| p.check().err())
            .collect();
        assert!(failed.iter().any(|e| matches!(
            e,
            ContrastError::TooLow {
                name: "accent on sidebar-bg",
                ..
            }
        )));
    }

    #[test]
    fn indicator_pair_is_declared_once_as_non_text() {
        let pairs = contrast_pairs(Theme::Light, Accent::Blue);
        let found: Vec<_> = pairs
            .iter()
            .filter(|p| p.name() == "accent on sidebar-bg")
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].requirement(), Requirement::NonText);
    }

    #[test]
    fn pairs_are_named_after_their_colours_and_declared_once() {
        for theme in Theme::ALL {
            for accent in Accent::ALL {
                let entries = tokens(*theme, *accent).entries();
                let colour = |n: &str| {
                    entries.iter().find_map(|(name, v)| match v {
                        TokenValue::Colour(c) if *name == n => Some(*c),
                        TokenValue::Colour(_)
                        | TokenValue::Px(_)
                        | TokenValue::Em(_)
                        | TokenValue::Millis(_)
                        | TokenValue::Weight(_)
                        | TokenValue::Keyword(_) => None,
                    })
                };
                let mut seen: Vec<&str> = Vec::new();
                for p in contrast_pairs(*theme, *accent) {
                    let ctx = format!("{theme:?} {accent:?}: {}", p.name());
                    let (f, b) = p.name().split_once(" on ").expect(&ctx);
                    assert_eq!(colour(f), Some(p.foreground()), "{ctx}");
                    assert_eq!(colour(b), Some(p.background()), "{ctx}");
                    assert!(!seen.contains(&p.name()), "duplicate {ctx}");
                    seen.push(p.name());
                }
            }
        }
    }

    #[test]
    fn text_pairs_need_at_least_4_5_in_every_theme() {
        for theme in Theme::ALL {
            let pairs = contrast_pairs(*theme, Accent::Blue);
            let text = pairs.iter().find(|p| p.name() == "text on surface");
            let min = text.map(|p| p.requirement().minimum());
            assert!(min >= Some(Requirement::NormalText.minimum()), "{theme:?}");
        }
    }

    #[test]
    fn sidebar_width_is_chrome_width() {
        assert_eq!(TOKENS.sidebar_width, Px::new(CHROME_WIDTH));
    }

    fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }

    #[test]
    fn token_names_are_unique_kebab_case() {
        let entries = TOKENS.entries();
        for (i, (name, _)) in entries.iter().enumerate() {
            assert!(valid_name(name), "{name}");
            assert!(entries.iter().skip(i + 1).all(|(other, _)| other != name));
        }
    }

    #[test]
    fn name_check_rejects_bad_names() {
        for bad in ["", "Text", "a b", "a;b", "a_b"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn values_display_as_css() {
        let css = |n: &str| {
            TOKENS
                .entries()
                .iter()
                .find(|(name, _)| *name == n)
                .map(|(_, v)| v.to_string())
        };
        assert_eq!(css("sidebar-bg").as_deref(), Some("#f6f5f4"));
        assert_eq!(css("font-size-base").as_deref(), Some("14px"));
        assert_eq!(css("duration-fade").as_deref(), Some("150ms"));
        assert_eq!(css("font-weight-bold").as_deref(), Some("700"));
        assert_eq!(css("status-line").as_deref(), Some("1.2em"));
        assert_eq!(css("prompt-min-height").as_deref(), Some("4em"));
        assert_eq!(css("elevation-flat").as_deref(), Some("none"));
        assert_eq!(css("sidebar-width").as_deref(), Some("300px"));
        assert_eq!(css("card-margin").as_deref(), Some("12px"));
        assert_eq!(css("card-radius"), None);
    }

    #[test]
    fn target_min_is_24() {
        assert_eq!(TARGET_MIN.get(), 24);
    }

    #[test]
    fn standard_spacing_is_tokens() {
        let s = spacing(Density::Standard);
        assert_eq!(
            (s.space_1, s.space_2, s.space_3, s.space_4),
            (
                TOKENS.space_1,
                TOKENS.space_2,
                TOKENS.space_3,
                TOKENS.space_4
            )
        );
    }

    #[test]
    fn dense_spacing_tightens_tab_row() {
        let (d, s) = (spacing(Density::Dense), spacing(Density::Standard));
        assert!(d.space_1 < s.space_1); // li padding
        assert!(d.space_4 < s.space_4); // #tabs li left padding
        assert!(d.space_2 <= s.space_2 && d.space_3 <= s.space_3);
    }

    #[test]
    fn spacing_is_non_decreasing() {
        for d in Density::ALL {
            let s = spacing(*d);
            assert!(s.space_1 <= s.space_2 && s.space_2 <= s.space_3 && s.space_3 <= s.space_4);
        }
    }

    proptest::proptest! {
        #[test]
        fn ratio_bounds_and_symmetry(a: (u8, u8, u8), b: (u8, u8, u8)) {
            let (a, b) = (Rgb::new(a.0, a.1, a.2), Rgb::new(b.0, b.1, b.2));
            let ab = contrast_ratio(a, b).get();
            proptest::prop_assert!((1.0..=21.0 + 1e-9).contains(&ab));
            proptest::prop_assert!((ab - contrast_ratio(b, a).get()).abs() < 1e-12);
        }

        #[test]
        fn luminance_in_range_and_monotonic(r: u8, g: u8, b: u8) {
            let l = relative_luminance(Rgb::new(r, g, b));
            proptest::prop_assert!((0.0..=1.0 + 1e-12).contains(&l));
            proptest::prop_assert!(relative_luminance(Rgb::new(r.saturating_add(1), g, b)) >= l);
            proptest::prop_assert!(relative_luminance(Rgb::new(r, g.saturating_add(1), b)) >= l);
            proptest::prop_assert!(relative_luminance(Rgb::new(r, g, b.saturating_add(1))) >= l);
        }
    }
}
