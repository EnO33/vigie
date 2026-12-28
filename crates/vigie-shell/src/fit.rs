//! Fitting the window: the layout, and the once-per-episode report of its errors.

use std::mem::{Discriminant, discriminant};

use tao::dpi::LogicalSize;
use vigie_app::design::Px;
use vigie_app::layout::{ChromeMode, Layout, LayoutError, PanelState, layout};
use vigie_app::ports::{PageArea, PageEngine};

use crate::report;

/// Kind of the layout error being reported, until a valid size.
#[derive(Default)]
pub(crate) struct LayoutEpisode(Option<Discriminant<LayoutError>>);

impl LayoutEpisode {
    /// Whether this result must be reported. A success ends the episode; an error is reported
    /// only if its kind differs from the remembered one.
    pub(crate) fn should_report(&mut self, result: &Result<Layout, LayoutError>) -> bool {
        match result {
            Ok(_) => {
                self.0 = None;
                false
            }
            Err(error) => {
                let kind = discriminant(error);
                let fresh = self.0 != Some(kind);
                self.0 = Some(kind);
                fresh
            }
        }
    }
}

/// What the layout needs besides the window: the margin around the pages and how the chrome sits.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub(crate) margin: Px,
    pub(crate) mode: ChromeMode,
}

/// The chrome mode of the compact setting.
pub(crate) const fn chrome_mode(compact: bool) -> ChromeMode {
    if compact {
        ChromeMode::Overlay
    } else {
        ChromeMode::Docked
    }
}

impl Frame {
    /// The chrome beside the pages.
    #[cfg(test)]
    pub(crate) const fn docked(margin: Px) -> Self {
        Self {
            margin,
            mode: ChromeMode::Docked,
        }
    }
}

/// Fits the bar and the pages in the window; a failure is reported without stopping the shell.
/// A layout error is reported once per episode: `episode` holds its kind until a valid size.
fn fit(
    engine: &mut impl PageEngine,
    set_chrome: impl FnOnce(PageArea),
    size: LogicalSize<u32>,
    state: PanelState,
    frame: Frame,
    episode: &mut LayoutEpisode,
    mut report: impl FnMut(&dyn std::fmt::Display),
) -> Option<PanelState> {
    let result = layout(size.width, size.height, state, frame.margin, frame.mode);
    let fresh = episode.should_report(&result);
    match result {
        Ok(l) => {
            if let Err(error) = engine.set_page_area(l.pages) {
                report(&error);
            }
            set_chrome(l.chrome);
            Some(l.panel)
        }
        Err(error) => {
            if fresh {
                report(&error);
            }
            None
        }
    }
}

/// Fits the window and reports a failure on stderr. Returns the panel state actually applied.
pub(crate) fn on_resize(
    engine: &mut impl PageEngine,
    set_chrome: impl FnOnce(PageArea),
    size: LogicalSize<u32>,
    state: PanelState,
    frame: Frame,
    episode: &mut LayoutEpisode,
) -> Option<PanelState> {
    fit(engine, set_chrome, size, state, frame, episode, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Recorder;

    #[test]
    fn fit_sends_the_layout_areas() {
        let mut engine = Recorder::default();
        let mut chrome = None;
        fit(
            &mut engine,
            |a| {
                chrome = Some(a);
            },
            LogicalSize::new(1024, 768),
            PanelState::Closed,
            Frame::docked(Px::new(0)),
            &mut LayoutEpisode::default(),
            |_| {},
        );
        let l = layout(
            1024,
            768,
            PanelState::Closed,
            Px::new(0),
            ChromeMode::Docked,
        )
        .unwrap();
        assert_eq!(engine.0, [l.pages]);
        assert_eq!(chrome, Some(l.chrome));
    }

    #[test]
    fn compact_mode_lays_the_pages_over_the_whole_window() {
        assert_eq!(chrome_mode(true), ChromeMode::Overlay);
        assert_eq!(chrome_mode(false), ChromeMode::Docked);
        let (mut docked, mut overlay) = (Recorder::default(), Recorder::default());
        for (engine, compact) in [(&mut docked, false), (&mut overlay, true)] {
            let frame = Frame {
                margin: Px::new(0),
                mode: chrome_mode(compact),
            };
            let episode = &mut LayoutEpisode::default();
            let size = LogicalSize::new(1024, 768);
            fit(
                engine,
                |_| {},
                size,
                PanelState::Closed,
                frame,
                episode,
                |_| {},
            );
        }
        assert_eq!(overlay.0.len(), 1);
        assert_ne!(overlay.0, docked.0);
        assert_eq!(overlay.0.first().map(PageArea::width), Some(1024));
    }

    #[test]
    fn fit_sends_nothing_for_a_too_narrow_window() {
        let mut engine = Recorder::default();
        let mut called = false;
        fit(
            &mut engine,
            |_| {
                called = true;
            },
            LogicalSize::new(200, 768),
            PanelState::Closed,
            Frame::docked(Px::new(0)),
            &mut LayoutEpisode::default(),
            |_| {},
        );
        assert_eq!(engine.0.len(), 0);
        assert!(!called);
    }

    #[test]
    fn narrow_window_is_reported_once_per_episode() {
        let mut engine = Recorder::default();
        let mut episode = LayoutEpisode::default();
        let mut lines = 0;
        for width in [200, 200, 250, 280, 299, 1024, 200] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, 768),
                PanelState::Closed,
                Frame::docked(Px::new(0)),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn a_different_layout_error_is_reported_within_an_episode() {
        let mut engine = Recorder::default();
        let mut episode = LayoutEpisode::default();
        let mut lines = 0;
        for (width, height) in [(1024, 0), (250, 768)] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, height),
                PanelState::Closed,
                Frame::docked(Px::new(0)),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn episode_resets_after_a_valid_size_between_two_kinds() {
        let mut engine = Recorder::default();
        let mut episode = LayoutEpisode::default();
        let mut lines = 0;
        for (width, height) in [(250, 768), (1024, 0), (1024, 768), (1024, 0)] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, height),
                PanelState::Closed,
                Frame::docked(Px::new(0)),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 3);
    }

    #[test]
    fn an_engine_error_is_reported_every_time() {
        let mut engine = Recorder(Vec::new(), true);
        let mut episode = LayoutEpisode::default();
        let mut lines = 0;
        for _ in 0..2 {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(1024, 768),
                PanelState::Closed,
                Frame::docked(Px::new(0)),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn on_resize_applies_the_layout() {
        let mut engine = Recorder::default();
        let mut chrome = None;
        on_resize(
            &mut engine,
            |a| chrome = Some(a),
            LogicalSize::new(1024, 768),
            PanelState::Closed,
            Frame::docked(Px::new(0)),
            &mut LayoutEpisode::default(),
        );
        assert_eq!(engine.0.len(), 1);
        assert!(chrome.is_some());
    }

    proptest::proptest! {
        #[test]
        fn one_report_per_maximal_run_of_the_same_error_kind(
            seq in proptest::collection::vec(0u8..3, 0..40)
        ) {
            let mut episode = LayoutEpisode::default();
            let mut reported = 0;
            let mut runs = 0;
            let mut prev = None;
            for step in &seq {
                let result = match step {
                    0 => layout(1024, 768, PanelState::Closed, Px::new(0), ChromeMode::Docked),
                    1 => layout(200, 768, PanelState::Closed, Px::new(0), ChromeMode::Docked),
                    _ => layout(1024, 0, PanelState::Closed, Px::new(0), ChromeMode::Docked),
                };
                if episode.should_report(&result) {
                    reported = usize::saturating_add(reported, 1);
                }
                let kind = result.as_ref().err().map(discriminant);
                if kind.is_some() && kind != prev {
                    runs = usize::saturating_add(runs, 1);
                }
                prev = kind;
            }
            proptest::prop_assert_eq!(reported, runs);
        }
    }
}
