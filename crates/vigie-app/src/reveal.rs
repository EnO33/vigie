//! Show/hide policy of the chrome in compact mode (ADR-0017 §3).
//!
//! A pure state machine: the shell feeds [`RevealEvent`]s in and applies the
//! [`RevealEffects`] that come out. No toolkit type appears here.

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
    /// Compact mode switched on or off.
    Compact(bool),
    /// The pointer entered a zone.
    Pointer(PointerZone),
    /// The reveal shortcut was pressed.
    Chord,
    /// The escape key was pressed.
    Escape,
    /// `true`: keyboard focus is inside the chrome.
    Focus(bool),
    /// A panel (menu, popover) anchored to the chrome opened or closed.
    Panel(bool),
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Compact off: always shown.
    Docked,
    Hidden,
    Hover,
    Shortcut,
}

/// Visibility state of the chrome.
#[derive(Clone, Copy, Debug)]
pub struct ChromeReveal {
    mode: Mode,
    focus_inside: bool,
    panel: bool,
    zone: PointerZone,
}

impl ChromeReveal {
    /// Starts docked (`compact` off) or hidden (`compact` on).
    #[must_use]
    pub fn new(compact: bool) -> Self {
        Self {
            mode: if compact { Mode::Hidden } else { Mode::Docked },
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

    /// Feeds one event and returns the effects to carry out.
    pub fn apply(&mut self, event: RevealEvent) -> RevealEffects {
        let compact = self.mode != Mode::Docked;
        match event {
            RevealEvent::Compact(on) => return self.set_compact(on),
            RevealEvent::Pointer(zone) => {
                self.zone = zone;
                if self.mode == Mode::Hidden && !self.panel && zone == PointerZone::Edge {
                    return self.set(Mode::Hover, None);
                }
            }
            RevealEvent::Focus(inside) => self.focus_inside = inside,
            RevealEvent::Panel(open) => {
                let was_open = std::mem::replace(&mut self.panel, open);
                if open && self.mode == Mode::Hidden {
                    return self.set(Mode::Hover, None);
                }
                if !was_open || open {
                    return RevealEffects::default();
                }
            }
            RevealEvent::Chord if compact && !self.panel => {
                return if self.mode == Mode::Hidden {
                    self.set(Mode::Shortcut, Some(FocusTarget::Chrome))
                } else {
                    self.set(Mode::Hidden, Some(FocusTarget::Page))
                };
            }
            RevealEvent::Escape if compact && !self.panel && self.mode != Mode::Hidden => {
                return self.set(Mode::Hidden, Some(FocusTarget::Page));
            }
            RevealEvent::Chord | RevealEvent::Escape => return RevealEffects::default(),
        }
        self.hover_hide()
    }

    fn set_compact(&mut self, on: bool) -> RevealEffects {
        match (on, self.mode) {
            (false, Mode::Docked) | (true, Mode::Hidden | Mode::Hover | Mode::Shortcut) => {
                RevealEffects::default()
            }
            (false, _) => self.set(Mode::Docked, None),
            (true, _) if self.panel => self.set(Mode::Hover, None),
            (true, _) => {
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
        let mut r = ChromeReveal::new(false);
        assert!(r.is_shown());
        for e in [
            E::Pointer(Edge),
            E::Pointer(Page),
            E::Chord,
            E::Escape,
            E::Panel(true),
            E::Panel(false),
            E::Focus(false),
        ] {
            assert!(quiet(r.apply(e)));
            assert!(r.is_shown());
        }
        assert_eq!(go(&mut r, E::Compact(true)), HIDE);
    }

    #[test]
    fn hover_reveals_and_hides() {
        let mut r = ChromeReveal::new(true);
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
        let mut r = ChromeReveal::new(true);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        assert!(quiet(r.apply(E::Pointer(Page))));
        assert_eq!(go(&mut r, E::Focus(false)), HIDE);
    }

    #[test]
    fn focus_lost_with_pointer_in_chrome_stays() {
        let mut r = ChromeReveal::new(true);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        go(&mut r, E::Pointer(Chrome));
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(r.is_shown());
    }

    #[test]
    fn chord_shows_then_ignores_pointer_then_hides() {
        let mut r = ChromeReveal::new(true);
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
        let mut r = ChromeReveal::new(true);
        assert!(quiet(r.apply(E::Escape)));
    }

    #[test]
    fn panel_pins_chrome() {
        let mut r = ChromeReveal::new(true);
        assert_eq!(go(&mut r, E::Panel(true)), SHOW);
        assert!(quiet(r.apply(E::Chord)));
        assert!(quiet(r.apply(E::Escape)));
        assert!(quiet(r.apply(E::Pointer(Page))));
        assert_eq!(go(&mut r, E::Panel(false)), HIDE);
    }

    #[test]
    fn panel_close_stays_when_pointer_in_chrome_or_focus_inside() {
        let mut r = ChromeReveal::new(true);
        go(&mut r, E::Panel(true));
        go(&mut r, E::Pointer(Chrome));
        assert!(quiet(r.apply(E::Panel(false))));

        let mut r2 = ChromeReveal::new(true);
        go(&mut r2, E::Panel(true));
        go(&mut r2, E::Pointer(Page));
        go(&mut r2, E::Focus(true));
        assert!(quiet(r2.apply(E::Panel(false))));
        assert!(r2.is_shown());
    }

    #[test]
    fn compact_off_docks_and_compact_on_hides_with_focus() {
        let mut r = ChromeReveal::new(true);
        go(&mut r, E::Pointer(Edge));
        go(&mut r, E::Focus(true));
        let e5 = r.apply(E::Compact(false));
        assert!(e5.show.is_none() && e5.focus.is_none());
        assert!(r.is_shown());
        let e6 = r.apply(E::Compact(true));
        assert_eq!((e6.show, e6.focus), (HIDE, Some(FocusTarget::Page)));
    }

    #[test]
    fn adversarial_inputs_are_harmless() {
        let mut r = ChromeReveal::new(true);
        assert!(quiet(r.apply(E::Focus(false))));
        assert!(quiet(r.apply(E::Panel(false))));
        assert!(quiet(r.apply(E::Panel(false))));
        go(&mut r, E::Pointer(Edge));
        assert!(quiet(r.apply(E::Pointer(Edge))));
        assert!(quiet(r.apply(E::Compact(true))));
    }

    fn event() -> impl Strategy<Value = RevealEvent> {
        let zone = prop_oneof![Just(Edge), Just(Chrome), Just(Page), Just(Outside)];
        prop_oneof![
            any::<bool>().prop_map(E::Compact),
            zone.prop_map(E::Pointer),
            Just(E::Chord),
            Just(E::Escape),
            any::<bool>().prop_map(E::Focus),
            any::<bool>().prop_map(E::Panel),
        ]
    }

    proptest! {
        #[test]
        fn show_effects_alternate_and_replay(
            compact in any::<bool>(),
            events in prop::collection::vec(event(), 0..64),
        ) {
            let mut r = ChromeReveal::new(compact);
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
        fn chords_toggle(n in 0usize..50) {
            let mut r = ChromeReveal::new(true);
            for _ in 0..n {
                go(&mut r, E::Chord);
            }
            prop_assert_eq!(r.is_shown(), n % 2 == 1);
        }

        #[test]
        fn panel_and_dock_invariants(events in prop::collection::vec(event(), 0..64)) {
            let mut r = ChromeReveal::new(true);
            let (mut panel, mut compact) = (false, true);
            for ev in events {
                go(&mut r, ev);
                match ev {
                    E::Panel(p) => panel = p,
                    E::Compact(c) => compact = c,
                    E::Pointer(_) | E::Chord | E::Escape | E::Focus(_) => {}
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
