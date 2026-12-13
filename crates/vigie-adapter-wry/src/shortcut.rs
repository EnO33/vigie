//! The `Ctrl+Shift+A` chord that toggles the AI panel (ADR-0013 §6), caught on the toplevel
//! before GTK forwards the key to the focused view, so the page never sees it.

use gtk::gdk::{self, EventKey, ModifierType, keys::constants};
use gtk::glib::Propagation;
use gtk::prelude::{IsA, WidgetExt};

/// Modifiers that change a chord. `AltGr` (`MOD5`) is; Caps Lock (`LOCK`) and Num Lock (`MOD2`) are not.
const CHORD_MODIFIERS: ModifierType = ModifierType::CONTROL_MASK
    .union(ModifierType::SHIFT_MASK)
    .union(ModifierType::MOD1_MASK)
    .union(ModifierType::MOD5_MASK)
    .union(ModifierType::SUPER_MASK)
    .union(ModifierType::HYPER_MASK)
    .union(ModifierType::META_MASK);

/// Whether `keyval` with `modifiers` is exactly `Ctrl+Shift+A`; `A` and `a` both match.
#[must_use]
pub fn is_panel_toggle(keyval: u32, modifiers: ModifierType) -> bool {
    modifiers & CHORD_MODIFIERS == ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK
        && (keyval == *constants::A || keyval == *constants::a)
}

/// Whether `keyval` is an ASCII letter (`A`-`Z`, `a`-`z`).
fn is_latin_letter(keyval: u32) -> bool {
    char::from_u32(keyval).is_some_and(|c| c.is_ascii_alphabetic())
}

/// The keyval of `event`'s hardware key in keyboard group 0 with no modifier, so a non-Latin
/// active layout still matches the physical `A` key when group 0 is Latin.
fn group0_keyval(event: &EventKey) -> Option<u32> {
    let keymap = gdk::Keymap::for_display(&gdk::Display::default()?)?;
    keymap
        .translate_keyboard_state(
            u32::from(event.hardware_keycode()),
            ModifierType::empty(),
            0,
        )
        .map(|(keyval, ..)| keyval)
}

/// Calls `toggle` on `Ctrl+Shift+A` and swallows the key; every other key goes on unchanged.
/// Connect it on the toplevel: a handler there runs before the window's default handler, which
/// is what forwards the key to the focused widget.
pub fn on_panel_toggle(window: &impl IsA<gtk::Widget>, toggle: impl Fn() + 'static) {
    window.connect_key_press_event(move |_, event| {
        let state = event.state();
        let keyval = *event.keyval();
        // The keymap lookup only runs for the right modifiers and a non-Latin active key.
        let matched = is_panel_toggle(keyval, state)
            || (state & CHORD_MODIFIERS == ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK
                && !is_latin_letter(keyval)
                && group0_keyval(event).is_some_and(|k| is_panel_toggle(k, state)));
        if matched {
            toggle();
            Propagation::Stop
        } else {
            Propagation::Proceed
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CS: ModifierType = ModifierType::CONTROL_MASK.union(ModifierType::SHIFT_MASK);

    #[test]
    fn the_chord_matches_in_either_case() {
        assert!(is_panel_toggle(*constants::A, CS));
        assert!(is_panel_toggle(*constants::a, CS));
    }

    #[test]
    fn lock_modifiers_are_ignored() {
        let locks = ModifierType::LOCK_MASK | ModifierType::MOD2_MASK;
        assert!(is_panel_toggle(*constants::A, CS | locks));
    }

    #[test]
    fn altgr_is_not_ignored() {
        assert!(!is_panel_toggle(
            *constants::A,
            CS | ModifierType::MOD5_MASK
        ));
    }

    #[test]
    fn only_ascii_letters_are_latin() {
        assert!(is_latin_letter(*constants::q));
        assert!(!is_latin_letter(*constants::Cyrillic_ef));
    }

    #[test]
    fn other_chords_do_not_match() {
        let none = ModifierType::empty();
        assert!(!is_panel_toggle(*constants::a, ModifierType::CONTROL_MASK)); // Ctrl+A
        assert!(!is_panel_toggle(*constants::A, ModifierType::SHIFT_MASK)); // Shift+A
        assert!(!is_panel_toggle(*constants::a, none)); // A
        assert!(!is_panel_toggle(*constants::B, CS)); // Ctrl+Shift+B
        assert!(!is_panel_toggle(
            *constants::A,
            CS | ModifierType::MOD1_MASK
        )); // Alt added
    }

    #[test]
    fn a_non_latin_keyval_does_not_match() {
        assert!(!is_panel_toggle(*constants::Cyrillic_ef, CS));
    }
}
