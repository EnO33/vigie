//! `WryPageEngine` : une vue wry par onglet, événements remontés au puits (ADR-0005 §2, §3, §5).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gtk::glib::prelude::ObjectExt;
use vigie_app::ports::{
    HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind,
};
use vigie_domain::{TabId, WebUrl};
use webkit2gtk::glib::SignalHandlerId;
use webkit2gtk::{LoadEvent, SettingsExt, WebViewExt};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect, WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

use crate::environment::X11Environment;
use crate::policy;
use crate::view_host::ViewHost;

type Sink = Rc<dyn Fn(PageEvent)>;

/// Taille des vues tant que le shell n'a pas appelé `set_page_area`.
const DEFAULT_SIZE: LogicalSize<u32> = LogicalSize::new(1024, 768);

/// Moteur de pages basé sur wry, parent fourni par le shell.
pub struct WryPageEngine {
    views: BTreeMap<TabId, View>,
    host: ViewHost,
    sink: Sink,
    /// Zone courante ; `None` avant le premier `set_page_area`.
    area: Option<PageArea>,
    /// Called on each button press in a page view; set before the first view is built.
    on_click: Option<Rc<dyn Fn()>>,
}

/// Ce qui fait avancer le suivi d'URL d'une vue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UrlSignal {
    Committed,
    /// `LoadEvent::Started`.
    Started,
    /// Host `load()` / `history()`, signalled before the wry call.
    HostNavigation,
    /// Notification `uri` ; `loading` est `is_loading()` lu dans le rappel.
    UriNotify {
        loading: bool,
    },
    /// Notification `is-loading` passée à faux.
    LoadingStopped,
}

/// What the tracker tells the caller to emit.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UrlChange {
    /// `UrlChanged`.
    Changed(WebUrl),
    /// `UrlCleared`: the main frame committed a document that has no web address.
    Cleared,
}

/// Decides when a URI becomes `UrlChanged` (#126, #137). A `uri` notification while loading
/// (`is_loading()` true) is unvalidated and stays hidden, except a same-origin change of a
/// validated document (a page `pushState`).
#[derive(Debug, Default)]
struct UrlTracker {
    last: Option<WebUrl>,
    /// The current document is committed and no navigation has started since (#137).
    validated: bool,
}

impl UrlTracker {
    /// `uri` is `None` when the URI is not a `WebUrl`. A main-frame commit of such a document is
    /// `Cleared`; any other signal emits nothing and keeps `last`.
    fn observe(&mut self, signal: UrlSignal, uri: Option<WebUrl>) -> Option<UrlChange> {
        match signal {
            UrlSignal::Started | UrlSignal::HostNavigation => {
                self.validated = false;
                return None;
            }
            UrlSignal::Committed if uri.is_none() => {
                self.last = None;
                self.validated = false;
                return Some(UrlChange::Cleared);
            }
            // A non-web URI cannot validate the stale origin.
            UrlSignal::Committed | UrlSignal::LoadingStopped => {
                self.validated = self.validated || uri.is_some();
            }
            UrlSignal::UriNotify { loading: true } => {
                // Busy: only a same-origin change of a validated document (a page `pushState`) shows.
                let same_origin =
                    matches!((&self.last, &uri), (Some(l), Some(u)) if l.same_origin(u));
                if !(self.validated && same_origin) {
                    return None;
                }
            }
            UrlSignal::UriNotify { loading: false } => {}
        }
        let uri = uri?;
        // A main-frame commit repeats the current address (reload, same-address navigation):
        // it is a visit. Same-document paths stay deduplicated.
        if signal != UrlSignal::Committed && self.last.as_ref() == Some(&uri) {
            return None;
        }
        self.last = Some(uri.clone());
        Some(UrlChange::Changed(uri))
    }
}

/// Tracker signal of a `WebKit` load event, if it has one.
fn load_signal(e: LoadEvent) -> Option<UrlSignal> {
    // `LoadEvent` is `#[non_exhaustive]` and `wildcard_enum_match_arm` is denied.
    if e == LoadEvent::Started {
        Some(UrlSignal::Started)
    } else if e == LoadEvent::Committed {
        Some(UrlSignal::Committed)
    } else {
        None
    }
}

/// Une vue et son signal `web-process-terminated`, déconnecté avant la destruction de la vue.
struct View {
    webview: WebView,
    terminated: Option<SignalHandlerId>,
    /// Faux dès que la vue est détruite (par exemple `window.close()` côté wry) : ses handlers
    /// ont alors disparu et un `disconnect` déclencherait un GLib-CRITICAL.
    alive: Rc<Cell<bool>>,
    /// Set by the host before it drops the view, so the `destroy` handler stays silent.
    host_closing: Rc<Cell<bool>>,
    tracker: Rc<RefCell<UrlTracker>>,
}

impl Drop for View {
    fn drop(&mut self) {
        self.host_closing.set(true);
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

/// wry bounds of an area, in logical pixels; the default size while no area is set.
pub(crate) fn bounds(area: Option<PageArea>) -> Rect {
    let (x, y, size) = area.map_or((0, 0, DEFAULT_SIZE), |a| {
        (a.x(), a.y(), LogicalSize::new(a.width(), a.height()))
    });
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: size.into(),
    }
}

/// Vrai si la zone diffère de celle déjà appliquée.
pub(crate) fn area_changed(current: Option<PageArea>, new: PageArea) -> bool {
    current != Some(new)
}

impl WryPageEngine {
    /// Le jeton [`X11Environment`] prouve que GTK est initialisé sur X11.
    pub fn new(_env: X11Environment, host: ViewHost, sink: Sink) -> Self {
        Self {
            views: BTreeMap::new(),
            host,
            sink,
            area: None,
            on_click: None,
        }
    }

    /// Calls `sink` on each button press in a page view of the views built afterwards. The press
    /// goes on to the page unchanged.
    pub fn on_page_click(&mut self, sink: impl Fn() + 'static) {
        self.on_click = Some(Rc::new(sink));
    }

    fn build_view(&self, tab: TabId) -> Result<View, PageEngineError> {
        let new_window_sink = Rc::clone(&self.sink);
        let view = WebViewBuilder::new()
            // wry grabs focus by default; the new view must not take it from the focused one.
            .with_focused(false)
            .with_incognito(ViewConfig::SECURE.incognito)
            .with_devtools(ViewConfig::SECURE.devtools)
            .with_download_started_handler(|_, _| ViewConfig::SECURE.downloads)
            .with_navigation_handler(|u| policy::navigation_allowed(&u))
            .with_new_window_req_handler(move |url, _| {
                let (response, kind) = policy::new_window(&url);
                new_window_sink(PageEvent { tab, kind });
                response
            })
            .build_gtk(self.host.layout())
            .map_err(|e| engine_error(&e))?;
        // wry leaves the bounds of a `Layout` child to the adapter (ADR-0011, amendment 1).
        self.host.place(&view, bounds(self.area));
        // Hide afterwards: `with_visible(false)` left a black rectangle (#97).
        view.set_visible(false).map_err(|e| engine_error(&e))?;
        let webview = view.webview();
        // Réglages posés avant tout `load_url` ; sans eux, la vue est jetée.
        let settings = webview.settings().ok_or_else(|| PageEngineError::Engine {
            reason: "réglages de la vue indisponibles".to_owned(),
        })?;
        settings.set_enable_dns_prefetching(false);
        settings.set_enable_hyperlink_auditing(false);
        // A page must not take over the window (#1050, VISION principle 2): the page sees no Fullscreen API.
        settings.set_enable_fullscreen(false);
        if let Some(click) = &self.on_click {
            let click = Rc::clone(click);
            gtk::prelude::WidgetExt::connect_button_press_event(&webview, move |_, _| {
                click();
                gtk::glib::Propagation::Proceed
            });
        }
        let tracker = Rc::new(RefCell::new(UrlTracker::default()));
        let emit =
            move |sink: &Sink, state: &RefCell<UrlTracker>, signal, wv: &webkit2gtk::WebView| {
                let uri = wv.uri().and_then(|u| policy::page_url(&u));
                let kind = match state.borrow_mut().observe(signal, uri) {
                    Some(UrlChange::Changed(url)) => PageEventKind::UrlChanged(url),
                    Some(UrlChange::Cleared) => PageEventKind::UrlCleared,
                    None => return,
                };
                sink(PageEvent { tab, kind });
            };
        let load_sink = Rc::clone(&self.sink);
        let load_tracker = Rc::clone(&tracker);
        let view_tracker = Rc::clone(&tracker);
        webview.connect_load_changed(move |wv, e| {
            // Le suivi précède l'événement de chargement : `UrlChanged` avant `LoadFinished`.
            match load_signal(e) {
                Some(UrlSignal::Committed) => {
                    emit(&load_sink, &load_tracker, UrlSignal::Committed, wv);
                }
                Some(signal) => {
                    load_tracker.borrow_mut().observe(signal, None);
                }
                None => {}
            }
            if let Some(kind) = policy::load_event(e) {
                load_sink(PageEvent { tab, kind });
            }
        });
        let notify_sink = Rc::clone(&self.sink);
        let notify_tracker = Rc::clone(&tracker);
        webview.connect_uri_notify(move |wv| {
            let signal = UrlSignal::UriNotify {
                loading: wv.is_loading(),
            };
            emit(&notify_sink, &notify_tracker, signal, wv);
        });
        let stop_sink = Rc::clone(&self.sink);
        webview.connect_is_loading_notify(move |wv| {
            if !wv.is_loading() {
                emit(&stop_sink, &tracker, UrlSignal::LoadingStopped, wv);
            }
        });
        let title_sink = Rc::clone(&self.sink);
        webview.connect_title_notify(move |wv| {
            title_sink(PageEvent {
                tab,
                kind: policy::title_event(wv.title().as_deref()),
            });
        });
        // La raison (`WebProcessTerminationReason`) n'est pas remontée : tout se traite par un reload.
        let lost_sink = Rc::clone(&self.sink);
        let terminated = webview.connect_web_process_terminated(move |_, _| {
            lost_sink(PageEvent {
                tab,
                kind: PageEventKind::RendererLost,
            });
        });
        let (alive, host_closing) = self.watch_destroy(&webview, tab);
        Ok(View {
            webview: view,
            terminated: Some(terminated),
            alive,
            host_closing,
            tracker: view_tracker,
        })
    }

    /// Hooks `destroy`: a page-initiated close is reported once; a host close stays silent.
    fn watch_destroy(
        &self,
        webview: &webkit2gtk::WebView,
        tab: TabId,
    ) -> (Rc<Cell<bool>>, Rc<Cell<bool>>) {
        let alive = Rc::new(Cell::new(true));
        let host_closing = Rc::new(Cell::new(false));
        let destroyed = Rc::clone(&alive);
        let closing = Rc::clone(&host_closing);
        let sink = Rc::clone(&self.sink);
        // Never touches `views`: the host drops a view while it holds the table (ADR-0005 §5).
        gtk::prelude::WidgetExt::connect_destroy(webview, move |_| {
            destroyed.set(false);
            if !closing.get() {
                sink(PageEvent {
                    tab,
                    kind: PageEventKind::ViewClosed,
                });
            }
        });
        (alive, host_closing)
    }

    /// The live views: drops first those their pages closed (`window.close()`). A destroyed view
    /// has no handler left to disconnect. The one way to reach `views` from the engine methods.
    fn live_views(&mut self) -> &mut BTreeMap<TabId, View> {
        self.views.retain(|_, v| v.alive.get());
        &mut self.views
    }

    /// Marks the view's document unvalidated; must precede the wry call (the `uri` notification fires during it).
    fn host_navigation(&mut self, tab: TabId) -> Result<&WebView, PageEngineError> {
        let v = self
            .live_views()
            .get(&tab)
            .ok_or(PageEngineError::UnknownView(tab))?;
        v.tracker
            .borrow_mut()
            .observe(UrlSignal::HostNavigation, None);
        Ok(&v.webview)
    }

    /// Gives the keyboard focus to the page view of `tab` (the AI panel closed).
    ///
    /// # Errors
    ///
    /// [`PageEngineError`] if the view does not exist or wry refuses the focus.
    pub fn focus_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        self.view(tab)?.focus().map_err(|e| engine_error(&e))
    }

    fn view(&mut self, tab: TabId) -> Result<&WebView, PageEngineError> {
        self.live_views()
            .get(&tab)
            .map(|v| &v.webview)
            .ok_or(PageEngineError::UnknownView(tab))
    }
}

impl PageEngine for WryPageEngine {
    fn create_view(&mut self, tab: TabId) -> Result<(), PageEngineError> {
        if self.live_views().contains_key(&tab) {
            return Err(PageEngineError::ViewAlreadyExists(tab));
        }
        let view = self.build_view(tab)?;
        self.live_views().insert(tab, view);
        Ok(())
    }

    fn load(&mut self, tab: TabId, url: &WebUrl) -> Result<(), PageEngineError> {
        self.host_navigation(tab)?
            .load_url(url.as_str())
            .map_err(|e| engine_error(&e))
    }

    fn history(&mut self, tab: TabId, step: HistoryStep) -> Result<(), PageEngineError> {
        // wry's `go_back`/`go_forward` return `Ok` even with no entry (wry 0.58.2, webkitgtk/mod.rs),
        // so ask first; before `host_navigation`, which marks the document unvalidated.
        let probe = self.view(tab)?;
        let has_entry = match step {
            HistoryStep::Back => probe.can_go_back(),
            HistoryStep::Forward => probe.can_go_forward(),
        }
        .map_err(|e| engine_error(&e))?;
        if !has_entry {
            return Err(PageEngineError::NoHistoryEntry(tab, step));
        }
        let view = self.host_navigation(tab)?;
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
        self.live_views()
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
        let host = self.host.clone();
        for v in self.live_views().values() {
            host.place(&v.webview, rect);
        }
        // Stored once placed.
        self.area = Some(area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> WebUrl {
        WebUrl::parse(s).unwrap()
    }

    fn changed(s: &str) -> UrlChange {
        UrlChange::Changed(url(s))
    }

    fn tracker_at(s: &str) -> UrlTracker {
        let mut t = UrlTracker::default();
        assert_eq!(
            t.observe(UrlSignal::Committed, Some(url(s))),
            Some(changed(s))
        );
        t
    }

    #[test]
    fn push_state_while_busy_after_commit_is_emitted() {
        let mut t = tracker_at("http://a.test/spa");
        assert_eq!(
            t.observe(BUSY, Some(url("http://a.test/route2"))),
            Some(changed("http://a.test/route2"))
        );
    }

    #[test]
    fn busy_notification_after_started_or_host_navigation_is_ignored() {
        for sig in [UrlSignal::Started, UrlSignal::HostNavigation] {
            let mut t = tracker_at("http://a.test/spa");
            assert_eq!(t.observe(sig, None), None);
            assert_eq!(t.observe(BUSY, Some(url("http://a.test/x"))), None);
            assert_eq!(
                t.observe(UrlSignal::Committed, Some(url("http://a.test/x"))),
                Some(changed("http://a.test/x"))
            );
        }
    }

    #[test]
    fn busy_cross_origin_notification_while_validated_is_ignored() {
        let mut t = tracker_at("http://a.test/spa");
        assert_eq!(t.observe(BUSY, Some(url("http://b.test/"))), None);
        assert_eq!(t.observe(BUSY, Some(url("https://a.test/"))), None);
    }

    #[test]
    fn loading_stopped_validates_again() {
        let mut t = tracker_at("http://a.test/spa");
        t.observe(UrlSignal::HostNavigation, None);
        t.observe(UrlSignal::LoadingStopped, Some(url("http://a.test/spa")));
        assert_eq!(
            t.observe(BUSY, Some(url("http://a.test/r"))),
            Some(changed("http://a.test/r"))
        );
    }

    const IDLE: UrlSignal = UrlSignal::UriNotify { loading: false };
    const BUSY: UrlSignal = UrlSignal::UriNotify { loading: true };

    #[test]
    fn same_document_change_is_emitted_once() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(
            t.observe(IDLE, Some(url("http://a.test/b"))),
            Some(changed("http://a.test/b"))
        );
        assert_eq!(t.observe(IDLE, Some(url("http://a.test/b"))), None);
        assert_eq!(
            t.observe(IDLE, Some(url("http://a.test/b#x"))),
            Some(changed("http://a.test/b#x"))
        );
        assert_eq!(
            t.observe(IDLE, Some(url("http://a.test/b"))),
            Some(changed("http://a.test/b"))
        );
    }

    #[test]
    fn notification_while_loading_is_ignored_then_committed_emits_once() {
        let mut t = tracker_at("http://a.test/");
        t.observe(UrlSignal::HostNavigation, None);
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/slow"))), None);
        assert_eq!(
            t.observe(UrlSignal::Committed, Some(url("http://a.test/slow"))),
            Some(changed("http://a.test/slow"))
        );
        assert_eq!(
            t.observe(UrlSignal::LoadingStopped, Some(url("http://a.test/slow"))),
            None
        );
    }

    #[test]
    fn commit_of_same_address_is_emitted_again() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(
            t.observe(UrlSignal::Committed, Some(url("http://a.test/"))),
            Some(changed("http://a.test/"))
        );
        assert_eq!(t.observe(IDLE, Some(url("http://a.test/"))), None);
        assert_eq!(
            t.observe(UrlSignal::LoadingStopped, Some(url("http://a.test/"))),
            None
        );
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/"))), None);
    }

    #[test]
    fn reload_sequence_emits_twice() {
        let mut t = UrlTracker::default();
        let a = || Some(url("http://a.test/"));
        let mut n = 0;
        for _ in 0..2 {
            n += usize::from(t.observe(BUSY, a()).is_some());
            n += usize::from(t.observe(UrlSignal::Committed, a()).is_some());
            n += usize::from(t.observe(UrlSignal::LoadingStopped, a()).is_some());
        }
        assert_eq!(n, 2);
    }

    #[test]
    fn spoofed_busy_notification_never_leaks_before_commit() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(t.observe(BUSY, Some(url("http://evil.test/"))), None);
        assert_eq!(
            t.observe(UrlSignal::Committed, Some(url("http://a.test/"))),
            Some(changed("http://a.test/"))
        );
    }

    #[test]
    fn first_load_is_not_shown_before_commit() {
        let mut t = UrlTracker::default();
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/"))), None);
    }

    #[test]
    fn host_same_document_navigation_is_caught_when_loading_stops() {
        let mut t = tracker_at("http://a.test/p");
        t.observe(UrlSignal::HostNavigation, None);
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/p#f"))), None);
        assert_eq!(
            t.observe(UrlSignal::LoadingStopped, Some(url("http://a.test/p#f"))),
            Some(changed("http://a.test/p#f"))
        );
    }

    #[test]
    fn aborted_load_is_caught_when_loading_stops() {
        let mut t = tracker_at("http://a.test/");
        t.observe(UrlSignal::HostNavigation, None);
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/c"))), None);
        assert_eq!(
            t.observe(UrlSignal::LoadingStopped, Some(url("http://a.test/c"))),
            Some(changed("http://a.test/c"))
        );
    }

    #[test]
    fn non_web_url_is_ignored_while_idle_and_cleared_on_commit() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(t.observe(IDLE, None), None);
        assert_eq!(t.observe(IDLE, Some(url("http://a.test/"))), None);
        assert_eq!(
            t.observe(UrlSignal::Committed, None),
            Some(UrlChange::Cleared)
        );
    }

    #[test]
    fn non_web_loading_stopped_does_not_validate_the_stale_origin() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(t.observe(UrlSignal::HostNavigation, None), None);
        assert_eq!(t.observe(UrlSignal::LoadingStopped, None), None);
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/x"))), None);
    }

    #[test]
    fn busy_notification_directly_after_a_clear_is_ignored() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(
            t.observe(UrlSignal::Committed, None),
            Some(UrlChange::Cleared)
        );
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/"))), None);
    }

    #[test]
    fn clear_resets_validation_and_the_previous_address_is_emitted_again() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(
            t.observe(UrlSignal::Committed, None),
            Some(UrlChange::Cleared)
        );
        assert_eq!(t.observe(IDLE, None), None);
        assert_eq!(
            t.observe(IDLE, Some(url("http://a.test/"))),
            Some(changed("http://a.test/"))
        );
        assert_eq!(t.observe(BUSY, Some(url("http://a.test/x"))), None);
    }

    #[test]
    fn loading_stopped_keeps_a_validated_document_validated() {
        for uri in [None, Some(url("http://a.test/"))] {
            let mut t = tracker_at("http://a.test/");
            assert_eq!(t.observe(UrlSignal::LoadingStopped, uri), None);
            assert_eq!(
                t.observe(BUSY, Some(url("http://a.test/r"))),
                Some(changed("http://a.test/r"))
            );
        }
    }

    #[test]
    fn non_web_commit_clears_even_when_not_validated() {
        let mut t = tracker_at("http://a.test/");
        assert_eq!(t.observe(UrlSignal::Started, None), None);
        assert_eq!(
            t.observe(UrlSignal::Committed, None),
            Some(UrlChange::Cleared)
        );
    }

    #[test]
    fn load_events_map_to_tracker_signals() {
        assert_eq!(load_signal(LoadEvent::Started), Some(UrlSignal::Started));
        assert_eq!(
            load_signal(LoadEvent::Committed),
            Some(UrlSignal::Committed)
        );
        assert_eq!(load_signal(LoadEvent::Redirected), None);
        assert_eq!(load_signal(LoadEvent::Finished), None);
    }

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
        assert_eq!(rect.position, LogicalPosition::new(300_u32, 0_u32).into());
        assert_eq!(rect.size, LogicalSize::new(724_u32, 768_u32).into());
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
