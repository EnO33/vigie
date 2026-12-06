//! Fake en mémoire de [`PageEngine`], partagé par les tests de la couche application.

use std::collections::{BTreeMap, HashSet};

use vigie_domain::{TabId, WebUrl};

use super::{HistoryStep, PageArea, PageEngine, PageEngineError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EngineCall {
    CreateView(TabId),
    Load(TabId, WebUrl),
    History(TabId, HistoryStep),
    Reload(TabId),
    CloseView(TabId),
    Show(TabId),
    Hide(TabId),
    SetArea(PageArea),
}

/// Fake en mémoire : mêmes règles d'erreur qu'un vrai moteur.
#[derive(Default)]
pub(crate) struct FakePageEngine {
    pub(crate) views: HashSet<TabId>,
    pub(crate) visible: HashSet<TabId>,
    pub(crate) area: Option<PageArea>,
    pub(crate) calls: Vec<EngineCall>,
    forced: BTreeMap<usize, PageEngineError>,
    refuse_history: bool,
}

impl FakePageEngine {
    /// Fait échouer le prochain appel.
    pub(crate) fn fail_next(&mut self, reason: &str) {
        self.fail_call(0, reason);
    }

    /// Fait échouer le `n`-ième appel à venir (`0` = le prochain). Les appels se cumulent.
    pub(crate) fn fail_call(&mut self, n: usize, reason: &str) {
        self.forced.insert(
            self.calls.len().saturating_add(n),
            PageEngineError::Engine {
                reason: reason.to_owned(),
            },
        );
    }

    /// Makes the next call, which must be a history step, fail with `NoHistoryEntry`.
    pub(crate) fn refuse_next_history(&mut self) {
        self.refuse_history = true;
    }

    fn record(&mut self, call: EngineCall) -> Result<(), PageEngineError> {
        let forced = self.forced.remove(&self.calls.len());
        self.calls.push(call);
        forced.map_or(Ok(()), Err)
    }

    fn require(&self, tab: TabId) -> Result<(), PageEngineError> {
        if self.views.contains(&tab) {
            Ok(())
        } else {
            Err(PageEngineError::UnknownView(tab))
        }
    }
}

impl PageEngine for FakePageEngine {
    fn create_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        if self.views.contains(&tab) {
            return Err(PageEngineError::ViewAlreadyExists(tab));
        }
        self.record(EngineCall::CreateView(tab))?;
        self.views.insert(tab);
        Ok(())
    }

    fn load(&mut self, tab: TabId, url: &WebUrl) -> Result<(), PageEngineError> {
        self.require(tab)?;
        self.record(EngineCall::Load(tab, url.clone()))
    }

    fn history(&mut self, tab: TabId, step: HistoryStep) -> Result<(), PageEngineError> {
        self.require(tab)?;
        if std::mem::take(&mut self.refuse_history) {
            self.forced
                .insert(self.calls.len(), PageEngineError::NoHistoryEntry(tab, step));
        }
        self.record(EngineCall::History(tab, step))
    }

    fn reload(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.require(tab)?;
        self.record(EngineCall::Reload(tab))
    }

    fn close_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.require(tab)?;
        self.record(EngineCall::CloseView(tab))?;
        self.views.remove(&tab);
        self.visible.remove(&tab);
        Ok(())
    }

    fn show_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.require(tab)?;
        self.record(EngineCall::Show(tab))?;
        self.visible.insert(tab);
        Ok(())
    }

    fn hide_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.require(tab)?;
        self.record(EngineCall::Hide(tab))?;
        self.visible.remove(&tab);
        Ok(())
    }

    fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError> {
        self.record(EngineCall::SetArea(area))?;
        self.area = Some(area);
        Ok(())
    }
}
