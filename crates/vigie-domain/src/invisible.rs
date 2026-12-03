//! The one list of characters that draw nothing, shared by the address bar and page titles.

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

/// Control, ignorable or interlinear-annotation character: nothing on screen.
pub(crate) fn is_invisible(c: char) -> bool {
    c.is_control()
        || ('\u{FFF9}'..='\u{FFFB}').contains(&c)
        || DEFAULT_IGNORABLE
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&c))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::DEFAULT_IGNORABLE;

    // Written independently of the production table.
    pub(crate) const REFERENCE: &[(u32, u32)] = &[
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
}
