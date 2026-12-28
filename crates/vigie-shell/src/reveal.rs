//! Carries out the effects of the chrome's show/hide policy (ADR-0017 §3) on the real views, and
//! keeps the policy in line with what is on screen when a call fails.

use std::fmt::Display;
use std::mem::{Discriminant, discriminant};

use vigie_adapter_wry::{ChromeError, InterfaceFocus};
use vigie_app::layout::{ChromeMode, PanelState};
use vigie_app::ports::PageArea;
use vigie_app::reveal::{ChromeReveal, FocusTarget, RevealEffects, RevealEvent};

use vigie_app::ui_command::UiCommand;

use crate::events::ShellEvent;

/// The views the effects act on.
pub(crate) trait RevealPort {
    /// Raises the chrome above the pages at `area` and shows it.
    fn reveal(&mut self, area: PageArea) -> Result<(), ChromeError>;
    /// Hides the chrome, and gives the keyboard to the page if the chrome held it.
    fn conceal(&mut self) -> Result<(), ChromeError>;
    /// Gives the keyboard to the chrome.
    fn focus_chrome(&mut self) -> Result<(), ChromeError>;
    /// Whether the chrome is the window's focus widget right now. It stays so while the window is
    /// deactivated.
    fn chrome_focus(&self) -> InterfaceFocus;
}

/// The reveal event a shell event stands for; `Err` hands back an event that is not one.
pub(crate) fn reveal_step(event: ShellEvent) -> Result<RevealEvent, ShellEvent> {
    match event {
        ShellEvent::RevealChord => Ok(RevealEvent::Chord),
        ShellEvent::Ui(Ok(UiCommand::Conceal)) => Ok(RevealEvent::Escape),
        ShellEvent::ChromeFocus(inside) => Ok(RevealEvent::Focus(inside)),
        other @ (ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Ai(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown) => Err(other),
    }
}

/// The event a change of chrome mode feeds the policy, if the mode changed.
pub(crate) fn mode_change(before: ChromeMode, after: ChromeMode) -> Option<RevealEvent> {
    (before != after).then_some(RevealEvent::Compact(after))
}

/// The policy, and what is needed to carry it out.
pub(crate) struct Reveal {
    state: ChromeReveal,
    overlay: bool,
    /// Whether the policy was last told the AI panel is open.
    panel: bool,
    /// A reveal failed and the chrome is still meant to be shown: the next layout retries it.
    retry: bool,
    /// Kinds of chrome error already reported, until a reveal succeeds.
    reported: Vec<Discriminant<ChromeError>>,
}

impl Reveal {
    pub(crate) fn new(mode: ChromeMode) -> Self {
        Self {
            state: ChromeReveal::new(mode),
            overlay: mode == ChromeMode::Overlay,
            panel: false,
            retry: false,
            reported: Vec::new(),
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
        let was_overlay = self.overlay;
        if let RevealEvent::Compact(mode) = event {
            self.overlay = mode == ChromeMode::Overlay;
        }
        // A focus-out while the chrome is still the window's focus widget is a deactivation or a
        // popup grab, not a move: the user keeps typing where they were.
        if matches!(event, RevealEvent::Focus(false))
            && matches!(port.chrome_focus(), InterfaceFocus::Focused)
        {
            return;
        }
        let effects = self.state.apply(event);
        // A chrome that stays shown (a panel is open) when the pages grow under it must be
        // raised above them: the policy has no effect to ask for it.
        let raise = self.overlay && !was_overlay && effects.show.is_none();
        self.carry_out(effects, area, port, report);
        // A failure is retried by the next layout: the chrome is shown and in overlay mode.
        if raise && self.state.is_shown() {
            self.show(area, port, report);
        }
    }

    /// Tells the policy the AI panel is open or closed, if that is news.
    pub(crate) fn panel(
        &mut self,
        open: bool,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if open != self.panel {
            self.panel = open;
            let state = if open {
                PanelState::Open
            } else {
                PanelState::Closed
            };
            self.event(RevealEvent::Panel(state), area, port, report);
        }
    }

    /// After a layout: a shown overlay chrome is raised again at its new area, and so is a chrome
    /// whose last reveal failed.
    pub(crate) fn laid_out(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        // A failure here keeps the chrome "shown": unlike the chord path, the view is still where
        // the last successful reveal left it, so the policy matches the screen; the next layout retries.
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
                // Back in line: hidden again. `Escape` cannot hide a chrome a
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
        // `FocusTarget::Page` needs no call: the policy only asks for it along with a hide, and
        // `conceal` hands the keyboard to the page (ADR-0017, amendment 1).
        if effects.focus == Some(FocusTarget::Chrome)
            && let Err(error) = port.focus_chrome()
        {
            self.note(&error, report);
        }
    }

    /// Whether the chrome is now on screen; a failure is reported once per kind.
    fn show(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) -> bool {
        // No layout yet: nothing to raise, and nothing wrong to report; the next layout retries.
        let Some(area) = area else { return false };
        match port.reveal(area) {
            Ok(()) => {
                self.reported.clear();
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
        if !self.reported.contains(&kind) {
            self.reported.push(kind);
            report(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::reveal::PointerZone;

    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        reveal_error: Option<fn() -> ChromeError>,
        focused: bool,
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
        fn chrome_focus(&self) -> InterfaceFocus {
            if self.focused {
                InterfaceFocus::Focused
            } else {
                InterfaceFocus::Unfocused
            }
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
    fn the_chord_reveals_with_focus_in_the_chrome_then_hides() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "focus_chrome"]);
        assert_eq!(rig.event(RevealEvent::Chord), ["conceal"]);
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
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "conceal"]);
        assert_eq!(rig.reports, 1);
        assert!(!rig.reveal.state.is_shown());
        // The second chord tries again; the same kind is not reported again.
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "conceal"]);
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
    fn alternating_error_kinds_are_each_reported_once() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        for _ in 0..2 {
            rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
            rig.event(RevealEvent::Chord);
            rig.port.reveal_error = Some(|| ChromeError::Detached);
            rig.event(RevealEvent::Chord);
        }
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_tab_opened_while_shown_is_followed_by_a_raise() {
        // `on_browse` and `on_dock` call `laid_out` after every step: a new page view is on top.
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_reveal_before_the_first_layout_is_not_an_error() {
        let mut reveal = Reveal::new(ChromeMode::Overlay);
        let (mut port, mut reports) = (Fake::default(), 0);
        reveal.event(RevealEvent::Chord, None, &mut port, &mut |_| reports += 1);
        assert_eq!((reports, port.calls.contains(&"reveal")), (0, false));
    }

    #[test]
    fn the_chord_is_a_reveal_event_and_nothing_else_is() {
        assert!(matches!(
            reveal_step(ShellEvent::RevealChord),
            Ok(RevealEvent::Chord)
        ));
        assert!(reveal_step(ShellEvent::Shutdown).is_err());
    }

    #[test]
    fn only_a_changed_mode_is_fed_to_the_policy() {
        let (d, o) = (ChromeMode::Docked, ChromeMode::Overlay);
        assert!(matches!(mode_change(d, o), Some(RevealEvent::Compact(m)) if m == o));
        assert!(matches!(mode_change(o, d), Some(RevealEvent::Compact(m)) if m == d));
        assert!(mode_change(o, o).is_none());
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

    #[test]
    fn conceal_and_chrome_focus_are_reveal_events() {
        let conceal = ShellEvent::Ui(Ok(UiCommand::Conceal));
        assert!(matches!(reveal_step(conceal), Ok(RevealEvent::Escape)));
        assert!(matches!(
            reveal_step(ShellEvent::ChromeFocus(false)),
            Ok(RevealEvent::Focus(false))
        ));
    }

    #[test]
    fn escape_hides_a_chord_shown_chrome() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.event(RevealEvent::Escape), ["conceal"]);
        assert_eq!(rig.event(RevealEvent::Escape), NONE);
    }

    #[test]
    fn a_pointer_leaving_does_not_hide_a_chrome_the_user_types_in() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Focus(true));
        assert_eq!(rig.event(RevealEvent::Pointer(PointerZone::Page)), NONE);
        assert!(rig.reveal.state.is_shown());
    }

    #[test]
    fn a_focus_out_that_leaves_the_chrome_focused_is_dropped() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Focus(true));
        rig.port.focused = true; // window deactivated, or a popup grab
        assert_eq!(rig.event(RevealEvent::Focus(false)), NONE);
        rig.event(RevealEvent::Pointer(PointerZone::Page));
        assert!(rig.reveal.state.is_shown());
        rig.port.focused = false; // the focus really moved
        assert_eq!(rig.event(RevealEvent::Focus(false)), ["conceal"]);
    }

    #[test]
    fn the_panel_reveals_the_chrome_and_holds_it_until_closed() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        let panel = |r: &mut Rig, open| {
            let reports = &mut r.reports;
            r.reveal
                .panel(open, area(), &mut r.port, &mut |_| *reports += 1);
            std::mem::take(&mut r.port.calls)
        };
        assert_eq!(panel(&mut rig, true), ["reveal"]);
        assert_eq!(panel(&mut rig, true), NONE);
        assert_eq!(rig.event(RevealEvent::Chord), NONE);
        assert_eq!(rig.event(RevealEvent::Escape), NONE);
        // A forced close reaches the policy the same way.
        assert_eq!(panel(&mut rig, false), ["conceal"]);
    }

    #[test]
    fn compact_on_with_the_panel_open_raises_the_shown_chrome() {
        let mut rig = Rig::new(ChromeMode::Docked);
        rig.event(RevealEvent::Panel(PanelState::Open));
        assert_eq!(
            rig.event(RevealEvent::Compact(ChromeMode::Overlay)),
            ["reveal"]
        );
    }
}
