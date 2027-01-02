//! Show/hide policy of the chrome in compact mode (ADR-0017 §3).
//!
//! A pure state machine: the shell feeds [`RevealEvent`]s in and applies the
//! [`RevealEffects`] that come out. No toolkit type appears here.

use crate::layout::{ChromeMode, PanelState};

/// Width, in logical px, of the window's left strip that reveals the chrome.
pub const EDGE_ZONE: u32 = 4;

/// Where the pointer is, relative to the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerZone {
    /// Within [`EDGE_ZONE`] of the window's left side.
    Edge,
    /// Over the chrome.
    Chrome,
    /// Over the page.
    Page,
    /// Outside the window or unknown.
    Outside,
}

/// Classifies a pointer abscissa. `None` or `x >= window_width` is `Outside`;
/// the edge strip wins over the chrome even when the chrome is narrower.
#[must_use]
pub fn pointer_zone(x: Option<u32>, chrome_width: u32, window_width: u32) -> PointerZone {
    match x {
        None => PointerZone::Outside,
        Some(x) if x >= window_width => PointerZone::Outside,
        Some(x) if x < EDGE_ZONE => PointerZone::Edge,
        Some(x) if x < chrome_width => PointerZone::Chrome,
        Some(_) => PointerZone::Page,
    }
}

/// An input to the state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealEvent {
    /// The chrome mode changed (docked or overlay).
    Compact(ChromeMode),
    /// The pointer entered a zone.
    Pointer(PointerZone),
    /// The reveal shortcut was pressed.
    Chord,
    /// The escape key was pressed.
    Escape,
    /// `true`: keyboard focus is inside the chrome.
    Focus(bool),
    /// The AI panel opened or closed.
    Panel(PanelState),
    /// The user acted in the page (click, typing): a pending chord focus request expires.
    PageInput,
}

/// Where keyboard focus should go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusTarget {
    /// Focus the chrome.
    Chrome,
    /// Focus the page.
    Page,
}

/// What the shell must do after an event.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RevealEffects {
    /// `Some` only when visibility changes.
    pub show: Option<bool>,
    /// Where to move keyboard focus, if anywhere.
    pub focus: Option<FocusTarget>,
}

/// Visibility state; `Hover` and `Shortcut` record what revealed the chrome.
/// `Shortcut` becomes `ShortcutEntered` once focus has entered the chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Compact off: always shown.
    Docked,
    Hidden,
    Hover,
    Shortcut,
    ShortcutEntered,
}

/// Visibility state of the chrome.
#[derive(Clone, Debug)]
pub struct ChromeReveal {
    mode: Mode,
    focus_inside: bool,
    panel: bool,
    zone: PointerZone,
}

impl ChromeReveal {
    /// Starts docked or, in overlay mode, hidden.
    #[must_use]
    pub fn new(mode: ChromeMode) -> Self {
        Self {
            mode: match mode {
                ChromeMode::Overlay => Mode::Hidden,
                ChromeMode::Docked => Mode::Docked,
            },
            focus_inside: false,
            panel: false,
            zone: PointerZone::Outside,
        }
    }

    /// Whether the chrome is currently visible.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.mode != Mode::Hidden
    }

    /// Whether the chord's reveal is in force and its request for the keyboard has not expired.
    #[must_use]
    pub fn awaits_focus(&self) -> bool {
        matches!(self.mode, Mode::Shortcut | Mode::ShortcutEntered)
    }

    /// Feeds one event and returns the effects to carry out.
    pub fn apply(&mut self, event: RevealEvent) -> RevealEffects {
        let compact = self.mode != Mode::Docked;
        match event {
            RevealEvent::Compact(mode) => return self.set_compact(mode),
            RevealEvent::Pointer(zone) => {
                self.zone = zone;
                if self.mode == Mode::Hidden && zone == PointerZone::Edge {
                    return self.set(Mode::Hover, None);
                }
            }
            RevealEvent::Focus(inside) => {
                self.focus_inside = inside;
                match (self.mode, inside) {
                    (Mode::Shortcut, true) => self.mode = Mode::ShortcutEntered,
                    // Focus left a shortcut chrome: it now follows the hover rules.
                    (Mode::ShortcutEntered, false) => self.mode = Mode::Hover,
                    _ => {}
                }
            }
            RevealEvent::Panel(state) => {
                let open = state == PanelState::Open;
                self.panel = open;
                if open && self.mode == Mode::Hidden {
                    return self.set(Mode::Hover, None);
                }
            }
            RevealEvent::PageInput if self.awaits_focus() => self.mode = Mode::Hover,
            RevealEvent::Chord if compact && !self.panel => {
                return if self.mode == Mode::Hidden {
                    // Focus already inside will not report entering again.
                    let entered = if self.focus_inside {
                        Mode::ShortcutEntered
                    } else {
                        Mode::Shortcut
                    };
                    self.set(entered, Some(FocusTarget::Chrome))
                } else {
                    self.set(Mode::Hidden, Some(FocusTarget::Page))
                };
            }
            RevealEvent::Escape if compact && !self.panel && self.mode != Mode::Hidden => {
                return self.set(Mode::Hidden, Some(FocusTarget::Page));
            }
            RevealEvent::PageInput | RevealEvent::Chord | RevealEvent::Escape => {
                return RevealEffects::default();
            }
        }
        self.hover_hide()
    }

    fn set_compact(&mut self, mode: ChromeMode) -> RevealEffects {
        let overlay = mode == ChromeMode::Overlay;
        if overlay == (self.mode != Mode::Docked) {
            return RevealEffects::default();
        }
        // The pointer watch only runs in overlay mode: a zone from before is stale.
        self.zone = PointerZone::Outside;
        match overlay {
            false => self.set(Mode::Docked, None),
            true if self.panel => self.set(Mode::Hover, None),
            true => {
                let focus = self.focus_inside.then_some(FocusTarget::Page);
                self.set(Mode::Hidden, focus)
            }
        }
    }

    /// Hides a hover-revealed chrome once the pointer and focus have left it.
    fn hover_hide(&mut self) -> RevealEffects {
        let away = matches!(self.zone, PointerZone::Page | PointerZone::Outside);
        if self.mode == Mode::Hover && !self.panel && !self.focus_inside && away {
            return self.set(Mode::Hidden, None);
        }
        RevealEffects::default()
    }

    fn set(&mut self, mode: Mode, focus: Option<FocusTarget>) -> RevealEffects {
        let before = self.is_shown();
        self.mode = mode;
        // A requested move to the page is taken as done: no blur report is awaited.
        if focus == Some(FocusTarget::Page) {
            self.focus_inside = false;
        }
        let after = self.is_shown();
        RevealEffects {
            show: (before != after).then_some(after),
            focus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChromeMode::{Docked, Overlay};
    use PanelState::{Closed, Open};
    use PointerZone::{Chrome, Edge, Outside, Page};
    use RevealEvent as E;
    use proptest::prelude::*;

    const HIDE: Option<bool> = Some(false);
    const SHOW: Option<bool> = Some(true);

    fn go(r: &mut ChromeReveal, ev: RevealEvent) -> Option<bool> {
        r.apply(ev).show
    }

    fn quiet(e: RevealEffects) -> bool {
        e.show.is_none() && e.focus.is_none()
    }

    #[test]
    fn zone_table() {
        assert_eq!(pointer_zone(None, 300, 1024), Outside);
        assert_eq!(pointer_zone(Some(0), 300, 1024), Edge);
        assert_eq!(pointer_zone(Some(3), 300, 1024), Edge);
        assert_eq!(pointer_zone(Some(4), 300, 1024), Chrome);
        assert_eq!(pointer_zone(Some(299), 300, 1024), Chrome);
        assert_eq!(pointer_zone(Some(300), 300, 1024), Page);
        assert_eq!(pointer_zone(Some(1024), 300, 1024), Outside);
        assert_eq!(pointer_zone(Some(2), 1, 1024), Edge);
        assert_eq!(pointer_zone(Some(5), 1, 1024), Page);
    }

    #[test]
    fn compact_off_ignores_everything_but_compact_on() {
        let mut r = ChromeReveal::new(Docked);
        assert!(r.is_shown());
        for e in [
            E::Pointer(Edge),
            E::Pointer(Page),
            E::Chord,
            E::Escape,
            E::Panel(Open),
            E::Panel(Closed),
            E::Focus(false),
            E::Focus(true),
            E::Pointer(Chrome),
            E::Pointer(Outside),
            E::Compact(Docked),
        ] {
            assert!(quiet(r.apply(e)));
            assert!(r.is_shown());
        }
        let e5 = r.apply(E::Compact(Overlay));
        assert_eq!(e5.show, HIDE);
        // Focus was reported inside above, so the hide asks for the page.
        assert_eq!(e5.focus, Some(FocusTarget::Page));
        let e6 = ChromeReveal::new(Docked).apply(E::Compact(Overlay));
        assert_eq!((e6.show, e6.focus), (HIDE, None));
    }

    #[test]
    fn hover_reveals_and_hides() {
        let mut r = ChromeReveal::new(Overlay);
        assert!(!r.is_shown());
        let e1 = r.apply(E::Pointer(Edge));
        assert_eq!((e1.show, e1.focus), (SHOW, None));
        assert!(quiet(r.apply(E::Pointer(Chrome))));
        assert_eq!(go(&mut r, E::Pointer(Page)), HIDE);

        go(&mut r, E::Pointer(Edge));
        assert_eq!(go(&mut r, E::Pointer(Outside)), HIDE);
    }

    #[test]
    fn focus_keeps_hover_chrome_open() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        assert!(quiet(r.apply(E::Pointer(Page))));
        assert_eq!(go(&mut r, E::Focus(false)), HIDE);
    }

    #[test]
    fn focus_lost_with_pointer_in_chrome_stays() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        go(&mut r, E::Pointer(Chrome));
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(r.is_shown());
    }

    #[test]
    fn chord_shows_then_ignores_pointer_then_hides() {
        let mut r = ChromeReveal::new(Overlay);
        let e2 = r.apply(E::Chord);
        assert_eq!((e2.show, e2.focus), (SHOW, Some(FocusTarget::Chrome)));
        assert!(quiet(r.apply(E::Pointer(Page))));
        let e3 = r.apply(E::Chord);
        assert_eq!((e3.show, e3.focus), (HIDE, Some(FocusTarget::Page)));

        go(&mut r, E::Chord);
        let e4 = r.apply(E::Escape);
        assert_eq!((e4.show, e4.focus), (HIDE, Some(FocusTarget::Page)));
    }

    #[test]
    fn escape_when_hidden_is_noop() {
        let mut r = ChromeReveal::new(Overlay);
        assert!(quiet(r.apply(E::Escape)));
    }

    #[test]
    fn panel_pins_chrome() {
        let mut r = ChromeReveal::new(Overlay);
        assert_eq!(go(&mut r, E::Panel(Open)), SHOW);
        assert!(quiet(r.apply(E::Chord)));
        assert!(quiet(r.apply(E::Escape)));
        assert!(quiet(r.apply(E::Pointer(Page))));
        assert_eq!(go(&mut r, E::Panel(Closed)), HIDE);
    }

    #[test]
    fn panel_close_stays_when_pointer_in_chrome_or_focus_inside() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Panel(Open));
        go(&mut r, E::Pointer(Chrome));
        assert!(quiet(r.apply(E::Panel(Closed))));

        let mut r2 = ChromeReveal::new(Overlay);
        go(&mut r2, E::Panel(Open));
        go(&mut r2, E::Pointer(Page));
        go(&mut r2, E::Focus(true));
        assert!(quiet(r2.apply(E::Panel(Closed))));
        assert!(r2.is_shown());
    }

    #[test]
    fn compact_off_docks_and_compact_on_hides_with_focus() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        let e5 = r.apply(E::Compact(Docked));
        assert!(quiet(e5));
        assert!(r.is_shown());
        let e6 = r.apply(E::Compact(Overlay));
        assert_eq!((e6.show, e6.focus), (HIDE, Some(FocusTarget::Page)));
    }

    #[test]
    fn chords_toggle() {
        let mut r = ChromeReveal::new(Overlay);
        for n in 0..50 {
            go(&mut r, E::Chord);
            assert_eq!(r.is_shown(), n % 2 == 0);
        }
    }

    fn after_compact_switch(pointer: Option<PointerZone>) -> ChromeReveal {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Pointer(Page));
        go(&mut r, E::Compact(Docked));
        go(&mut r, E::Panel(Open));
        go(&mut r, E::Compact(Overlay));
        if let Some(z) = pointer {
            go(&mut r, E::Pointer(z));
        }
        r
    }

    #[test]
    fn compact_switch_drops_a_stale_chrome_zone() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Pointer(Chrome));
        go(&mut r, E::Compact(Docked));
        go(&mut r, E::Panel(Open));
        go(&mut r, E::Compact(Overlay));
        assert_eq!(go(&mut r, E::Panel(Closed)), HIDE);
    }

    #[test]
    fn compact_switch_resets_zone() {
        let mut over_chrome = after_compact_switch(Some(Chrome));
        assert!(quiet(over_chrome.apply(E::Panel(Closed))));
        let mut unknown = after_compact_switch(None);
        assert_eq!(go(&mut unknown, E::Panel(Closed)), HIDE);
    }

    #[test]
    fn explicit_hide_is_not_undone_by_a_still_pointer() {
        for hide in [E::Chord, E::Escape] {
            let mut r = ChromeReveal::new(Overlay);
            go(&mut r, E::Pointer(Edge));
            assert_eq!(go(&mut r, hide), HIDE);
            assert!(!r.is_shown());
            go(&mut r, E::Pointer(Chrome));
            assert_eq!(go(&mut r, E::Pointer(Edge)), SHOW);
        }
    }

    #[test]
    fn requested_page_focus_clears_focus_inside() {
        let mut shown = ChromeReveal::new(Overlay);
        go(&mut shown, E::Chord);
        go(&mut shown, E::Focus(true));
        let mut docked = ChromeReveal::new(Docked);
        go(&mut docked, E::Focus(true));
        let mut escaped = shown.clone();
        for (r, ev) in [
            (&mut shown, E::Chord),
            (&mut escaped, E::Escape),
            (&mut docked, E::Compact(Overlay)),
        ] {
            assert_eq!(r.apply(ev).focus, Some(FocusTarget::Page));
            go(r, E::Pointer(Edge));
            assert_eq!(go(r, E::Pointer(Page)), HIDE);
        }
    }

    fn entered() -> ChromeReveal {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Chord);
        go(&mut r, E::Focus(true));
        r
    }

    #[test]
    fn shortcut_chrome_hides_when_focus_moves_to_page() {
        let mut r = entered();
        go(&mut r, E::Pointer(Page));
        assert_eq!(go(&mut r, E::Focus(false)), HIDE);
    }

    #[test]
    fn shortcut_chrome_waits_for_focus_to_enter() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Chord);
        go(&mut r, E::Pointer(Page));
        // Repeated blurs before focus ever entered must not arm the hide.
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(quiet(r.apply(E::Focus(false))));
        go(&mut r, E::Pointer(Page));
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(r.is_shown());
    }

    #[test]
    fn chord_with_focus_already_inside_arms_the_hide() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Focus(true));
        go(&mut r, E::Chord);
        go(&mut r, E::Pointer(Page));
        assert_eq!(go(&mut r, E::Focus(false)), HIDE);
    }

    #[test]
    fn shortcut_chrome_with_pointer_over_it_hides_on_leave() {
        let mut r = entered();
        go(&mut r, E::Pointer(Chrome));
        assert!(quiet(r.apply(E::Focus(false))));
        assert_eq!(go(&mut r, E::Pointer(Page)), HIDE);
    }

    #[test]
    fn shortcut_chrome_with_panel_open_stays_until_panel_closes() {
        let mut r = entered();
        go(&mut r, E::Panel(Open));
        go(&mut r, E::Pointer(Page));
        assert!(quiet(r.apply(E::Focus(false))));
        assert_eq!(go(&mut r, E::Panel(Closed)), HIDE);
    }

    #[test]
    fn page_input_ends_the_chord_focus_request() {
        let mut waiting = ChromeReveal::new(Overlay);
        go(&mut waiting, E::Chord);
        assert!(waiting.awaits_focus());
        go(&mut waiting, E::PageInput);
        assert!(!waiting.awaits_focus());
        let mut inside = entered();
        assert!(inside.awaits_focus());
        go(&mut inside, E::PageInput);
        assert!(!inside.awaits_focus());
        assert!(inside.is_shown());
    }

    #[test]
    fn a_second_chord_cancels_a_pending_chord_focus_request() {
        let mut r = ChromeReveal::new(Overlay);
        go(&mut r, E::Chord);
        assert_eq!(go(&mut r, E::Chord), HIDE);
        assert!(!r.is_shown());
        assert!(!r.awaits_focus());
    }

    #[test]
    fn page_input_is_quiet_outside_a_shortcut_chrome() {
        let mut hidden = ChromeReveal::new(Overlay);
        let mut hover = ChromeReveal::new(Overlay);
        go(&mut hover, E::Pointer(Edge));
        go(&mut hover, E::Focus(true));
        let mut docked = ChromeReveal::new(Docked);
        for r in [&mut hidden, &mut hover, &mut docked] {
            assert!(quiet(r.apply(E::PageInput)));
            assert!(!r.awaits_focus());
        }
        assert!(hover.is_shown());
    }

    #[test]
    fn adversarial_inputs_are_harmless() {
        let mut r = ChromeReveal::new(Overlay);
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(quiet(r.apply(E::Panel(Closed))));
        assert!(quiet(r.apply(E::Panel(Closed))));
        go(&mut r, E::Pointer(Edge));
        assert!(quiet(r.apply(E::Pointer(Edge))));
        assert!(quiet(r.apply(E::Compact(Overlay))));
    }

    fn event() -> impl Strategy<Value = RevealEvent> {
        let zone = prop_oneof![Just(Edge), Just(Chrome), Just(Page), Just(Outside)];
        prop_oneof![
            prop_oneof![Just(Docked), Just(Overlay)].prop_map(E::Compact),
            zone.prop_map(E::Pointer),
            Just(E::Chord),
            Just(E::Escape),
            any::<bool>().prop_map(E::Focus),
            prop_oneof![Just(Closed), Just(Open)].prop_map(E::Panel),
            Just(E::PageInput),
        ]
    }

    proptest! {
        #[test]
        fn show_effects_alternate_and_replay(
            compact in any::<bool>(),
            events in prop::collection::vec(event(), 0..64),
        ) {
            let mut r = ChromeReveal::new(if compact { Overlay } else { Docked });
            let mut replay = !compact;
            for ev in events {
                if let Some(v) = r.apply(ev).show {
                    prop_assert_eq!(v, !replay);
                    replay = v;
                }
                prop_assert_eq!(replay, r.is_shown());
            }
        }

        #[test]
        fn focus_effects_match_visibility(events in prop::collection::vec(event(), 0..64)) {
            let mut r = ChromeReveal::new(Overlay);
            for ev in events {
                let e = r.apply(ev);
                match e.focus {
                    Some(FocusTarget::Chrome) => {
                        prop_assert_eq!((ev, e.show), (E::Chord, SHOW));
                    }
                    Some(FocusTarget::Page) => prop_assert_eq!(e.show, HIDE),
                    None => {}
                }
            }
        }

        #[test]
        fn a_request_does_not_survive_page_input_docking_or_a_hide(
            events in prop::collection::vec(event(), 0..64),
        ) {
            let mut r = ChromeReveal::new(Overlay);
            for ev in events {
                let e = r.apply(ev);
                if ev == E::PageInput || ev == E::Compact(Docked) || e.show == HIDE {
                    prop_assert!(!r.awaits_focus());
                }
            }
        }

        #[test]
        fn panel_and_dock_invariants(events in prop::collection::vec(event(), 0..64)) {
            let mut r = ChromeReveal::new(Overlay);
            let (mut panel, mut compact) = (false, true);
            for ev in events {
                go(&mut r, ev);
                match ev {
                    E::Panel(p) => panel = p == Open,
                    E::Compact(c) => compact = c == Overlay,
                    E::Pointer(_) | E::Chord | E::Escape | E::Focus(_) | E::PageInput => {}
                }
                if panel {
                    prop_assert!(r.is_shown());
                }
                if !compact {
                    prop_assert!(r.is_shown());
                }
            }
        }
    }
}
