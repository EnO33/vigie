//! Design-system value types and WCAG 2.2 contrast functions (ADR-0015 §1, §3).

use std::fmt;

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

macro_rules! scalar {
    ($(#[$doc:meta])* $name:ident, $inner:ty) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($inner);

        impl $name {
            /// Wraps the raw value.
            #[must_use]
            pub const fn new(value: $inner) -> Self {
                Self(value)
            }

            /// The raw value.
            #[must_use]
            pub const fn get(self) -> $inner {
                self.0
            }
        }
    };
}

scalar!(
    /// A length in CSS pixels.
    Px,
    u32
);
scalar!(
    /// A duration in milliseconds.
    Millis,
    u32
);
scalar!(
    /// A CSS font weight.
    FontWeight,
    u16
);

/// A WCAG contrast ratio, between 1 and 21; only built by [`contrast_ratio`].
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct ContrastRatio(f64);

impl ContrastRatio {
    /// The ratio, `n` in `n:1`.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// What a colour pair must reach (WCAG 2.2 SC 1.4.3 and 1.4.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// Text under 18 pt (or 14 pt bold): 4.5:1.
    NormalText,
    /// Larger text: 3:1.
    LargeText,
    /// Interface components and graphics: 3:1.
    NonText,
}

impl Requirement {
    /// Minimum contrast ratio.
    #[must_use]
    pub const fn minimum(self) -> f64 {
        match self {
            Self::NormalText => 4.5,
            Self::LargeText | Self::NonText => 3.0,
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
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    ContrastRatio((lighter + 0.05) / (darker + 0.05))
}

/// A named foreground/background pair and the contrast it must reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContrastPair {
    name: &'static str,
    foreground: Rgb,
    background: Rgb,
    requirement: Requirement,
}

/// A pair that does not reach its requirement.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum ContrastError {
    /// Ratio under the minimum.
    #[error("{name}: contrast {ratio:.2}:1 below {minimum}:1")]
    TooLow {
        /// Name of the failing pair.
        name: &'static str,
        /// Ratio reached.
        ratio: f64,
        /// Ratio required.
        minimum: f64,
    },
}

impl ContrastPair {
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
        let ratio = contrast_ratio(self.foreground, self.background).get();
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
        // The old 0.03928 threshold would give a different, non-matching value here.
        assert!((grey(11) - linear(11.0)).abs() > 1e-6);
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
                assert!(ratio < 4.5);
                assert!((minimum - 4.5).abs() < f64::EPSILON);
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
        assert!(
            err.to_string()
                .starts_with("p: contrast 4.48:1 below 4.5:1")
        );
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
        assert_eq!(FontWeight::new(600).get(), 600);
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
