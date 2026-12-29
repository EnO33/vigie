//! Appearance wiring: runs a user command or an OS scheme reading through the session, applies
//! what changed, and saves a user command's result (never a scheme reading).

use vigie_adapter_config::TomlAppearanceStore;
use vigie_adapter_wry::{ChromeError, ViewHost};
use vigie_app::appearance::{
    Accent, Appearance, AppearanceCommand, AppearanceSession, AppearanceView, ColorScheme, Density,
    Shown, Theme, window_background,
};
use vigie_app::design::{Px, TOKENS};
use vigie_app::layout::ChromeMode;
use vigie_app::ports::{AppearanceStore, AppearanceStoreError, ColorSchemeError, WindowSurface};

use std::fmt::Display;
use std::io::{self, Write};

use crate::events::LookStep;
use crate::fit::{Frame, chrome_mode};
use crate::ready::LINE_PREFIX;
use crate::report;

type Sent = Result<(), ChromeError>;

/// What the window needs to show and keep the appearance: the session (the one owner of the
/// choice), its file, and the window background.
pub(crate) struct Look<S = ViewHost, St = TomlAppearanceStore> {
    session: AppearanceSession,
    store: St,
    host: S,
    /// The scheme error being reported, until a successful reading. Starts as `Unavailable`
    /// ("nothing has worked yet"), so a clean start without a portal is not logged.
    scheme_error: Option<ColorSchemeError>,
}

impl<S: WindowSurface, St: AppearanceStore> Look<S, St> {
    pub(crate) const fn new(session: AppearanceSession, store: St, host: S) -> Self {
        Self {
            session,
            store,
            host,
            scheme_error: Some(ColorSchemeError::Unavailable),
        }
    }

    /// The error to log for this reading: once per episode. Only a success ends an episode.
    /// `Unavailable` is logged unless nothing has worked yet (the starting state, or a previous
    /// `Unavailable`): no portal at start is a normal desktop and stays quiet. After a
    /// success, `Unavailable` means the signal stream ended, i.e. the session bus connection was
    /// lost (the stream does not track the portal's owner): that is logged once (#1175). A portal
    /// crash during the first read is reported by the port as `Disconnected`, which is logged
    /// (#1178).
    fn scheme_line(
        &mut self,
        reading: Result<ColorScheme, ColorSchemeError>,
    ) -> Option<ColorSchemeError> {
        let error = reading.err();
        let fresh = error.filter(|e| self.scheme_error != Some(*e));
        self.scheme_error = error;
        fresh
    }

    /// The layout margin of the current choice.
    pub(crate) const fn margin(&self) -> Px {
        card_margin(self.session.shown().card)
    }

    /// Where the chrome sits: over the pages in compact mode, else beside them.
    pub(crate) const fn mode(&self) -> ChromeMode {
        chrome_mode(self.session.shown().compact)
    }

    /// The layout inputs of the current choice.
    pub(crate) const fn frame(&self) -> Frame {
        Frame {
            margin: self.margin(),
            mode: self.mode(),
        }
    }

    /// Reloads or restarts the interface in the session's theme, accent and density (ADR-0016).
    pub(crate) fn recover(&self, load: impl FnOnce(Theme, Accent, Density) -> Sent) -> Sent {
        let (theme, accent, density) = recovery_look(&self.session);
        load(theme, accent, density)
    }

    /// First batch after a recovery: idempotent with the document's own look.
    pub(crate) fn resend(
        &self,
        set: impl FnOnce(Theme, Accent, Density) -> Sent,
        render: impl FnOnce(AppearanceView) -> Sent,
    ) {
        let (theme, accent, density) = recovery_look(&self.session);
        set(theme, accent, density)
            .and_then(|()| render(self.session.view()))
            .unwrap_or_else(|e| report(&e));
    }

    /// The OS scheme changed (or could not be read): shows and repaints what the session says,
    /// never saves. The card is not touched, so the layout does not move.
    fn scheme(
        &mut self,
        set: impl FnOnce(Theme, Accent, Density) -> Sent,
        render: impl FnOnce(AppearanceView) -> Sent,
        scheme: Result<ColorScheme, ColorSchemeError>,
        mut report: impl FnMut(&dyn Display),
    ) {
        if let Some(error) = self.scheme_line(scheme) {
            report(&error);
        }
        let page = recovery_look(&self.session);
        let effects = self.session.on_scheme(scheme);
        if let Some(now) = effects.show {
            show(&self.host, page, set, now);
        }
        if effects.repaint {
            render(self.session.view()).unwrap_or_else(|e| report(&e));
        }
    }

    /// Runs one step. Returns whether the layout frame (margin or chrome mode) changed: only a command can move it.
    pub(crate) fn step(
        &mut self,
        set: impl FnOnce(Theme, Accent, Density) -> Sent,
        render: impl FnOnce(AppearanceView) -> Sent,
        step: LookStep,
        report: impl FnMut(&dyn Display),
    ) -> bool {
        match step {
            LookStep::Command(command) => self.command(set, render, command),
            LookStep::Scheme(scheme) => {
                self.scheme(set, render, scheme, report);
                false
            }
        }
    }

    /// Runs a user command. Returns whether the layout frame changed: the pages must follow.
    fn command(
        &mut self,
        set: impl FnOnce(Theme, Accent, Density) -> Sent,
        render: impl FnOnce(AppearanceView) -> Sent,
        command: AppearanceCommand,
    ) -> bool {
        let before = self.frame();
        let page = recovery_look(&self.session);
        run(
            &mut self.session,
            &self.store,
            command,
            &mut io::stderr(),
            |now| show(&self.host, page, set, now),
            |view| {
                render(*view).unwrap_or_else(|e| report(&e));
            },
        );
        self.frame() != before
    }
}

/// Paints `now`, and sends `set` only if the page's theme, accent or density differ: the card
/// changes nothing the page shows.
fn show(
    host: &impl WindowSurface,
    page: (Theme, Accent, Density),
    set: impl FnOnce(Theme, Accent, Density) -> Sent,
    now: Shown,
) {
    paint(host, now);
    if (now.theme, now.accent, now.density) != page {
        set(now.theme, now.accent, now.density).unwrap_or_else(|e| report(&e));
    }
}

/// The theme, accent and density a recovered interface document must load in: the session's, shown or not
/// yet shown by the page (a failed `setAppearance` must not lose them).
pub(crate) fn recovery_look(session: &AppearanceSession) -> (Theme, Accent, Density) {
    let now = session.shown();
    (now.theme, now.accent, now.density)
}

/// The margin the layout leaves around the pages: the card's, or none without a card.
pub(crate) const fn card_margin(card: bool) -> Px {
    if card { TOKENS.card_margin } else { Px::new(0) }
}

/// Paints the window background for `shown`.
pub(crate) fn paint(surface: &impl WindowSurface, shown: Shown) {
    surface.paint(window_background(shown.theme, shown.accent, shown.backdrop));
}

/// Loads the saved appearance; a failure is logged by kind before the session falls back.
pub(crate) fn load_logged(
    store: &impl AppearanceStore,
    log: &mut impl Write,
) -> Result<Option<Appearance>, AppearanceStoreError> {
    let loaded = store.load();
    if let Err(error) = &loaded {
        log_store_error(log, "load", *error);
    }
    loaded
}

/// Logs the failure kind, never a path or content (the error carries neither).
fn log_store_error(log: &mut impl Write, action: &str, error: AppearanceStoreError) {
    writeln!(log, "{LINE_PREFIX}appearance {action}: {error:?}").ok(); // nowhere to report a failed write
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
    log: &mut impl Write,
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
            Err(error) => {
                log_store_error(log, "save", error);
                session.save_failed(choice)
            }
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

    type Call = (&'static str, Option<(Theme, Accent, Density)>);

    #[derive(Default)]
    struct Chrome {
        calls: RefCell<Vec<Call>>,
        lines: RefCell<Vec<String>>,
    }

    impl Chrome {
        fn log(&self, name: &'static str, look: Option<(Theme, Accent, Density)>) {
            self.calls.borrow_mut().push((name, look));
        }
    }

    #[derive(Default)]
    struct Surface(Cell<u32>);

    impl WindowSurface for Surface {
        fn paint(&self, _: vigie_app::appearance::WindowBackground) {
            self.0.set(self.0.get().saturating_add(1));
        }
    }

    fn step(look: &mut Look<Surface, Store>, chrome: &Chrome, s: LookStep) -> bool {
        look.step(
            |t, a, d| {
                chrome.log("set", Some((t, a, d)));
                Ok(())
            },
            |_| {
                chrome.log("render", None);
                Ok(())
            },
            s,
            |line| chrome.lines.borrow_mut().push(line.to_string()),
        )
    }

    fn cmd(look: &mut Look<Surface, Store>, chrome: &Chrome, c: AppearanceCommand) -> bool {
        step(look, chrome, LookStep::Command(c))
    }

    fn look() -> Look<Surface, Store> {
        Look::new(session(), Store::default(), Surface::default())
    }

    #[test]
    fn the_frame_follows_the_compact_setting() {
        let (mut look, chrome) = (look(), Chrome::default());
        assert_eq!(look.mode(), ChromeMode::Docked);
        assert!(cmd(&mut look, &chrome, AppearanceCommand::SetCompact(true)));
        assert_eq!(look.mode(), ChromeMode::Overlay);
        assert_eq!(look.frame().mode, ChromeMode::Overlay);
        assert!(cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetCompact(false)
        ));
        assert_eq!(look.frame().mode, ChromeMode::Docked);
    }

    #[test]
    fn recovery_replays_the_session_after_a_failed_set_appearance() {
        let (mut look, chrome) = (look(), Chrome::default());
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark)),
        );
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetAccent(Accent::Violet),
        );
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetDensity(Density::Dense),
        );
        chrome.calls.borrow_mut().clear();
        let dark_violet = Some((Theme::Dark, Accent::Violet, Density::Dense));
        let at = |name, t, a, d| {
            chrome.log(name, Some((t, a, d)));
            Ok(())
        };
        assert!(look.recover(|t, a, d| at("reload", t, a, d)).is_ok());
        assert!(look.recover(|t, a, d| at("restart", t, a, d)).is_ok());
        look.resend(
            |t, a, d| at("set", t, a, d),
            |_| {
                chrome.log("render", None);
                Ok(())
            },
        );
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
        assert!(!cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetAccent(Accent::Violet)
        ));
        assert_eq!(look.host.0.get(), 1);
        assert!(cmd(&mut look, &chrome, AppearanceCommand::SetCard(false)));
        assert_eq!(look.host.0.get(), 2);
        assert!(cmd(&mut look, &chrome, AppearanceCommand::SetCard(true)));
    }

    fn scheme(
        look: &mut Look<Surface, Store>,
        chrome: &Chrome,
        r: Result<ColorScheme, ColorSchemeError>,
    ) {
        let moved = step(look, chrome, LookStep::Scheme(r));
        assert!(!moved, "a scheme reading never moves the layout");
    }

    #[test]
    fn system_choice_follows_the_os_scheme_without_saving() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Ok(ColorScheme::Dark));
        assert_eq!(look.host.0.get(), 1);
        assert_eq!(
            *chrome.calls.borrow(),
            [(
                "set",
                Some((
                    Theme::Dark,
                    recovery_look(&look.session).1,
                    Density::Standard
                ))
            )]
        );
        assert!(look.store.saved.borrow().is_empty());
    }

    #[test]
    fn an_unreadable_scheme_shows_the_notice_and_never_saves() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Err(ColorSchemeError::Unavailable));
        assert_eq!(*chrome.calls.borrow(), [("render", None)]);
        assert!(look.store.saved.borrow().is_empty());
    }

    #[test]
    fn scheme_errors_are_logged_once_per_episode() {
        use ColorSchemeError::{Disconnected, SettingNotFound, Timeout, UnknownValue, Unsupported};
        let (mut look, chrome) = (look(), Chrome::default());
        for e in [
            Timeout,
            Unsupported,
            SettingNotFound,
            UnknownValue,
            Disconnected,
        ] {
            chrome.lines.borrow_mut().clear();
            scheme(&mut look, &chrome, Err(e));
            assert_eq!(*chrome.lines.borrow(), [e.to_string()]);
            scheme(&mut look, &chrome, Err(e));
            assert_eq!(chrome.lines.borrow().len(), 1, "same error twice");
            scheme(&mut look, &chrome, Ok(ColorScheme::Dark));
            scheme(&mut look, &chrome, Err(e));
            assert_eq!(chrome.lines.borrow().len(), 2, "new episode after success");
        }
    }

    #[test]
    fn a_portal_that_was_never_there_stays_quiet() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Err(ColorSchemeError::Unavailable));
        assert!(chrome.lines.borrow().is_empty(), "clean start is silent");
    }

    #[test]
    fn a_portal_crash_during_the_first_read_is_logged_once() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Err(ColorSchemeError::Disconnected));
        scheme(&mut look, &chrome, Err(ColorSchemeError::Disconnected));
        assert_eq!(
            *chrome.lines.borrow(),
            [ColorSchemeError::Disconnected.to_string()]
        );
    }

    #[test]
    fn a_portal_lost_after_working_is_logged_once() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Ok(ColorScheme::Dark));
        scheme(&mut look, &chrome, Err(ColorSchemeError::Unavailable));
        scheme(&mut look, &chrome, Err(ColorSchemeError::Unavailable));
        assert_eq!(
            *chrome.lines.borrow(),
            [ColorSchemeError::Unavailable.to_string()]
        );
    }

    #[test]
    fn unavailable_after_another_error_is_logged() {
        let (mut look, chrome) = (look(), Chrome::default());
        scheme(&mut look, &chrome, Err(ColorSchemeError::Timeout));
        scheme(&mut look, &chrome, Err(ColorSchemeError::Unavailable));
        assert_eq!(chrome.lines.borrow().len(), 2);
    }

    #[test]
    fn a_fixed_theme_ignores_the_os_scheme() {
        let (mut look, chrome) = (look(), Chrome::default());
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Sage)),
        );
        chrome.calls.borrow_mut().clear();
        let painted = look.host.0.get();
        scheme(&mut look, &chrome, Ok(ColorScheme::Dark));
        assert!(chrome.calls.borrow().is_empty());
        assert_eq!(look.host.0.get(), painted);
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
        run(
            s,
            store,
            c,
            &mut Vec::new(),
            |x| shown.push(x),
            |v| views.push(*v),
        );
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
        assert_eq!(
            recovery_look(&s),
            (Theme::Dark, Accent::Violet, Density::Standard)
        );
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
                card: false,
                ..Appearance::default()
            })
        );
    }

    struct Failing(AppearanceStoreError);

    impl AppearanceStore for Failing {
        fn load(&self) -> Result<Option<Appearance>, AppearanceStoreError> {
            Err(self.0)
        }
        fn save(&self, _: &Appearance) -> Result<(), AppearanceStoreError> {
            Err(self.0)
        }
    }

    fn text(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap_or_default()
    }

    #[test]
    fn a_failed_load_logs_its_kind_only() {
        for kind in [
            AppearanceStoreError::Unreadable,
            AppearanceStoreError::TooLarge,
            AppearanceStoreError::Malformed,
        ] {
            let mut out = Vec::new();
            assert_eq!(load_logged(&Failing(kind), &mut out), Err(kind));
            assert_eq!(
                text(out),
                format!("{LINE_PREFIX}appearance load: {kind:?}\n")
            );
        }
    }

    #[test]
    fn a_failed_save_logs_its_kind_and_keeps_the_notice() {
        let mut s = session();
        let mut out = Vec::new();
        let mut views = vec![];
        run(
            &mut s,
            &Failing(AppearanceStoreError::Unwritable),
            AppearanceCommand::SetAccent(Accent::Violet),
            &mut out,
            |_| {},
            |v| views.push(*v),
        );
        assert_eq!(
            text(out),
            format!("{LINE_PREFIX}appearance save: Unwritable\n")
        );
        assert_eq!(
            views.last().and_then(|v| v.notice),
            Some(AppearanceNotice::ChoiceNotSaved)
        );
    }

    #[test]
    fn success_logs_nothing() {
        let mut out = Vec::new();
        assert!(load_logged(&Store::default(), &mut out).is_ok());
        let mut s = session();
        run(
            &mut s,
            &Store::default(),
            AppearanceCommand::SetCard(false),
            &mut out,
            |_| {},
            |_| {},
        );
        assert_eq!(text(out), "");
    }

    #[test]
    fn a_density_change_alone_sends_set_appearance() {
        let (mut look, chrome) = (look(), Chrome::default());
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetDensity(Density::Dense),
        );
        let sets: Vec<_> = chrome
            .calls
            .borrow()
            .iter()
            .filter(|c| c.0 == "set")
            .map(|c| c.1)
            .collect();
        assert_eq!(sets.len(), 1);
        assert_eq!(
            sets.first().and_then(|s| s.map(|l| l.2)),
            Some(Density::Dense)
        );
    }

    #[test]
    fn set_appearance_is_sent_only_when_theme_accent_or_density_changes() {
        let (mut look, chrome) = (look(), Chrome::default());
        cmd(&mut look, &chrome, AppearanceCommand::SetCard(false));
        assert!(chrome.calls.borrow().iter().all(|c| c.0 != "set"));
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetAccent(Accent::Violet),
        );
        let sets = chrome
            .calls
            .borrow()
            .iter()
            .filter(|c| c.0 == "set")
            .count();
        assert_eq!(sets, 1);
        cmd(
            &mut look,
            &chrome,
            AppearanceCommand::SetDensity(Density::Dense),
        );
        let sets_after_density = chrome
            .calls
            .borrow()
            .iter()
            .filter(|c| c.0 == "set")
            .count();
        assert_eq!(sets_after_density, 2);
    }
}
