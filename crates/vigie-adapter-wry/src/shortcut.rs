//! The `Ctrl+Shift+A` chord that toggles the AI panel (ADR-0013 §6), caught on the toplevel
//! before GTK forwards the key to the focused view, so the page never sees it.

use std::cell::Cell;
use std::rc::Rc;

use gtk::gdk::{
    self, ModifierType,
    keys::{Key, constants},
};
use gtk::glib::{Propagation, SignalHandlerId};
use gtk::prelude::{IsA, WidgetExt};

/// Modifiers that change a chord. `AltGr` (`MOD5`) is; Caps Lock (`LOCK`) and Num Lock (`MOD2`) are not.
const CHORD_MODIFIERS: ModifierType = ModifierType::CONTROL_MASK
    .union(ModifierType::SHIFT_MASK)
    .union(ModifierType::MOD1_MASK)
    .union(ModifierType::MOD5_MASK)
    .union(ModifierType::SUPER_MASK)
    .union(ModifierType::HYPER_MASK)
    .union(ModifierType::META_MASK);

const CHORD: ModifierType = ModifierType::CONTROL_MASK.union(ModifierType::SHIFT_MASK);

/// Whether `key` with `modifiers` is exactly `Ctrl+Shift+A`; `A` and `a` both match.
fn is_panel_toggle(key: Key, modifiers: ModifierType) -> bool {
    modifiers & CHORD_MODIFIERS == CHORD && key.to_lower() == constants::a
}

/// Whether `key` is an ASCII letter (`A`-`Z`, `a`-`z`).
fn is_latin_letter(key: Key) -> bool {
    key.to_unicode().is_some_and(|c| c.is_ascii_alphabetic())
}

/// The key of the hardware key `keycode` in keyboard group 0 with no modifier, so a non-Latin
/// active layout still matches the physical `A` key when group 0 is Latin.
fn group0_keyval(keycode: u16) -> Option<Key> {
    let keymap = gdk::Keymap::for_display(&gdk::Display::default()?)?;
    keymap
        .translate_keyboard_state(u32::from(keycode), ModifierType::empty(), 0)
        .map(|(keyval, ..)| Key::from(keyval))
}

/// Whether a key press is the chord: the active key matches, or, for a non-Latin active key,
/// the key of the same hardware key in group 0 (`group0`, only called then) does.
fn is_toggle_press(key: Key, state: ModifierType, group0: impl FnOnce() -> Option<Key>) -> bool {
    is_panel_toggle(key, state)
        || (state & CHORD_MODIFIERS == CHORD
            && !is_latin_letter(key)
            && group0().is_some_and(|k| is_panel_toggle(k, state)))
}

/// The hardware key of the chord while it is held down, so autorepeat presses do not toggle again.
#[derive(Default)]
struct Held(Cell<Option<u16>>);

impl Held {
    /// Whether this press of `code` is a new physical press (not an autorepeat of the held one).
    fn press(&self, code: u16) -> bool {
        let fresh = self.0.get() != Some(code);
        self.0.set(Some(code));
        fresh
    }

    /// Re-arms the chord when `code` is released.
    fn release(&self, code: u16) {
        if self.0.get() == Some(code) {
            self.0.set(None);
        }
    }

    /// Re-arms the chord: the release of a key held while the focus left never arrives.
    fn clear(&self) {
        self.0.set(None);
    }
}

/// Calls `toggle` once per physical press of `Ctrl+Shift+A` and swallows its key presses,
/// autorepeats included; every other key, and every release, goes on unchanged.
/// Connect it on the toplevel: a handler there runs before the window's default handler, which
/// is what forwards the key to the focused widget.
///
/// Returns the connected handlers, for a caller that must disconnect them; dropping them keeps
/// the handlers connected.
#[must_use]
pub fn on_panel_toggle(
    window: &impl IsA<gtk::Widget>,
    toggle: impl Fn() + 'static,
) -> Vec<SignalHandlerId> {
    let held = Rc::new(Held::default());
    let on_press = Rc::clone(&held);
    let press = window.connect_key_press_event(move |_, event| {
        if is_toggle_press(event.keyval(), event.state(), || {
            group0_keyval(event.hardware_keycode())
        }) {
            if on_press.press(event.hardware_keycode()) {
                toggle();
            }
            Propagation::Stop
        } else {
            Propagation::Proceed
        }
    });
    let on_release = Rc::clone(&held);
    let release = window.connect_key_release_event(move |_, event| {
        on_release.release(event.hardware_keycode());
        Propagation::Proceed
    });
    let focus_out = window.connect_focus_out_event(move |_, _| {
        held.clear();
        Propagation::Proceed
    });
    vec![press, release, focus_out]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CS: ModifierType = ModifierType::CONTROL_MASK.union(ModifierType::SHIFT_MASK);

    #[test]
    fn the_chord_matches_in_either_case() {
        assert!(is_panel_toggle(constants::A, CS));
        assert!(is_panel_toggle(constants::a, CS));
    }

    #[test]
    fn lock_modifiers_are_ignored() {
        let locks = ModifierType::LOCK_MASK | ModifierType::MOD2_MASK;
        assert!(is_panel_toggle(constants::A, CS | locks));
    }

    #[test]
    fn a_non_latin_key_falls_back_to_group_0_only_for_the_right_modifiers() {
        let ef = constants::Cyrillic_ef;
        assert!(is_toggle_press(ef, CS, || Some(constants::a)));
        assert!(!is_toggle_press(ef, CS, || Some(constants::b)));
        assert!(!is_toggle_press(ef, CS, || None));
        assert!(!is_toggle_press(ef, ModifierType::CONTROL_MASK, || Some(
            constants::a
        )));
        assert!(!is_toggle_press(ef, CS | ModifierType::MOD1_MASK, || Some(
            constants::a
        )));
    }

    #[test]
    fn a_latin_key_never_asks_group_0() {
        // AZERTY group 0 with a QWERTY active group: Ctrl+Shift+Q must not toggle.
        assert!(!is_toggle_press(constants::Q, CS, || panic!(
            "group 0 asked"
        )));
        assert!(is_toggle_press(constants::A, CS, || panic!(
            "group 0 asked"
        )));
    }

    #[test]
    fn exactly_the_two_chord_modifiers_match() {
        let (c, s) = (ModifierType::CONTROL_MASK, ModifierType::SHIFT_MASK);
        assert!(!is_panel_toggle(constants::A, c));
        assert!(!is_panel_toggle(constants::A, s));
        assert!(!is_panel_toggle(
            constants::A,
            c ^ s ^ ModifierType::MOD1_MASK
        ));
    }

    #[test]
    fn altgr_is_not_ignored() {
        assert!(!is_panel_toggle(constants::A, CS | ModifierType::MOD5_MASK));
    }

    #[test]
    fn only_ascii_letters_are_latin() {
        assert!(is_latin_letter(constants::q));
        assert!(!is_latin_letter(constants::Cyrillic_ef));
    }

    #[test]
    fn other_chords_do_not_match() {
        let none = ModifierType::empty();
        assert!(!is_panel_toggle(constants::a, ModifierType::CONTROL_MASK)); // Ctrl+A
        assert!(!is_panel_toggle(constants::A, ModifierType::SHIFT_MASK)); // Shift+A
        assert!(!is_panel_toggle(constants::a, none)); // A
        assert!(!is_panel_toggle(constants::B, CS)); // Ctrl+Shift+B
        assert!(!is_panel_toggle(constants::A, CS | ModifierType::MOD1_MASK)); // Alt added
    }

    #[test]
    fn a_non_latin_keyval_does_not_match() {
        assert!(!is_panel_toggle(constants::Cyrillic_ef, CS));
    }

    #[test]
    fn autorepeat_presses_of_the_held_key_do_not_toggle_again() {
        let held = Held::default();
        assert!(held.press(38));
        assert!(!held.press(38));
        assert!(!held.press(38));
        held.release(38);
        assert!(held.press(38));
    }

    #[test]
    fn releasing_another_key_does_not_re_arm() {
        let held = Held::default();
        assert!(held.press(38));
        held.release(50);
        assert!(!held.press(38));
    }

    #[test]
    fn clearing_re_arms() {
        let held = Held::default();
        assert!(held.press(38));
        held.clear();
        assert!(held.press(38));
    }

    /// Real keymap: needs a display, so it skips itself without `VIGIE_REQUIRE_X11=1`.
    #[test]
    fn group_0_keyval_of_the_a_key_is_a() {
        let require = std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1");
        if gtk::init().is_err() {
            assert!(!require, "gtk::init failed under VIGIE_REQUIRE_X11=1");
            return;
        }
        let keymap = gdk::Display::default()
            .and_then(|d| gdk::Keymap::for_display(&d))
            .expect("keymap");
        let entry = keymap
            .entries_for_keyval(*constants::a)
            .into_iter()
            .next()
            .expect("a key for a");
        let code = u16::try_from(entry.keycode()).expect("keycode fits u16");
        assert_eq!(group0_keyval(code), Some(constants::a));
    }

    #[test]
    fn super_hyper_and_meta_are_not_ignored() {
        for extra in [
            ModifierType::SUPER_MASK,
            ModifierType::HYPER_MASK,
            ModifierType::META_MASK,
        ] {
            assert!(!is_panel_toggle(constants::A, CS | extra));
        }
    }
}
