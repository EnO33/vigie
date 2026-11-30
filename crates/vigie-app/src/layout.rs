//! Mise en page de la fenêtre : barre de 300 px à gauche, pages à droite.

use crate::ports::{PageArea, PageAreaError};

/// Largeur fixe de la barre, en pixels.
pub const CHROME_WIDTH: u32 = 300;

/// Les deux zones de la fenêtre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Barre (onglets, adresse, assistant).
    pub chrome: PageArea,
    /// Pages web.
    pub pages: PageArea,
}

/// Découpe une fenêtre de `width` × `height` pixels.
///
/// # Errors
///
/// [`PageAreaError::Empty`] si la hauteur est nulle,
/// [`PageAreaError::TooNarrow`] si la largeur ne dépasse pas [`CHROME_WIDTH`].
pub fn layout(width: u32, height: u32) -> Result<Layout, PageAreaError> {
    let pages_width = width
        .checked_sub(CHROME_WIDTH)
        .filter(|w| *w > 0)
        .ok_or(PageAreaError::TooNarrow { width })?;
    Ok(Layout {
        chrome: PageArea::new(0, 0, CHROME_WIDTH, height)?,
        pages: PageArea::new(CHROME_WIDTH, 0, pages_width, height)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_window() {
        let l = layout(1024, 768).unwrap();
        assert_eq!(l.chrome, PageArea::new(0, 0, 300, 768).unwrap());
        assert_eq!(l.pages, PageArea::new(300, 0, 724, 768).unwrap());
    }

    #[test]
    fn narrow_window_is_refused() {
        for w in [0, 1, 10, 299, 300] {
            assert_eq!(layout(w, 768), Err(PageAreaError::TooNarrow { width: w }));
        }
    }

    #[test]
    fn empty_height_is_refused() {
        assert_eq!(layout(1024, 0), Err(PageAreaError::Empty));
    }

    #[test]
    fn edges() {
        assert_eq!(layout(301, 1).unwrap().pages.width(), 1);
        assert_eq!(
            layout(u32::MAX, u32::MAX).unwrap().pages.width(),
            u32::MAX - 300
        );
    }
}
