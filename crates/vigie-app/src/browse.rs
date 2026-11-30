//! Cas d'usage de navigation : ouvrir une page, naviguer, recharger et intégrer
//! les événements du moteur dans l'état des onglets (ADR-0005).

use std::collections::HashSet;

use vigie_domain::{TabId, TabStrip, TabStripError, WebUrl};

use crate::ports::{HistoryStep, PageEngine, PageEngineError, PageEvent, PageEventKind};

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
}

/// État de navigation : onglets et vues dont le rendu est perdu.
#[derive(Debug, Default)]
pub struct Browser {
    tabs: TabStrip,
    renderer_lost: HashSet<TabId>,
}

impl Browser {
    /// Navigateur sans onglet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ouvre un onglet et y charge `url`. L'URL de l'onglet arrive par `UrlChanged`
    /// (adresse finale après redirections).
    ///
    /// # Errors
    ///
    /// [`BrowseError`] ; l'onglet est alors retiré et sa vue fermée.
    pub fn open_page(
        &mut self,
        engine: &mut dyn PageEngine,
        url: &WebUrl,
    ) -> Result<TabId, BrowseError> {
        let previous = self.active_id();
        let tab = self.open_blank(engine)?;
        if let Err(error) = engine.load(tab, url) {
            // Le rollback est au mieux : l'erreur renvoyée reste celle du `load`.
            engine.close_view(tab).ok();
            self.rollback(tab, previous);
            if let Some(previous) = previous {
                engine.show_view(previous).ok();
            }
            return Err(error.into());
        }
        Ok(tab)
    }

    /// Ouvre un onglet vide, sans chargement.
    ///
    /// # Errors
    ///
    /// [`BrowseError`] ; l'onglet est alors retiré de la barre.
    pub fn open_blank(&mut self, engine: &mut dyn PageEngine) -> Result<TabId, BrowseError> {
        let previous = self.active_id();
        let tab = self.tabs.open_blank()?;
        if let Err(error) = engine.create_view(tab) {
            self.rollback(tab, previous);
            return Err(error.into());
        }
        if let Err(error) = Self::switch(engine, previous, tab) {
            // `switch` a déjà remis l'ancien actif visible ; reste la vue créée.
            engine.close_view(tab).ok();
            self.rollback(tab, previous);
            return Err(error.into());
        }
        Ok(tab)
    }

    /// Rend `tab` actif : masque la vue de l'ancien actif, puis affiche celle de `tab`.
    /// Activer l'onglet déjà actif ne touche pas le moteur.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur
    /// échoue ; l'onglet actif reste alors l'ancien, remis visible au mieux.
    pub fn activate(&mut self, engine: &mut dyn PageEngine, tab: TabId) -> Result<(), BrowseError> {
        self.require(tab)?;
        let previous = self.active_id();
        if previous == Some(tab) {
            return Ok(());
        }
        Self::switch(engine, previous, tab)?;
        Ok(self.tabs.activate(tab)?)
    }

    /// Ferme la vue puis l'onglet, et affiche le nouvel actif s'il a changé.
    ///
    /// # Errors
    ///
    /// [`BrowseError::Tabs`] si l'onglet n'existe pas, [`BrowseError::Engine`] si le moteur
    /// échoue. Si `close_view` échoue, l'onglet reste dans la barre. Si l'affichage du nouvel
    /// actif échoue, l'onglet est déjà fermé et le voisin est actif mais sa vue reste cachée.
    pub fn close_tab(
        &mut self,
        engine: &mut dyn PageEngine,
        tab: TabId,
    ) -> Result<(), BrowseError> {
        self.require(tab)?;
        engine.close_view(tab)?;
        self.remove(engine, tab)
    }

    /// Navigue d'un pas dans l'historique de l'onglet.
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
        Ok(engine.history(tab, step)?)
    }

    /// Recharge l'onglet ; efface l'état « rendu perdu » en cas de succès.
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
    /// l'onglet est alors déjà retiré et le nouvel actif a une vue cachée.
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
                self.tabs.set_url(tab, url).ok();
            }
            PageEventKind::TitleChanged(title) => {
                self.tabs.set_title(tab, title).ok();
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

    /// Le rendu de l'onglet a-t-il été perdu (jusqu'au prochain rechargement) ?
    #[must_use]
    pub fn renderer_lost(&self, tab: TabId) -> bool {
        self.renderer_lost.contains(&tab)
    }

    /// Titre de l'onglet actif, à défaut l'hôte de son adresse, à défaut « Vigie ».
    #[must_use]
    pub fn window_title(&self) -> String {
        self.tabs
            .active()
            .and_then(|tab| {
                tab.title()
                    .map(vigie_domain::PageTitle::as_str)
                    .or_else(|| tab.url().map(WebUrl::host))
            })
            .unwrap_or(APP_TITLE)
            .to_owned()
    }

    /// Barre d'onglets, en lecture seule.
    #[must_use]
    pub const fn tabs(&self) -> &TabStrip {
        &self.tabs
    }

    /// Retire l'onglet de la barre ; si c'était l'actif, affiche son remplaçant.
    fn remove(&mut self, engine: &mut dyn PageEngine, tab: TabId) -> Result<(), BrowseError> {
        let was_active = self.active_id() == Some(tab);
        self.tabs.close(tab)?;
        self.renderer_lost.remove(&tab);
        if let (true, Some(next)) = (was_active, self.active_id()) {
            engine.show_view(next)?;
        }
        Ok(())
    }

    /// Masque `from` puis affiche `to`. Si l'affichage échoue, `from` est remis visible au mieux.
    fn switch(
        engine: &mut dyn PageEngine,
        from: Option<TabId>,
        to: TabId,
    ) -> Result<(), PageEngineError> {
        if let Some(from) = from {
            engine.hide_view(from)?;
        }
        if let Err(error) = engine.show_view(to) {
            if let Some(from) = from {
                engine.show_view(from).ok();
            }
            return Err(error);
        }
        Ok(())
    }

    fn active_id(&self) -> Option<TabId> {
        self.tabs.active().map(vigie_domain::Tab::id)
    }

    /// Retire l'onglet ouvert et rend l'activité à l'onglet qui l'était avant.
    fn rollback(&mut self, tab: TabId, previous: Option<TabId>) {
        self.tabs.close(tab).ok();
        if let Some(previous) = previous {
            self.tabs.activate(previous).ok();
        }
    }

    fn require(&self, tab: TabId) -> Result<(), TabStripError> {
        if self.tabs.tabs().iter().any(|t| t.id() == tab) {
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

    /// `TabId` absent du navigateur : le 3e onglet d'une autre barre (ids 0 et 1 pris ailleurs).
    fn foreign_tab() -> TabId {
        let mut other = TabStrip::new();
        other.open_blank().unwrap();
        other.open_blank().unwrap();
        other.open_blank().unwrap()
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
        let ghost = foreign_tab();
        for kind in [
            PageEventKind::UrlChanged(url("https://a.test/")),
            PageEventKind::TitleChanged(title("T")),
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
        let ghost = foreign_tab();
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
}
