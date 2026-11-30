//! `WryPageEngine` : une vue wry par onglet, événements remontés au puits (ADR-0005 §2, §3, §5).

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use vigie_app::ports::{
    HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind,
};
use vigie_domain::{TabId, WebUrl};
use webkit2gtk::glib::{ObjectExt, SignalHandlerId};
use webkit2gtk::{LoadEvent, SettingsExt, WebViewExt};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::raw_window_handle::HasWindowHandle;
use wry::{Rect, WebView, WebViewBuilder, WebViewExtUnix};

use crate::environment::X11Environment;
use crate::policy;

type Sink = Rc<dyn Fn(PageEvent)>;

/// Taille des vues tant que le shell n'a pas appelé `set_page_area`.
const DEFAULT_SIZE: PhysicalSize<u32> = PhysicalSize::new(1024, 768);

/// Moteur de pages basé sur wry, parent fourni par le shell.
pub struct WryPageEngine<W: HasWindowHandle> {
    // Les champs se droppent dans l'ordre : les vues avant leur fenêtre parente.
    views: BTreeMap<TabId, View>,
    window: W,
    sink: Sink,
    /// Zone courante ; `None` avant le premier `set_page_area`.
    area: Option<PageArea>,
}

/// Une vue et son signal `web-process-terminated`, déconnecté avant la destruction de la vue.
struct View {
    webview: WebView,
    terminated: Option<SignalHandlerId>,
    /// Faux dès que la vue est détruite (par exemple `window.close()` côté wry) : ses handlers
    /// ont alors disparu et un `disconnect` déclencherait un GLib-CRITICAL.
    alive: Rc<Cell<bool>>,
}

impl Drop for View {
    fn drop(&mut self) {
        if let (true, Some(id)) = (self.alive.get(), self.terminated.take()) {
            self.webview.webview().disconnect(id);
        }
    }
}

/// Réglages de confidentialité de chaque vue (ADR-0005 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ViewConfig {
    pub(crate) incognito: bool,
    pub(crate) devtools: bool,
    pub(crate) downloads: bool,
}

impl ViewConfig {
    pub(crate) const SECURE: Self = Self {
        incognito: true,
        devtools: false,
        downloads: false,
    };
}

fn engine_error(e: &wry::Error) -> PageEngineError {
    PageEngineError::Engine {
        reason: e.to_string(),
    }
}

/// Bornes wry d'une zone ; la taille par défaut tant qu'aucune zone n'est posée.
pub(crate) fn bounds(area: Option<PageArea>) -> Rect {
    let (x, y, size) = area.map_or((0, 0, DEFAULT_SIZE), |a| {
        (a.x(), a.y(), PhysicalSize::new(a.width(), a.height()))
    });
    Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: size.into(),
    }
}

/// Vrai si la zone diffère de celle déjà appliquée.
fn area_changed(current: Option<PageArea>, new: PageArea) -> bool {
    current != Some(new)
}

impl<W: HasWindowHandle> WryPageEngine<W> {
    /// Le jeton [`X11Environment`] prouve que GTK est initialisé sur X11.
    pub fn new(_env: X11Environment, window: W, sink: Sink) -> Self {
        Self {
            views: BTreeMap::new(),
            window,
            sink,
            area: None,
        }
    }

    fn build_view(&self, tab: TabId) -> Result<View, PageEngineError> {
        let new_window_sink = Rc::clone(&self.sink);
        let view = WebViewBuilder::new()
            .with_incognito(ViewConfig::SECURE.incognito)
            .with_devtools(ViewConfig::SECURE.devtools)
            .with_download_started_handler(|_, _| ViewConfig::SECURE.downloads)
            .with_navigation_handler(|u| policy::navigation_allowed(&u))
            .with_new_window_req_handler(move |url, _| {
                let (response, kind) = policy::new_window(&url);
                new_window_sink(PageEvent { tab, kind });
                response
            })
            .with_bounds(bounds(self.area))
            .build_as_child(&self.window)
            .map_err(|e| engine_error(&e))?;
        // Sous la taille naturelle de GTK, `with_bounds` seul laisse une allocation fausse (#97).
        view.set_bounds(bounds(self.area))
            .map_err(|e| engine_error(&e))?;
        // `with_visible(false)` ne démappe pas la fenêtre X11 (rectangle noir, #97) : masquer après coup.
        view.set_visible(false).map_err(|e| engine_error(&e))?;
        let webview = view.webview();
        // Réglages posés avant tout `load_url` ; sans eux, la vue est jetée.
        let settings = webview.settings().ok_or_else(|| PageEngineError::Engine {
            reason: "réglages de la vue indisponibles".to_owned(),
        })?;
        settings.set_enable_dns_prefetching(false);
        settings.set_enable_hyperlink_auditing(false);
        let load_sink = Rc::clone(&self.sink);
        webview.connect_load_changed(move |wv, e| {
            if e == LoadEvent::Committed {
                if let Some(url) = wv.uri().and_then(|u| policy::page_url(&u)) {
                    load_sink(PageEvent {
                        tab,
                        kind: PageEventKind::UrlChanged(url),
                    });
                }
            } else if let Some(kind) = policy::load_event(e) {
                load_sink(PageEvent { tab, kind });
            }
        });
        let title_sink = Rc::clone(&self.sink);
        webview.connect_title_notify(move |wv| {
            if let Some(title) = wv.title().and_then(|t| policy::page_title(&t)) {
                title_sink(PageEvent {
                    tab,
                    kind: PageEventKind::TitleChanged(title),
                });
            }
        });
        // La raison (`WebProcessTerminationReason`) n'est pas remontée : tout se traite par un reload.
        let lost_sink = Rc::clone(&self.sink);
        let terminated = webview.connect_web_process_terminated(move |_, _| {
            lost_sink(PageEvent {
                tab,
                kind: PageEventKind::RendererLost,
            });
        });
        let alive = Rc::new(Cell::new(true));
        let destroyed = Rc::clone(&alive);
        gtk::prelude::WidgetExt::connect_destroy(&webview, move |_| destroyed.set(false));
        Ok(View {
            webview: view,
            terminated: Some(terminated),
            alive,
        })
    }

    fn view(&self, tab: TabId) -> Result<&WebView, PageEngineError> {
        self.views
            .get(&tab)
            .map(|v| &v.webview)
            .ok_or(PageEngineError::UnknownView(tab))
    }
}

impl<W: HasWindowHandle> PageEngine for WryPageEngine<W> {
    fn create_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        if self.views.contains_key(&tab) {
            return Err(PageEngineError::ViewAlreadyExists(tab));
        }
        let view = self.build_view(tab)?;
        self.views.insert(tab, view);
        Ok(())
    }

    fn load(&mut self, tab: TabId, url: &WebUrl) -> Result<(), PageEngineError> {
        self.view(tab)?
            .load_url(url.as_str())
            .map_err(|e| engine_error(&e))
    }

    fn history(&mut self, tab: TabId, step: HistoryStep) -> Result<(), PageEngineError> {
        let view = self.view(tab)?;
        match step {
            HistoryStep::Back => view.go_back(),
            HistoryStep::Forward => view.go_forward(),
        }
        .map_err(|e| engine_error(&e))
    }

    fn reload(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.view(tab)?.reload().map_err(|e| engine_error(&e))
    }

    fn close_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        // Retirée de la table avant le drop : `Drop` détruit la vue de façon synchrone (ADR-0005 §5).
        self.views
            .remove(&tab)
            .map(drop)
            .ok_or(PageEngineError::UnknownView(tab))
    }

    fn show_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.view(tab)?
            .set_visible(true)
            .map_err(|e| engine_error(&e))
    }

    fn hide_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.view(tab)?
            .set_visible(false)
            .map_err(|e| engine_error(&e))
    }

    fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError> {
        if !area_changed(self.area, area) {
            return Ok(());
        }
        let rect = bounds(Some(area));
        self.views
            .values()
            .try_for_each(|v| v.webview.set_bounds(rect))
            .map_err(|e| engine_error(&e))?;
        // Mémorisée après succès.
        self.area = Some(area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_error_carries_display_only() {
        let reason = wry::Error::MessageSender.to_string();
        assert_eq!(
            engine_error(&wry::Error::MessageSender),
            PageEngineError::Engine { reason }
        );
    }

    #[test]
    fn views_are_private() {
        assert_eq!(
            ViewConfig::SECURE,
            ViewConfig {
                incognito: true,
                devtools: false,
                downloads: false
            }
        );
    }

    #[test]
    fn page_area_converts_to_rect() {
        let rect = bounds(Some(PageArea::new(300, 0, 724, 768).unwrap()));
        assert_eq!(rect.position, PhysicalPosition::new(300_u32, 0_u32).into());
        assert_eq!(rect.size, PhysicalSize::new(724_u32, 768_u32).into());
    }

    #[test]
    fn same_area_is_not_applied_twice() {
        let a = PageArea::new(300, 0, 724, 768).unwrap();
        assert!(area_changed(None, a));
        assert!(!area_changed(Some(a), a));
        assert!(area_changed(
            Some(a),
            PageArea::new(300, 0, 500, 768).unwrap()
        ));
    }
}
