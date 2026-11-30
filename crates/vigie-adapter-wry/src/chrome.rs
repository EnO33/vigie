//! `WryChrome` : la vue d'interface embarquée (ADR-0006 §3, §4, §5).
//!
//! **Seule exception** à « aucun `with_ipc_handler` » : `engine.rs` (vues de page) n'en pose
//! jamais, car le handler et `window.ipc` n'existent que sur la vue qui en a un (G2). Tout
//! message reçu ici est hostile jusqu'à `ui_protocol::decode`, et son contenu n'est jamais
//! journalisé.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use vigie_app::ports::PageArea;
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::UiCommand;
use wry::raw_window_handle::HasWindowHandle;
use wry::{NewWindowResponse, WebView, WebViewBuilder};

use crate::engine::bounds;
use crate::environment::X11Environment;
use crate::ui_protocol::{UiMessageError, decode, encode_render};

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
struct InitialLoadOnly(AtomicBool);

impl InitialLoadOnly {
    fn admit(&self) -> bool {
        !self.0.swap(true, Ordering::SeqCst)
    }
}

/// Vue d'interface wry, enfant de la fenêtre fournie par le shell.
pub struct WryChrome<W: HasWindowHandle> {
    // La vue se droppe avant sa fenêtre parente.
    view: WebView,
    _window: W,
}

impl<W: HasWindowHandle> WryChrome<W> {
    /// Construit la vue dans `area`. Le jeton [`X11Environment`] (copie de celui du moteur)
    /// prouve que GTK est initialisé sur X11.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] si wry échoue.
    pub fn new(
        _env: X11Environment,
        window: W,
        area: PageArea,
        sink: Sink,
    ) -> Result<Self, ChromeError> {
        let first_load = InitialLoadOnly::default();
        let view = WebViewBuilder::new()
            .with_html(CHROME_HTML)
            .with_incognito(true)
            .with_devtools(false)
            .with_download_started_handler(|_, _| false)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_navigation_handler(move |_| first_load.admit())
            .with_ipc_handler(move |request| sink(decode(request.body())))
            .with_bounds(bounds(Some(area)))
            .build_as_child(&window)
            .map_err(|e| build_error(&e))?;
        // `with_bounds` seul laisse une allocation fausse sous la taille naturelle de GTK (#97).
        view.set_bounds(bounds(Some(area)))
            .map_err(|e| build_error(&e))?;
        Ok(Self {
            view,
            _window: window,
        })
    }

    /// Affiche les onglets (texte seul : ADR-0006 §3).
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] ou [`ChromeError::Script`].
    pub fn render(&self, rows: &[TabRow]) -> Result<(), ChromeError> {
        let script = encode_render(rows)?;
        self.view
            .evaluate_script(&script)
            .map_err(|e| ChromeError::Script {
                reason: e.to_string(),
            })
    }

    /// Évalue `js` dans l'interface et transmet le résultat (JSON) à `callback` ; sert aux
    /// scénarios X11, qui lisent le DOM et simulent des clics.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Script`] si wry échoue.
    pub fn evaluate_with_callback(
        &self,
        js: &str,
        callback: impl Fn(String) + Send + 'static,
    ) -> Result<(), ChromeError> {
        self.view
            .evaluate_script_with_callback(js, callback)
            .map_err(|e| ChromeError::Script {
                reason: e.to_string(),
            })
    }

    /// Place la vue d'interface.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] si wry échoue.
    pub fn set_area(&self, area: PageArea) -> Result<(), ChromeError> {
        self.view
            .set_bounds(bounds(Some(area)))
            .map_err(|e| build_error(&e))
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
    fn only_initial_load_is_admitted() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit());
        assert!(!gate.admit());
        assert!(!gate.admit());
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
