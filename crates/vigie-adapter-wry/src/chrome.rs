//! `WryChrome` : la vue d'interface embarquée (ADR-0006 §3, §4, §5).
//!
//! **Seule exception** à « aucun `with_ipc_handler` » : `engine.rs` (vues de page) n'en pose
//! jamais, car le handler et `window.ipc` n'existent que sur la vue qui en a un (G2). Tout
//! message reçu ici est hostile jusqu'à `ui_protocol::decode`, et son contenu n'est jamais
//! journalisé.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use vigie_app::address_bar::AddressBar;
use vigie_app::history_view::HistoryView;
use vigie_app::keys_view::KeysView;
use vigie_app::ports::PageArea;
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::UiCommand;
use webkit2gtk::{SettingsExt, WebViewExt};
use wry::{
    NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder, WebViewBuilderExtUnix,
    WebViewExtUnix,
};

use crate::engine::{ViewConfig, bounds};
use crate::environment::X11Environment;
use crate::ui_protocol::{
    InterfaceFocus, UiMessageError, decode, encode_history, encode_keys, encode_render,
};
use crate::view_host::ViewHost;

/// The one place a GTK `is_focus` bool becomes an [`InterfaceFocus`].
fn focus_of(is_focus: bool) -> InterfaceFocus {
    if is_focus {
        InterfaceFocus::Focused
    } else {
        InterfaceFocus::Unfocused
    }
}

type Sink = Rc<dyn Fn(Result<UiCommand, UiMessageError>)>;

/// Le document de l'interface (HTML, CSS, JS) ; sa CSP admet son seul script, par empreinte.
const CHROME_HTML: &str = include_str!("../assets/chrome.html");

/// Échec de la vue d'interface ; les raisons ne contiennent aucune donnée de page.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChromeError {
    /// La vue n'a pas pu être construite ou placée.
    #[error("vue d'interface : {reason}")]
    Build {
        /// Message de wry.
        reason: String,
    },
    /// Le script de rendu n'a pas pu être envoyé.
    #[error("script d'interface : {reason}")]
    Script {
        /// Message de wry.
        reason: String,
    },
    /// Le rendu n'a pas pu être encodé.
    #[error(transparent)]
    Encode(#[from] UiMessageError),
}

/// Seul le chargement initial (`about:blank`, ADR-0006 G1) est admis : le premier appel passe.
#[derive(Debug, Default)]
struct InitialLoadOnly(Cell<bool>);

impl InitialLoadOnly {
    fn admit(&self) -> bool {
        !self.0.replace(true)
    }
}

/// Which script a pending slot holds. Slots are flushed in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Render,
    History,
    Keys,
}

/// Scripts requested before the page finished loading: wry drops the callbacks of queued
/// scripts and replays them on `Committed`, before the page script has defined `window.vigie`.
/// So the last script of each kind is kept and sent at `Finished`.
enum State {
    Pending(BTreeMap<Slot, String>),
    Loaded,
}

struct Loading(RefCell<State>);

impl Default for Loading {
    fn default() -> Self {
        Self(RefCell::new(State::Pending(BTreeMap::new())))
    }
}

// Pending scripts embed titles and addresses: show the slots only.
impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &*self.0.borrow() {
            State::Pending(kept) => f
                .debug_struct("Loading")
                .field("loaded", &false)
                .field("pending", &kept.keys().collect::<Vec<_>>())
                .finish(),
            State::Loaded => f.debug_struct("Loading").field("loaded", &true).finish(),
        }
    }
}

impl Loading {
    fn is_loaded(&self) -> bool {
        matches!(*self.0.borrow(), State::Loaded)
    }

    /// `Some(script)` if the page is loaded and `script` can go out; otherwise keeps it.
    fn submit(&self, slot: Slot, script: String) -> Option<String> {
        match &mut *self.0.borrow_mut() {
            State::Pending(kept) => {
                kept.insert(slot, script);
                None
            }
            State::Loaded => Some(script),
        }
    }

    /// Marks the page loaded and returns the kept scripts in slot order. Each one is sent on
    /// its own, so a throwing script cannot hide the next.
    fn finish(&self) -> Vec<String> {
        match self.0.replace(State::Loaded) {
            State::Pending(kept) => kept.into_values().collect(),
            State::Loaded => Vec::new(),
        }
    }
}

/// wry interface view, hosted in the shell's `ViewHost`.
pub struct WryChrome {
    view: Rc<OnceCell<WebView>>,
    loading: Rc<Loading>,
    host: ViewHost,
}

impl WryChrome {
    /// Construit la vue dans `area`. Le jeton [`X11Environment`] (copie de celui du moteur)
    /// prouve que GTK est initialisé sur X11.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] si wry échoue.
    pub fn new(
        _env: X11Environment,
        host: ViewHost,
        area: PageArea,
        sink: Sink,
    ) -> Result<Self, ChromeError> {
        let first_load = InitialLoadOnly::default();
        let loading = Rc::new(Loading::default());
        let view: Rc<OnceCell<WebView>> = Rc::default();
        let (on_load, on_load_view) = (Rc::clone(&loading), Rc::downgrade(&view));
        let webview = WebViewBuilder::new()
            .with_html(CHROME_HTML)
            .with_incognito(ViewConfig::SECURE.incognito)
            .with_devtools(ViewConfig::SECURE.devtools)
            .with_download_started_handler(|_, _| ViewConfig::SECURE.downloads)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_navigation_handler(move |_| first_load.admit())
            .with_on_page_load_handler(move |event, _| {
                if !matches!(event, PageLoadEvent::Finished) {
                    return;
                }
                let Some(webview) = on_load_view.upgrade() else {
                    return;
                };
                for script in on_load.finish() {
                    // First load: the view shows only the bare chrome HTML, no earlier state. A
                    // failure is dropped, nothing retries it: that kind's part stays unrendered
                    // until the next call of the same kind (render, history or keys).
                    webview.get().map(|w| w.evaluate_script(&script));
                }
            })
            .with_ipc_handler(move |request| {
                sink(decode(request.body()));
            })
            .with_bounds(bounds(Some(area)))
            .build_gtk(host.layout())
            .map_err(|e| build_error(&e))?;
        host.place(&webview, bounds(Some(area)));
        // Même réglage que les vues de page (`engine.rs`) : aucune résolution DNS anticipée.
        let settings = webview.webview().settings().ok_or(ChromeError::Build {
            reason: "réglages de la vue indisponibles".to_owned(),
        })?;
        settings.set_enable_dns_prefetching(false);
        view.set(webview).ok();
        Ok(Self {
            view,
            loading,
            host,
        })
    }

    fn view(&self) -> Result<&WebView, ChromeError> {
        self.view.get().ok_or(ChromeError::Build {
            reason: "vue absente".to_owned(),
        })
    }

    /// Affiche les onglets et la barre d'URL (texte seul : ADR-0006 §3). Avant la fin du chargement,
    /// le dernier rendu est gardé et envoyé à ce moment.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] ou [`ChromeError::Script`].
    pub fn render(&self, rows: &[TabRow], bar: &AddressBar) -> Result<(), ChromeError> {
        // A render queued before the page loads keeps the value read now: no draft exists yet.
        let focus = focus_of(gtk::prelude::WidgetExt::is_focus(&self.view()?.webview()));
        self.send(Slot::Render, encode_render(rows, bar, focus)?)
    }

    /// Shows the history panel, or closes it with `None`. Before the page has loaded, the last
    /// panel is kept and sent then, after the last render.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn render_history(&self, view: Option<&HistoryView>) -> Result<(), ChromeError> {
        self.send(Slot::History, encode_history(view)?)
    }

    /// Renders the "AI keys" view, which answers the `opening`-th opening of the view (counted
    /// from 1, like the page does): the page drops it if it has been reopened since. The page ignores it unless the user has opened the view. Before
    /// the page has loaded, the last view is kept and sent then, after the history panel; the
    /// page then drops it, since the view starts closed.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn render_keys(&self, view: &KeysView, opening: u64) -> Result<(), ChromeError> {
        self.send(Slot::Keys, encode_keys(view, opening)?)
    }

    fn send(&self, slot: Slot, script: String) -> Result<(), ChromeError> {
        match self.loading.submit(slot, script) {
            Some(script) => self
                .view()?
                .evaluate_script(&script)
                .map_err(|e| script_error(&e)),
            None => Ok(()),
        }
    }

    /// Évalue `js` dans l'interface et transmet le résultat (JSON) à `callback` ; sert aux
    /// scénarios X11, qui lisent le DOM et simulent des clics, et à eux seuls : le shell n'a
    /// aucune raison de l'appeler. Refusé avant la fin du chargement, car wry jetterait le callback.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Script`] si wry échoue ou si la vue n'est pas chargée.
    pub fn evaluate_with_callback(
        &self,
        js: &str,
        callback: impl Fn(String) + Send + 'static,
    ) -> Result<(), ChromeError> {
        if !self.loading.is_loaded() {
            return Err(ChromeError::Script {
                reason: "vue pas encore chargée".to_owned(),
            });
        }
        self.view()?
            .evaluate_script_with_callback(js, callback)
            .map_err(|e| script_error(&e))
    }

    /// Place la vue d'interface.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] si wry échoue.
    pub fn set_area(&self, area: PageArea) -> Result<(), ChromeError> {
        self.host.place(self.view()?, bounds(Some(area)));
        Ok(())
    }
}

fn script_error(e: &wry::Error) -> ChromeError {
    ChromeError::Script {
        reason: e.to_string(),
    }
}

fn build_error(e: &wry::Error) -> ChromeError {
    ChromeError::Build {
        reason: e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_of_maps_true_to_focused() {
        assert!(matches!(focus_of(true), InterfaceFocus::Focused));
        assert!(matches!(focus_of(false), InterfaceFocus::Unfocused));
    }

    #[test]
    fn loading_debug_shows_slots_not_scripts() {
        let l = Loading::default();
        assert_eq!(
            l.submit(Slot::Render, "witness-title evil.example".into()),
            None
        );
        let out = format!("{l:?}");
        assert!(out.contains("loaded") && out.contains("Render"));
        assert!(!out.contains("witness") && !out.contains("evil.example"));
    }

    /// Les constructions de DOM interdites par ADR-0006 §3 et la story #94.
    const FORBIDDEN: [&str; 8] = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
        "new Function",
        "<iframe",
        "setAttribute(\"on",
    ];

    #[test]
    fn asset_has_no_dangerous_dom_api() {
        for word in FORBIDDEN {
            assert!(!CHROME_HTML.contains(word), "{word}");
        }
    }

    #[test]
    fn asset_has_no_external_resource() {
        for word in ["http://", "https://", " src=", "<link", "@import", "url("] {
            assert!(!CHROME_HTML.contains(word), "{word}");
        }
    }

    #[test]
    fn asset_csp_is_closed() {
        assert!(CHROME_HTML.contains("default-src 'none'"));
        assert!(CHROME_HTML.contains("script-src 'sha256-"));
        assert!(!CHROME_HTML.contains("unsafe-eval"));
        assert_eq!(CHROME_HTML.matches("<script").count(), 1);
    }

    #[test]
    fn csp_hash_matches_script() {
        use base64::Engine as _;
        use sha2::{Digest, Sha256};
        let open = "<script data-vigie>";
        let start = CHROME_HTML.find(open).map(|i| i + open.len());
        let end = CHROME_HTML.find("</script>");
        let script = start
            .zip(end)
            .and_then(|(s, e)| CHROME_HTML.get(s..e))
            .unwrap_or_default();
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script));
        assert!(
            CHROME_HTML.contains(&format!("script-src 'sha256-{digest}'")),
            "empreinte attendue : {digest}"
        );
    }

    #[test]
    fn only_initial_load_is_admitted() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit());
        assert!(!gate.admit());
        assert!(!gate.admit());
    }

    #[test]
    fn render_before_load_is_kept_until_finished() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Render, "a;".into()), None);
        assert_eq!(l.submit(Slot::Render, "b;".into()), None);
        assert_eq!(l.finish(), ["b;"]);
        assert_eq!(l.finish(), Vec::<String>::new());
        assert_eq!(l.submit(Slot::Render, "c;".into()), Some("c;".to_owned()));
    }

    #[test]
    fn history_does_not_replace_render_before_load() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::History, "h1;".into()), None);
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        assert_eq!(l.submit(Slot::History, "h2;".into()), None);
        assert_eq!(l.finish(), ["r;", "h2;"]);
    }

    #[test]
    fn keys_follow_history_before_load() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Keys, "k;".into()), None);
        assert_eq!(l.submit(Slot::History, "h;".into()), None);
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        assert_eq!(l.finish(), ["r;", "h;", "k;"]);
    }

    #[test]
    fn chrome_error_hides_nothing_but_wry_message() {
        let e = build_error(&wry::Error::MessageSender);
        assert_eq!(
            e,
            ChromeError::Build {
                reason: wry::Error::MessageSender.to_string()
            }
        );
    }
}
