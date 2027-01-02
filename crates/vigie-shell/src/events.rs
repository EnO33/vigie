//! Événements de la boucle et projection affichée : testable sans display.

use std::path::Path;

use vigie_adapter_wry::UiMessageError;
use vigie_app::address_bar::AddressBar;
use vigie_app::appearance::{AppearanceCommand, ColorScheme};
use vigie_app::browse::{BrowseError, Browser, HistoryStatus};
use vigie_app::history_view::HistoryView;
use vigie_app::keys_view::KeysView;
use vigie_app::ports::{ColorSchemeError, HistoryError, PageEngine, PageEvent};
use vigie_app::reveal::PointerZone;
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::{KeyCommand, UiCommand};

use crate::ai::AiEvent;
use crate::history::permissions_warning;

/// Ce qui réveille la boucle : le moteur de pages ou l'interface.
#[derive(Debug)]
pub(crate) enum ShellEvent {
    /// Notification d'une vue de page.
    Page(PageEvent),
    /// Message de la barre, déjà décodé (ou rejeté).
    Ui(Result<UiCommand, UiMessageError>),
    /// Answer of the keychain worker to a command of the given opening of the view.
    Keys(KeysGeneration, KeysView),
    /// Answer of the keychain worker to the AI panel's own key request: a route apart from the
    /// "AI keys" view, so neither answer can render into the other.
    PanelKeys(KeysView),
    /// The keychain worker thread has ended.
    KeysStopped,
    /// The interface view's web process died (ADR-0012).
    ChromeLost,
    /// The deadline armed for this ticket (first load or rebuild) has elapsed.
    ChromeReloadDue(ReloadTicket),
    /// The AI worker has something for the UI thread.
    Ai(AiEvent),
    /// The OS colour scheme was read, or changed, or could not be read.
    Scheme(Result<ColorScheme, ColorSchemeError>),
    /// The reveal chord (`Ctrl+Shift+S`) was pressed.
    RevealChord,
    /// The interface view gained (`true`) or lost (`false`) the keyboard focus. A loss may only
    /// be the window being deactivated: the reveal handler checks before believing it.
    ChromeFocus(bool),
    /// The hover watch saw the pointer enter a zone.
    Pointer(PointerZone),
    /// The user acted in the page (a click, or a key typed outside the chrome).
    PageInput,
    /// A termination signal arrived: leave the loop.
    Shutdown,
}

impl From<AiEvent> for ShellEvent {
    fn from(event: AiEvent) -> Self {
        Self::Ai(event)
    }
}

/// How many times per session the interface view may be rebuilt (ADR-0012 §2).
const MAX_REBUILDS: u8 = 3;

/// Crash-loop guard: allows [`MAX_REBUILDS`] rebuilds, then refuses.
#[derive(Debug, Default)]
pub(crate) struct RebuildBudget(u8);

impl RebuildBudget {
    /// `true` (and the rebuild is counted) while the budget lasts.
    pub(crate) fn allow(&mut self) -> bool {
        let Some(next) = self.0.checked_add(1).filter(|n| *n <= MAX_REBUILDS) else {
            return false;
        };
        self.0 = next;
        true
    }
}

/// Identifies one armed reload deadline (ADR-0012 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ReloadTicket(u64);

impl ReloadTicket {
    /// The ticket after this one.
    pub(crate) fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// The reload deadline currently armed, if any. Arming voids every earlier ticket, so a deadline
/// of a reload that a crash already replaced is ignored.
#[derive(Debug, Default)]
pub(crate) struct ReloadWatch {
    last: ReloadTicket,
    current: Option<ReloadTicket>,
}

impl ReloadWatch {
    /// A new ticket, which voids the earlier ones.
    pub(crate) fn arm(&mut self) -> ReloadTicket {
        self.last = self.last.next();
        self.current = Some(self.last);
        self.last
    }

    /// `true` only for the current ticket on a page that is not loaded. A current ticket
    /// disarms, whatever the answer.
    pub(crate) fn expired(&mut self, ticket: ReloadTicket, loaded: bool) -> bool {
        self.current.take_if(|current| *current == ticket).is_some() && !loaded
    }
}

/// Which opening of the "AI keys" view a command belongs to: a Close starts a new one, so an
/// answer to an earlier opening can be told apart and dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct KeysGeneration(u64);

impl KeysGeneration {
    /// The opening after this one.
    pub(crate) fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }

    /// Number of this opening since `base`, counted from 1: what the page counts on each click
    /// on open since its own load.
    fn opening_since(self, base: Self) -> u64 {
        self.0.wrapping_sub(base.0).wrapping_add(1)
    }
}

/// Whether the view is open, and its current opening.
#[derive(Debug, Default)]
pub(crate) struct KeysGate {
    open: bool,
    generation: KeysGeneration,
    /// The generation at the last reload of the page, which counts its openings from 1 again.
    base: KeysGeneration,
}

impl KeysGate {
    /// The page-relative number of `generation`'s opening, as the page counts it.
    pub(crate) fn opening(&self, generation: KeysGeneration) -> u64 {
        generation.opening_since(self.base)
    }

    /// The page was reloaded: it starts with the view closed and counts from 1. Answers
    /// computed for an earlier generation are dropped.
    pub(crate) fn reloaded(&mut self) {
        self.open = false;
        self.generation = self.generation.next();
        self.base = self.generation;
    }
}

/// What the loop does with an "AI keys" event, given the state of the view.
#[derive(Debug)]
pub(crate) enum KeysStep {
    /// Queue the command, tagged with the opening, on the worker.
    Send(KeysGeneration, KeyCommand),
    /// Draw the view, which answers the given opening; the AI panel learns the snapshot too.
    Render(KeysGeneration, KeysView),
    /// A snapshot only the AI panel takes: its own request, or a view answer that came late.
    Panel(KeysView),
    /// Drop the worker; show the unavailable view if the view is open.
    WorkerStopped {
        open: bool,
        generation: KeysGeneration,
    },
    /// Nothing to do.
    Ignore,
}

/// Routes an appearance command out of the event stream, before the browser sees it (it would
/// be `NotABrowseCommand` there). Any other event comes back unchanged.
pub(crate) fn appearance_step(event: ShellEvent) -> Result<LookStep, ShellEvent> {
    match event {
        ShellEvent::Ui(Ok(UiCommand::Appearance(command))) => Ok(LookStep::Command(command)),
        ShellEvent::Scheme(scheme) => Ok(LookStep::Scheme(scheme)),
        other @ (ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::RevealChord
        | ShellEvent::ChromeFocus(_)
        | ShellEvent::Pointer(_)
        | ShellEvent::PageInput
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Ai(_)
        | ShellEvent::Shutdown) => Err(other),
    }
}

/// What changes the look: a user command, or the OS scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LookStep {
    Command(AppearanceCommand),
    Scheme(Result<ColorScheme, ColorSchemeError>),
}

/// Splits the "AI keys" events off and decides them; anything else comes back for [`apply`].
///
/// Tracks the opening of the view, so a late worker answer cannot reopen a closed view or
/// overwrite a newer one. `Close` never reaches the worker: the view script hides and empties
/// itself.
pub(crate) fn keys_step(gate: &mut KeysGate, event: ShellEvent) -> Result<KeysStep, ShellEvent> {
    Ok(match event {
        ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Close))) => {
            gate.open = false;
            gate.generation = gate.generation.next();
            // The view empties and hides itself on click: nothing to echo back.
            KeysStep::Ignore
        }
        ShellEvent::Ui(Ok(UiCommand::Keys(command))) => {
            gate.open = true;
            KeysStep::Send(gate.generation, command)
        }
        ShellEvent::Keys(generation, view) if gate.open && generation == gate.generation => {
            KeysStep::Render(generation, view)
        }
        // The keychain did change, whatever the view shows now: the panel still learns it.
        ShellEvent::Keys(_, view) | ShellEvent::PanelKeys(view) => KeysStep::Panel(view),
        ShellEvent::KeysStopped => KeysStep::WorkerStopped {
            open: gate.open,
            generation: gate.generation,
        },
        other @ (ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::RevealChord
        | ShellEvent::ChromeFocus(_)
        | ShellEvent::Pointer(_)
        | ShellEvent::PageInput
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Ai(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown) => {
            return Err(other);
        }
    })
}

/// Échec du traitement d'un événement ; la boucle le journalise et continue.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EventError {
    /// Message de l'interface rejeté (sans son contenu).
    #[error(transparent)]
    Message(#[from] UiMessageError),
    /// Échec du cas d'usage.
    #[error(transparent)]
    Browse(#[from] BrowseError),
}

/// Applique l'événement au navigateur.
///
/// # Errors
///
/// [`EventError`] : message invalide ou échec du cas d'usage.
pub(crate) fn apply(
    browser: &mut Browser,
    engine: &mut dyn PageEngine,
    event: ShellEvent,
) -> Result<(), EventError> {
    match event {
        ShellEvent::Page(event) => browser.on_page_event(engine, event)?,
        // Saisie refusée : une notice dans la barre, pas une erreur (ADR-0007 §4).
        ShellEvent::Ui(Err(UiMessageError::InputTooLong)) => browser.input_too_long(),
        ShellEvent::Ui(command) => browser.handle(engine, command?)?,
        // `Keys` and `Ai` are routed by `keys_step` and `ai_step` before `apply`, `Shutdown` is
        // handled by the loop itself; nothing for the browser.
        ShellEvent::Ai(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::RevealChord
        | ShellEvent::ChromeFocus(_)
        | ShellEvent::Pointer(_)
        | ShellEvent::PageInput
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown => {}
    }
    Ok(())
}

/// The log line for a handled `HistoryRecover`: `ok` or the error's Display. `None` for
/// any other failure (including `RecoveryNotOffered`), which the caller logs like any
/// rejected command. Never carries a path or a file name.
pub(crate) fn recovery_line(result: &Result<(), EventError>) -> Option<String> {
    match result {
        Ok(()) => Some("history recovery: ok".to_owned()),
        Err(EventError::Browse(BrowseError::Recovery(e))) => Some(format!("history recovery: {e}")),
        Err(_) => None,
    }
}

/// All the log lines for a handled `HistoryRecover`: [`recovery_line`], then, after a success,
/// the permissions warning for the new history file at `path` (as the startup open logs it).
pub(crate) fn recovery_lines(result: &Result<(), EventError>, path: Option<&Path>) -> Vec<String> {
    let warning = result.as_ref().ok().and(path).and_then(permissions_warning);
    recovery_line(result).into_iter().chain(warning).collect()
}

/// The log lines for an applied event: a recovery's own lines, else the error's Display.
pub(crate) fn applied_lines(
    recovering: bool,
    applied: Result<(), EventError>,
    path: Option<&Path>,
) -> Vec<String> {
    if recovering {
        let lines = recovery_lines(&applied, path);
        if !lines.is_empty() {
            return lines;
        }
    }
    applied.err().map(|e| e.to_string()).into_iter().collect()
}

/// Derniers onglets, dernière barre d'URL et dernier titre effectivement affichés.
#[derive(Debug, Default)]
pub(crate) struct Shown {
    rows: Option<Vec<TabRow>>,
    bar: Option<AddressBar>,
    title: Option<String>,
    history: Option<HistoryView>,
    status: HistoryStatus,
}

impl Shown {
    /// N'appelle `render` / `set_title` que si la valeur diffère de la dernière affichée ;
    /// un rendu en échec n'est pas mémorisé, donc retenté au prochain événement.
    ///
    /// # Errors
    ///
    /// Celle de `render`.
    pub(crate) fn refresh<E>(
        &mut self,
        browser: &Browser,
        render: impl FnOnce(&[TabRow], &AddressBar) -> Result<(), E>,
        set_title: impl FnOnce(&str),
    ) -> Result<(), E> {
        let title = browser.window_title();
        if self.title.as_ref() != Some(&title) {
            set_title(&title);
            self.title = Some(title);
        }
        let (rows, bar) = (browser.tab_bar(), browser.address_bar());
        if self.rows.as_ref() != Some(&rows) || self.bar.as_ref() != Some(&bar) {
            render(&rows, &bar)?;
            self.rows = Some(rows);
            self.bar = Some(bar);
        }
        Ok(())
    }

    /// What `browser` shows right now, recorded without being rendered or logged. The window
    /// title is the one the window was built with, so a change during `start` is still applied
    /// by the first refresh.
    pub(crate) fn recorded(browser: &Browser, window_title: String) -> Self {
        Self {
            rows: Some(browser.tab_bar()),
            bar: Some(browser.address_bar()),
            title: Some(window_title),
            history: browser.history_view(),
            status: browser.history_status(),
        }
    }

    /// Forgets what the page shows, so the next refreshes replay it in full (a rebuilt page is
    /// blank). The history status stays: a rebuild is not a new failure to log. The title stays
    /// too: it belongs to the window, which a rebuild does not touch.
    pub(crate) fn reset(&mut self) {
        let (status, title) = (self.status, self.title.take());
        *self = Self {
            title,
            status,
            ..Self::default()
        };
    }

    /// Brings the interface up to date with the browser: the tabs, the title and the history
    /// panel. Failures go to `report`, they are not fatal.
    pub(crate) fn refresh_all<E: std::fmt::Display, H: std::fmt::Display>(
        &mut self,
        browser: &Browser,
        (render, set_title): (
            impl FnOnce(&[TabRow], &AddressBar) -> Result<(), E>,
            impl FnOnce(&str),
        ),
        (render_history, on_unavailable): (
            impl FnOnce(Option<&HistoryView>) -> Result<(), H>,
            impl FnOnce(HistoryError),
        ),
        report: impl Fn(&dyn std::fmt::Display),
    ) {
        if let Err(error) = self.refresh(browser, render, set_title) {
            report(&error);
        }
        if let Err(error) = self.refresh_history(browser, render_history, on_unavailable) {
            report(&error);
        }
    }

    /// Records the browser's history status as already reported, so that `refresh_history` does
    /// not log it again (a recovery attempt logs its own outcome).
    pub(crate) fn settle_history_status(&mut self, browser: &Browser) {
        self.status = browser.history_status();
    }

    /// Calls `render` only if the history panel changed (a failed render is retried), and
    /// `on_unavailable` once per transition of the status to `Unavailable`.
    ///
    /// # Errors
    ///
    /// That of `render`.
    pub(crate) fn refresh_history<E>(
        &mut self,
        browser: &Browser,
        render: impl FnOnce(Option<&HistoryView>) -> Result<(), E>,
        on_unavailable: impl FnOnce(HistoryError),
    ) -> Result<(), E> {
        let status = browser.history_status();
        if let HistoryStatus::Unavailable(error) = status
            && self.status != status
        {
            on_unavailable(error);
        }
        self.status = status;
        let view = browser.history_view();
        if self.history != view {
            render(view.as_ref())?;
            self.history = view;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_current_ticket_on_an_unloaded_page_expires() {
        let mut watch = ReloadWatch::default();
        let t = watch.arm();
        assert!(watch.expired(t, false));
        // Disarmed by the first answer.
        assert!(!watch.expired(t, false));
    }

    #[test]
    fn arming_twice_leaves_only_the_second_ticket_to_expire_once() {
        let mut watch = ReloadWatch::default();
        let (first, second) = (watch.arm(), watch.arm());
        assert!(!watch.expired(first, false));
        assert!(watch.expired(second, false));
        assert!(!watch.expired(second, false));
    }

    #[test]
    fn a_loaded_page_disarms_the_watch() {
        let mut watch = ReloadWatch::default();
        let t = watch.arm();
        assert!(!watch.expired(t, true));
        assert!(!watch.expired(t, false));
    }

    #[test]
    fn a_rearm_voids_every_earlier_ticket() {
        let mut watch = ReloadWatch::default();
        let (t1, t2) = (watch.arm(), watch.arm());
        let t3 = watch.arm();
        assert!(!watch.expired(t1, false));
        assert!(!watch.expired(t2, false));
        assert!(watch.expired(t3, false));
    }

    #[test]
    fn a_stale_ticket_leaves_the_current_one_armed() {
        let mut watch = ReloadWatch::default();
        let old = watch.arm();
        let current = watch.arm();
        assert!(!watch.expired(old, false));
        assert!(watch.expired(current, false));
    }

    #[test]
    fn the_panel_shown_notification_passes_the_keys_step_untouched() {
        let mut gate = KeysGate::default();
        let event = ShellEvent::Ui(Ok(UiCommand::AiPanelShown));
        assert!(matches!(
            keys_step(&mut gate, event),
            Err(ShellEvent::Ui(Ok(UiCommand::AiPanelShown)))
        ));
        assert!(!gate.open);
        assert_eq!(gate.generation, KeysGate::default().generation);
    }

    #[test]
    fn reload_due_goes_back_to_the_loop() {
        let mut watch = ReloadWatch::default();
        let event = ShellEvent::ChromeReloadDue(watch.arm());
        assert!(keys_step(&mut KeysGate::default(), event).is_err());
    }

    use std::cell::Cell;

    use vigie_adapter_wry::decode;
    use vigie_app::ports::{HistoryStep, PageEngineError};
    use vigie_domain::{TabId, WebUrl};

    use super::*;

    struct Fake;

    impl PageEngine for Fake {
        fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn load(&mut self, _: TabId, _: &WebUrl) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn set_page_area(&mut self, _: vigie_app::ports::PageArea) -> Result<(), PageEngineError> {
            Ok(())
        }
    }

    #[test]
    fn ui_commands_open_activate_and_close_tabs() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let first = browser.open_blank(&mut engine).unwrap();
        apply(
            &mut browser,
            &mut engine,
            ShellEvent::Ui(Ok(UiCommand::NewTab)),
        )
        .unwrap();
        assert_eq!(browser.tab_bar().len(), 2);
        apply(
            &mut browser,
            &mut engine,
            ShellEvent::Ui(Ok(UiCommand::Activate(first))),
        )
        .unwrap();
        assert!(browser.tab_bar().first().is_some_and(|r| r.active));
        for row in browser.tab_bar() {
            apply(
                &mut browser,
                &mut engine,
                ShellEvent::Ui(Ok(UiCommand::Close(row.id))),
            )
            .unwrap();
        }
        assert_eq!(browser.tab_bar().len(), 0);
        assert_eq!(browser.window_title(), "Vigie");
    }

    /// Chemin de l'IPC : texte brut de la vue → `decode` de l'adaptateur → `apply`.
    #[test]
    fn raw_ipc_messages_open_then_activate_the_first_tab() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let first = browser.open_blank(&mut engine).unwrap();
        for raw in [
            r#"{"cmd":"new_tab"}"#.to_owned(),
            format!(r#"{{"cmd":"activate","tab":"{}"}}"#, first.get()),
        ] {
            apply(&mut browser, &mut engine, ShellEvent::Ui(decode(&raw))).unwrap();
        }
        let rows = browser.tab_bar();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().filter(|r| r.active).count(), 1);
        assert!(rows.first().is_some_and(|r| r.active && r.id == first));
    }

    #[test]
    fn invalid_message_is_an_error_and_changes_nothing() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let err = UiMessageError::Malformed;
        let shown = apply(&mut browser, &mut engine, ShellEvent::Ui(Err(err)));
        assert!(matches!(shown, Err(EventError::Message(_))));
        assert_eq!(browser.tab_bar().len(), 0);
    }

    #[test]
    fn refresh_renders_and_titles_only_on_change() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let (renders, titles) = (Cell::new(0), Cell::new(0));
        let mut refresh = |current: &Browser| {
            shown
                .refresh(
                    current,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| titles.set(titles.get() + 1),
                )
                .unwrap();
        };
        refresh(&browser);
        refresh(&browser);
        assert_eq!((renders.get(), titles.get()), (1, 1));
        browser.open_blank(&mut engine).unwrap();
        refresh(&browser);
        assert_eq!(renders.get(), 2);
    }

    #[test]
    fn failed_render_is_retried() {
        let (browser, mut shown) = (Browser::new(), Shown::default());
        assert!(shown.refresh(&browser, |_, _| Err(()), |_| {}).is_err());
        let ok = Cell::new(false);
        shown
            .refresh(
                &browser,
                |_, _| {
                    ok.set(true);
                    Ok::<(), ()>(())
                },
                |_| {},
            )
            .unwrap();
        assert!(ok.get());
    }

    #[test]
    fn url_change_without_label_change_renders_again() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let tab = browser.open_blank(&mut engine).unwrap();
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser| {
            shown
                .refresh(
                    b,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| {},
                )
                .unwrap();
        };
        refresh(&browser);
        refresh(&browser);
        assert_eq!(renders.get(), 1);
        let go = |b: &mut Browser, e: &mut Fake, path: &str| {
            let url = WebUrl::parse(&format!("https://example.org/{path}")).unwrap();
            let kind = vigie_app::ports::PageEventKind::UrlChanged(url);
            apply(b, e, ShellEvent::Page(PageEvent { tab, kind })).unwrap();
        };
        // Libellé (hôte) stabilisé d'abord : seul le chemin change ensuite.
        go(&mut browser, &mut engine, "a");
        refresh(&browser);
        assert_eq!(renders.get(), 2);
        go(&mut browser, &mut engine, "b");
        refresh(&browser);
        assert_eq!(renders.get(), 3);
    }

    #[test]
    fn input_too_long_sets_a_notice_without_error_or_engine_call() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser| {
            shown
                .refresh(
                    b,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| {},
                )
                .unwrap();
        };
        refresh(&browser);
        let event = ShellEvent::Ui(Err(UiMessageError::InputTooLong));
        apply(&mut browser, &mut engine, event).unwrap();
        assert_eq!(browser.tab_bar().len(), 0);
        assert!(browser.address_bar().notice.is_some());
        refresh(&browser);
        assert_eq!(renders.get(), 2);
    }

    #[test]
    fn go_loads_through_the_engine() {
        use vigie_domain::AddressInput;
        #[derive(Default)]
        struct Loads(Vec<String>);
        impl PageEngine for Loads {
            fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn load(&mut self, _: TabId, url: &WebUrl) -> Result<(), PageEngineError> {
                self.0.push(url.as_str().to_owned());
                Ok(())
            }
            fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn set_page_area(
                &mut self,
                _: vigie_app::ports::PageArea,
            ) -> Result<(), PageEngineError> {
                Ok(())
            }
        }
        let (mut browser, mut engine) = (Browser::new(), Loads::default());
        let input = AddressInput::new("example.org/x").unwrap();
        let event = ShellEvent::Ui(Ok(UiCommand::Go(input)));
        apply(&mut browser, &mut engine, event).unwrap();
        assert_eq!(engine.0, ["https://example.org/x"]);
    }

    #[test]
    fn keys_events_are_routed_and_close_stays_on_the_ui_thread() {
        use vigie_app::ai::ProviderKind;
        let mut gate = KeysGate::default();
        let mut routed = |c| keys_step(&mut gate, ShellEvent::Ui(Ok(UiCommand::Keys(c))));
        assert!(matches!(routed(KeyCommand::Close), Ok(KeysStep::Ignore)));
        assert!(matches!(
            routed(KeyCommand::Open),
            Ok(KeysStep::Send(_, KeyCommand::Open))
        ));
        assert!(matches!(
            routed(KeyCommand::Remove(ProviderKind::OpenAi)),
            Ok(KeysStep::Send(_, KeyCommand::Remove(_)))
        ));
        let mut other = KeysGate::default();
        assert!(keys_step(&mut other, ShellEvent::Ui(Ok(UiCommand::NewTab))).is_err());
        let malformed = ShellEvent::Ui(Err(UiMessageError::Malformed));
        assert!(keys_step(&mut other, malformed).is_err());
    }

    fn step(gate: &mut KeysGate, event: ShellEvent) -> KeysStep {
        keys_step(gate, event).unwrap()
    }

    fn empty_view() -> KeysView {
        use vigie_app::keys_view::{KeychainState, KeysView};
        KeysView {
            keychain: KeychainState::Available,
            rows: Vec::new(),
            notice: None,
        }
    }

    #[test]
    fn a_late_answer_does_not_reopen_a_closed_view() {
        let mut gate = KeysGate::default();
        let g0 = KeysGeneration::default();
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(g0, empty_view())),
            KeysStep::Panel(_)
        ));
        assert!(matches!(
            step(&mut gate, ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Open)))),
            KeysStep::Send(g, _) if g == g0
        ));
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(g0, empty_view())),
            KeysStep::Render(..)
        ));
        assert!(matches!(
            step(
                &mut gate,
                ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Close)))
            ),
            KeysStep::Ignore
        ));
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(g0, empty_view())),
            KeysStep::Panel(_)
        ));
    }

    #[test]
    fn an_answer_from_an_earlier_opening_is_ignored_after_a_reopen() {
        let mut gate = KeysGate::default();
        let KeysStep::Send(first, _) = step(
            &mut gate,
            ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Open))),
        ) else {
            panic!("expected a send");
        };
        step(
            &mut gate,
            ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Close))),
        );
        let KeysStep::Send(second, _) = step(
            &mut gate,
            ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Open))),
        ) else {
            panic!("expected a send");
        };
        assert_ne!(first, second);
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(first, empty_view())),
            KeysStep::Panel(_)
        ));
        // The stamp the page compares with its own count: 1 for the first opening, 2 for the next.
        assert_eq!((gate.opening(first), gate.opening(second)), (1, 2));
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(second, empty_view())),
            KeysStep::Render(g, _) if g == second
        ));
    }

    #[test]
    fn a_reload_drops_stale_answers_and_restarts_the_opening_count() {
        let mut gate = KeysGate::default();
        let open = || ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Open)));
        let KeysStep::Send(before, _) = step(&mut gate, open()) else {
            panic!("expected a send");
        };
        gate.reloaded();
        // The request in flight answers after the reload: not rendered.
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(before, empty_view())),
            KeysStep::Panel(_)
        ));
        // The page is blank and closed: the user opens the view again.
        let KeysStep::Send(after, _) = step(&mut gate, open()) else {
            panic!("expected a send");
        };
        assert_eq!(gate.opening(after), 1);
        assert!(matches!(
            step(&mut gate, ShellEvent::Keys(after, empty_view())),
            KeysStep::Render(g, _) if g == after
        ));
        // A close then a reopen is the page's 2nd opening since its load.
        step(
            &mut gate,
            ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Close))),
        );
        let KeysStep::Send(again, _) = step(&mut gate, open()) else {
            panic!("expected a send");
        };
        assert_eq!(gate.opening(again), 2);
    }

    #[test]
    fn rebuild_budget_allows_three_then_refuses() {
        let mut budget = RebuildBudget::default();
        assert!([(); 3].iter().all(|()| budget.allow()));
        assert!(!budget.allow());
        assert!(!budget.allow());
    }

    #[test]
    fn reset_replays_the_page_but_not_the_window_title_or_the_history_status() {
        let (mut engine, mut shown) = (Fake, Shown::default());
        let mut browser = Browser::new().with_history_unavailable(HistoryError::Corrupt);
        browser.open_blank(&mut engine).unwrap();
        let (renders, titles, panels, statuses) =
            (Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0));
        let refresh = |target: &mut Shown| {
            target.refresh_all(
                &browser,
                (
                    |_: &[TabRow], _: &AddressBar| {
                        renders.set(renders.get() + 1);
                        Ok::<(), String>(())
                    },
                    |_: &str| titles.set(titles.get() + 1),
                ),
                (
                    |_: Option<&HistoryView>| {
                        panels.set(panels.get() + 1);
                        Ok::<(), String>(())
                    },
                    |_| statuses.set(statuses.get() + 1),
                ),
                |_| {},
            );
        };
        refresh(&mut shown);
        refresh(&mut shown);
        assert_eq!((renders.get(), titles.get(), statuses.get()), (1, 1, 1));
        shown.reset();
        refresh(&mut shown);
        assert_eq!((renders.get(), titles.get()), (2, 1));
        // The status line is not logged again by a rebuild.
        assert_eq!(statuses.get(), 1);
    }

    #[test]
    fn a_recorded_shown_replays_nothing() {
        let mut engine = Fake;
        let mut browser = Browser::new().with_history_unavailable(HistoryError::Corrupt);
        browser.open_blank(&mut engine).unwrap();
        Shown::recorded(&browser, browser.window_title()).refresh_all(
            &browser,
            (
                |_: &[TabRow], _: &AddressBar| Err::<(), _>("render"),
                |_: &str| panic!("title"),
            ),
            (
                |_: Option<&HistoryView>| Err::<(), _>("panel"),
                |_| panic!("status"),
            ),
            |_| panic!("nothing to render"),
        );
    }

    #[test]
    fn a_title_changed_since_the_window_was_built_is_set_once() {
        let mut engine = Fake;
        let mut browser = Browser::new();
        browser.open_blank(&mut engine).unwrap();
        let mut shown = Shown::recorded(&browser, "Old".to_owned());
        let titles = Cell::new(0);
        for _ in 0..2 {
            shown
                .refresh(
                    &browser,
                    |_: &[TabRow], _: &AddressBar| Ok::<(), String>(()),
                    |title| {
                        assert_eq!(title, browser.window_title());
                        titles.set(titles.get() + 1);
                    },
                )
                .unwrap();
        }
        assert_eq!(titles.get(), 1);
    }

    #[test]
    fn appearance_commands_are_routed_before_the_browser() {
        let event = ShellEvent::Ui(Ok(UiCommand::Appearance(AppearanceCommand::Open)));
        assert!(matches!(
            appearance_step(event),
            Ok(LookStep::Command(AppearanceCommand::Open))
        ));
        assert!(appearance_step(ShellEvent::Ui(Ok(UiCommand::NewTab))).is_err());
    }

    #[test]
    fn scheme_readings_are_routed_before_the_browser() {
        for reading in [Ok(ColorScheme::Dark), Err(ColorSchemeError::Unavailable)] {
            assert!(matches!(
                appearance_step(ShellEvent::Scheme(reading)),
                Ok(LookStep::Scheme(r)) if r == reading
            ));
        }
    }

    #[test]
    fn refresh_all_reports_failures() {
        let (mut engine, mut shown) = (Fake, Shown::default());
        let mut browser = Browser::new();
        browser.open_blank(&mut engine).unwrap();
        let reports = Cell::new(0);
        shown.refresh_all(
            &browser,
            (
                |_: &[TabRow], _: &AddressBar| Err::<(), _>("render"),
                |_: &str| {},
            ),
            (|_: Option<&HistoryView>| Ok::<(), String>(()), |_| {}),
            |_| reports.set(reports.get() + 1),
        );
        assert_eq!(reports.get(), 1);
    }

    #[test]
    fn a_stopped_worker_reports_whether_the_view_is_open() {
        let mut gate = KeysGate::default();
        assert!(matches!(
            step(&mut gate, ShellEvent::KeysStopped),
            KeysStep::WorkerStopped { open: false, .. }
        ));
        step(
            &mut gate,
            ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Open))),
        );
        assert!(matches!(
            step(&mut gate, ShellEvent::KeysStopped),
            KeysStep::WorkerStopped { open: true, .. }
        ));
    }

    #[test]
    fn rejected_key_messages_and_events_never_show_the_key() {
        let witness = "sk-vigie-witness";
        let long = format!("sk-{}", "x".repeat(5000));
        let raws = [
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{witness}"}}"#),
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{long}"}}"#),
            format!(r#"{{"cmd":"key_set","provider":"{witness}","key":"{witness}"}}"#),
            format!(r#"{{"cmd":"key_set","key":"{witness}""#),
        ];
        for raw in raws {
            // What the loop reports: `report(&error)` writes the `Display` text.
            let event = ShellEvent::Ui(decode(&raw));
            let debug = format!("{event:?}");
            let shown = match keys_step(&mut KeysGate::default(), event) {
                Ok(_) => debug.clone(),
                Err(event) => match apply(&mut Browser::new(), &mut Fake, event) {
                    Err(error) => format!("{error} {error:?} {debug}"),
                    Ok(()) => debug.clone(),
                },
            };
            assert!(
                !shown.contains(witness) && !shown.contains("xxxx"),
                "{shown}"
            );
        }
    }

    #[test]
    fn query_too_long_is_a_non_fatal_error_without_content() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let event = ShellEvent::Ui(Err(UiMessageError::QueryTooLong));
        let error = apply(&mut browser, &mut engine, event).unwrap_err();
        assert!(matches!(
            error,
            EventError::Message(UiMessageError::QueryTooLong)
        ));
        assert_eq!(error.to_string(), "query too long");
    }

    #[test]
    fn unavailable_history_is_reported_once_per_transition() {
        let mut shown = Shown::default();
        let browser = Browser::new().with_history_unavailable(HistoryError::Corrupt);
        let reports = Cell::new(0);
        for _ in 0..3 {
            shown
                .refresh_history(
                    &browser,
                    |_| Ok::<(), ()>(()),
                    |e| {
                        assert_eq!(e, HistoryError::Corrupt);
                        reports.set(reports.get() + 1);
                    },
                )
                .unwrap();
        }
        assert_eq!(reports.get(), 1);
    }

    #[test]
    fn settled_status_is_not_reported_again() {
        let mut shown = Shown::default();
        let browser = Browser::new().with_history_unavailable(HistoryError::Corrupt);
        shown.settle_history_status(&browser);
        shown
            .refresh_history(&browser, |_| Ok::<(), ()>(()), |_| panic!("reported twice"))
            .unwrap();
    }

    #[test]
    fn history_panel_renders_only_on_change_and_failure_is_retried() {
        use vigie_domain::HistoryQuery;
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser, fail: bool| {
            shown.refresh_history(
                b,
                |_| {
                    renders.set(renders.get() + 1);
                    if fail { Err(()) } else { Ok(()) }
                },
                |_| {},
            )
        };
        refresh(&browser, false).unwrap();
        assert_eq!(renders.get(), 0);
        let search = UiCommand::HistorySearch(HistoryQuery::new("").unwrap());
        browser.handle(&mut engine, search).unwrap();
        assert!(refresh(&browser, true).is_err());
        refresh(&browser, false).unwrap();
        refresh(&browser, false).unwrap();
        assert_eq!(renders.get(), 2);
    }
}
