//! Appearance wiring: runs a user command through the session, applies what changed, saves it.

use vigie_adapter_config::TomlAppearanceStore;
use vigie_adapter_wry::{ChromeError, ViewHost, WryChrome};
use vigie_app::appearance::{
    Accent, AppearanceCommand, AppearanceSession, AppearanceView, Shown, Theme, window_background,
};
use vigie_app::design::{Px, TOKENS};
use vigie_app::ports::{AppearanceStore, WindowSurface};

use std::mem::Discriminant;

use vigie_app::layout::LayoutError;

use crate::report;

/// The interface document, as far as the appearance is concerned (a seam for tests).
pub(crate) trait Interface {
    fn reload(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError>;
    fn restart(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError>;
    fn set_appearance(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError>;
    fn render_appearance(&self, view: AppearanceView) -> Result<(), ChromeError>;
}

impl Interface for WryChrome {
    fn reload(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError> {
        Self::reload(self, theme, accent)
    }
    fn restart(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError> {
        Self::restart(self, theme, accent)
    }
    fn set_appearance(&self, theme: Theme, accent: Accent) -> Result<(), ChromeError> {
        Self::set_appearance(self, theme, accent)
    }
    fn render_appearance(&self, view: AppearanceView) -> Result<(), ChromeError> {
        Self::render_appearance(self, &view)
    }
}

/// What the window needs to show and keep the appearance: the session (the one owner of the
/// choice), its file, and the window background.
pub(crate) struct Look<S = ViewHost, St = TomlAppearanceStore> {
    session: AppearanceSession,
    store: St,
    host: S,
    /// Kind of the layout error being reported, until a valid size.
    pub(crate) episode: Option<Discriminant<LayoutError>>,
}

impl<S: WindowSurface, St: AppearanceStore> Look<S, St> {
    pub(crate) const fn new(session: AppearanceSession, store: St, host: S) -> Self {
        Self {
            session,
            store,
            host,
            episode: None,
        }
    }

    /// The layout margin of the current choice.
    pub(crate) const fn margin(&self) -> Px {
        card_margin(self.session.shown().card)
    }

    /// Reloads the interface document in the session's theme and accent (ADR-0016).
    pub(crate) fn reload(&self, chrome: &impl Interface) -> Result<(), ChromeError> {
        let (theme, accent) = recovery_look(&self.session);
        chrome.reload(theme, accent)
    }

    /// Restarts the interface web process, then loads it in the session's theme and accent.
    pub(crate) fn restart(&self, chrome: &impl Interface) -> Result<(), ChromeError> {
        let (theme, accent) = recovery_look(&self.session);
        chrome.restart(theme, accent)
    }

    /// First batch after a recovery: idempotent with the document's own theme.
    pub(crate) fn resend(&self, chrome: &impl Interface) {
        let (theme, accent) = recovery_look(&self.session);
        chrome
            .set_appearance(theme, accent)
            .and_then(|()| chrome.render_appearance(self.session.view()))
            .unwrap_or_else(|e| report(&e));
    }

    /// Runs a user command. Returns whether the layout margin changed: the pages must follow.
    pub(crate) fn command(&mut self, chrome: &impl Interface, command: AppearanceCommand) -> bool {
        let before = self.margin();
        run(
            &mut self.session,
            &self.store,
            command,
            |now| {
                paint(&self.host, now);
                chrome
                    .set_appearance(now.theme, now.accent)
                    .unwrap_or_else(|e| report(&e));
            },
            |view| {
                chrome
                    .render_appearance(*view)
                    .unwrap_or_else(|e| report(&e));
            },
        );
        self.margin() != before
    }
}

/// The theme and accent a recovered interface document must load in: the session's, shown or not
/// yet shown by the page (a failed `setAppearance` must not lose them).
pub(crate) fn recovery_look(session: &AppearanceSession) -> (Theme, Accent) {
    let now = session.shown();
    (now.theme, now.accent)
}

/// The margin the layout leaves around the pages: the card's, or none without a card.
pub(crate) const fn card_margin(card: bool) -> Px {
    if card { TOKENS.card_margin } else { Px::new(0) }
}

/// Paints the window background for `shown`.
pub(crate) fn paint(surface: &impl WindowSurface, shown: Shown) {
    surface.paint(window_background(shown.theme, shown.accent, shown.backdrop));
}

/// Applies `command`: shows what changed through `show`, then saves a changed choice. A failed
/// save does not undo the change: the session turns it into a notice. `render` repaints the
/// section once, after both.
///
/// The save runs on the calling thread: a `fsync` of a ~100-byte file (see the PR for timings).
pub(crate) fn run(
    session: &mut AppearanceSession,
    store: &impl AppearanceStore,
    command: AppearanceCommand,
    show: impl FnOnce(Shown),
    render: impl FnOnce(&AppearanceView),
) {
    let effects = session.apply(command);
    let mut repaint = effects.repaint;
    if let Some(shown) = effects.show {
        show(shown);
    }
    if let Some(choice) = effects.save {
        let after = match store.save(&choice) {
            Ok(()) => session.save_succeeded(choice),
            Err(_) => session.save_failed(choice),
        };
        repaint |= after.repaint;
    }
    if repaint {
        render(&session.view());
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use vigie_app::appearance::{
        Appearance, AppearanceNotice, BackdropStyle, ColorScheme, Theme, ThemeChoice,
    };
    use vigie_app::ports::AppearanceStoreError;

    use super::*;

    #[derive(Default)]
    struct Store {
        saved: RefCell<Vec<Appearance>>,
        fail: Cell<bool>,
    }

    impl AppearanceStore for Store {
        fn load(&self) -> Result<Option<Appearance>, AppearanceStoreError> {
            Ok(None)
        }
        fn save(&self, a: &Appearance) -> Result<(), AppearanceStoreError> {
            if self.fail.get() {
                return Err(AppearanceStoreError::Unwritable);
            }
            self.saved.borrow_mut().push(*a);
            Ok(())
        }
    }

    type Call = (&'static str, Option<(Theme, Accent)>);

    #[derive(Default)]
    struct Chrome {
        calls: RefCell<Vec<Call>>,
    }

    impl Chrome {
        fn log(&self, name: &'static str, look: Option<(Theme, Accent)>) {
            self.calls.borrow_mut().push((name, look));
        }
    }

    impl Interface for Chrome {
        fn reload(&self, t: Theme, a: Accent) -> Result<(), ChromeError> {
            self.log("reload", Some((t, a)));
            Ok(())
        }
        fn restart(&self, t: Theme, a: Accent) -> Result<(), ChromeError> {
            self.log("restart", Some((t, a)));
            Ok(())
        }
        fn set_appearance(&self, t: Theme, a: Accent) -> Result<(), ChromeError> {
            self.log("set", Some((t, a)));
            Ok(())
        }
        fn render_appearance(&self, _: AppearanceView) -> Result<(), ChromeError> {
            self.log("render", None);
            Ok(())
        }
    }

    #[derive(Default)]
    struct Surface(Cell<u32>);

    impl WindowSurface for Surface {
        fn paint(&self, _: vigie_app::appearance::WindowBackground) {
            self.0.set(self.0.get().saturating_add(1));
        }
    }

    fn look() -> Look<Surface, Store> {
        Look::new(session(), Store::default(), Surface::default())
    }

    #[test]
    fn recovery_replays_the_session_after_a_failed_set_appearance() {
        let (mut look, chrome) = (look(), Chrome::default());
        look.command(
            &chrome,
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark)),
        );
        look.command(&chrome, AppearanceCommand::SetAccent(Accent::Violet));
        chrome.calls.borrow_mut().clear();
        let dark_violet = Some((Theme::Dark, Accent::Violet));
        assert!(look.reload(&chrome).is_ok());
        assert!(look.restart(&chrome).is_ok());
        look.resend(&chrome);
        assert_eq!(
            *chrome.calls.borrow(),
            [
                ("reload", dark_violet),
                ("restart", dark_violet),
                ("set", dark_violet),
                ("render", None)
            ]
        );
    }

    #[test]
    fn only_the_card_moves_the_layout_and_every_change_is_painted() {
        let (mut look, chrome) = (look(), Chrome::default());
        assert!(!look.command(&chrome, AppearanceCommand::SetAccent(Accent::Violet)));
        assert_eq!(look.host.0.get(), 1);
        assert!(look.command(&chrome, AppearanceCommand::SetCard(false)));
        assert_eq!(look.host.0.get(), 2);
        assert!(look.command(&chrome, AppearanceCommand::SetCard(true)));
    }

    #[test]
    fn paint_reaches_the_surface() {
        let surface = Surface::default();
        paint(&surface, session().shown());
        assert_eq!(surface.0.get(), 1);
    }

    fn session() -> AppearanceSession {
        AppearanceSession::new(Ok(None), Ok(ColorScheme::Light))
    }

    fn go(
        s: &mut AppearanceSession,
        store: &Store,
        c: AppearanceCommand,
    ) -> (Vec<Shown>, Vec<AppearanceView>) {
        let (mut shown, mut views) = (vec![], vec![]);
        run(s, store, c, |x| shown.push(x), |v| views.push(*v));
        (shown, views)
    }

    #[test]
    fn a_change_is_shown_saved_and_rendered_once() {
        let (mut s, store) = (session(), Store::default());
        let (shown, views) = go(
            &mut s,
            &store,
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark)),
        );
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].theme, Theme::Dark);
        assert_eq!(store.saved.borrow().len(), 1);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].notice, None);
    }

    #[test]
    fn recovery_uses_the_session_choice_after_a_failed_save() {
        let (mut s, store) = (session(), Store::default());
        store.fail.set(true);
        go(
            &mut s,
            &store,
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark)),
        );
        go(&mut s, &store, AppearanceCommand::SetAccent(Accent::Violet));
        assert_eq!(recovery_look(&s), (Theme::Dark, Accent::Violet));
    }

    #[test]
    fn card_off_means_no_margin() {
        let (mut s, store) = (session(), Store::default());
        let (shown, _) = go(&mut s, &store, AppearanceCommand::SetCard(false));
        assert_eq!(shown.first().map(|x| card_margin(x.card)), Some(Px::new(0)));
        assert_eq!(card_margin(true), TOKENS.card_margin);
    }

    #[test]
    fn a_failed_save_still_applies_and_shows_the_notice() {
        let (mut s, store) = (session(), Store::default());
        store.fail.set(true);
        let (shown, views) = go(&mut s, &store, AppearanceCommand::SetAccent(Accent::Violet));
        assert_eq!(shown.first().map(|x| x.accent), Some(Accent::Violet));
        assert_eq!(
            views.last().and_then(|v| v.notice),
            Some(AppearanceNotice::ChoiceNotSaved)
        );
    }

    #[test]
    fn open_saves_nothing() {
        let (mut s, store) = (session(), Store::default());
        let (shown, views) = go(&mut s, &store, AppearanceCommand::Open);
        assert!(shown.is_empty() && store.saved.borrow().is_empty());
        assert!(views.first().is_some_and(|v| v.open));
    }

    #[test]
    fn the_whole_choice_of_the_story_applies_at_once() {
        let (mut s, store) = (session(), Store::default());
        for c in [
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Sage)),
            AppearanceCommand::SetAccent(Accent::Violet),
            AppearanceCommand::SetBackdrop(BackdropStyle::Gradient),
            AppearanceCommand::SetCard(false),
        ] {
            go(&mut s, &store, c);
        }
        let last = store.saved.borrow().last().copied();
        assert_eq!(
            last,
            Some(Appearance {
                theme: ThemeChoice::Fixed(Theme::Sage),
                accent: Accent::Violet,
                backdrop: BackdropStyle::Gradient,
                card: false
            })
        );
    }
}
