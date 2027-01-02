//! Carries out the effects of the chrome's show/hide policy (ADR-0017 §3) on the real views, and
//! keeps the policy in line with what is on screen when a call fails.

use std::fmt::Display;
use std::mem::{Discriminant, discriminant};

use vigie_adapter_wry::{ChromeError, HoverError, InterfaceFocus};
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

/// What a look change does to the reveal policy and the layout, in order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LookStep {
    Compact(ChromeMode),
    Relayout,
}

/// The policy hears about the mode first: a switch to Docked then drops the pending chord focus
/// before the layout can deliver it (#1248). An unchanged window needs no layout.
pub(crate) fn look_steps(mode: ChromeMode, moved: bool) -> Vec<LookStep> {
    let mut steps = vec![LookStep::Compact(mode)];
    if moved {
        steps.push(LookStep::Relayout);
    }
    steps
}

/// The reveal event a shell event stands for; `Err` hands back an event that is not one.
pub(crate) fn reveal_step(event: ShellEvent) -> Result<RevealEvent, ShellEvent> {
    match event {
        ShellEvent::RevealChord => Ok(RevealEvent::Chord),
        ShellEvent::ChromeFocus(inside) => Ok(RevealEvent::Focus(inside)),
        ShellEvent::Pointer(zone) => Ok(RevealEvent::Pointer(zone)),
        ShellEvent::PageInput => Ok(RevealEvent::PageInput),
        ShellEvent::Ui(Ok(UiCommand::Conceal)) => Ok(RevealEvent::Escape),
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

/// Keeps the pointer watch in line with the chrome mode: running in overlay (compact on), dropped
/// when docked. A failed start is reported once; the chord still reveals.
pub(crate) fn sync_hover<W>(
    watch: &mut Option<W>,
    mode: ChromeMode,
    start: impl FnOnce() -> Result<W, HoverError>,
    report: &mut impl FnMut(&dyn Display),
) {
    match mode {
        ChromeMode::Docked => *watch = None,
        ChromeMode::Overlay if watch.is_none() => match start() {
            Ok(started) => *watch = Some(started),
            Err(error) => report(&error),
        },
        ChromeMode::Overlay => {}
    }
}

/// The chrome call a failure came from; each is deduplicated on its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Reveal,
    Conceal,
    Focus,
}

/// How a raise of the chrome ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Raised {
    Shown,
    /// The chrome cannot be shown yet (no layout, or the interface document is reloading): the
    /// policy stays as it is and a later raise retries.
    Pending,
    Failed,
}

/// What the next layout must retry. A pending chord focus request is not kept here: the policy
/// holds it (`ChromeReveal::awaits_focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retry {
    Nothing,
    /// A reveal failed or is pending and the chrome is still meant to be shown.
    Raise,
}

/// The policy, and what is needed to carry it out.
pub(crate) struct Reveal {
    state: ChromeReveal,
    overlay: bool,
    /// What the policy was last told about the AI panel.
    panel: PanelState,
    retry: Retry,
    /// Kinds of chrome error already reported per operation. A failure is reported once per
    /// episode: the operation's own next success ends it and clears only its entries.
    reported: Vec<(Operation, Discriminant<ChromeError>)>,
}

impl Reveal {
    pub(crate) fn new(mode: ChromeMode) -> Self {
        Self {
            state: ChromeReveal::new(mode),
            overlay: mode == ChromeMode::Overlay,
            panel: PanelState::Closed,
            retry: Retry::Nothing,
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

    /// Feeds one event. `area` is the chrome area reported by `WryChrome::area()`: the construction area, or the last
    /// `set_area` / `reveal`.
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
        state: PanelState,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if state != self.panel {
            self.panel = state;
            self.event(RevealEvent::Panel(state), area, port, report);
        }
    }

    /// After a layout: a shown overlay chrome is raised again at its new area, and so is a chrome
    /// whose last reveal failed. A pending chord's focus request is delivered once the raise
    /// succeeds. If the raise fails for real, an overlay chrome goes back to hidden (focus moves
    /// to the page) unless a panel keeps it open.
    pub(crate) fn laid_out(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        if self.state.is_shown() && (self.overlay || self.retry != Retry::Nothing) {
            // `Shown`: done. `Pending`: kept for the next layout, with any chord focus request.
            // `Failed`: an overlay chrome is hidden again, unless a panel keeps it open (retried).
            let effects = RevealEffects {
                show: Some(true),
                focus: (self.retry == Retry::Raise && self.state.awaits_focus())
                    .then_some(FocusTarget::Chrome),
            };
            self.carry_out(effects, area, port, report);
        }
    }

    fn carry_out(
        &mut self,
        effects: RevealEffects,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        let raised = (effects.show == Some(true)).then(|| self.show(area, port, report));
        match raised {
            // The chord's focus request waits for the retry, in the policy.
            Some(Raised::Pending) => return,
            Some(Raised::Failed) => {
                // A hide below ends the retry again.
                self.retry = Retry::Raise;
                if self.overlay {
                    // Back in line: hidden again. `Escape` cannot hide a chrome a
                    // panel keeps open: that one is retried like a docked chrome.
                    let back = self.state.apply(RevealEvent::Escape);
                    self.carry_out(back, area, port, report);
                }
                return;
            }
            Some(Raised::Shown) | None => {}
        }
        if effects.show == Some(false) {
            // A hide also ends the retry and its pending focus request.
            self.retry = Retry::Nothing;
            self.conceal(port, report);
        }
        // `FocusTarget::Page` needs no call: the policy only asks for it along with a hide, and
        // `conceal` hands the keyboard to the page (ADR-0017, amendment 1).
        if effects.focus == Some(FocusTarget::Chrome) {
            self.focus_chrome(port, report);
        }
    }

    /// Gives the keyboard to the chrome. The one place that calls it, so a failure is reported
    /// once per episode whichever path asks (the reveal chord or the AI dock). The policy is
    /// not touched.
    pub(crate) fn focus_chrome(
        &mut self,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) {
        match port.focus_chrome() {
            Ok(()) => self.succeeded(Operation::Focus),
            Err(error) => self.note(Operation::Focus, &error, report),
        }
    }

    /// Raises the chrome: `Shown`, `Pending` (cannot be shown yet, retried) or `Failed`. A failure
    /// is reported once per operation and kind; `Pending` is reported only for `NotLoaded`.
    fn show(
        &mut self,
        area: Option<PageArea>,
        port: &mut impl RevealPort,
        report: &mut impl FnMut(&dyn Display),
    ) -> Raised {
        // Production always has an area (`WryChrome::area()` starts at `Some`, see the #1226
        // decision); the `None` guard is kept for the port signature and the rig tests.
        // Nothing to raise and nothing wrong to report; the next layout retries.
        let Some(area) = area else {
            self.retry_raise();
            return Raised::Pending;
        };
        match port.reveal(area) {
            Ok(()) => {
                self.succeeded(Operation::Reveal);
                self.retry = Retry::Nothing;
                Raised::Shown
            }
            Err(error) => {
                self.note(Operation::Reveal, &error, report);
                if matches!(error, ChromeError::NotLoaded) {
                    self.retry_raise();
                    Raised::Pending
                } else {
                    Raised::Failed
                }
            }
        }
    }

    /// Marks a raise to retry.
    fn retry_raise(&mut self) {
        if self.retry == Retry::Nothing {
            self.retry = Retry::Raise;
        }
    }

    fn conceal(&mut self, port: &mut impl RevealPort, report: &mut impl FnMut(&dyn Display)) {
        match port.conceal() {
            Ok(()) => self.succeeded(Operation::Conceal),
            Err(error) => self.note(Operation::Conceal, &error, report),
        }
    }

    /// Ends the failure episode of `operation`; the other operations' episodes go on.
    fn succeeded(&mut self, operation: Operation) {
        self.reported.retain(|(done, _)| *done != operation);
    }

    /// The interface view was rebuilt: a new view, so a new failure episode for every operation.
    /// A pending focus request is kept: a chord pressed during a reload gets its focus once the
    /// chrome is back (#1238).
    pub(crate) fn rebuilt(&mut self) {
        self.reported.clear();
    }

    fn note(
        &mut self,
        operation: Operation,
        error: &ChromeError,
        report: &mut impl FnMut(&dyn Display),
    ) {
        let key = (operation, discriminant(error));
        if !self.reported.contains(&key) {
            self.reported.push(key);
            report(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::reveal::PointerZone;

    #[test]
    fn the_watch_runs_only_while_compact_is_on() {
        let mut watch = None;
        let mut lines = Vec::new();
        let mut report = |m: &dyn Display| lines.push(m.to_string());
        sync_hover(&mut watch, ChromeMode::Docked, || Ok(1), &mut report);
        assert_eq!(watch, None);
        sync_hover(&mut watch, ChromeMode::Overlay, || Ok(1), &mut report);
        assert_eq!(watch, Some(1));
        // Already running: not started a second time.
        sync_hover(&mut watch, ChromeMode::Overlay, || Ok(2), &mut report);
        assert_eq!(watch, Some(1));
        sync_hover(&mut watch, ChromeMode::Docked, || Ok(3), &mut report);
        assert_eq!(watch, None);
        assert_eq!(lines.len(), 0);
    }

    #[test]
    fn an_unavailable_pointer_is_reported_once_per_start() {
        let mut watch: Option<u8> = None;
        let mut lines = Vec::new();
        let mut report = |m: &dyn Display| lines.push(m.to_string());
        sync_hover(
            &mut watch,
            ChromeMode::Overlay,
            || Err(HoverError::Unavailable),
            &mut report,
        );
        assert_eq!(watch, None);
        assert_eq!(lines, ["pointer position unavailable"]);
    }

    #[test]
    fn a_pointer_event_feeds_the_policy() {
        let event = reveal_step(ShellEvent::Pointer(PointerZone::Edge));
        assert!(matches!(event, Ok(RevealEvent::Pointer(PointerZone::Edge))));
    }

    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
        reveal_error: Option<fn() -> ChromeError>,
        focused: bool,
        conceal_error: Option<fn() -> ChromeError>,
        focus_error: Option<fn() -> ChromeError>,
    }

    impl RevealPort for Fake {
        fn reveal(&mut self, _: PageArea) -> Result<(), ChromeError> {
            self.calls.push("reveal");
            self.reveal_error.map_or(Ok(()), |e| Err(e()))
        }
        fn conceal(&mut self) -> Result<(), ChromeError> {
            self.calls.push("conceal");
            self.conceal_error.map_or(Ok(()), |e| Err(e()))
        }
        fn focus_chrome(&mut self) -> Result<(), ChromeError> {
            self.calls.push("focus_chrome");
            self.focus_error.map_or(Ok(()), |e| Err(e()))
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

        fn start(&mut self) {
            let reports = &mut self.reports;
            self.reveal.start(&mut self.port, &mut |_| {
                *reports = reports.saturating_add(1);
            });
        }

        fn laid_out(&mut self) -> Vec<&'static str> {
            let reports = &mut self.reports;
            self.reveal.laid_out(area(), &mut self.port, &mut |_| {
                *reports = reports.saturating_add(1);
            });
            std::mem::take(&mut self.port.calls)
        }

        fn focus_chrome(&mut self) {
            let reports = &mut self.reports;
            self.reveal.focus_chrome(&mut self.port, &mut |_| {
                *reports = reports.saturating_add(1);
            });
        }
    }

    #[test]
    fn a_repeating_dock_focus_failure_is_reported_once() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        for _ in 0..3 {
            rig.focus_chrome();
        }
        assert_eq!(rig.reports, 1);
    }

    #[test]
    fn the_dock_and_the_chord_share_one_focus_episode() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.focus_chrome();
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 1);

        let mut reverse = Rig::new(ChromeMode::Overlay);
        reverse.port.focus_error = Some(|| ChromeError::NotLoaded);
        reverse.event(RevealEvent::Chord);
        reverse.focus_chrome();
        assert_eq!(reverse.reports, 1);
    }

    #[test]
    fn a_focus_success_on_either_path_ends_the_episode() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.focus_chrome();
        rig.port.focus_error = None;
        rig.event(RevealEvent::Chord); // the chord's focus succeeds
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.focus_chrome();
        assert_eq!(rig.reports, 2);
        rig.port.focus_error = None;
        rig.focus_chrome(); // the dock's focus succeeds
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord); // hides: no focus call
        rig.event(RevealEvent::Chord); // reveals: focus fails
        assert_eq!(rig.reports, 3);
    }

    #[test]
    fn a_rebuild_ends_the_dock_focus_episode() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.focus_chrome();
        rig.reveal.rebuilt();
        rig.focus_chrome();
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn the_dock_focus_leaves_the_policy_alone() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        let before = rig.reveal.state.is_shown();
        rig.focus_chrome();
        assert_eq!(rig.reveal.state.is_shown(), before);
        rig.event(RevealEvent::Chord);
        let shown = rig.reveal.state.is_shown();
        rig.focus_chrome();
        assert_eq!(rig.reveal.state.is_shown(), shown);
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
        rig.port.reveal_error = Some(|| ChromeError::Detached);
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
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        rig.event(RevealEvent::Chord);
        rig.port.reveal_error = Some(|| ChromeError::Build {
            reason: String::new(),
        });
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn alternating_error_kinds_are_each_reported_once() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        for _ in 0..2 {
            rig.port.reveal_error = Some(|| ChromeError::Build {
                reason: String::new(),
            });
            rig.event(RevealEvent::Chord);
            rig.port.reveal_error = Some(|| ChromeError::Detached);
            rig.event(RevealEvent::Chord);
        }
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_reveal_failure_is_reported_after_the_same_kind_failed_in_conceal() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.start();
        assert_eq!(rig.reports, 1);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        // The reveal failure, then the put-back conceal failure (already reported).
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_focus_failure_is_reported_after_the_same_kind_failed_in_conceal() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.start();
        assert_eq!(rig.reports, 1);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_repeating_focus_failure_is_reported_once_across_reveals() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        for _ in 0..3 {
            rig.event(RevealEvent::Chord);
            rig.event(RevealEvent::Chord);
        }
        assert_eq!(rig.reports, 1);
    }

    #[test]
    fn a_repeating_conceal_failure_is_reported_once_across_cycles() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        for _ in 0..3 {
            rig.event(RevealEvent::Chord);
            rig.event(RevealEvent::Chord);
        }
        assert_eq!(rig.reports, 1);
    }

    #[test]
    fn a_conceal_failure_after_a_conceal_success_is_reported_again() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 1);
        rig.port.conceal_error = None;
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_focus_failure_after_a_focus_success_is_reported_again() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 1);
        rig.port.focus_error = None;
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_reveal_success_keeps_the_conceal_and_focus_entries() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 2);
        for _ in 0..2 {
            rig.event(RevealEvent::Chord);
            rig.event(RevealEvent::Chord);
        }
        assert_eq!(rig.reports, 2);
    }

    #[test]
    fn a_successful_reveal_re_arms_the_reporting() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, 1);
        rig.port.reveal_error = None;
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        rig.event(RevealEvent::Chord);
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
    fn a_failed_raise_above_a_new_page_view_hides_the_policy_so_the_chord_reveals() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        assert_eq!(rig.laid_out(), ["reveal", "conceal"]);
        assert!(!rig.reveal.state.is_shown());
        rig.port.reveal_error = None;
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal", "focus_chrome"]);
    }

    #[test]
    fn a_failed_raise_with_a_panel_open_stays_shown_and_is_retried() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Panel(PanelState::Open));
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert!(rig.reveal.state.is_shown());
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    fn shown_overlay_rig() -> Rig {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Chord);
        rig
    }

    #[test]
    fn a_not_loaded_layout_raise_keeps_the_chrome_shown_and_the_next_raise_shows_it() {
        let mut rig = shown_overlay_rig();
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert!(rig.reveal.state.is_shown());
        assert_eq!(rig.reveal.retry, Retry::Raise);
        rig.port.reveal_error = None;
        // The chord's request has not expired (no page input): the retry gives the keyboard again.
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
        assert_eq!(rig.reveal.retry, Retry::Nothing);
    }

    #[test]
    fn no_layout_yet_keeps_an_overlay_chrome_shown_with_a_retry_and_reports_nothing() {
        let mut rig = shown_overlay_rig();
        rig.reveal
            .laid_out(None, &mut rig.port, &mut |_| rig.reports += 1);
        assert_eq!(std::mem::take(&mut rig.port.calls), NONE);
        assert!(rig.reveal.state.is_shown());
        // No layout yet: nothing was tried, so a plain `Raise` is queued.
        assert_eq!(rig.reveal.retry, Retry::Raise);
        assert_eq!(rig.reports, 0);
    }

    #[test]
    fn a_hover_reveal_survives_a_not_loaded_layout_raise() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Pointer(PointerZone::Edge));
        assert!(rig.reveal.state.is_shown());
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.laid_out();
        assert!(rig.reveal.state.is_shown());
        // A hover never asks for the keyboard: a plain `Raise`.
        assert_eq!(rig.reveal.retry, Retry::Raise);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_not_loaded_raise_on_the_docked_switch_neither_hides_nor_flickers() {
        let mut rig = shown_overlay_rig();
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        // `on_resized` raises while `overlay` is still true, then the mode change arrives.
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.event(RevealEvent::Compact(ChromeMode::Docked)), NONE);
        assert!(rig.reveal.state.is_shown());
    }

    #[test]
    fn another_failed_layout_raise_still_hides_the_chrome() {
        let mut rig = shown_overlay_rig();
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        assert_eq!(rig.laid_out(), ["reveal", "conceal"]);
        assert!(!rig.reveal.state.is_shown());
    }

    #[test]
    fn a_chord_raise_left_pending_focuses_the_chrome_once_it_succeeds() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        assert_eq!(rig.event(RevealEvent::Chord), ["reveal"]);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_chord_before_the_first_layout_focuses_the_chrome_at_the_first_one() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.reveal
            .event(RevealEvent::Chord, None, &mut rig.port, &mut |_| {});
        assert_eq!(std::mem::take(&mut rig.port.calls), NONE);
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
    }

    #[test]
    fn a_second_chord_before_the_retry_drops_the_pending_focus_and_the_reveal() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.event(RevealEvent::Chord), ["conceal"]);
        // A hover raise is pending again: it must not inherit the dropped focus request.
        assert_eq!(
            rig.event(RevealEvent::Pointer(PointerZone::Edge)),
            ["reveal"]
        );
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_failed_raise_kept_open_by_a_panel_keeps_the_pending_focus_until_page_input() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Panel(PanelState::Open));
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        assert_eq!(rig.laid_out(), ["reveal"]);
        rig.event(RevealEvent::PageInput);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_failed_raise_kept_open_by_a_panel_keeps_the_pending_focus_for_the_next_retry() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Panel(PanelState::Open));
        rig.port.reveal_error = Some(|| ChromeError::Detached);
        assert_eq!(rig.laid_out(), ["reveal"]);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
    }

    #[test]
    fn page_input_drops_the_pending_focus_and_the_raise_still_succeeds() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Pointer(PointerZone::Chrome));
        assert_eq!(rig.event(RevealEvent::PageInput), NONE);
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.reveal.retry, Retry::Nothing);
    }

    #[test]
    fn the_policy_hears_of_a_look_change_before_the_layout() {
        assert_eq!(
            look_steps(ChromeMode::Docked, true),
            [LookStep::Compact(ChromeMode::Docked), LookStep::Relayout]
        );
        assert_eq!(
            look_steps(ChromeMode::Docked, false),
            [LookStep::Compact(ChromeMode::Docked)]
        );
    }

    #[test]
    fn a_docked_switch_drops_the_pending_focus() {
        // Driven by `look_steps`, the order `on_look` runs (#1248).
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.port.reveal_error = None;
        let mut calls = Vec::new();
        for step in look_steps(ChromeMode::Docked, true) {
            calls.extend(match step {
                LookStep::Compact(mode) => rig.event(RevealEvent::Compact(mode)),
                LookStep::Relayout => rig.laid_out(),
            });
        }
        assert_eq!(calls, ["reveal"]);
    }

    #[test]
    fn a_docked_then_overlay_round_trip_never_takes_the_keyboard_back() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reveal.retry, Retry::Raise);
        rig.event(RevealEvent::Panel(PanelState::Open));
        rig.event(RevealEvent::Compact(ChromeMode::Docked));
        rig.event(RevealEvent::Compact(ChromeMode::Overlay));
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
        assert_eq!(rig.reveal.retry, Retry::Nothing);
    }

    #[test]
    fn an_unchanged_mode_keeps_the_pending_focus() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Compact(ChromeMode::Overlay));
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
    }

    #[test]
    fn a_rebuilt_view_keeps_the_pending_focus() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.reveal.rebuilt();
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal", "focus_chrome"]);
    }

    #[test]
    fn a_focus_that_left_the_chrome_cancels_the_pending_focus() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.event(RevealEvent::Focus(true)); // focus sits in the hidden chrome
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Pointer(PointerZone::Chrome));
        rig.event(RevealEvent::Focus(false)); // the user moved on
        rig.port.reveal_error = None;
        assert_eq!(rig.laid_out(), ["reveal"]);
    }

    #[test]
    fn a_hide_ends_the_retry() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert!(!rig.reveal.state.is_shown() && rig.reveal.retry == Retry::Nothing);
    }

    #[test]
    fn a_repeating_not_loaded_raise_is_reported_once() {
        let mut rig = shown_overlay_rig();
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        for _ in 0..3 {
            rig.laid_out();
        }
        assert_eq!(rig.reports, 1);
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
    fn an_unchanged_mode_makes_no_chrome_call() {
        for mode in [ChromeMode::Docked, ChromeMode::Overlay] {
            let mut rig = Rig::new(mode);
            rig.start();
            rig.port.calls.clear();
            assert_eq!(rig.event(RevealEvent::Compact(mode)), Vec::<&str>::new());
        }
    }

    #[test]
    fn an_unchanged_mode_does_not_hide_a_shown_overlay_chrome() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.start();
        rig.event(RevealEvent::Chord);
        assert_eq!(
            rig.event(RevealEvent::Compact(ChromeMode::Overlay)),
            Vec::<&str>::new()
        );
        assert!(rig.reveal.state.is_shown());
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
    fn chrome_focus_is_a_reveal_event() {
        assert!(matches!(
            reveal_step(ShellEvent::ChromeFocus(false)),
            Ok(RevealEvent::Focus(false))
        ));
    }

    #[test]
    fn page_input_is_a_reveal_event() {
        assert_eq!(
            reveal_step(ShellEvent::PageInput).ok(),
            Some(RevealEvent::PageInput)
        );
    }

    #[test]
    fn escape_in_the_chrome_is_a_reveal_event() {
        assert!(matches!(
            reveal_step(ShellEvent::Ui(Ok(UiCommand::Conceal))),
            Ok(RevealEvent::Escape)
        ));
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
        let panel = |r: &mut Rig, open: PanelState| {
            let reports = &mut r.reports;
            r.reveal
                .panel(open, area(), &mut r.port, &mut |_| *reports += 1);
            std::mem::take(&mut r.port.calls)
        };
        assert_eq!(panel(&mut rig, PanelState::Open), ["reveal"]);
        assert_eq!(panel(&mut rig, PanelState::Open), NONE);
        assert_eq!(rig.event(RevealEvent::Chord), NONE);
        assert_eq!(rig.event(RevealEvent::Escape), NONE);
        // A forced close reaches the policy the same way.
        assert_eq!(panel(&mut rig, PanelState::Closed), ["conceal"]);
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

    #[test]
    fn a_rebuilt_view_starts_a_new_episode_for_every_operation() {
        let mut rig = Rig::new(ChromeMode::Overlay);
        rig.port.reveal_error = Some(|| ChromeError::NotLoaded);
        rig.port.conceal_error = Some(|| ChromeError::NotLoaded);
        rig.port.focus_error = Some(|| ChromeError::NotLoaded);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        let first = rig.reports;
        assert_eq!(first, 2);
        rig.reveal.rebuilt();
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, first * 2);
        rig.event(RevealEvent::Chord);
        rig.event(RevealEvent::Chord);
        assert_eq!(rig.reports, first * 2);
    }

    #[test]
    fn a_rebuilt_view_re_reports_each_operation() {
        for op in 0..3 {
            let mut rig = Rig::new(ChromeMode::Overlay);
            match op {
                0 => rig.port.conceal_error = Some(|| ChromeError::NotLoaded),
                1 => rig.port.focus_error = Some(|| ChromeError::NotLoaded),
                _ => rig.port.reveal_error = Some(|| ChromeError::NotLoaded),
            }
            rig.event(RevealEvent::Chord);
            rig.event(RevealEvent::Chord);
            assert_eq!(rig.reports, 1);
            rig.reveal.rebuilt();
            rig.event(RevealEvent::Chord);
            rig.event(RevealEvent::Chord);
            assert_eq!(rig.reports, 2, "operation {op}");
        }
    }
}
