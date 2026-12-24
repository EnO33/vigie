//! Window layout: a 300 px chrome on the left, pages on the right (the whole window when the
//! chrome overlays them); the AI panel widens the chrome.

use crate::design::Px;
use crate::ports::{PageArea, PageAreaError};

/// Fixed chrome width without the AI panel, in pixels.
pub const CHROME_WIDTH: u32 = 300;

/// The two areas of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Chrome (tabs, address, assistant, AI panel when open).
    pub chrome: PageArea,
    /// Web pages.
    pub pages: PageArea,
    /// Panel state actually applied: `Closed` when an open panel did not fit.
    pub panel: PanelState,
}

/// Width the AI panel adds to the chrome when open, in pixels.
pub const AI_PANEL_WIDTH: u32 = 380;

/// Narrowest the AI panel may get while open, in pixels (ADR-0013 §1).
pub const AI_PANEL_MIN_WIDTH: u32 = 200;

/// Narrowest the pages may get, in pixels.
pub const MIN_PAGES_WIDTH: u32 = 1;

/// Why a window cannot be laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// The window does not leave at least [`MIN_PAGES_WIDTH`] px of pages (beside the chrome when
    /// docked).
    #[error("window too narrow: {width} px")]
    TooNarrow {
        /// Width provided.
        width: u32,
    },
    /// The computed area is invalid (see [`PageAreaError`]).
    #[error(transparent)]
    Area(#[from] PageAreaError),
}

/// How the chrome relates to the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeMode {
    /// The chrome pushes the pages to its right.
    Docked,
    /// The chrome floats over the pages, which are laid out as if it were 0 px wide.
    Overlay,
}

/// Whether the AI panel is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelState {
    /// Panel hidden.
    Closed,
    /// Panel shown beside the chrome.
    Open,
}

/// Chrome width with the AI panel fully open, in pixels.
const OPEN_CHROME_WIDTH: u32 = CHROME_WIDTH + AI_PANEL_WIDTH; // overflow = compile error

/// Splits a window of `width` × `height` logical (CSS) pixels.
///
/// When the panel is open the chrome grows by [`AI_PANEL_WIDTH`], shrinking
/// the panel if needed so the pages keep [`MIN_PAGES_WIDTH`]. If the panel
/// would get less than [`AI_PANEL_MIN_WIDTH`], it is not shown: the chrome is
/// [`CHROME_WIDTH`] wide and [`Layout::panel`] is `Closed`, so the caller can
/// close the panel and move the focus.
///
/// In [`ChromeMode::Overlay`] the chrome and panel are the same, but the pages span the whole
/// window width (as if the chrome were 0 px wide).
///
/// The pages are then inset by `card_margin` on all four sides (the chrome is unchanged), after
/// the panel decision. The margin never causes an error: it is reduced per axis to what still
/// leaves [`MIN_PAGES_WIDTH`] of width and 1 px of height.
///
/// # Errors
///
/// [`LayoutError::Area`] if the computed area is invalid (see [`PageAreaError`]),
/// [`LayoutError::TooNarrow`] if the window does not leave [`MIN_PAGES_WIDTH`] px beside the
/// chrome.
pub fn layout(
    width: u32,
    height: u32,
    panel: PanelState,
    card_margin: Px,
    mode: ChromeMode,
) -> Result<Layout, LayoutError> {
    let max_chrome = width
        .checked_sub(MIN_PAGES_WIDTH)
        .filter(|w| *w >= CHROME_WIDTH)
        .ok_or(LayoutError::TooNarrow { width })?;
    let open_chrome = OPEN_CHROME_WIDTH.min(max_chrome);
    let fits = open_chrome.saturating_sub(CHROME_WIDTH) >= AI_PANEL_MIN_WIDTH;
    let (chrome_width, panel) = if panel == PanelState::Open && fits {
        (open_chrome, PanelState::Open)
    } else {
        (CHROME_WIDTH, PanelState::Closed)
    };
    let docked_inset = match mode {
        ChromeMode::Docked => chrome_width,
        ChromeMode::Overlay => 0,
    };
    // Cannot underflow: `chrome_width <= max_chrome < width`.
    let pages_width = width.saturating_sub(docked_inset);
    let margin = card_margin.get();
    let mx = margin.min(pages_width.saturating_sub(MIN_PAGES_WIDTH) / 2);
    let my = margin.min(height.saturating_sub(1) / 2);
    Ok(Layout {
        chrome: PageArea::new(0, 0, chrome_width, height)?,
        pages: PageArea::new(
            docked_inset.saturating_add(mx),
            my,
            pages_width.saturating_sub(mx.saturating_mul(2)),
            height.saturating_sub(my.saturating_mul(2)),
        )?,
        panel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn area(x: u32, w: u32, h: u32) -> PageArea {
        PageArea::new(x, 0, w, h).unwrap()
    }

    #[test]
    fn standard_window() {
        let l = layout(
            1024,
            768,
            PanelState::Closed,
            Px::new(0),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(l.chrome, area(0, 300, 768));
        assert_eq!(l.pages, area(300, 724, 768));
    }

    #[test]
    fn open_panel_widens_chrome() {
        let l = layout(1024, 768, PanelState::Open, Px::new(0), ChromeMode::Docked).unwrap();
        assert_eq!(l.chrome, area(0, 680, 768));
        assert_eq!(l.pages, area(680, 344, 768));
    }

    #[test]
    fn open_panel_shrinks_down_to_its_minimum() {
        // Exactly AI_PANEL_MIN_WIDTH px for the panel.
        let w = CHROME_WIDTH + AI_PANEL_MIN_WIDTH + MIN_PAGES_WIDTH;
        let l = layout(w, 768, PanelState::Open, Px::new(0), ChromeMode::Docked).unwrap();
        assert_eq!(l.panel, PanelState::Open);
        assert_eq!(l.chrome.width(), CHROME_WIDTH + AI_PANEL_MIN_WIDTH);
        assert_eq!(
            l.pages,
            area(CHROME_WIDTH + AI_PANEL_MIN_WIDTH, MIN_PAGES_WIDTH, 768)
        );
    }

    #[test]
    fn open_panel_below_minimum_is_closed() {
        let w = CHROME_WIDTH + AI_PANEL_MIN_WIDTH + MIN_PAGES_WIDTH - 1;
        let l = layout(w, 768, PanelState::Open, Px::new(0), ChromeMode::Docked).unwrap();
        assert_eq!(l.panel, PanelState::Closed);
        assert_eq!(l.chrome, area(0, CHROME_WIDTH, 768));
        assert_eq!(l.pages, area(CHROME_WIDTH, w - CHROME_WIDTH, 768));
    }

    #[test]
    fn open_panel_full_width_boundary() {
        let full = CHROME_WIDTH + AI_PANEL_WIDTH;
        let l = layout(
            full + MIN_PAGES_WIDTH - 1,
            768,
            PanelState::Open,
            Px::new(0),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(l.chrome.width(), full - 1);
        assert_eq!(l.panel, PanelState::Open);
        let exact = layout(
            full + MIN_PAGES_WIDTH,
            768,
            PanelState::Open,
            Px::new(0),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(exact.chrome.width(), full);
        assert_eq!(exact.panel, PanelState::Open);
    }

    #[test]
    fn closed_panel_stays_closed() {
        let l = layout(
            1024,
            768,
            PanelState::Closed,
            Px::new(0),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(l.panel, PanelState::Closed);
    }

    #[test]
    fn narrow_window_is_refused() {
        for panel in [PanelState::Closed, PanelState::Open] {
            for w in [0, 1, 10, 299, 300] {
                assert_eq!(
                    layout(w, 768, panel, Px::new(0), ChromeMode::Docked),
                    Err(LayoutError::TooNarrow { width: w })
                );
            }
        }
    }

    #[test]
    fn empty_height_is_refused() {
        for panel in [PanelState::Closed, PanelState::Open] {
            assert_eq!(
                layout(1024, 0, panel, Px::new(0), ChromeMode::Docked),
                Err(LayoutError::Area(PageAreaError::Empty))
            );
        }
    }

    #[test]
    fn edges() {
        assert_eq!(
            layout(301, 1, PanelState::Closed, Px::new(0), ChromeMode::Docked)
                .unwrap()
                .pages
                .width(),
            1
        );
        assert_eq!(
            layout(
                u32::MAX,
                u32::MAX,
                PanelState::Closed,
                Px::new(0),
                ChromeMode::Docked
            )
            .unwrap()
            .pages
            .width(),
            u32::MAX - 300
        );
        assert_eq!(
            layout(
                u32::MAX,
                u32::MAX,
                PanelState::Open,
                Px::new(0),
                ChromeMode::Docked
            )
            .unwrap()
            .pages
            .width(),
            u32::MAX - 680
        );
    }

    #[test]
    fn margin_insets_pages() {
        let l = layout(
            1024,
            768,
            PanelState::Closed,
            Px::new(12),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(l.chrome, area(0, 300, 768));
        assert_eq!(l.pages, PageArea::new(312, 12, 700, 744).unwrap());
    }

    #[test]
    fn margin_applies_with_open_panel() {
        let l = layout(1024, 768, PanelState::Open, Px::new(12), ChromeMode::Docked).unwrap();
        assert_eq!(l.chrome, area(0, 680, 768));
        assert_eq!(l.pages, PageArea::new(692, 12, 320, 744).unwrap());
    }

    #[test]
    fn margin_shrinks_in_small_windows() {
        let l = layout(310, 5, PanelState::Closed, Px::new(12), ChromeMode::Docked).unwrap();
        assert_eq!(l.pages, PageArea::new(304, 2, 2, 1).unwrap());
        let tiny = layout(301, 1, PanelState::Closed, Px::new(12), ChromeMode::Docked).unwrap();
        assert_eq!(tiny.pages, PageArea::new(300, 0, 1, 1).unwrap());
        assert_eq!(
            layout(1024, 0, PanelState::Closed, Px::new(12), ChromeMode::Docked),
            Err(LayoutError::Area(PageAreaError::Empty))
        );
    }

    fn overlay(w: u32, h: u32, panel: PanelState, m: u32) -> Result<Layout, LayoutError> {
        layout(w, h, panel, Px::new(m), ChromeMode::Overlay)
    }

    #[test]
    fn overlay_pages_span_the_window() {
        let l = overlay(1024, 768, PanelState::Closed, 0).unwrap();
        assert_eq!(l.chrome, area(0, 300, 768));
        assert_eq!(l.pages, area(0, 1024, 768));
        let m = overlay(1024, 768, PanelState::Closed, 12).unwrap();
        assert_eq!(m.pages, PageArea::new(12, 12, 1000, 744).unwrap());
    }

    #[test]
    fn overlay_open_panel_keeps_pages() {
        let closed = overlay(1024, 768, PanelState::Closed, 0).unwrap();
        let open = overlay(1024, 768, PanelState::Open, 0).unwrap();
        assert_eq!(open.chrome.width(), 680);
        assert_eq!(open.panel, PanelState::Open);
        assert_eq!(open.pages, closed.pages);
    }

    #[test]
    fn overlay_refuses_narrow_and_empty() {
        for w in [0, 1, 300] {
            assert_eq!(
                overlay(w, 768, PanelState::Closed, 0),
                Err(LayoutError::TooNarrow { width: w })
            );
        }
        assert_eq!(
            overlay(1024, 0, PanelState::Closed, 0),
            Err(LayoutError::Area(PageAreaError::Empty))
        );
    }

    #[test]
    fn overlay_extreme_sizes() {
        let l = overlay(u32::MAX, u32::MAX, PanelState::Open, 0).unwrap();
        assert_eq!(l.pages.width(), u32::MAX);
        let m = overlay(u32::MAX, u32::MAX, PanelState::Open, u32::MAX).unwrap();
        assert_eq!(
            m.pages,
            PageArea::new(2_147_483_647, 2_147_483_647, 1, 1).unwrap()
        );
        // 2 * margin overflows u32: the margin is reduced, not wrapped.
        let h = overlay(u32::MAX, 768, PanelState::Closed, 1 << 31).unwrap();
        assert_eq!(h.pages.x(), 2_147_483_647);
    }

    #[test]
    fn overlay_cutoff_is_301() {
        assert_eq!(
            overlay(301, 768, PanelState::Closed, 0).unwrap().pages,
            area(0, 301, 768)
        );
    }

    proptest! {
        #[test]
        fn overlay_matches_docked_chrome_and_ignores_panel(
            width in 301..=u32::MAX, height in 1..=u32::MAX, margin: u32, open: bool,
        ) {
            let panel = if open { PanelState::Open } else { PanelState::Closed };
            let d = layout(width, height, panel, Px::new(margin), ChromeMode::Docked).unwrap();
            let o = overlay(width, height, panel, margin).unwrap();
            let other = overlay(width, height, PanelState::Closed, margin).unwrap();
            prop_assert_eq!(o.chrome, d.chrome);
            prop_assert_eq!(o.panel, d.panel);
            prop_assert_eq!(o.pages, other.pages);
            prop_assert!(o.pages.x().checked_add(o.pages.width()).is_some_and(|e| e <= width));
            prop_assert!(o.pages.y().checked_add(o.pages.height()).is_some_and(|e| e <= height));
            let right = width.saturating_sub(o.pages.x()).saturating_sub(o.pages.width());
            prop_assert_eq!(o.pages.x(), right);
            if margin
                .checked_mul(2)
                .and_then(|n| n.checked_add(MIN_PAGES_WIDTH))
                .is_some_and(|n| width >= n)
            {
                prop_assert_eq!(o.pages.x(), margin);
            }
        }
    }

    proptest! {
        #[test]
        fn margin_keeps_pages_inside(
            width in 301..=u32::MAX, height in 1..=u32::MAX, margin: u32, open: bool,
        ) {
            let panel = if open { PanelState::Open } else { PanelState::Closed };
            let base = layout(width, height, panel, Px::new(0), ChromeMode::Docked).unwrap();
            let l = layout(width, height, panel, Px::new(margin), ChromeMode::Docked).unwrap();
            prop_assert_eq!(l.chrome, base.chrome);
            prop_assert_eq!(l.panel, base.panel);
            prop_assert!(l.pages.x() >= l.chrome.width());
            prop_assert!(l.pages.width() >= MIN_PAGES_WIDTH && l.pages.height() >= 1);
            prop_assert!(l.pages.x().checked_add(l.pages.width()).is_some_and(|e| e <= width));
            prop_assert!(l.pages.y().checked_add(l.pages.height()).is_some_and(|e| e <= height));
        }

        #[test]
        fn margin_inset_is_symmetric(
            width in 301..=u32::MAX, height in 1..=u32::MAX, margin: u32, open: bool,
        ) {
            let panel = if open { PanelState::Open } else { PanelState::Closed };
            let l = layout(width, height, panel, Px::new(margin), ChromeMode::Docked).unwrap();
            let left = l.pages.x().saturating_sub(l.chrome.width());
            let right = width
                .saturating_sub(l.pages.x())
                .saturating_sub(l.pages.width());
            let bottom = height
                .saturating_sub(l.pages.y())
                .saturating_sub(l.pages.height());
            prop_assert_eq!(left, right);
            prop_assert_eq!(l.pages.y(), bottom);
            let needed = margin.saturating_mul(2).saturating_add(MIN_PAGES_WIDTH);
            if width.saturating_sub(l.chrome.width()) >= needed {
                prop_assert_eq!(left, margin);
            }
        }

        #[test]
        fn areas_tile_the_window(width in 301..=u32::MAX, height in 1..=u32::MAX, open: bool) {
            let panel = if open { PanelState::Open } else { PanelState::Closed };
            let l = layout(width, height, panel, Px::new(0), ChromeMode::Docked).unwrap();
            prop_assert_eq!(l.chrome.width().checked_add(l.pages.width()), Some(width));
            prop_assert_eq!(l.pages.x(), l.chrome.width());
            let expected = match l.panel {
                PanelState::Closed => CHROME_WIDTH,
                PanelState::Open => l.chrome.width(),
            };
            prop_assert_eq!(l.chrome.width(), expected);
            if l.panel == PanelState::Open {
                prop_assert!(open);
                prop_assert!(l.chrome.width().saturating_sub(CHROME_WIDTH) >= AI_PANEL_MIN_WIDTH);
                prop_assert!(l.chrome.width() <= CHROME_WIDTH + AI_PANEL_WIDTH);
            } else if open {
                prop_assert!(width.saturating_sub(MIN_PAGES_WIDTH + CHROME_WIDTH) < AI_PANEL_MIN_WIDTH);
            }
            prop_assert!(l.chrome.width() >= 300);
            prop_assert!(l.pages.width() >= 1);
        }
    }
}
