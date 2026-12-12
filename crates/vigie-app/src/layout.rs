//! Window layout: a 300 px chrome on the left, pages on the right; the AI panel widens the chrome.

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
}

/// Width the AI panel adds to the chrome when open, in pixels.
pub const AI_PANEL_WIDTH: u32 = 380;

/// Narrowest the pages may get, in pixels.
const MIN_PAGES_WIDTH: u32 = 1;

/// Whether the AI panel is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelState {
    /// Panel hidden.
    Closed,
    /// Panel shown beside the chrome.
    Open,
}

/// Splits a window of `width` × `height` pixels.
///
/// When the panel is open the chrome grows by [`AI_PANEL_WIDTH`], shrinking
/// the panel if needed so the pages keep [`MIN_PAGES_WIDTH`].
///
/// # Errors
///
/// [`PageAreaError::Empty`] if the height is zero,
/// [`PageAreaError::TooNarrow`] if the width does not exceed [`CHROME_WIDTH`].
pub fn layout(width: u32, height: u32, panel: PanelState) -> Result<Layout, PageAreaError> {
    let max_chrome = width
        .checked_sub(MIN_PAGES_WIDTH)
        .filter(|w| *w >= CHROME_WIDTH)
        .ok_or(PageAreaError::TooNarrow { width })?;
    let wanted = match panel {
        PanelState::Closed => CHROME_WIDTH,
        PanelState::Open => CHROME_WIDTH.saturating_add(AI_PANEL_WIDTH),
    };
    let chrome_width = wanted.min(max_chrome);
    Ok(Layout {
        chrome: PageArea::new(0, 0, chrome_width, height)?,
        pages: PageArea::new(chrome_width, 0, width.saturating_sub(chrome_width), height)?,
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
        let l = layout(1024, 768, PanelState::Closed).unwrap();
        assert_eq!(l.chrome, area(0, 300, 768));
        assert_eq!(l.pages, area(300, 724, 768));
    }

    #[test]
    fn open_panel_widens_chrome() {
        let l = layout(1024, 768, PanelState::Open).unwrap();
        assert_eq!(l.chrome, area(0, 680, 768));
        assert_eq!(l.pages, area(680, 344, 768));
    }

    #[test]
    fn open_panel_shrinks_to_keep_one_pixel_of_pages() {
        let l = layout(500, 768, PanelState::Open).unwrap();
        assert_eq!(l.chrome, area(0, 499, 768));
        assert_eq!(l.pages, area(499, 1, 768));
    }

    #[test]
    fn narrow_window_is_refused() {
        for panel in [PanelState::Closed, PanelState::Open] {
            for w in [0, 1, 10, 299, 300] {
                assert_eq!(
                    layout(w, 768, panel),
                    Err(PageAreaError::TooNarrow { width: w })
                );
            }
        }
    }

    #[test]
    fn empty_height_is_refused() {
        for panel in [PanelState::Closed, PanelState::Open] {
            assert_eq!(layout(1024, 0, panel), Err(PageAreaError::Empty));
        }
    }

    #[test]
    fn edges() {
        assert_eq!(layout(301, 1, PanelState::Closed).unwrap().pages.width(), 1);
        assert_eq!(
            layout(u32::MAX, u32::MAX, PanelState::Closed)
                .unwrap()
                .pages
                .width(),
            u32::MAX - 300
        );
        assert_eq!(
            layout(u32::MAX, u32::MAX, PanelState::Open)
                .unwrap()
                .pages
                .width(),
            u32::MAX - 680
        );
    }

    proptest! {
        #[test]
        fn areas_tile_the_window(width in 301..=u32::MAX, height in 1..=u32::MAX, open: bool) {
            let panel = if open { PanelState::Open } else { PanelState::Closed };
            let l = layout(width, height, panel).unwrap();
            prop_assert_eq!(l.chrome.width().checked_add(l.pages.width()), Some(width));
            prop_assert_eq!(l.pages.x(), l.chrome.width());
            prop_assert!(l.chrome.width() >= 300);
            prop_assert!(l.pages.width() >= 1);
        }
    }
}
