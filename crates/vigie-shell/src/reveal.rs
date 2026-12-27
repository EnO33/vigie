//! Carries out the effects of the chrome's show/hide policy (ADR-0017 §3) on the real views, and
//! keeps the policy in line with what is on screen when a call fails.

use std::fmt::Display;
use std::mem::{Discriminant, discriminant};

use vigie_adapter_wry::ChromeError;
use vigie_app::layout::ChromeMode;
use vigie_app::ports::{PageArea, PageEngineError};
use vigie_app::reveal::{ChromeReveal, FocusTarget, RevealEffects, RevealEvent};

/// The views the effects act on.
pub(crate) trait RevealPort {
    /// Raises the chrome above the pages at `area` and shows it.
    fn reveal(&mut self, area: PageArea) -> Result<(), ChromeError>;
    /// Hides the chrome.
    fn conceal(&mut self) -> Result<(), ChromeError>;
    /// Gives the keyboard to the chrome.
    fn focus_chrome(&mut self) -> Result<(), ChromeError>;
    /// Gives the keyboard to the active page.
    fn focus_page(&mut self) -> Result<(), PageEngineError>;
}

/// The policy, and what is needed to carry it out.
pub(crate) struct Reveal {
    state: ChromeReveal,
    overlay: bool,
    /// A reveal failed and the chrome is still meant to be shown: the next layout retries it.
    retry: bool,
    /// Kind of the chrome error being reported, until a reveal succeeds.
    reported: Option<Discriminant<ChromeError>>,
}

impl Reveal {
    pub(crate) fn new(mode: ChromeMode) -> Self {
        Self {
            state: ChromeReveal::new(mode),
            overlay: mode == ChromeMode::Overlay,
            retry: false,
            reported: None,
        }
    }

    /// Takes a chrome that starts in overlay mode off the page.
    pub(crate) fn start(
        &mut self,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if !self.state.is_shown() {
            self.conceal(port, report);
        }
    }

    /// Feeds one event. `area` is the chrome area of the last layout.
    pub(crate) fn event(
        &mut self,
        event: RevealEvent,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if let RevealEvent::Compact(mode) = event {
            self.overlay = mode == ChromeMode::Overlay;
        }
        let effects = self.state.apply(event);
        self.carry_out(effects, area, port, report);
    }

    /// After a layout: a shown overlay chrome is raised again at its new area, and so is a chrome
    /// whose last reveal failed.
    pub(crate) fn laid_out(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if self.state.is_shown() && (self.overlay || self.retry) {
            self.retry = !self.show(area, port, report);
        }
    }

    fn carry_out(
        &mut self,
        effects: RevealEffects,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if effects.show == Some(true) && !self.show(area, port, report) {
            if self.overlay {
                // Back in line: hidden again, focus on the page. `Escape` cannot hide a chrome a
                // panel keeps open: that one is retried like a docked chrome.
                let back = self.state.apply(RevealEvent::Escape);
                self.retry = self.state.is_shown();
                self.carry_out(back, area, port, report);
            } else {
                self.retry = true;
            }
            return;
        }
        if effects.show == Some(false) {
            self.conceal(port, report);
        }
        match effects.focus {
            Some(FocusTarget::Chrome) => {
                if let Err(error) = port.focus_chrome() {
                    self.note(&error, report);
                }
            }
            Some(FocusTarget::Page) => {
                if let Err(error) = port.focus_page() {
                    report(&error);
                }
            }
            None => {}
        }
    }

    /// Whether the chrome is now on screen; a failure is reported once per kind.
    fn show(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) -> bool {
        match area.map_or(Err(ChromeError::Detached), |a| port.reveal(a)) {
            Ok(()) => {
                self.reported = None;
                self.retry = false;
                true
            }
            Err(error) => {
                self.note(&error, report);
                false
            }
        }
    }

    fn conceal(&mut self, port: &mut impl RevealPort, report: &mut impl FnMut(&dyn Display)) {
        if let Err(error) = port.conceal() {
            self.note(&error, report);
        }
    }

    fn note(&mut self, error: &ChromeError, report: &mut impl FnMut(&dyn Display)) {
        let kind = discriminant(error);
        if self.reported != Some(kind) {
            report(error);
        }
        self.reported = Some(kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::layout::PanelState;

    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        reveal_error: Option<fn() -> ChromeError>,
    }

    impl RevealPort for Fake {
        fn reveal(&mut self, _: PageArea) -> Result<(), ChromeError> {
            self.calls.push("reveal");
            self.reveal_error.map_or(Ok(()), |e| Err(e()))
        }
        fn conceal(&mut self) -> Result<(), ChromeError> {
            self.calls.push("conceal");
            Ok(())
        }
        fn focus_chrome(&mut self) -> Result<(), ChromeError> {
            self.calls.push("focus_chrome");
            Ok(())
        }
        fn focus_page(&mut self) -> Result<(), PageEngineError> {
            self.calls.push("focus_page");
            Ok(())
        }
    }

    const NONE: [&str; 0] = [];

    fn area() -> Option<PageArea> {
        PageArea::new(0, 0, 300, 768).ok()
    }

    struct Rig {
        reveal: Reveal,
        port: Fake,
        reports: usize,
    }

    impl Rig {
        fn new(mode: ChromeMode) -> Self {
            Self {
                reveal: Reveal::new(mode),
                port: Fake::default(),
                reports: 0,
            }
        }

        fn event(&mut self, event: RevealEvent) -> Vec<&'static str> {
            let reports = &mut self.reports;
            self.reveal.event(event, area(), &mut self.port, &mut |_| {
                *reports = reports.saturating_add(1);
            });
            std::mem::take(&mut self.port.calls)
        }

        fn laid_out(&mut self) -> Vec<&'static str> {
            let reports = &mut self.reports;
            self.reveal.laid_out(area(), &mut self.port, &mut |_| {
                *reports = reports.saturating_add(1);
            });
            std::mem::take(&mut self.port.calls)
        }
    }

    #[test]
    fn the_chord_reveals_with_focus_in_the_chrome_then_hides_with_focus_on_the_page() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "focus_chrome"]);
        assert_eq!(rig.event(RevealEvent::Chord), ["conceal", "focus_page"]);
        assert!(!rig.reveal.state.is_shown());
    }

    #[test]
    fn a_chrome_starting_in_overlay_mode_is_concealed() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.reveal.start(&mut rig.port, &mut |_| {});
        assert_eq!(rig.port.calls, ["conceal"]);
        let mut docked = Rig::new(ChromeMode::Docked);
        docked.reveal.start(&mut docked.port, &mut |_| {});
        assert_eq!(docked.port.calls, NONE);
    }

    #[test]
    fn a_resize_while_shown_raises_the_chrome_again() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        assert_eq!(rig.laid_out(), NONE);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.laid_out(), ["reveal"]);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.laid_out(), NONE);
    }

    #[test]
    fn compact_on_hides_and_compact_off_shows_again() {
        let mut rig = Rig::new(ChromeMode::Docked);
        assert_eq!(rig.laid_out(), NONE);
        assert_eq!(
            rig.event(RevealEvent::Compact(ChromeMode::Overlay)),
            ["conceal"]
        );
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "focus_chrome"]);
        assert_eq!(rig.event(RevealEvent::Compact(ChromeMode::Docked)), NONE);
        assert!(rig.reveal.state.is_shown());
    }

    #[test]
    fn a_failed_chord_reveal_is_reported_then_put_back_hidden() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(
            rig.event(RevealEvent::Chord),
            ["reveal", "conceal", "focus_page"]
        );
        assert_eq!(rig.reports, 1);
        assert!(!rig.reveal.state.is_shown());
        // The second chord tries again; the same kind is not reported again.
        assert_eq!(
            rig.event(RevealEvent::Chord),
            ["reveal", "conceal", "focus_page"]
        );
        assert_eq!(rig.reports, 1);
    }

    #[test]
    fn another_kind_of_error_is_reported_too() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_failed_docked_reveal_is_retried_by_the_next_layout() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Compact(ChromeMode::Docked));
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(
            rig.event(RevealEvent::Compact(ChromeMode::Overlay)),
            ["conceal"]
        );
        assert_eq!(
            rig.event(RevealEvent::Compact(ChromeMode::Docked)),
            ["reveal"]
        );
        assert_eq!(rig.reports, 1);
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.reports, 1);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.laid_out(), NONE);
    }

    #[test]
    fn a_failed_reveal_with_a_panel_open_is_retried_by_the_next_layout() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(rig.event(RevealEvent::Panel(PanelState::Open)), ["reveal"]);
        assert!(rig.reveal.state.is_shown());
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }
}
