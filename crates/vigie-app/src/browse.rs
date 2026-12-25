//! Cas d'usage de navigation : ouvrir une page, naviguer, recharger et intégrer
//! les événements du moteur dans l'état des onglets (ADR-0005).

use std::collections::HashSet;
use std::fmt;

use vigie_domain::{
    AddressInput, Destination, HistoryEntry, HistoryEntryId, HistoryQuery, SearchEngine, TabId,
    TabStrip, TabStripError, VisitUrl, WebUrl, classify,
};

use crate::address_bar::{AddressBar, AddressNotice, AddressText};
use crate::history_view::{HISTORY_ROWS, HistoryRow, HistoryView, RecoveryOffer};
use crate::ports::{
    Clock, History, HistoryError, HistoryRecovery, HistoryStep, OldDatabase, PageEngine,
    PageEngineError, PageEvent, PageEventKind, Recovered, RecoveryError,
};
use crate::tab_bar::{TabLabel, TabRow, page_label};
#[cfg(test)]
use crate::ui_command::KeyCommand;
use crate::ui_command::UiCommand;

/// Titre de fenêtre quand aucun onglet n'a ni titre ni adresse.
const APP_TITLE: &str = "Vigie";

/// Échecs d'une action de navigation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrowseError {
    /// Opération impossible sur la barre d'onglets.
    #[error(transparent)]
    Tabs(#[from] TabStripError),
    /// Le moteur de pages a échoué.
    #[error(transparent)]
    Engine(#[from] PageEngineError),
    /// The history port failed, or the entry is not in the displayed result.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The history recovery failed.
    #[error(transparent)]
    Recovery(#[from] RecoveryError),
    /// `HistoryRecover` arrived while the recovery is not offered: nothing was called.
    #[error("history recovery is not offered")]
    RecoveryNotOffered,
    /// A key command reached the browser: the shell routes those to the keychain worker.
    #[error("key commands are not browse commands")]
    NotABrowseCommand,
}

/// State of the navigation history.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HistoryStatus {
    /// Visits are recorded.
    Enabled,
    /// No history was provided: nothing is recorded.
    #[default]
    Disabled,
    /// Storage failed; navigation continues without recording.
    Unavailable(HistoryError),
}

/// Result of the last recovery attempt, kept for the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryOutcome {
    Failed(RecoveryError),
    Recovered(OldDatabase),
}

/// État de navigation : onglets et vues dont le rendu est perdu.
#[derive(Default)]
pub struct Browser {
    tabs: TabStrip,
    renderer_lost: HashSet<TabId>,
    /// The active tab's view failed to show and is still hidden; `activate` retries it.
    active_hidden: bool,
    search: Option<SearchEngine>,
    notice: Option<AddressNotice>,
    history: Option<Box<dyn History>>,
    /// Serves both visit recording and recovery; survives the drop of `history`.
    clock: Option<Box<dyn Clock>>,
    recovery: Option<Box<dyn HistoryRecovery>>,
    /// Outcome of the last recovery attempt. `Recovered` is cleared by a visit, a removal or a
    /// clear (even when the port call fails: the call reached the port); a retryable failure by
    /// any history change.
    recovery_outcome: Option<RecoveryOutcome>,
    /// A retry puts no user data at risk: nothing was set aside since the last
    /// `Reopen { Missing }`. Survives `Failed(SetAside | NamesExhausted)`, which change nothing
    /// on disk, and the forgetting of the outcome.
    retry_safe: bool,
    history_status: HistoryStatus,
    /// Last query and its result; `Some` while the history panel is open. The query is
    /// kept only here and never logged.
    history_panel: Option<(HistoryQuery, Vec<HistoryEntry>)>,
}

// Manual: tabs hold addresses and titles, which must never reach a debug output.
impl fmt::Debug for Browser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Browser")
            .field("tab_count", &self.tabs.tabs().len())
            .field("active", &self.active_id())
            .field("renderer_lost", &self.renderer_lost)
            .field("active_hidden", &self.active_hidden)
            .field("search", &self.search)
            .field("notice", &self.notice)
            .field("history_status", &self.history_status)
            .field("recovery", &self.recovery.is_some())
            .field(
                "history_rows",
                &self.history_panel.as_ref().map(|(_, rows)| rows.len()),
            )
            .finish_non_exhaustive()
    }
}

impl Browser {
    /// Navigateur sans onglet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Fixe le moteur de recherche ; sans lui, une recherche est refusée.
    #[must_use]
    pub fn with_search_engine(mut self, search: Option<SearchEngine>) -> Self {
        self.search = search;
        self
    }

    /// Enables visit recording.
    #[must_use]
    pub fn with_history(mut self, history: Box<dyn History>, clock: Box<dyn Clock>) -> Self {
        self.history = Some(history);
        self.clock = Some(clock);
        self.history_status = HistoryStatus::Enabled;
        self
    }

    /// Enables the guided recovery of a damaged history (ADR-0008 §11). The clock gives the
    /// time handed to the port.
    #[must_use]
    pub fn with_history_recovery(
        mut self,
        recovery: Box<dyn HistoryRecovery>,
        clock: Box<dyn Clock>,
    ) -> Self {
        self.recovery = Some(recovery);
        self.clock = Some(clock);
        self
    }

    /// Opening the history failed: nothing is recorded and the status says so.
    #[must_use]
    pub fn with_history_unavailable(mut self, error: HistoryError) -> Self {
        self.history = None;
        self.history_status = HistoryStatus::Unavailable(error);
        self
    }

    /// Current history state.
    #[must_use]
    pub const fn history_status(&self) -> HistoryStatus {
        self.history_status
    }

    /// Valide la barre d'URL : charge l'adresse ou la recherche dans l'onglet actif (ou dans un
    /// nouvel onglet s'il n'y en a aucun). Un refus n'appelle pas le moteur : il laisse une
    /// notice et renvoie `Ok(())`.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Engine`] si le moteur échoue ; la notice reste inchangée.
    pub fn submit_address(
        &mut self,
        engine: &mut dyn PageEngine,
        input: &AddressInput,
    ) -> Result<(), BrowseError> {
        let url = match classify(input) {
            Ok(Destination::Page(url)) => url,
            Ok(Destination::Search(query)) => {
                let Some(search) = &self.search else {
                    self.notice = Some(AddressNotice::NoSearchEngine);
                    return Ok(());
                };
                search.url_for(&query)
            }
            Err(refusal) => {
                self.notice = Some(refusal.into());
                return Ok(());
            }
        };
        self.load_in_active(engine, &url)
    }

    /// Loads `url` in the active tab, or in a new one if there is none.
    fn load_in_active(
        &mut self,
        engine: &mut dyn PageEngine,
        url: &WebUrl,
    ) -> Result<(), BrowseError> {
        match self.active_id() {
            Some(tab) => {
                self.load(engine, tab, url)?;
                self.notice = None;
            }
            None => {
                self.open_page(engine, url)?;
            }
        }
        Ok(())
    }

    /// Loads `url` in `tab`; a successful load clears its renderer-lost mark, like `reload`.
    fn load(
        &mut self,
        engine: &mut dyn PageEngine,
        tab: TabId,
        url: &WebUrl,
    ) -> Result<(), BrowseError> {
        engine.load(tab, url)?;
        self.renderer_lost.remove(&tab);
        Ok(())
    }

    /// Enregistre [`AddressNotice::InputTooLong`] : la saisie n'a pas pu devenir une
    /// [`AddressInput`]. Aucun appel au moteur.
    pub fn input_too_long(&mut self) {
        self.notice = Some(AddressNotice::InputTooLong);
    }

    /// Barre d'URL de l'onglet actif ; l'adresse est tronquée à [`AddressInput::MAX_LEN`] octets.
    #[must_use]
    pub fn address_bar(&self) -> AddressBar {
        AddressBar {
            text: self
                .tabs
                .active()
                .and_then(|tab| tab.url())
                .map(|url| AddressText::from_url(url.as_str(), AddressInput::MAX_LEN)),
            notice: self.notice,
        }
    }

    /// Opens a tab and loads `url` into it. The previous active view is hidden and the new one
    /// shown before the load; on failure the new view is hidden and closed, and the previous
    /// one is shown again. The tab's URL arrives through `UrlChanged` (final address after
    /// redirects).
    ///
    /// # Errors
    ///
    /// [`BrowseError`]; the tab is then removed and its view closed (best effort).
    pub fn open_page(
        &mut self,
        engine: &mut dyn PageEngine,
        url: &WebUrl,
    ) -> Result<TabId, BrowseError> {
        let previous = self.active_id();
        let tab = self.create_active(engine)?;
        if let Err(error) = self.load(engine, tab, url) {
            // Best-effort rollback: the returned error stays the `load` one. Hide first so a
            // failed `close_view` cannot leave an orphan view visible.
            engine.hide_view(tab).ok();
            engine.close_view(tab).ok();
            self.rollback(tab, previous);
            self.show_again(engine, previous);
            return Err(error);
        }
        self.notice = None;
        Ok(tab)
    }

    /// Opens an empty tab without loading: the previous active view is hidden and the new one
    /// shown.
    ///
    /// # Errors
    ///
    /// [`BrowseError`]; the tab is then removed from the strip and the previous view shown again.
    pub fn open_blank(&mut self, engine: &mut dyn PageEngine) -> Result<TabId, BrowseError> {
        let tab = self.create_active(engine)?;
        self.notice = None;
        Ok(tab)
    }

    /// Creates a tab and makes it active, without touching the notice.
    fn create_active(&mut self, engine: &mut dyn PageEngine) -> Result<TabId, BrowseError> {
        let previous = self.active_id();
        let tab = self.tabs.open_blank()?;
        if let Err(error) = engine.create_view(tab) {
            self.rollback(tab, previous);
            return Err(error.into());
        }
        if let Err(error) = self.switch(engine, previous, tab) {
            // Best effort: `switch` showed the previous view again, but that may have failed too;
            // the view is then still hidden and `active_hidden` is set. The created view remains
            // and is closed here; the `switch` error is the one returned.
            engine.close_view(tab).ok();
            self.rollback(tab, previous);
            return Err(error.into());
        }
        self.active_hidden = false;
        Ok(tab)
    }

    /// Rend `tab` actif : masque la vue de l'ancien actif, puis affiche celle de `tab`.
    /// Activating the active tab touches the engine only to show a view left hidden by an
    /// earlier failure.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur
    /// échoue ; l'onglet actif reste alors l'ancien, remis visible au mieux.
    pub fn activate(&mut self, engine: &mut dyn PageEngine, tab: TabId) -> Result<(), BrowseError> {
        self.require(tab)?;
        let previous = self.active_id();
        if previous == Some(tab) {
            if self.active_hidden {
                engine.show_view(tab)?;
                self.active_hidden = false;
            }
            return Ok(());
        }
        self.switch(engine, previous, tab)?;
        self.active_hidden = false;
        self.tabs.activate(tab)?;
        self.notice = None;
        Ok(())
    }

    /// Ferme la vue puis l'onglet, et affiche le nouvel actif s'il a changé.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur
    /// échoue. Si `close_view` échoue, l'onglet reste dans la barre. Si l'affichage du nouvel
    /// actif échoue, l'onglet est déjà fermé et le voisin est actif mais sa vue reste cachée
    /// until the next `activate` of that tab shows it.
    pub fn close_tab(
        &mut self,
        engine: &mut dyn PageEngine,
        tab: TabId,
    ) -> Result<(), BrowseError> {
        self.require(tab)?;
        engine.close_view(tab)?;
        self.remove(engine, tab)
    }

    /// Navigue d'un pas dans l'historique de l'onglet ; clears the "renderer lost" state on
    /// success.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur échoue.
    pub fn navigate(
        &mut self,
        engine: &mut dyn PageEngine,
        tab: TabId,
        step: HistoryStep,
    ) -> Result<(), BrowseError> {
        self.require(tab)?;
        engine.history(tab, step)?;
        self.renderer_lost.remove(&tab);
        Ok(())
    }

    /// Recharge l'onglet ; clears the "renderer lost" state on success.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur échoue.
    pub fn reload(&mut self, engine: &mut dyn PageEngine, tab: TabId) -> Result<(), BrowseError> {
        self.require(tab)?;
        engine.reload(tab)?;
        self.renderer_lost.remove(&tab);
        Ok(())
    }

    /// Intègre un événement du moteur. Un onglet inconnu (vue déjà fermée) est ignoré.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Engine`] si l'affichage du nouvel actif échoue après `ViewClosed` ;
    /// l'onglet est alors déjà retiré et le nouvel actif a une vue cachée, that a later `activate`
    /// of it shows.
    pub fn on_page_event(
        &mut self,
        engine: &mut dyn PageEngine,
        event: PageEvent,
    ) -> Result<(), BrowseError> {
        let PageEvent { tab, kind } = event;
        if self.require(tab).is_err() {
            return Ok(());
        }
        match kind {
            PageEventKind::UrlChanged(url) => {
                let recorded = self.record(|history, clock| {
                    // Too long to store: skip silently, status unchanged.
                    VisitUrl::new(&url)
                        .ok()
                        .map(|url| history.record_visit(&url, clock.now()))
                });
                if recorded {
                    self.forget_stale_recovery();
                }
                // A same-origin change, including a reload, keeps the title: `set_url` handles it.
                // `require` above proved the tab exists, so `set_url` cannot fail.
                self.tabs.set_url(tab, url).ok();
            }
            PageEventKind::UrlCleared => {
                // No address any more: the tab is blank, nothing to record in the history.
                // `require` above proved the tab exists, so `clear_url` cannot fail.
                self.tabs.clear_url(tab).ok();
            }
            PageEventKind::TitleChanged(title) => {
                // `ok()`: the tab exists (see `require`); `None` skips the history title, and on a blank tab
                // `set_title` fails so the strip title is lost too.
                let attached = self.tabs.set_title(tab, title.clone()).ok().cloned();
                self.record(|history, _| {
                    let url = VisitUrl::new(&attached?).ok()?;
                    Some(history.set_title(&url, &title))
                });
            }
            PageEventKind::TitleCleared => {
                // The history keeps the last non-empty title: no `History` call.
                // `require` above proved the tab exists, so `clear_title` cannot fail.
                self.tabs.clear_title(tab).ok();
            }
            PageEventKind::RendererLost => {
                self.renderer_lost.insert(tab);
            }
            PageEventKind::ViewClosed => return self.remove(engine, tab),
            PageEventKind::LoadStarted
            | PageEventKind::LoadFinished
            | PageEventKind::NewWindowRequested(_) => {}
        }
        Ok(())
    }

    /// Has the tab's renderer been lost? The mark lasts until a successful load, reload or history
    /// step.
    #[must_use]
    pub fn renderer_lost(&self, tab: TabId) -> bool {
        self.renderer_lost.contains(&tab)
    }

    /// Titre de l'onglet actif, à défaut l'hôte de son adresse, à défaut « Vigie ».
    #[must_use]
    pub fn window_title(&self) -> String {
        self.tabs
            .active()
            .and_then(page_label)
            .unwrap_or(APP_TITLE)
            .to_owned()
    }

    /// Lignes de la barre, dans l'ordre des onglets.
    #[must_use]
    pub fn tab_bar(&self) -> Vec<TabRow> {
        let active = self.active_id();
        self.tabs
            .tabs()
            .iter()
            .map(|tab| TabRow {
                id: tab.id(),
                label: TabLabel::from(tab),
                active: active == Some(tab.id()),
                renderer_lost: self.renderer_lost(tab.id()),
            })
            .collect()
    }

    /// Exécute une demande de l'interface en déléguant au cas d'usage correspondant.
    ///
    /// # Errors
    ///
    /// Celles du cas d'usage délégué ; un onglet absent donne `Tabs(NotFound)` sans appel moteur.
    pub fn handle(
        &mut self,
        engine: &mut dyn PageEngine,
        command: UiCommand,
    ) -> Result<(), BrowseError> {
        match command {
            UiCommand::Activate(tab) => self.activate(engine, tab),
            UiCommand::Close(tab) => self.close_tab(engine, tab),
            UiCommand::Reload(tab) => self.reload(engine, tab),
            UiCommand::NewTab => self.open_blank(engine).map(|_| ()),
            UiCommand::Go(input) => self.submit_address(engine, &input),
            UiCommand::HistorySearch(query) => {
                self.search_history(&query);
                Ok(())
            }
            UiCommand::HistoryClose => {
                self.history_panel = None;
                Ok(())
            }
            UiCommand::HistoryOpen(id) => self.open_history_entry(engine, id),
            UiCommand::HistoryRemove(id) => self.remove_history_entry(id),
            UiCommand::HistoryClear => self.clear_history(),
            UiCommand::HistoryRecover => self.recover_history(),
            UiCommand::Keys(_)
            | UiCommand::Ai(_)
            | UiCommand::Appearance(_)
            | UiCommand::AiPanelShown
            | UiCommand::InterfaceShown
            | UiCommand::Conceal => Err(BrowseError::NotABrowseCommand),
        }
    }

    /// The displayed entry `id`, or `NotFound`: forged ids never reach the port.
    fn displayed_entry(&self, id: HistoryEntryId) -> Result<&HistoryEntry, BrowseError> {
        self.history_panel
            .as_ref()
            .and_then(|(_, entries)| entries.iter().find(|entry| entry.id == id))
            .ok_or(BrowseError::History(HistoryError::NotFound))
    }

    fn open_history_entry(
        &mut self,
        engine: &mut dyn PageEngine,
        id: HistoryEntryId,
    ) -> Result<(), BrowseError> {
        let url = self.displayed_entry(id)?.url.as_web_url().clone();
        self.load_in_active(engine, &url)?;
        self.history_panel = None;
        Ok(())
    }

    fn remove_history_entry(&mut self, id: HistoryEntryId) -> Result<(), BrowseError> {
        let url = self.displayed_entry(id)?.url.clone();
        let Some(history) = &mut self.history else {
            return Err(BrowseError::History(HistoryError::NotFound));
        };
        let result = history.remove(id, &url);
        // The call reached the port, whatever it answered.
        self.forget_stale_recovery();
        // A refresh failing after a removal that worked only sets the status.
        if let Err(error) = result
            && error != HistoryError::NotFound
        {
            self.history_status = HistoryStatus::Unavailable(error);
            return Err(error.into());
        }
        // `NotFound`: the port is fine, the row is gone or reused. Refresh the panel.
        if let Some((query, _)) = self.history_panel.take() {
            self.search_history(&query);
        }
        result.map_err(Into::into)
    }

    fn clear_history(&mut self) -> Result<(), BrowseError> {
        let Some(history) = &mut self.history else {
            return Err(BrowseError::History(match self.history_status {
                HistoryStatus::Unavailable(error) => error,
                HistoryStatus::Enabled | HistoryStatus::Disabled => HistoryError::Unavailable,
            }));
        };
        let cleared = history.clear();
        // The call reached the port, whatever it answered.
        self.forget_stale_recovery();
        if let Err(error) = cleared {
            self.history_status = HistoryStatus::Unavailable(error);
            return Err(error.into());
        }
        self.history_status = HistoryStatus::Enabled;
        self.empty_panel();
        Ok(())
    }

    /// History panel projection; `None` when the panel is closed.
    #[must_use]
    pub fn history_view(&self) -> Option<HistoryView> {
        let (query, entries) = self.history_panel.as_ref()?;
        Some(HistoryView {
            status: self.history_status,
            rows: entries.iter().map(HistoryRow::from).collect(),
            searched: !query.is_empty(),
            query: query.clone(),
            recovery: self.recovery_offer(),
        })
    }

    /// The history changes: a recovery success or retryable failure is no longer news. Only a
    /// failed reopen after the old database was set aside (`Reopen { SetAside }`) stays, it is
    /// what keeps the button hidden.
    fn forget_stale_recovery(&mut self) {
        if !self.reopen_failed() {
            self.recovery_outcome = None;
        }
    }

    /// Like `forget_stale_recovery`, but keeps the success marker and every failed reopen
    /// (`Reopen { SetAside }` and `Reopen { Missing }`): a title update or a search must not hide
    /// the recovery note, nor the reopen failure.
    fn forget_retryable_failure(&mut self) {
        if matches!(self.recovery_outcome, Some(RecoveryOutcome::Failed(_)))
            && self.failed_reopen().is_none()
        {
            self.recovery_outcome = None;
        }
    }

    /// What the last failed reopen did with the old database, if the last recovery ended so.
    const fn failed_reopen(&self) -> Option<OldDatabase> {
        match self.recovery_outcome {
            Some(RecoveryOutcome::Failed(RecoveryError::Reopen { old_database, .. })) => {
                Some(old_database)
            }
            _ => None,
        }
    }

    /// The new history failed to open after the old one was set aside: the old data is already
    /// safe, and another recovery cannot fix the new file's failure (ADR-0008 §5).
    fn reopen_failed(&self) -> bool {
        self.failed_reopen() == Some(OldDatabase::SetAside)
    }

    /// Empties the rows of an open panel, keeping the panel open.
    fn empty_panel(&mut self) {
        if let Some((_, entries)) = &mut self.history_panel {
            entries.clear();
        }
    }

    /// What the panel shows about the recovery. It is the one predicate for the button and for
    /// `HistoryRecover` (`RecoveryOffer::button_shown`, ADR-0008 §11).
    ///
    /// With no outcome to report, the button is offered when a recovery port exists and either
    /// the status is a damaged file (`Corrupt`, `Incompatible`) or `retry_safe` holds: the last
    /// reopen failed with no old database moved, so a retry sets nothing aside. A failed reopen
    /// after the old database was set aside never offers it: the old data is already safe and
    /// another recovery cannot fix the new file's failure. A kept success note refuses the command, even after a new `Corrupt`.
    fn recovery_offer(&self) -> RecoveryOffer {
        match self.recovery_outcome {
            Some(RecoveryOutcome::Recovered(old)) => RecoveryOffer::Recovered(old),
            Some(RecoveryOutcome::Failed(error)) => RecoveryOffer::Failed(error),
            None if self.recovery.is_some()
                && (matches!(
                    self.history_status,
                    HistoryStatus::Unavailable(HistoryError::Corrupt | HistoryError::Incompatible)
                ) || self.retry_safe) =>
            {
                RecoveryOffer::Offered
            }
            None => RecoveryOffer::Hidden,
        }
    }

    fn recover_history(&mut self) -> Result<(), BrowseError> {
        let offered = self.recovery_offer().button_shown();
        let (true, Some(recovery), Some(clock)) = (offered, &mut self.recovery, &self.clock) else {
            return Err(BrowseError::RecoveryNotOffered);
        };
        let at = clock.now();
        // No connection of this process may stay on the old file during the rename.
        self.history = None;
        let result = recovery.set_aside_and_open(at);
        // The old rows belong to a history that is gone, whatever the outcome.
        self.empty_panel();
        match result {
            Ok(Recovered {
                history,
                old_database,
            }) => {
                self.history = Some(history);
                self.history_status = HistoryStatus::Enabled;
                self.recovery_outcome = Some(RecoveryOutcome::Recovered(old_database));
                self.retry_safe = false;
                Ok(())
            }
            Err(error) => {
                if let RecoveryError::Reopen {
                    reason,
                    old_database,
                } = error
                {
                    self.history_status = HistoryStatus::Unavailable(reason);
                    self.retry_safe = old_database == OldDatabase::Missing;
                }
                self.recovery_outcome = Some(RecoveryOutcome::Failed(error));
                Err(error.into())
            }
        }
    }

    /// Opens the panel with the matches of `query`; a port failure is not fatal.
    fn search_history(&mut self, query: &HistoryQuery) {
        self.forget_retryable_failure();
        let Some(history) = &self.history else {
            self.history_panel = Some((query.clone(), Vec::new()));
            return;
        };
        let result = history.search(query, HISTORY_ROWS);
        let (status, entries) = match result {
            Ok(entries) => (HistoryStatus::Enabled, entries),
            Err(error) => (HistoryStatus::Unavailable(error), Vec::new()),
        };
        self.history_status = status;
        self.history_panel = Some((query.clone(), entries));
    }

    /// Barre d'onglets, en lecture seule.
    #[must_use]
    pub const fn tabs(&self) -> &TabStrip {
        &self.tabs
    }

    /// Runs a port operation; `None` means nothing was attempted. A failure degrades the
    /// status but never the navigation.
    fn record(
        &mut self,
        op: impl FnOnce(&mut dyn History, &dyn Clock) -> Option<Result<(), HistoryError>>,
    ) -> bool {
        let (Some(history), Some(clock)) = (&mut self.history, &self.clock) else {
            return false;
        };
        let attempted = op(history.as_mut(), clock.as_ref());
        if let Some(result) = attempted {
            self.forget_retryable_failure();
            let was_unavailable = matches!(self.history_status, HistoryStatus::Unavailable(_));
            self.history_status = match result {
                Ok(()) => HistoryStatus::Enabled,
                Err(error) => HistoryStatus::Unavailable(error),
            };
            // The rows of an open panel come from a search that failed: load them again,
            // so an empty panel never claims "no entry" about a search that never answered.
            if was_unavailable
                && result.is_ok()
                && let Some((query, _)) = self.history_panel.clone()
            {
                self.search_history(&query);
            }
        }
        attempted.is_some()
    }

    /// Retire l'onglet de la barre ; si c'était l'actif, affiche son remplaçant.
    fn remove(&mut self, engine: &mut dyn PageEngine, tab: TabId) -> Result<(), BrowseError> {
        let was_active = self.active_id() == Some(tab);
        self.tabs.close(tab)?;
        self.renderer_lost.remove(&tab);
        if was_active {
            self.notice = None;
        }
        if let (true, Some(next)) = (was_active, self.active_id()) {
            let shown = engine.show_view(next);
            self.active_hidden = shown.is_err();
            shown?;
        }
        Ok(())
    }

    /// Masque `from` puis affiche `to`. Si l'affichage échoue, `from` est remis visible au mieux
    /// and `active_hidden` records whether it is still hidden.
    fn switch(
        &mut self,
        engine: &mut dyn PageEngine,
        from: Option<TabId>,
        to: TabId,
    ) -> Result<(), PageEngineError> {
        if let Some(from) = from {
            engine.hide_view(from)?;
        }
        if let Err(error) = engine.show_view(to) {
            self.show_again(engine, from);
            return Err(error);
        }
        Ok(())
    }

    /// Shows the previous active view again after a failed switch or open, and records whether
    /// it is still hidden so `activate` can retry it.
    fn show_again(&mut self, engine: &mut dyn PageEngine, view: Option<TabId>) {
        // Best-effort: the caller returns the original error, which matters more.
        self.active_hidden = view.is_some_and(|view| engine.show_view(view).is_err());
    }

    /// The active tab, if any.
    #[must_use]
    pub fn active_id(&self) -> Option<TabId> {
        self.tabs.active().map(vigie_domain::Tab::id)
    }

    /// Retire l'onglet ouvert et rend l'activité à l'onglet qui l'était avant.
    fn rollback(&mut self, tab: TabId, previous: Option<TabId>) {
        // Cannot fail: `tab` was just opened and `previous` was active; the state stays valid.
        self.tabs.close(tab).ok();
        if let Some(previous) = previous {
            self.tabs.activate(previous).ok();
        }
    }

    fn require(&self, tab: TabId) -> Result<(), TabStripError> {
        if self.tabs.contains(tab) {
            Ok(())
        } else {
            Err(TabStripError::NotFound(tab))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use vigie_domain::PageTitle;

    use super::*;
    use crate::ports::fake_page_engine::{EngineCall, FakePageEngine};

    fn url(s: &str) -> WebUrl {
        WebUrl::parse(s).unwrap()
    }

    fn title(s: &str) -> PageTitle {
        PageTitle::parse(s).unwrap()
    }

    fn event(tab: TabId, kind: PageEventKind) -> PageEvent {
        PageEvent { tab, kind }
    }

    fn engine_error(reason: &str) -> BrowseError {
        BrowseError::Engine(PageEngineError::Engine {
            reason: reason.to_owned(),
        })
    }

    fn blank() -> (Browser, FakePageEngine, TabId) {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        let tab = browser.open_blank(&mut fake).unwrap();
        (browser, fake, tab)
    }

    #[test]
    fn active_id_is_none_without_tab_then_the_opened_one() {
        let (browser, _, tab) = blank();
        assert_eq!(Browser::new().active_id(), None);
        assert_eq!(browser.active_id(), Some(tab));
    }

    #[test]
    fn open_page_creates_view_then_loads() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        let u = url("https://example.org");
        let t = browser.open_page(&mut fake, &u).unwrap();
        assert_eq!(
            fake.calls,
            vec![
                EngineCall::CreateView(t),
                EngineCall::Show(t),
                EngineCall::Load(t, u)
            ]
        );
        assert_eq!(browser.tabs().active().map(vigie_domain::Tab::id), Some(t));
        assert_eq!(browser.tabs().active().and_then(|x| x.url()), None);
    }

    #[test]
    fn open_blank_shows_new_view_and_hides_previous() {
        let (mut browser, mut fake, t) = blank();
        assert_eq!(
            fake.calls,
            vec![EngineCall::CreateView(t), EngineCall::Show(t)]
        );
        assert_eq!(browser.tabs().active().map(vigie_domain::Tab::id), Some(t));
        fake.calls.clear();
        let n = browser.open_blank(&mut fake).unwrap();
        assert_eq!(
            fake.calls,
            vec![
                EngineCall::CreateView(n),
                EngineCall::Hide(t),
                EngineCall::Show(n)
            ]
        );
        assert_eq!(fake.visible, HashSet::from([n]));
    }

    #[test]
    fn create_view_failure_leaves_no_tab() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        fake.fail_next("boom");
        assert_eq!(
            browser.open_page(&mut fake, &url("https://example.org")),
            Err(engine_error("boom"))
        );
        assert_eq!(browser.tabs().tabs(), []);
        fake.fail_next("bang");
        assert_eq!(browser.open_blank(&mut fake), Err(engine_error("bang")));
        assert_eq!(browser.tabs().tabs(), []);
    }

    #[test]
    fn load_failure_closes_view_and_tab() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        fake.fail_call(2, "boom");
        let result = browser.open_page(&mut fake, &url("https://example.org"));
        assert_eq!(result, Err(engine_error("boom")));
        let Some(&EngineCall::CreateView(t)) = fake.calls.first() else {
            panic!("create_view attendu en premier");
        };
        assert_eq!(fake.calls.last(), Some(&EngineCall::CloseView(t)));
        assert!(fake.views.is_empty());
        assert_eq!(browser.tabs().tabs(), []);
    }

    #[test]
    fn failed_open_keeps_previous_active_tab() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        let a = browser.open_blank(&mut fake).unwrap();
        browser.open_blank(&mut fake).unwrap();
        browser.open_blank(&mut fake).unwrap();
        browser.tabs.activate(a).unwrap();
        fake.fail_next("view");
        assert!(browser.open_blank(&mut fake).is_err());
        assert_eq!(browser.active_id(), Some(a));
        fake.fail_call(2, "load");
        assert!(
            browser
                .open_page(&mut fake, &url("https://example.org"))
                .is_err()
        );
        assert_eq!(browser.active_id(), Some(a));
        assert_eq!(browser.tabs().tabs().len(), 3);
    }

    #[test]
    fn load_then_close_failure_returns_load_error() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        fake.fail_call(2, "load");
        fake.fail_call(3, "close");
        let result = browser.open_page(&mut fake, &url("https://example.org"));
        assert_eq!(result, Err(engine_error("load")));
        assert_eq!(browser.tabs().tabs(), []);
    }

    #[test]
    fn window_title_follows_events() {
        let (mut browser, mut fake, t) = blank();
        assert_eq!(browser.window_title(), "Vigie");
        browser
            .on_page_event(
                &mut fake,
                event(t, PageEventKind::UrlChanged(url("https://a.test/"))),
            )
            .unwrap();
        assert_eq!(browser.window_title(), "a.test");
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::TitleChanged(title("T"))))
            .unwrap();
        assert_eq!(browser.window_title(), "T");
        browser
            .on_page_event(
                &mut fake,
                event(t, PageEventKind::UrlChanged(url("https://b.test/"))),
            )
            .unwrap();
        assert_eq!(browser.window_title(), "b.test");
    }

    #[test]
    fn untitled_window_title_is_bounded_for_a_long_host() {
        let (mut browser, mut fake, t) = blank();
        let u = url(&format!("https://{}/", vec!["a"; 300].join(".")));
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::UrlChanged(u)))
            .unwrap();
        assert_eq!(browser.window_title().len(), WebUrl::MAX_HOST_BYTES);
    }

    #[test]
    fn untitled_window_title_hides_credentials() {
        let (mut browser, mut fake, t) = blank();
        let u = url("https://u:p@a.test/long/chemin");
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::UrlChanged(u)))
            .unwrap();
        assert_eq!(browser.window_title(), "a.test");
    }

    #[test]
    fn empty_strip_title_is_app_name() {
        assert_eq!(Browser::new().window_title(), "Vigie");
    }

    #[test]
    fn events_on_unknown_tab_are_ignored() {
        let (mut browser, mut fake, t) = blank();
        let ghost = ghost();
        for kind in [
            PageEventKind::UrlChanged(url("https://a.test/")),
            PageEventKind::TitleChanged(title("T")),
            PageEventKind::TitleCleared,
            PageEventKind::RendererLost,
            PageEventKind::ViewClosed,
        ] {
            browser
                .on_page_event(&mut fake, event(ghost, kind))
                .unwrap();
        }
        assert_eq!(browser.tabs().tabs().len(), 1);
        assert_eq!(browser.window_title(), "Vigie");
        assert!(!browser.renderer_lost(ghost));
        assert!(!browser.renderer_lost(t));
    }

    #[test]
    fn reload_clears_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        assert!(browser.renderer_lost(t));
        assert_eq!(fake.calls.len(), 2, "pas de rechargement automatique");
        browser.reload(&mut fake, t).unwrap();
        assert!(!browser.renderer_lost(t));
        assert_eq!(fake.calls.last(), Some(&EngineCall::Reload(t)));
    }

    #[test]
    fn failed_reload_keeps_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        fake.fail_next("boom");
        assert_eq!(browser.reload(&mut fake, t), Err(engine_error("boom")));
        assert!(browser.renderer_lost(t));
    }

    #[test]
    fn successful_navigate_clears_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        browser.navigate(&mut fake, t, HistoryStep::Back).unwrap();
        assert_eq!(
            fake.calls.last(),
            Some(&EngineCall::History(t, HistoryStep::Back))
        );
        assert!(!browser.renderer_lost(t));
    }

    #[test]
    fn failed_navigate_keeps_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        fake.fail_next("boom");
        assert_eq!(
            browser.navigate(&mut fake, t, HistoryStep::Back),
            Err(engine_error("boom"))
        );
        assert!(browser.renderer_lost(t));
    }

    #[test]
    fn navigate_propagates_no_history_entry_like_any_engine_error() {
        let (mut browser, mut fake, t) = blank();
        fake.refuse_next_history();
        assert_eq!(
            browser.navigate(&mut fake, t, HistoryStep::Back),
            Err(BrowseError::Engine(PageEngineError::NoHistoryEntry(
                t,
                HistoryStep::Back
            )))
        );
    }

    #[test]
    fn successful_load_clears_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        browser
            .submit_address(&mut fake, &AddressInput::new("example.com").unwrap())
            .unwrap();
        assert!(!browser.renderer_lost(t));
        assert!(browser.tab_bar().iter().all(|r| !r.renderer_lost));
    }

    #[test]
    fn failed_load_keeps_renderer_lost() {
        let (mut browser, mut fake, t) = blank();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::RendererLost))
            .unwrap();
        fake.fail_next("boom");
        let result = browser.submit_address(&mut fake, &AddressInput::new("example.com").unwrap());
        assert_eq!(result, Err(engine_error("boom")));
        assert!(browser.renderer_lost(t));
    }

    #[test]
    fn failed_open_page_keeps_notice_and_success_clears_it() {
        let (mut browser, mut fake, a) = blank();
        browser.input_too_long();
        fake.fail_call(3, "load"); // create, hide, show, load
        assert!(
            browser
                .open_page(&mut fake, &url("https://example.org"))
                .is_err()
        );
        assert_eq!(browser.active_id(), Some(a));
        assert_eq!(
            browser.address_bar().notice,
            Some(AddressNotice::InputTooLong)
        );
        browser
            .open_page(&mut fake, &url("https://example.org"))
            .unwrap();
        assert_eq!(browser.address_bar().notice, None);
    }

    #[test]
    fn navigate_goes_through_history() {
        let (mut browser, mut fake, t) = blank();
        browser.navigate(&mut fake, t, HistoryStep::Back).unwrap();
        assert_eq!(
            fake.calls.last(),
            Some(&EngineCall::History(t, HistoryStep::Back))
        );
        fake.fail_next("boom");
        assert_eq!(
            browser.navigate(&mut fake, t, HistoryStep::Forward),
            Err(engine_error("boom"))
        );
    }

    #[test]
    fn unknown_tab_is_rejected_without_engine_call() {
        let (mut browser, mut fake, _t) = blank();
        let ghost = ghost();
        let expected = Err(BrowseError::Tabs(TabStripError::NotFound(ghost)));
        assert_eq!(
            browser.navigate(&mut fake, ghost, HistoryStep::Back),
            expected
        );
        assert_eq!(browser.reload(&mut fake, ghost), expected);
        assert_eq!(fake.calls.len(), 2);
    }

    #[test]
    fn view_closed_removes_tab_without_engine_call() {
        let (mut browser, mut fake, first) = blank();
        let second = browser.open_blank(&mut fake).unwrap();
        browser
            .on_page_event(&mut fake, event(first, PageEventKind::RendererLost))
            .unwrap();
        browser
            .on_page_event(&mut fake, event(first, PageEventKind::ViewClosed))
            .unwrap();
        let ids: Vec<_> = browser
            .tabs()
            .tabs()
            .iter()
            .map(vigie_domain::Tab::id)
            .collect();
        assert_eq!(ids, vec![second]);
        assert!(!browser.renderer_lost(first));
        assert!(
            !fake
                .calls
                .iter()
                .any(|c| matches!(c, EngineCall::CloseView(_)))
        );
    }

    #[test]
    fn passive_events_change_nothing() {
        let (mut browser, mut fake, t) = blank();
        for kind in [
            PageEventKind::NewWindowRequested(Some(url("https://a.test/"))),
            PageEventKind::LoadStarted,
            PageEventKind::LoadFinished,
        ] {
            browser.on_page_event(&mut fake, event(t, kind)).unwrap();
        }
        assert_eq!(fake.calls.len(), 2);
        assert_eq!(browser.tabs().tabs().len(), 1);
        assert_eq!(browser.window_title(), "Vigie");
        assert!(!browser.renderer_lost(t));
    }

    fn three() -> (Browser, FakePageEngine, [TabId; 3]) {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        let a = browser.open_blank(&mut fake).unwrap();
        let b = browser.open_blank(&mut fake).unwrap();
        let c = browser.open_blank(&mut fake).unwrap();
        browser.activate(&mut fake, b).unwrap();
        fake.calls.clear();
        (browser, fake, [a, b, c])
    }

    fn ghost() -> TabId {
        TabId::from_raw(999)
    }

    #[test]
    fn activate_hides_old_then_shows_new() {
        let (mut browser, mut fake, [a, b, _]) = three();
        browser.activate(&mut fake, a).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::Hide(b), EngineCall::Show(a)]);
        assert_eq!(browser.active_id(), Some(a));
        assert_eq!(fake.visible, HashSet::from([a]));
    }

    #[test]
    fn activate_shows_active_view_left_hidden_by_a_failed_close() {
        let (mut browser, mut fake, [a, b, _]) = three();
        browser.activate(&mut fake, a).unwrap();
        fake.calls.clear();
        fake.fail_call(1, "show"); // close_view(a), show(b)
        assert_eq!(browser.close_tab(&mut fake, a), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(b));
        assert!(!fake.visible.contains(&b));
        browser.activate(&mut fake, b).unwrap();
        assert_eq!(fake.visible, HashSet::from([b]));
        fake.calls.clear();
        browser.activate(&mut fake, b).unwrap();
        assert_eq!(fake.calls, vec![], "in sync again: no engine call");
    }

    #[test]
    fn activating_another_tab_clears_the_hidden_flag() {
        let (mut browser, mut fake, [a, b, c]) = three();
        browser.activate(&mut fake, a).unwrap();
        fake.calls.clear();
        fake.fail_call(1, "show");
        assert_eq!(browser.close_tab(&mut fake, a), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(b));
        browser.activate(&mut fake, c).unwrap();
        fake.calls.clear();
        browser.activate(&mut fake, c).unwrap();
        assert_eq!(fake.calls, vec![], "view already visible: no engine call");
    }

    #[test]
    fn double_failed_switch_leaves_the_active_tab_retryable() {
        let (mut browser, mut fake, [a, b, _]) = three();
        fake.fail_call(1, "show"); // hide(b), show(a)
        fake.fail_call(2, "again"); // show_again(b)
        assert_eq!(browser.activate(&mut fake, a), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(b));
        assert!(fake.visible.is_empty());
        fake.calls.clear();
        browser.activate(&mut fake, b).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::Show(b)]);
        assert_eq!(fake.visible, HashSet::from([b]));
    }

    #[test]
    fn creating_a_tab_resets_the_hidden_flag() {
        let (mut browser, mut fake, [a, _, _]) = three();
        browser.activate(&mut fake, a).unwrap();
        fake.fail_call(1, "show"); // close(a), show(b)
        assert_eq!(browser.close_tab(&mut fake, a), Err(engine_error("show")));
        let new = browser.open_blank(&mut fake).unwrap();
        fake.calls.clear();
        browser.activate(&mut fake, new).unwrap();
        assert_eq!(fake.calls, vec![], "new view is shown: no engine call");
    }

    #[test]
    fn successful_show_again_clears_the_hidden_flag() {
        let (mut browser, mut fake, [a, b, c]) = three();
        browser.activate(&mut fake, a).unwrap();
        fake.fail_call(1, "show"); // close(a), show(b)
        assert_eq!(browser.close_tab(&mut fake, a), Err(engine_error("show")));
        fake.fail_call(1, "show"); // hide(b), show(c); show_again(b) succeeds
        assert_eq!(browser.activate(&mut fake, c), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(b));
        fake.calls.clear();
        browser.activate(&mut fake, b).unwrap();
        assert_eq!(fake.calls, vec![], "b is shown again: no engine call");
    }

    #[test]
    fn open_page_rollback_hides_view_before_close_even_if_close_fails() {
        let (mut browser, mut fake, a) = blank();
        fake.calls.clear();
        fake.fail_call(3, "load"); // create, hide(a), show(new), load
        fake.fail_call(5, "close"); // hide(new), close(new)
        let error = browser
            .open_page(&mut fake, &url("https://x.test/"))
            .unwrap_err();
        assert_eq!(error, engine_error("load"));
        let new = TabId::from_raw(1);
        assert_eq!(
            fake.calls[4..],
            [
                EngineCall::Hide(new),
                EngineCall::CloseView(new),
                EngineCall::Show(a)
            ]
        );
        assert_eq!(fake.visible, HashSet::from([a]));
    }

    #[test]
    fn double_failed_open_page_rollback_leaves_the_active_tab_retryable() {
        let (mut browser, mut fake, a) = blank();
        fake.calls.clear();
        fake.fail_call(3, "load"); // create, hide(a), show(new), load
        fake.fail_call(6, "again"); // hide(new), close(new), show_again(a)
        let error = browser
            .open_page(&mut fake, &url("https://x.test/"))
            .unwrap_err();
        assert_eq!(error, engine_error("load"));
        assert_eq!(browser.active_id(), Some(a));
        assert!(fake.visible.is_empty());
        fake.calls.clear();
        browser.activate(&mut fake, a).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::Show(a)]);
        assert_eq!(fake.visible, HashSet::from([a]));
    }

    #[test]
    fn double_failed_open_blank_leaves_the_active_tab_retryable() {
        let (mut browser, mut fake, a) = blank();
        fake.calls.clear();
        fake.fail_call(2, "show"); // create, hide(a), show(new)
        fake.fail_call(3, "again"); // show_again(a)
        assert_eq!(browser.open_blank(&mut fake), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(a));
        assert!(fake.visible.is_empty());
        fake.calls.clear();
        browser.activate(&mut fake, a).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::Show(a)]);
        assert_eq!(fake.visible, HashSet::from([a]));
    }

    #[test]
    fn activate_active_tab_is_noop() {
        let (mut browser, mut fake, [_, b, _]) = three();
        browser.activate(&mut fake, b).unwrap();
        assert_eq!(fake.calls, vec![]);
    }

    #[test]
    fn activate_and_close_unknown_tab_touch_nothing() {
        let (mut browser, mut fake, _) = three();
        let expected = Err(BrowseError::Tabs(TabStripError::NotFound(ghost())));
        assert_eq!(browser.activate(&mut fake, ghost()), expected);
        assert_eq!(browser.close_tab(&mut fake, ghost()), expected);
        assert_eq!(fake.calls, vec![]);
    }

    #[test]
    fn activate_failure_keeps_old_active_and_shows_it() {
        for failing in 0..2 {
            let (mut browser, mut fake, [a, b, _]) = three();
            fake.fail_call(failing, "boom");
            assert_eq!(browser.activate(&mut fake, a), Err(engine_error("boom")));
            assert_eq!(browser.active_id(), Some(b));
        }
        let (mut browser, mut fake, [a, b, _]) = three();
        fake.fail_call(1, "boom");
        browser.activate(&mut fake, a).ok();
        assert!(fake.visible.contains(&b), "ancien actif remis visible");
        assert!(!fake.visible.contains(&a));
    }

    #[test]
    fn close_tab_shows_right_neighbour_then_left() {
        let (mut browser, mut fake, [a, b, c]) = three();
        browser.close_tab(&mut fake, b).unwrap();
        assert_eq!(
            fake.calls,
            vec![EngineCall::CloseView(b), EngineCall::Show(c)]
        );
        assert_eq!(browser.active_id(), Some(c));
        fake.calls.clear();
        browser.close_tab(&mut fake, c).unwrap();
        assert_eq!(
            fake.calls,
            vec![EngineCall::CloseView(c), EngineCall::Show(a)]
        );
    }

    #[test]
    fn close_inactive_tab_shows_nothing() {
        let (mut browser, mut fake, [a, b, _]) = three();
        browser.close_tab(&mut fake, a).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::CloseView(a)]);
        assert_eq!(browser.active_id(), Some(b));
    }

    #[test]
    fn close_last_tab_leaves_empty_strip() {
        let (mut browser, mut fake, t) = blank();
        fake.calls.clear();
        browser.close_tab(&mut fake, t).unwrap();
        assert_eq!(fake.calls, vec![EngineCall::CloseView(t)]);
        assert_eq!(browser.tabs().tabs(), []);
        assert_eq!(browser.window_title(), "Vigie");
    }

    #[test]
    fn close_view_failure_keeps_tab() {
        let (mut browser, mut fake, [_, b, _]) = three();
        fake.fail_next("boom");
        assert_eq!(browser.close_tab(&mut fake, b), Err(engine_error("boom")));
        assert_eq!(browser.tabs().tabs().len(), 3);
        assert_eq!(browser.active_id(), Some(b));
    }

    #[test]
    fn show_failure_after_close_reports_error_and_keeps_new_state() {
        let (mut browser, mut fake, [_, b, c]) = three();
        fake.fail_call(1, "show"); // close_view(b), show(c)
        assert_eq!(browser.close_tab(&mut fake, b), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(c));
        assert_eq!(browser.tabs().tabs().len(), 2);
        assert!(!fake.visible.contains(&c));
    }

    #[test]
    fn show_failure_after_view_closed_reports_error() {
        let (mut browser, mut fake, [_, b, c]) = three();
        fake.fail_next("show");
        assert_eq!(
            browser.on_page_event(&mut fake, event(b, PageEventKind::ViewClosed)),
            Err(engine_error("show"))
        );
        assert_eq!(browser.active_id(), Some(c));
        assert_eq!(browser.tabs().tabs().len(), 2);
    }

    #[test]
    fn view_closed_shows_new_active_only_if_active_closed() {
        let (mut browser, mut fake, [a, b, c]) = three();
        browser
            .on_page_event(&mut fake, event(a, PageEventKind::ViewClosed))
            .unwrap();
        assert_eq!(fake.calls, vec![]);
        browser
            .on_page_event(&mut fake, event(b, PageEventKind::ViewClosed))
            .unwrap();
        assert_eq!(fake.calls, vec![EngineCall::Show(c)]);
        assert_eq!(browser.active_id(), Some(c));
    }

    #[test]
    fn open_failure_makes_previous_visible_again() {
        let (mut browser, mut fake, a) = blank();
        fake.fail_call(2, "show"); // create, hide(a), show(new)
        assert_eq!(browser.open_blank(&mut fake), Err(engine_error("show")));
        assert_eq!(browser.active_id(), Some(a));
        assert_eq!(fake.visible, HashSet::from([a]));
        let u = url("https://example.org");
        fake.fail_call(3, "load"); // create, hide, show, load
        assert!(browser.open_page(&mut fake, &u).is_err());
        assert_eq!(browser.active_id(), Some(a));
        assert_eq!(fake.visible, HashSet::from([a]));
        assert_eq!(fake.views, HashSet::from([a]));
    }

    fn labels(browser: &Browser) -> Vec<String> {
        browser
            .tab_bar()
            .iter()
            .map(|r| r.label.as_str().to_owned())
            .collect()
    }

    #[test]
    fn tab_bar_labels_and_active_flag() {
        let (mut browser, mut fake, [a, b, _]) = three();
        browser
            .on_page_event(
                &mut fake,
                event(a, PageEventKind::UrlChanged(url("https://a.test/"))),
            )
            .unwrap();
        browser
            .on_page_event(
                &mut fake,
                event(a, PageEventKind::TitleChanged(title("Titre"))),
            )
            .unwrap();
        browser
            .on_page_event(
                &mut fake,
                event(b, PageEventKind::UrlChanged(url("https://u:p@h.test/x"))),
            )
            .unwrap();
        assert_eq!(labels(&browser), ["Titre", "h.test", "Nouvel onglet"]);
        let flags: Vec<_> = browser.tab_bar().iter().map(|r| r.active).collect();
        assert_eq!(flags, [false, true, false]);
    }

    #[test]
    fn tab_bar_renderer_lost_until_reload() {
        let (mut browser, mut fake, [_, b, _]) = three();
        browser
            .on_page_event(&mut fake, event(b, PageEventKind::RendererLost))
            .unwrap();
        let lost: Vec<_> = browser.tab_bar().iter().map(|r| r.renderer_lost).collect();
        assert_eq!(lost, [false, true, false]);
        browser.handle(&mut fake, UiCommand::Reload(b)).unwrap();
        assert!(browser.tab_bar().iter().all(|r| !r.renderer_lost));
    }

    #[test]
    fn tab_bar_label_is_raw_page_title() {
        let (mut browser, mut fake, t) = blank();
        let raw = "<img src=x onerror=alert(1)>";
        browser
            .on_page_event(
                &mut fake,
                event(t, PageEventKind::UrlChanged(url("https://a.test/"))),
            )
            .unwrap();
        browser
            .on_page_event(&mut fake, event(t, PageEventKind::TitleChanged(title(raw))))
            .unwrap();
        assert_eq!(labels(&browser), [raw]);
    }

    #[test]
    fn empty_tab_bar_then_new_tab() {
        let mut browser = Browser::new();
        let mut fake = FakePageEngine::default();
        assert_eq!(browser.tab_bar(), vec![]);
        browser.handle(&mut fake, UiCommand::NewTab).unwrap();
        assert_eq!(labels(&browser), ["Nouvel onglet"]);
    }

    #[test]
    fn handle_delegates_every_command() {
        let (mut browser, mut fake, [a, b, _]) = three();
        // `match` exhaustif : ajouter une variante casse la compilation ici.
        // No history is wired on this fixture: history commands are refused or no-ops,
        // with no engine call.
        let not_found = Err(BrowseError::History(HistoryError::NotFound));
        let cases = [
            (UiCommand::Activate(a), Ok(())),
            (UiCommand::Reload(a), Ok(())),
            (UiCommand::Close(a), Ok(())),
            (UiCommand::NewTab, Ok(())),
            (
                UiCommand::Go(AddressInput::new("example.com").unwrap()),
                Ok(()),
            ),
            (
                UiCommand::HistorySearch(HistoryQuery::new("").unwrap()),
                Ok(()),
            ),
            (UiCommand::HistoryClose, Ok(())),
            (
                UiCommand::HistoryClear,
                Err(BrowseError::History(HistoryError::Unavailable)),
            ),
            (
                UiCommand::HistoryOpen(HistoryEntryId::from_raw(1)),
                not_found.clone(),
            ),
            (
                UiCommand::HistoryRemove(HistoryEntryId::from_raw(1)),
                not_found,
            ),
            (
                UiCommand::HistoryRecover,
                Err(BrowseError::RecoveryNotOffered),
            ),
        ];
        for (command, outcome) in cases {
            fake.calls.clear();
            assert_eq!(browser.handle(&mut fake, command.clone()), outcome);
            let expected = match command {
                UiCommand::Activate(t) => vec![EngineCall::Hide(b), EngineCall::Show(t)],
                UiCommand::Reload(t) => vec![EngineCall::Reload(t)],
                UiCommand::Close(t) => vec![EngineCall::CloseView(t), EngineCall::Show(b)],
                UiCommand::NewTab => {
                    let n = browser.active_id().unwrap();
                    vec![
                        EngineCall::CreateView(n),
                        EngineCall::Hide(b),
                        EngineCall::Show(n),
                    ]
                }
                UiCommand::Go(_) => {
                    let n = browser.active_id().unwrap();
                    vec![EngineCall::Load(n, url("https://example.com/"))]
                }
                UiCommand::HistorySearch(_)
                | UiCommand::Keys(_)
                | UiCommand::Ai(_)
                | UiCommand::Appearance(_)
                | UiCommand::AiPanelShown
                | UiCommand::InterfaceShown
                | UiCommand::Conceal
                | UiCommand::HistoryClose
                | UiCommand::HistoryClear
                | UiCommand::HistoryRecover
                | UiCommand::HistoryOpen(_)
                | UiCommand::HistoryRemove(_) => {
                    vec![]
                }
            };
            assert_eq!(fake.calls, expected);
        }
    }

    #[test]
    fn handle_refuses_key_commands() {
        let (mut browser, mut fake, _) = three();
        let before = browser.tab_bar();
        assert_eq!(
            browser.handle(&mut fake, UiCommand::Keys(KeyCommand::Open)),
            Err(BrowseError::NotABrowseCommand)
        );
        assert_eq!(browser.tab_bar(), before);
        assert_eq!(fake.calls, vec![]);
    }

    #[test]
    fn handle_unknown_tab_changes_nothing() {
        let (mut browser, mut fake, _) = three();
        let before = browser.tab_bar();
        let expected = Err(BrowseError::Tabs(TabStripError::NotFound(ghost())));
        for command in [
            UiCommand::Activate(ghost()),
            UiCommand::Close(ghost()),
            UiCommand::Reload(ghost()),
        ] {
            assert_eq!(browser.handle(&mut fake, command), expected);
        }
        assert_eq!(fake.calls, vec![]);
        assert_eq!(browser.tab_bar(), before);
    }

    mod history {
        use std::cell::RefCell;
        use std::rc::Rc;

        use vigie_domain::{HistoryEntryId, HistoryQuery, PageTitle, VisitTime};

        use super::*;
        use crate::ports::fake_clock::FakeClock;
        use crate::ports::fake_history::{FakeHistory, HistoryCall};
        use crate::ports::{History, HistoryError};

        type Rig = (
            Browser,
            FakePageEngine,
            TabId,
            Rc<RefCell<FakeHistory>>,
            Rc<FakeClock>,
        );

        fn rig() -> Rig {
            let history = Rc::new(RefCell::new(FakeHistory::new()));
            let clock = Rc::new(FakeClock::at(1_000));
            let mut browser = Browser::new()
                .with_history(Box::new(Rc::clone(&history)), Box::new(Rc::clone(&clock)));
            let mut fake = FakePageEngine::default();
            let tab = browser.open_blank(&mut fake).unwrap();
            (browser, fake, tab, history, clock)
        }

        fn urls(history: &Rc<RefCell<FakeHistory>>) -> Vec<String> {
            let all = HistoryQuery::new("").unwrap();
            let found = history.borrow().search(&all, 10).unwrap();
            found.iter().map(|e| e.url.as_str().to_owned()).collect()
        }

        fn no_port_call(history: &Rc<RefCell<FakeHistory>>) -> bool {
            history.borrow().calls().is_empty()
        }

        fn send(b: &mut Browser, e: &mut FakePageEngine, tab: TabId, kind: PageEventKind) {
            b.on_page_event(e, event(tab, kind)).unwrap();
        }

        #[test]
        fn visit_and_title_are_recorded() {
            let (mut b, mut e, t, h, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("A")));
            let found = h
                .borrow()
                .search(&HistoryQuery::new("").unwrap(), 10)
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].url.as_str(), "https://a.test/");
            assert_eq!(found[0].title, Some(title("A")));
            assert_eq!(found[0].last_visit, VisitTime::from_millis(1_000));
            assert_eq!(b.history_status(), HistoryStatus::Enabled);
        }

        #[test]
        fn without_history_status_is_disabled_and_tab_updates() {
            let (mut b, mut e, t) = blank();
            assert_eq!(b.history_status(), HistoryStatus::Disabled);
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("A")));
            assert_eq!(b.history_status(), HistoryStatus::Disabled);
            assert_eq!(b.window_title(), "A");
        }

        #[test]
        fn unavailable_at_open_is_reported() {
            let b = Browser::new().with_history_unavailable(HistoryError::Corrupt);
            assert_eq!(
                b.history_status(),
                HistoryStatus::Unavailable(HistoryError::Corrupt)
            );
        }

        #[test]
        fn fragment_never_reaches_the_port_and_title_follows() {
            let (mut b, mut e, t, h, _) = rig();
            let full = url("https://app.test/cb?x=1#access_token=SECRETWITNESS");
            send(&mut b, &mut e, t, PageEventKind::UrlChanged(full.clone()));
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("T")));
            assert_eq!(urls(&h), ["https://app.test/cb?x=1"]);
            let all = HistoryQuery::new("").unwrap();
            let found = h.borrow().search(&all, 10).unwrap();
            assert_eq!(found[0].title, Some(title("T")));
            // The tab's own address keeps its fragment.
            assert_eq!(b.tabs().tabs()[0].url(), Some(&full));
        }

        #[test]
        fn title_on_a_blank_tab_changes_nothing_and_skips_history() {
            let (mut b, mut e, t, h, _) = rig();
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("X")));
            assert_eq!(b.window_title(), "Vigie");
            assert_eq!(b.tab_bar()[0].label.as_str(), "Nouvel onglet");
            assert!(no_port_call(&h));
        }

        #[test]
        fn url_cleared_blanks_the_tab_and_a_late_title_never_reaches_history() {
            let (mut b, mut e, t, h, _) = rig();
            let first = url("https://a.test/");
            send(&mut b, &mut e, t, PageEventKind::UrlChanged(first));
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("T")));
            let before = h.borrow().calls().len();
            send(&mut b, &mut e, t, PageEventKind::UrlCleared);
            assert_eq!(b.tabs().tabs()[0].url(), None);
            assert_eq!(b.window_title(), "Vigie");
            assert_eq!(
                h.borrow().calls().len(),
                before,
                "UrlCleared: no History call"
            );
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("Y")));
            assert_eq!(
                h.borrow().calls().len(),
                before,
                "late title: no History call"
            );
            let all = HistoryQuery::new("").unwrap();
            let found = h.borrow().search(&all, 10).unwrap();
            assert_eq!(found[0].title, Some(title("T")));
        }

        #[test]
        fn title_cleared_falls_back_to_host_without_touching_history() {
            let (mut b, mut e, t, h, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("T")));
            let before = h.borrow().calls().len();
            send(&mut b, &mut e, t, PageEventKind::TitleCleared);
            assert_eq!(b.window_title(), "a.test");
            assert_eq!(b.tabs().tabs()[0].title(), None);
            assert_eq!(h.borrow().calls().len(), before);
            let all = HistoryQuery::new("").unwrap();
            let found = h.borrow().search(&all, 10).unwrap();
            assert_eq!(found[0].title, Some(title("T")));
        }

        #[test]
        fn fragment_only_navigation_keeps_one_entry() {
            let (mut b, mut e, t, h, _) = rig();
            for u in ["https://a.test/p#one", "https://a.test/p#two"] {
                send(&mut b, &mut e, t, PageEventKind::UrlChanged(url(u)));
            }
            assert_eq!(urls(&h), ["https://a.test/p"]);
        }

        #[test]
        fn credentials_never_reach_the_port() {
            let (mut b, mut e, t, h, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://user:secret@a.test/")),
            );
            assert_eq!(urls(&h), ["https://a.test/"]);
            assert!(
                !format!(
                    "{:?}",
                    h.borrow().search(&HistoryQuery::new("").unwrap(), 10)
                )
                .contains("secret")
            );
        }

        #[test]
        fn title_before_url_makes_no_call() {
            let (mut b, mut e, t, h, _) = rig();
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("A")));
            assert!(no_port_call(&h));
        }

        #[test]
        fn unknown_tab_makes_no_call() {
            let (mut b, mut e, _, h, _) = rig();
            send(
                &mut b,
                &mut e,
                ghost(),
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            assert!(no_port_call(&h));
        }

        #[test]
        fn other_events_make_no_call() {
            let (mut b, mut e, t, h, _) = rig();
            for kind in [
                PageEventKind::LoadStarted,
                PageEventKind::LoadFinished,
                PageEventKind::RendererLost,
                PageEventKind::NewWindowRequested(Some(url("https://a.test/"))),
            ] {
                send(&mut b, &mut e, t, kind);
            }
            assert!(no_port_call(&h));
        }

        #[test]
        fn port_failure_degrades_then_recovers() {
            let (mut b, mut e, t, h, _) = rig();
            h.borrow().fail_next(HistoryError::DiskFull);
            let result = b.on_page_event(
                &mut e,
                event(t, PageEventKind::UrlChanged(url("https://a.test/"))),
            );
            assert_eq!(result, Ok(()));
            assert_eq!(
                b.address_bar().text.map(|text| text.as_str().to_owned()),
                Some("https://a.test/".to_owned())
            );
            assert_eq!(
                b.history_status(),
                HistoryStatus::Unavailable(HistoryError::DiskFull)
            );
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://b.test/")),
            );
            assert_eq!(b.history_status(), HistoryStatus::Enabled);
        }

        #[test]
        fn title_failure_degrades_too() {
            let (mut b, mut e, t, h, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            h.borrow().fail_next(HistoryError::Busy);
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("A")));
            assert_eq!(
                b.history_status(),
                HistoryStatus::Unavailable(HistoryError::Busy)
            );
            assert_eq!(b.window_title(), "A");
        }

        #[test]
        fn too_long_url_records_nothing_and_keeps_status() {
            let (mut b, mut e, t, h, _) = rig();
            let long = format!("https://a.test/{}", "x".repeat(AddressInput::MAX_LEN));
            send(&mut b, &mut e, t, PageEventKind::UrlChanged(url(&long)));
            assert!(no_port_call(&h));
            assert_eq!(b.history_status(), HistoryStatus::Enabled);
        }

        #[test]
        fn same_address_commit_without_clear_keeps_tab_title() {
            let (mut b, mut e, t, h, clock) = rig();
            let same = || PageEventKind::UrlChanged(url("https://a.test/"));
            send(&mut b, &mut e, t, same());
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("T")));
            clock.advance(500);
            send(&mut b, &mut e, t, same());
            assert_eq!(b.tabs().tabs()[0].title(), Some(&title("T")));
            let found = h
                .borrow()
                .search(&HistoryQuery::new("").unwrap(), 10)
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].last_visit, VisitTime::from_millis(1_500));
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://b.test/")),
            );
            assert_eq!(b.tabs().tabs()[0].title(), None);
        }

        #[test]
        fn reload_sequence_clears_tab_title_keeps_history_title() {
            let (mut b, mut e, t, h, clock) = rig();
            let same = || PageEventKind::UrlChanged(url("https://a.test/"));
            send(&mut b, &mut e, t, same());
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("T")));
            clock.advance(500);
            send(&mut b, &mut e, t, PageEventKind::LoadStarted);
            send(&mut b, &mut e, t, PageEventKind::TitleCleared);
            send(&mut b, &mut e, t, same());
            assert_eq!(b.tabs().tabs()[0].title(), None);
            let found = h
                .borrow()
                .search(&HistoryQuery::new("").unwrap(), 10)
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].title.as_ref().map(PageTitle::as_str), Some("T"));
            assert_eq!(found[0].last_visit, VisitTime::from_millis(1_500));
        }

        #[test]
        fn revisit_keeps_one_entry_with_latest_time() {
            let (mut b, mut e, t, h, clock) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            clock.advance(500);
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            let found = h
                .borrow()
                .search(&HistoryQuery::new("").unwrap(), 10)
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].last_visit, VisitTime::from_millis(1_500));
            assert_eq!(
                h.borrow()
                    .calls()
                    .iter()
                    .filter(|c| **c == HistoryCall::RecordVisit)
                    .count(),
                2
            );
        }

        fn vu(raw: &str) -> VisitUrl {
            VisitUrl::new(&url(raw)).unwrap()
        }

        fn q(text: &str) -> UiCommand {
            UiCommand::HistorySearch(HistoryQuery::new(text).unwrap())
        }

        fn visit(h: &Rc<RefCell<FakeHistory>>, raw: &str, at: u64) {
            h.borrow_mut()
                .record_visit(&vu(raw), VisitTime::from_millis(at))
                .unwrap();
        }

        #[test]
        fn history_view_debug_hides_addresses_and_titles() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://secret.example/x", 1);
            let title = PageTitle::parse("Private Title").unwrap();
            h.borrow_mut()
                .set_title(&vu("https://secret.example/x"), &title)
                .unwrap();
            b.handle(&mut fake, q("secret")).unwrap();
            let view = b.history_view().unwrap();
            assert_eq!(view.rows.len(), 1);
            let text = format!("{view:?} {:?}", view.rows[0].label);
            assert!(
                text.contains("HistoryRow") && text.contains("HistoryLabel"),
                "{text}"
            );
            assert!(!text.contains("secret"), "{text}");
            assert!(!text.contains("Private"), "{text}");
        }

        #[test]
        fn search_is_local_and_labels_by_title() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://doc.rust-lang.org/book/", 1);
            visit(&h, "https://example.com/a", 2);
            visit(&h, "https://example.org/b", 3);
            let title = PageTitle::parse("Rust Book").unwrap();
            h.borrow_mut()
                .set_title(&vu("https://doc.rust-lang.org/book/"), &title)
                .unwrap();
            fake.calls.clear();
            b.handle(&mut fake, q("rust")).unwrap();
            let view = b.history_view().unwrap();
            assert_eq!(view.status, HistoryStatus::Enabled);
            assert_eq!(view.rows.len(), 1);
            assert_eq!(view.rows[0].label.as_str(), "Rust Book");
            assert_eq!(fake.calls, vec![]);
        }

        #[test]
        fn empty_query_is_capped_and_recent_first() {
            let (mut b, mut fake, _, h, _) = rig();
            for n in 0..250 {
                visit(&h, &format!("https://example.com/{n}"), n);
            }
            b.handle(&mut fake, q("")).unwrap();
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows.len(), HISTORY_ROWS);
            assert_eq!(rows[0].url.as_str(), "https://example.com/249");
        }

        #[test]
        fn untitled_entry_shows_punycode_host() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://bücher.example/x", 1);
            b.handle(&mut fake, q("")).unwrap();
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows[0].label.as_str(), "xn--bcher-kva.example");
        }

        #[test]
        fn untitled_entry_label_is_bounded_for_a_long_host() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, &format!("https://{}/", vec!["a"; 300].join(".")), 1);
            b.handle(&mut fake, q("")).unwrap();
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows[0].label.as_str().len(), WebUrl::MAX_HOST_BYTES);
        }

        #[test]
        fn long_address_is_cut() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, &format!("https://example.com/{}", "a".repeat(2_000)), 1);
            b.handle(&mut fake, q("")).unwrap();
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows[0].url.as_str().len(), 1_024 + '…'.len_utf8());
            assert!(rows[0].url.as_str().ends_with('…'));
        }

        #[test]
        fn close_drops_the_result() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://secret.example/x", 1);
            b.handle(&mut fake, q("")).unwrap();
            assert!(format!("{b:?}").contains("history_rows: Some(1)"));
            b.handle(&mut fake, UiCommand::HistoryClose).unwrap();
            assert_eq!(b.history_view(), None);
            let shown = format!("{b:?}");
            assert!(!shown.contains("secret") && shown.contains("history_rows: None"));
        }

        #[test]
        fn disabled_history_opens_empty_panel() {
            let mut b = Browser::new();
            let mut fake = FakePageEngine::default();
            b.handle(&mut fake, q("")).unwrap();
            assert_eq!(
                b.history_view(),
                Some(HistoryView {
                    status: HistoryStatus::Disabled,
                    rows: vec![],
                    searched: false,
                    query: HistoryQuery::new("").unwrap(),
                    recovery: RecoveryOffer::Hidden,
                })
            );
        }

        #[test]
        fn view_tells_a_search_from_the_latest_entries() {
            // Same status, same (empty) rows: only `searched` differs, so the shell re-renders.
            let (mut b, mut fake, _, _, _) = rig();
            b.handle(&mut fake, q("")).unwrap();
            let latest = b.history_view().unwrap();
            b.handle(&mut fake, q("zzz")).unwrap();
            let searched = b.history_view().unwrap();
            assert_eq!((latest.searched, searched.searched), (false, true));
            assert_eq!(latest.rows, searched.rows);
            assert_ne!(latest, searched);
            // A query that cleans to nothing is the empty query, as for the search itself.
            b.handle(&mut fake, q("\u{200b}")).unwrap();
            assert!(!b.history_view().unwrap().searched);
        }

        #[test]
        fn view_carries_the_cleaned_query() {
            let (mut b, mut fake, _, _, _) = rig();
            b.handle(&mut fake, q("  rust  ")).unwrap();
            assert_eq!(b.history_view().unwrap().query.as_str(), "rust");
        }

        #[test]
        fn recovered_status_reloads_the_rows_of_an_open_panel() {
            // A failed search leaves no rows; the next success must not claim "no entry".
            let (mut b, mut e, t, h, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://a.test/")),
            );
            h.borrow().fail_next(HistoryError::Busy);
            b.handle(&mut e, q("")).unwrap();
            assert_eq!(
                b.history_view().unwrap().status,
                HistoryStatus::Unavailable(HistoryError::Busy)
            );
            send(&mut b, &mut e, t, PageEventKind::TitleChanged(title("A")));
            let view = b.history_view().unwrap();
            assert_eq!(view.status, HistoryStatus::Enabled);
            assert_eq!(view.rows.len(), 1);
        }

        #[test]
        fn unavailable_history_makes_no_call() {
            let mut b = Browser::new().with_history_unavailable(HistoryError::Busy);
            let mut fake = FakePageEngine::default();
            b.handle(&mut fake, q("")).unwrap();
            let view = b.history_view().unwrap();
            assert_eq!(view.status, HistoryStatus::Unavailable(HistoryError::Busy));
            assert_eq!(view.rows, vec![]);
        }

        #[test]
        fn port_failure_is_not_fatal_and_clears_rows() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://example.com/", 1);
            b.handle(&mut fake, q("")).unwrap();
            h.borrow().fail_next(HistoryError::Corrupt);
            assert_eq!(b.handle(&mut fake, q("")), Ok(()));
            let view = b.history_view().unwrap();
            assert_eq!(
                view.status,
                HistoryStatus::Unavailable(HistoryError::Corrupt)
            );
            assert_eq!(view.rows, vec![]);
            b.handle(&mut fake, q("")).unwrap();
            assert_eq!(b.history_view().unwrap().status, HistoryStatus::Enabled);
            assert_eq!(b.history_view().unwrap().rows.len(), 1);
        }

        fn id_of(h: &Rc<RefCell<FakeHistory>>, raw: &str) -> HistoryEntryId {
            let all = HistoryQuery::new("").unwrap();
            let found = h.borrow().search(&all, 10).unwrap();
            found
                .iter()
                .find(|e| e.url == *vu(raw).as_history_url())
                .unwrap()
                .id
        }

        fn not_found() -> Result<(), BrowseError> {
            Err(BrowseError::History(HistoryError::NotFound))
        }

        #[test]
        fn open_loads_in_active_tab_and_closes_panel() {
            let (mut b, mut fake, tab, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            fake.calls.clear();
            b.handle(&mut fake, UiCommand::HistoryOpen(id)).unwrap();
            assert_eq!(
                fake.calls,
                vec![EngineCall::Load(tab, url("https://a.test/"))]
            );
            assert_eq!(b.tabs().tabs().len(), 1);
            assert_eq!(b.history_view(), None);
        }

        #[test]
        fn open_without_tab_creates_one() {
            let h = Rc::new(RefCell::new(FakeHistory::new()));
            let mut b = Browser::new()
                .with_history(Box::new(Rc::clone(&h)), Box::new(Rc::new(FakeClock::at(1))));
            let mut fake = FakePageEngine::default();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            b.handle(&mut fake, UiCommand::HistoryOpen(id)).unwrap();
            let n = b.active_id().unwrap();
            assert_eq!(
                fake.calls,
                vec![
                    EngineCall::CreateView(n),
                    EngineCall::Show(n),
                    EngineCall::Load(n, url("https://a.test/"))
                ]
            );
        }

        #[test]
        fn open_engine_failure_keeps_panel() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            fake.fail_next("boom");
            assert!(b.handle(&mut fake, UiCommand::HistoryOpen(id)).is_err());
            assert!(b.history_view().is_some());
        }

        #[test]
        fn forged_ids_are_not_found_without_any_call() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            visit(&h, "https://b.test/", 2);
            // Only `a` is displayed; `b` exists in the port but not in the result.
            b.handle(&mut fake, q("a.test")).unwrap();
            let hidden = id_of(&h, "https://b.test/");
            fake.calls.clear();
            let port_calls = h.borrow().calls().len();
            for raw in [0, 99, u64::MAX, hidden.get()] {
                let id = HistoryEntryId::from_raw(raw);
                assert_eq!(b.handle(&mut fake, UiCommand::HistoryOpen(id)), not_found());
                assert_eq!(
                    b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                    not_found()
                );
            }
            assert_eq!(fake.calls, vec![]);
            assert_eq!(h.borrow().calls().len(), port_calls);
            assert!(b.history_view().is_some());
        }

        #[test]
        fn remove_deletes_and_refreshes_with_last_query() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            visit(&h, "https://a.test/two", 2);
            visit(&h, "https://other.test/", 3);
            b.handle(&mut fake, q(" a.test ")).unwrap();
            let id = id_of(&h, "https://a.test/");
            b.handle(&mut fake, UiCommand::HistoryRemove(id)).unwrap();
            assert_eq!(urls(&h), ["https://other.test/", "https://a.test/two"]);
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].url.as_str(), "https://a.test/two");
            assert_eq!(b.history_status(), HistoryStatus::Enabled);
        }

        #[test]
        fn reused_id_after_removal_is_not_found() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            b.handle(&mut fake, UiCommand::HistoryRemove(id)).unwrap();
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                not_found()
            );
            assert_eq!(b.handle(&mut fake, UiCommand::HistoryOpen(id)), not_found());
        }

        #[test]
        fn remove_port_not_found_is_reported() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            // Removed behind the panel's back.
            h.borrow_mut()
                .remove(id, vu("https://a.test/").as_history_url())
                .unwrap();
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                not_found()
            );
            assert_eq!(b.history_status(), HistoryStatus::Enabled);
        }

        #[test]
        fn remove_with_reused_id_spares_the_other_entry_and_refreshes() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://x.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://x.test/");
            // Behind the panel's back: X goes away and Y takes over the same id.
            h.borrow_mut()
                .remove(id, vu("https://x.test/").as_history_url())
                .unwrap();
            visit(&h, "https://y.test/", 2);
            assert_eq!(id_of(&h, "https://y.test/"), id);
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                not_found()
            );
            assert_eq!(urls(&h), ["https://y.test/"]);
            let rows = b.history_view().unwrap().rows;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].url.as_str(), "https://y.test/");
        }

        #[test]
        fn remove_ok_then_refresh_failure_is_ok_with_unavailable_status() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            h.borrow().fail_after_remove(HistoryError::Busy);
            assert_eq!(b.handle(&mut fake, UiCommand::HistoryRemove(id)), Ok(()));
            assert_eq!(
                b.history_view().unwrap().status,
                HistoryStatus::Unavailable(HistoryError::Busy)
            );
            assert_eq!(urls(&h), Vec::<String>::new());
        }

        #[test]
        fn clear_without_port_reports_why() {
            let mut fake = FakePageEngine::default();
            let mut b = Browser::new().with_history_unavailable(HistoryError::Corrupt);
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryClear),
                Err(BrowseError::History(HistoryError::Corrupt))
            );
        }

        #[test]
        fn remove_failure_sets_status_and_keeps_entry() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            let id = id_of(&h, "https://a.test/");
            h.borrow().fail_next(HistoryError::ReadOnly);
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                Err(BrowseError::History(HistoryError::ReadOnly))
            );
            assert_eq!(
                b.history_status(),
                HistoryStatus::Unavailable(HistoryError::ReadOnly)
            );
            assert_eq!(urls(&h), ["https://a.test/"]);
        }

        #[test]
        fn clear_empties_history_and_rows() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            b.handle(&mut fake, UiCommand::HistoryClear).unwrap();
            assert_eq!(urls(&h), Vec::<String>::new());
            let view = b.history_view().unwrap();
            assert_eq!(view.rows, vec![]);
            assert_eq!(view.status, HistoryStatus::Enabled);
        }

        #[test]
        fn clear_failure_sets_status_and_keeps_data() {
            let (mut b, mut fake, _, h, _) = rig();
            visit(&h, "https://a.test/", 1);
            b.handle(&mut fake, q("")).unwrap();
            h.borrow().fail_next(HistoryError::ReadOnly);
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryClear),
                Err(BrowseError::History(HistoryError::ReadOnly))
            );
            assert_eq!(
                b.history_status(),
                HistoryStatus::Unavailable(HistoryError::ReadOnly)
            );
            assert_eq!(urls(&h), ["https://a.test/"]);
            assert_eq!(b.history_view().unwrap().rows.len(), 1);
        }

        #[test]
        fn disabled_history_actions() {
            let mut b = Browser::new();
            let mut fake = FakePageEngine::default();
            b.handle(&mut fake, q("")).unwrap();
            let id = HistoryEntryId::from_raw(2);
            assert_eq!(b.handle(&mut fake, UiCommand::HistoryOpen(id)), not_found());
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryRemove(id)),
                not_found()
            );
            assert_eq!(
                b.handle(&mut fake, UiCommand::HistoryClear),
                Err(BrowseError::History(HistoryError::Unavailable))
            );
            assert_eq!(b.history_status(), HistoryStatus::Disabled);
            assert_eq!(fake.calls, vec![]);
        }

        #[test]
        fn browse_error_display_has_no_address() {
            let shown = BrowseError::History(HistoryError::NotFound).to_string();
            assert_eq!(shown, HistoryError::NotFound.to_string());
        }

        #[test]
        fn debug_hides_history_content() {
            let (mut b, mut e, t, _, _) = rig();
            send(
                &mut b,
                &mut e,
                t,
                PageEventKind::UrlChanged(url("https://user:secret@a.test/")),
            );
            let shown = format!("{b:?}");
            assert!(shown.contains("history_status: Enabled"));
            assert!(!shown.contains("a.test") && !shown.contains("secret"));
            assert!(!shown.contains("FakeHistory") && !shown.contains("RefCell"));
        }

        mod recovery {
            use std::cell::Cell;

            use super::*;
            use crate::history_view::RecoveryOffer;
            use crate::ports::fake_history_recovery::FakeHistoryRecovery;
            use crate::ports::{OldDatabase, Recovered, RecoveryError};

            type Rec = Rc<RefCell<FakeHistoryRecovery>>;

            fn fresh() -> (Rc<RefCell<FakeHistory>>, Box<dyn History>) {
                let h = Rc::new(RefCell::new(FakeHistory::new()));
                (Rc::clone(&h), Box::new(h))
            }

            fn rec_ok() -> (Rec, Rc<RefCell<FakeHistory>>) {
                let (new, boxed) = fresh();
                (
                    Rc::new(RefCell::new(FakeHistoryRecovery::succeeding(boxed))),
                    new,
                )
            }

            fn unavailable(error: HistoryError, rec: &Rec) -> Browser {
                Browser::new()
                    .with_history_unavailable(error)
                    .with_history_recovery(Box::new(Rc::clone(rec)), Box::new(FakeClock::at(7_000)))
            }

            const fn reopen(reason: HistoryError, old_database: OldDatabase) -> RecoveryError {
                RecoveryError::Reopen {
                    reason,
                    old_database,
                }
            }

            fn offer(b: &mut Browser) -> RecoveryOffer {
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                b.history_view().unwrap().recovery
            }

            #[test]
            fn offered_for_corrupt_and_incompatible() {
                for error in [HistoryError::Corrupt, HistoryError::Incompatible] {
                    let (rec, _) = rec_ok();
                    let mut b = unavailable(error, &rec);
                    assert_eq!(offer(&mut b), RecoveryOffer::Offered);
                }
            }

            #[test]
            fn hidden_otherwise_and_command_refused_without_call() {
                let (rec, _) = rec_ok();
                let mut e = FakePageEngine::default();
                let mut cases = vec![];
                for error in [
                    HistoryError::Busy,
                    HistoryError::ReadOnly,
                    HistoryError::DiskFull,
                    HistoryError::Unavailable,
                    HistoryError::NotFound,
                ] {
                    cases.push(unavailable(error, &rec));
                }
                // Disabled, with a recovery object.
                cases.push(
                    Browser::new().with_history_recovery(
                        Box::new(Rc::clone(&rec)),
                        Box::new(FakeClock::at(1)),
                    ),
                );
                // Corrupt but no recovery object.
                cases.push(Browser::new().with_history_unavailable(HistoryError::Corrupt));
                for mut b in cases {
                    assert_eq!(offer(&mut b), RecoveryOffer::Hidden);
                    assert_eq!(
                        b.handle(&mut e, UiCommand::HistoryRecover),
                        Err(BrowseError::RecoveryNotOffered)
                    );
                }
                assert_eq!(rec.borrow().calls(), []);
            }

            #[test]
            fn success_installs_the_new_history_and_marks_once() {
                let (rec, new) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                assert_eq!(rec.borrow().calls(), [VisitTime::from_millis(7_000)]);
                assert_eq!(b.history_status(), HistoryStatus::Enabled);
                let view = b.history_view().unwrap();
                assert_eq!(view.rows, vec![]);
                assert_eq!(
                    view.recovery,
                    RecoveryOffer::Recovered(OldDatabase::SetAside)
                );
                // A search does not clear it: the privacy note must be seen.
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Recovered(OldDatabase::SetAside)
                );
                assert!(new.borrow().calls().contains(&HistoryCall::Search));
                // Second command: not offered, no second port call.
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
                assert_eq!(rec.borrow().calls().len(), 1);
            }

            #[test]
            fn success_empties_rows_shown_from_the_old_history() {
                let old = Rc::new(RefCell::new(FakeHistory::new()));
                visit(&old, "https://a.test/", 1);
                let (rec, _) = rec_ok();
                let mut b = Browser::new()
                    .with_history(Box::new(Rc::clone(&old)), Box::new(FakeClock::at(1)))
                    .with_history_recovery(Box::new(Rc::clone(&rec)), Box::new(FakeClock::at(2)));
                let mut e = FakePageEngine::default();
                let tab = b.open_blank(&mut e).unwrap();
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(b.history_view().unwrap().rows.len(), 1);
                // A failing write degrades the status but keeps the rows on screen.
                old.borrow().fail_next(HistoryError::Corrupt);
                send(
                    &mut b,
                    &mut e,
                    tab,
                    PageEventKind::UrlChanged(url("https://b.test/")),
                );
                let view = b.history_view().unwrap();
                assert_eq!(view.recovery, RecoveryOffer::Offered);
                assert_eq!(view.rows.len(), 1);
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                assert_eq!(b.history_view().unwrap().rows, vec![]);
            }

            #[test]
            fn failed_clear_after_recovery_drops_the_success_marker() {
                let (rec, new) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                new.borrow().fail_next(HistoryError::Corrupt);
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryClear),
                    Err(BrowseError::History(HistoryError::Corrupt))
                );
                assert_eq!(b.history_view().unwrap().recovery, RecoveryOffer::Offered);
            }

            #[test]
            fn commands_that_miss_the_port_keep_a_failed_recovery() {
                let (rec, _) = rec_ok();
                rec.borrow_mut().script(Err(RecoveryError::SetAside));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert!(b.handle(&mut e, UiCommand::HistoryRecover).is_err());
                let failed = RecoveryOffer::Failed(RecoveryError::SetAside);
                assert_eq!(b.history_view().unwrap().recovery, failed);
                // No history installed: refused before the port.
                assert!(b.handle(&mut e, UiCommand::HistoryClear).is_err());
                assert_eq!(b.history_view().unwrap().recovery, failed);
                // Stale id: no row shown.
                let id = HistoryEntryId::from_raw(9);
                assert!(b.handle(&mut e, UiCommand::HistoryRemove(id)).is_err());
                assert_eq!(b.history_view().unwrap().recovery, failed);
            }

            fn chained(second: RecoveryError) -> (Browser, Rec, FakePageEngine) {
                let (rec, _) = rec_ok();
                rec.borrow_mut()
                    .script(Err(reopen(HistoryError::DiskFull, OldDatabase::Missing)));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert!(b.handle(&mut e, UiCommand::HistoryRecover).is_err());
                rec.borrow_mut().script(Err(second));
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::Recovery(second))
                );
                (b, rec, e)
            }

            #[test]
            fn retry_survives_a_chained_failure_that_changes_nothing() {
                for second in [RecoveryError::SetAside, RecoveryError::NamesExhausted] {
                    let (mut b, rec, mut e) = chained(second);
                    assert_eq!(
                        b.history_status(),
                        HistoryStatus::Unavailable(HistoryError::DiskFull)
                    );
                    assert_eq!(
                        b.history_view().unwrap().recovery,
                        RecoveryOffer::Failed(second)
                    );
                    // Third call reaches the port.
                    assert_eq!(
                        b.handle(&mut e, UiCommand::HistoryRecover),
                        Err(BrowseError::Recovery(RecoveryError::SetAside))
                    );
                    assert_eq!(rec.borrow().calls().len(), 3);
                }
            }

            #[test]
            fn retry_survives_a_search_after_a_chained_failure() {
                for second in [RecoveryError::SetAside, RecoveryError::NamesExhausted] {
                    let (mut b, _, mut e) = chained(second);
                    b.handle(&mut e, q("x")).unwrap();
                    assert_eq!(b.history_view().unwrap().recovery, RecoveryOffer::Offered);
                    assert!(!matches!(
                        b.handle(&mut e, UiCommand::HistoryRecover),
                        Err(BrowseError::RecoveryNotOffered)
                    ));
                }
            }

            #[test]
            fn reopen_after_set_aside_ends_the_retry() {
                let (rec, _) = rec_ok();
                rec.borrow_mut()
                    .script(Err(reopen(HistoryError::DiskFull, OldDatabase::Missing)));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert!(b.handle(&mut e, UiCommand::HistoryRecover).is_err());
                rec.borrow_mut()
                    .script(Err(reopen(HistoryError::DiskFull, OldDatabase::SetAside)));
                assert!(b.handle(&mut e, UiCommand::HistoryRecover).is_err());
                assert!(!b.history_view().unwrap().recovery.button_shown());
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
            }

            #[test]
            fn success_after_a_missing_reopen_clears_the_retry() {
                let (rec, _) = rec_ok();
                rec.borrow_mut()
                    .script(Err(reopen(HistoryError::ReadOnly, OldDatabase::Missing)));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert!(b.handle(&mut e, UiCommand::HistoryRecover).is_err());
                let (_, boxed) = fresh();
                rec.borrow_mut().script(Ok(Recovered {
                    history: boxed,
                    old_database: OldDatabase::Missing,
                }));
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                b.handle(&mut e, UiCommand::HistoryClear).unwrap();
                assert_eq!(b.history_status(), HistoryStatus::Enabled);
                assert_eq!(b.history_view().unwrap().recovery, RecoveryOffer::Hidden);
            }

            #[test]
            fn disk_full_without_earlier_recovery_is_not_offered() {
                let (rec, _) = rec_ok();
                let mut b = unavailable(HistoryError::DiskFull, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(b.history_view().unwrap().recovery, RecoveryOffer::Hidden);
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
            }

            #[test]
            fn button_matches_acceptance_along_scripted_sequences() {
                let outcomes = [
                    Err(RecoveryError::SetAside),
                    Err(RecoveryError::NamesExhausted),
                    Err(reopen(HistoryError::DiskFull, OldDatabase::Missing)),
                    Err(reopen(HistoryError::DiskFull, OldDatabase::SetAside)),
                    Ok(OldDatabase::Missing),
                    Ok(OldDatabase::SetAside),
                ];
                let starts = [
                    HistoryError::Corrupt,
                    HistoryError::Incompatible,
                    HistoryError::ReadOnly,
                    HistoryError::DiskFull,
                ];
                for start in starts {
                    for first in outcomes {
                        for second in outcomes {
                            for search in [false, true] {
                                // Rebuild per prefix: the acceptance probe is the last step.
                                for len in 0..=2 {
                                    let steps = [first, second];
                                    let (rec, _) = rec_ok();
                                    let mut b = unavailable(start, &rec);
                                    let mut e = FakePageEngine::default();
                                    b.handle(&mut e, q("")).unwrap();
                                    for step in steps.iter().take(len) {
                                        let (new, boxed) = fresh();
                                        let mut boxed = Some(boxed);
                                        let scripted = step.map(|old_database| Recovered {
                                            history: boxed.take().unwrap(),
                                            old_database,
                                        });
                                        rec.borrow_mut().script(scripted);
                                        drop(b.handle(&mut e, UiCommand::HistoryRecover));
                                        if search {
                                            // A history failure after the recovery.
                                            new.borrow().fail_next(HistoryError::Corrupt);
                                            b.handle(&mut e, q("x")).unwrap();
                                        }
                                    }
                                    let shown = b.history_view().unwrap().recovery.button_shown();
                                    let accepted = !matches!(
                                        b.handle(&mut e, UiCommand::HistoryRecover),
                                        Err(BrowseError::RecoveryNotOffered)
                                    );
                                    assert_eq!(
                                        shown, accepted,
                                        "{start:?} {first:?} {second:?} search={search} len={len}"
                                    );
                                }
                            }
                        }
                    }
                }
            }

            #[test]
            fn failure_after_success_keeps_note_and_refuses_command() {
                let (rec, _) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                let (new, boxed) = fresh();
                rec.borrow_mut().script(Ok(Recovered {
                    history: boxed,
                    old_database: OldDatabase::SetAside,
                }));
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                new.borrow().fail_next(HistoryError::Corrupt);
                b.handle(&mut e, q("x")).unwrap();
                assert_eq!(
                    b.history_status(),
                    HistoryStatus::Unavailable(HistoryError::Corrupt)
                );
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Recovered(OldDatabase::SetAside)
                );
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
            }

            #[test]
            fn closed_panel_stays_closed() {
                let (rec, _) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                assert_eq!(b.history_view(), None);
                assert_eq!(b.history_status(), HistoryStatus::Enabled);
            }

            #[test]
            fn old_history_is_dropped_before_the_port_call() {
                let dropped = Rc::new(Cell::new(false));
                let old = FakeHistory::new().with_drop_flag(Rc::clone(&dropped));
                let (_, boxed) = fresh();
                let rec = Rc::new(RefCell::new(
                    FakeHistoryRecovery::succeeding(boxed).watching(Rc::clone(&dropped)),
                ));
                let mut b = Browser::new()
                    .with_history(Box::new(old), Box::new(FakeClock::at(1)))
                    .with_history_recovery(Box::new(Rc::clone(&rec)), Box::new(FakeClock::at(2)));
                let mut e = FakePageEngine::default();
                // As after a query that reported `Corrupt` while the old history is still installed.
                b.history_status = HistoryStatus::Unavailable(HistoryError::Corrupt);
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                assert_eq!(rec.borrow().watched_at_call(), Some(true));
            }

            #[test]
            fn failure_before_reopen_keeps_status_and_stays_offered() {
                for error in [RecoveryError::SetAside, RecoveryError::NamesExhausted] {
                    let (rec, _) = rec_ok();
                    rec.borrow_mut().script(Err(error));
                    let mut b = unavailable(HistoryError::Incompatible, &rec);
                    let mut e = FakePageEngine::default();
                    b.handle(&mut e, q("")).unwrap();
                    assert_eq!(
                        b.handle(&mut e, UiCommand::HistoryRecover),
                        Err(BrowseError::Recovery(error))
                    );
                    assert_eq!(
                        b.history_status(),
                        HistoryStatus::Unavailable(HistoryError::Incompatible)
                    );
                    assert_eq!(
                        b.history_view().unwrap().recovery,
                        RecoveryOffer::Failed(error)
                    );
                    // Still callable.
                    let (_, boxed) = fresh();
                    rec.borrow_mut().script(Ok(Recovered {
                        history: boxed,
                        old_database: OldDatabase::SetAside,
                    }));
                    assert_eq!(b.handle(&mut e, UiCommand::HistoryRecover), Ok(()));
                }
            }

            #[test]
            fn a_search_clears_a_retryable_failure() {
                for error in [RecoveryError::SetAside, RecoveryError::NamesExhausted] {
                    let (rec, _) = rec_ok();
                    rec.borrow_mut().script(Err(error));
                    let mut b = unavailable(HistoryError::Corrupt, &rec);
                    let mut e = FakePageEngine::default();
                    b.handle(&mut e, q("")).unwrap();
                    b.handle(&mut e, UiCommand::HistoryRecover).unwrap_err();
                    assert_eq!(
                        b.history_view().unwrap().recovery,
                        RecoveryOffer::Failed(error)
                    );
                    b.handle(&mut e, q("")).unwrap();
                    assert_eq!(b.history_view().unwrap().recovery, RecoveryOffer::Offered);
                }
            }

            #[test]
            fn failed_reopen_sets_status_and_hides_the_button() {
                let (rec, _) = rec_ok();
                let error = reopen(HistoryError::DiskFull, OldDatabase::SetAside);
                rec.borrow_mut().script(Err(error));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::Recovery(error))
                );
                assert_eq!(
                    b.history_status(),
                    HistoryStatus::Unavailable(HistoryError::DiskFull)
                );
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Failed(error)
                );
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
                assert_eq!(rec.borrow().calls().len(), 1);
            }

            #[test]
            fn success_without_old_database_says_so() {
                let (_, boxed) = fresh();
                let rec = Rc::new(RefCell::new(FakeHistoryRecovery::succeeding_without_old(
                    boxed,
                )));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Recovered(OldDatabase::Missing)
                );
            }

            #[test]
            fn failed_reopen_without_old_database_stays_retryable() {
                let (rec, _) = rec_ok();
                let error = reopen(HistoryError::ReadOnly, OldDatabase::Missing);
                rec.borrow_mut().script(Err(error));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::Recovery(error))
                );
                // Typing in the panel query box must not lose the retry.
                b.handle(&mut e, q("x")).unwrap();
                assert_eq!(
                    b.history_status(),
                    HistoryStatus::Unavailable(HistoryError::ReadOnly)
                );
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Failed(error)
                );
                // The port is called again.
                let (_, boxed) = fresh();
                rec.borrow_mut().script(Ok(Recovered {
                    history: boxed,
                    old_database: OldDatabase::Missing,
                }));
                assert_eq!(b.handle(&mut e, UiCommand::HistoryRecover), Ok(()));
                assert_eq!(rec.borrow().calls().len(), 2);
            }

            #[test]
            fn failed_reopen_with_a_damaged_status_is_not_offered_again() {
                let (rec, _) = rec_ok();
                let error = reopen(HistoryError::Corrupt, OldDatabase::SetAside);
                rec.borrow_mut().script(Err(error));
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap_err();
                // A search does not clear the failure: the button stays hidden.
                b.handle(&mut e, q("")).unwrap();
                assert_eq!(
                    b.history_view().unwrap().recovery,
                    RecoveryOffer::Failed(error)
                );
                assert_eq!(
                    b.handle(&mut e, UiCommand::HistoryRecover),
                    Err(BrowseError::RecoveryNotOffered)
                );
            }

            #[test]
            fn later_visits_use_the_new_history() {
                let (rec, new) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                let t = b.open_blank(&mut e).unwrap();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                send(
                    &mut b,
                    &mut e,
                    t,
                    PageEventKind::UrlChanged(url("https://after.test/")),
                );
                assert_eq!(urls(&new), vec!["https://after.test/".to_owned()]);
            }

            fn recovered_with_tab() -> (Browser, FakePageEngine, TabId) {
                let (rec, _) = rec_ok();
                let mut b = unavailable(HistoryError::Corrupt, &rec);
                let mut e = FakePageEngine::default();
                let tab = b.open_blank(&mut e).unwrap();
                // Loaded before the recovery, so a later title has an address to attach to.
                send(
                    &mut b,
                    &mut e,
                    tab,
                    PageEventKind::UrlChanged(url("https://before.test/")),
                );
                b.handle(&mut e, q("")).unwrap();
                b.handle(&mut e, UiCommand::HistoryRecover).unwrap();
                (b, e, tab)
            }

            fn recovery_of(b: &Browser) -> RecoveryOffer {
                b.history_view().unwrap().recovery
            }

            #[test]
            fn title_change_keeps_the_success_marker() {
                let (mut b, mut e, tab) = recovered_with_tab();
                send(
                    &mut b,
                    &mut e,
                    tab,
                    PageEventKind::TitleChanged(PageTitle::parse("t").unwrap()),
                );
                assert_eq!(
                    recovery_of(&b),
                    RecoveryOffer::Recovered(OldDatabase::SetAside)
                );
            }

            #[test]
            fn search_keeps_the_success_marker() {
                let (mut b, mut e, _) = recovered_with_tab();
                b.handle(&mut e, q("")).unwrap();
                b.handle(&mut e, q("x")).unwrap();
                assert_eq!(
                    recovery_of(&b),
                    RecoveryOffer::Recovered(OldDatabase::SetAside)
                );
            }

            #[test]
            fn visit_drops_the_success_marker() {
                let (mut b, mut e, tab) = recovered_with_tab();
                send(
                    &mut b,
                    &mut e,
                    tab,
                    PageEventKind::UrlChanged(url("https://after.test/")),
                );
                assert_eq!(recovery_of(&b), RecoveryOffer::Hidden);
            }

            #[test]
            fn clear_drops_the_success_marker() {
                let (mut b, mut e, _) = recovered_with_tab();
                b.handle(&mut e, UiCommand::HistoryClear).unwrap();
                assert_eq!(recovery_of(&b), RecoveryOffer::Hidden);
            }

            #[test]
            fn removal_drops_the_success_marker() {
                let (mut b, mut e, tab) = recovered_with_tab();
                send(
                    &mut b,
                    &mut e,
                    tab,
                    PageEventKind::UrlChanged(url("https://after.test/")),
                );
                b.handle(&mut e, q("")).unwrap();
                let id = b.history_view().unwrap().rows[0].id;
                // The visit dropped the marker; put it back to isolate the removal.
                b.recovery_outcome = Some(RecoveryOutcome::Recovered(OldDatabase::SetAside));
                b.handle(&mut e, UiCommand::HistoryRemove(id)).unwrap();
                assert_eq!(recovery_of(&b), RecoveryOffer::Hidden);
            }

            #[test]
            fn failed_recovery_empties_the_panel() {
                for error in [
                    RecoveryError::SetAside,
                    RecoveryError::NamesExhausted,
                    reopen(HistoryError::DiskFull, OldDatabase::SetAside),
                    reopen(HistoryError::DiskFull, OldDatabase::Missing),
                ] {
                    let old = Rc::new(RefCell::new(FakeHistory::new()));
                    visit(&old, "https://a.test/", 1);
                    let (rec, _) = rec_ok();
                    rec.borrow_mut().script(Err(error));
                    let mut b = Browser::new()
                        .with_history(Box::new(Rc::clone(&old)), Box::new(FakeClock::at(1)))
                        .with_history_recovery(
                            Box::new(Rc::clone(&rec)),
                            Box::new(FakeClock::at(2)),
                        );
                    let mut e = FakePageEngine::default();
                    b.handle(&mut e, q("")).unwrap();
                    let id = b.history_view().unwrap().rows[0].id;
                    b.history_status = HistoryStatus::Unavailable(HistoryError::Corrupt);
                    b.handle(&mut e, UiCommand::HistoryRecover).unwrap_err();
                    assert_eq!(b.history_view().unwrap().rows, vec![]);
                    assert_eq!(
                        b.handle(&mut e, UiCommand::HistoryRemove(id)),
                        Err(BrowseError::History(HistoryError::NotFound))
                    );
                }
            }

            #[test]
            fn debug_names_the_recovery_without_its_content() {
                let (rec, _) = rec_ok();
                let b = unavailable(HistoryError::Corrupt, &rec);
                let shown = format!("{b:?}");
                assert!(shown.contains("recovery: true"), "{shown}");
                assert!(
                    !shown.contains('/') && !shown.contains("damaged"),
                    "{shown}"
                );
            }
        }
    }
}
