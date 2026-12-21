//! Fake of [`WindowSurface`]: records every call.

use std::cell::RefCell;

use super::WindowSurface;
use crate::appearance::WindowBackground;

#[derive(Default)]
pub(crate) struct FakeWindowSurface(RefCell<Vec<WindowBackground>>);

impl FakeWindowSurface {
    pub(crate) fn painted(&self) -> Vec<WindowBackground> {
        self.0.borrow().clone()
    }
}

impl WindowSurface for FakeWindowSurface {
    fn paint(&self, background: WindowBackground) {
        self.0.borrow_mut().push(background);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Rgb;

    #[test]
    fn records_paints_in_order() {
        let surface = FakeWindowSurface::default();
        let a = WindowBackground {
            start: Rgb::new(1, 2, 3),
            end: None,
        };
        let b = WindowBackground {
            start: Rgb::new(4, 5, 6),
            end: Some(Rgb::new(7, 8, 9)),
        };
        surface.paint(a);
        surface.paint(b);
        assert_eq!(surface.painted(), vec![a, b]);
    }
}
