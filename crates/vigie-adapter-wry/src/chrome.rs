//! `WryChrome` : la vue d'interface embarquée (ADR-0006 §3, §4, §5).
//!
//! **Seule exception** à « aucun `with_ipc_handler` » : `engine.rs` (vues de page) n'en pose
//! jamais, car le handler et `window.ipc` n'existent que sur la vue qui en a un (G2). Tout
//! message reçu ici est hostile jusqu'à `ui_protocol::decode`, et son contenu n'est jamais
//! journalisé.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use vigie_app::address_bar::AddressBar;
use vigie_app::ai_panel::AiPanelView;
use vigie_app::appearance::{Accent, AppearanceView, Density, Theme};
use vigie_app::design::{FontWeight, TOKENS};
use vigie_app::history_view::HistoryView;
use vigie_app::keys_view::KeysView;
use vigie_app::ports::PageArea;
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::UiCommand;
use webkit2gtk::{LoadEvent, SettingsExt, WebProcessTerminationReason, WebViewExt};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtUnix, WebViewExtUnix};

use crate::engine::{ViewConfig, area_changed, bounds};
use crate::environment::X11Environment;
use crate::replay::on_replay;
use crate::shortcut::{Chord, on_chord, on_panel_toggle};
use crate::tokens_css;
use crate::ui_protocol::{
    InterfaceFocus, UiMessageError, decode, encode_ai, encode_ai_append, encode_appearance,
    encode_appearance_view, encode_history, encode_keys, encode_render,
};
use crate::view_host::ViewHost;

/// Whether `keyval` is a modifier keysym: `Shift_L` to `Hyper_R`, `ISO_Level3_Shift` or `Mode_switch`.
fn is_modifier_keyval(keyval: u32) -> bool {
    // ISO latch/lock/shift/group keysyms, Mode_switch and Num_Lock, Shift_L to Hyper_R.
    matches!(keyval, 0xFE01..=0xFE13 | 0xFF7E..=0xFF7F | 0xFFE1..=0xFFEE)
}

/// The one place a GTK `is_focus` bool becomes an [`InterfaceFocus`].
fn focus_of(is_focus: bool) -> InterfaceFocus {
    if is_focus {
        InterfaceFocus::Focused
    } else {
        InterfaceFocus::Unfocused
    }
}

type Sink = Rc<dyn Fn(Result<UiCommand, UiMessageError>)>;

/// Called when the interface's web process died; the shell then asks for [`WryChrome::reload`].
pub type OnLost = Rc<dyn Fn()>;

/// Le document de l'interface (HTML, CSS, JS) ; sa CSP admet son seul script, par empreinte.
pub(crate) const CHROME_HTML: &str = include_str!("../assets/chrome.html");

/// The bundled Inter faces (Latin subset, WOFF2), provenance in `assets/fonts/PROVENANCE.md`.
const FONT_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.subset.woff2");
const FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.subset.woff2");

/// One `@font-face` rule of the private family, the font inlined as a `data:` URL.
fn font_face(weight: FontWeight, bytes: &[u8]) -> String {
    let data = BASE64.encode(bytes);
    format!(
        "@font-face{{font-family:\"Vigie Inter\";font-weight:{weight};src:url(data:font/woff2;base64,{data}) format(\"woff2\");}}"
    )
}

/// [`CHROME_HTML`] with the token marker replaced by the font faces and the `:root` block.
fn compose(regular: &[u8], bold: &[u8]) -> String {
    let css = format!(
        "{}{}{}{}{}",
        font_face(TOKENS.font_weight_regular, regular),
        font_face(TOKENS.font_weight_bold, bold),
        tokens_css::root_block(&TOKENS),
        tokens_css::class_blocks(),
        tokens_css::density_blocks()
    );
    CHROME_HTML.replacen(tokens_css::MARKER, &css, 1)
}

/// The composed interface document with `<html>` carrying the classes of `theme`, `accent` and `density`,
/// so the first paint already has them. The composition is built once.
fn chrome_document(theme: Theme, accent: Accent, density: Density) -> String {
    static DOCUMENT: LazyLock<String> = LazyLock::new(|| compose(FONT_REGULAR, FONT_BOLD));
    DOCUMENT.replacen(
        HTML_OPEN,
        &format!(
            "<html lang=\"fr\" class=\"theme-{} accent-{} density-{}\">",
            theme.name(),
            accent.name(),
            density.name()
        ),
        1,
    )
}

/// The `<html>` tag of the asset, which [`chrome_document`] gives its classes.
const HTML_OPEN: &str = "<html lang=\"fr\">";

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
    /// The keyboard focus could not be given to the view.
    #[error("interface view focus: {reason}")]
    Focus {
        /// wry message.
        reason: String,
    },
    /// The interface document is not loaded: the view cannot be shown.
    #[error("interface view not loaded")]
    NotLoaded,
    /// The interface view is not a child of the host layout.
    #[error("interface view is not a child of the host layout")]
    Detached,
    /// Le rendu n'a pas pu être encodé.
    #[error(transparent)]
    Encode(#[from] UiMessageError),
}

/// URI the engine reports for the interface document (ADR-0006 G1, verified on wry 0.58.2).
const CHROME_URI: &str = crate::policy::BLANK_URI;

/// Admits a navigation only if an admission is outstanding and the URI is exactly
/// [`CHROME_URI`]. One admission per `load_html`; every call consumes one, whatever the URI
/// (ADR-0006 §4 amendment).
#[derive(Debug)]
struct InitialLoadOnly(Cell<u8>);

impl Default for InitialLoadOnly {
    /// The initial `with_html` load.
    fn default() -> Self {
        Self(Cell::new(1))
    }
}

impl InitialLoadOnly {
    fn admit(&self, uri: &str) -> bool {
        let left = self.0.get();
        self.0.set(left.saturating_sub(1));
        left > 0 && uri == CHROME_URI
    }

    /// Runs `load` (a `load_html` call) with one more admission, and takes it back if `load`
    /// fails: no load is pending then, so a page's `about:blank` must stay refused (#697).
    /// Sound whether or not `WebKit` decides policy synchronously inside `load`.
    fn rearm_for<T, E>(&self, load: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.rearm();
        let result = load();
        if result.is_err() {
            self.0.set(self.0.get().saturating_sub(1));
        }
        result
    }

    /// One more admission per `load_html` (the reload of the interface document): two loads
    /// issued before the first `decide-policy` each need one (#692).
    fn rearm(&self) {
        self.0.set(self.0.get().saturating_add(1));
    }
}

/// Which script a pending slot holds. Slots are flushed in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Appearance,
    Render,
    History,
    Keys,
    AppearanceView,
    Ai,
}

/// Scripts requested before the page finished loading: wry drops the callbacks of queued
/// scripts and replays them on `Committed`, before the page script has defined `window.vigie`.
/// So the last script of each kind is kept and sent at `Finished`.
///
/// `Finished` only counts after a `Started` seen since the last reset: `WebKit` may emit a stray
/// `Finished` for a load that `load_html` cancelled (not verified), which must not mark the new
/// load `Loaded` (ADR-0012).
enum State {
    Pending {
        kept: BTreeMap<Slot, String>,
        started: bool,
        /// The shell replayed an open panel onto the page being loaded: every later AI script
        /// of this load is part of that replay and must not move the focus. It lives here so
        /// it is reset when the load is lost or finishes.
        replayed_open: bool,
    },
    Loaded,
}

impl State {
    fn pending() -> Self {
        Self::Pending {
            kept: BTreeMap::new(),
            started: false,
            replayed_open: false,
        }
    }
}

struct Loading {
    state: RefCell<State>,
}

impl Default for Loading {
    fn default() -> Self {
        Self {
            state: RefCell::new(State::pending()),
        }
    }
}

// Pending scripts embed titles and addresses: show the slots only.
impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &*self.state.borrow() {
            State::Pending { kept, .. } => f
                .debug_struct("Loading")
                .field("loaded", &false)
                .field("pending", &kept.keys().collect::<Vec<_>>())
                .finish_non_exhaustive(),
            State::Loaded => f
                .debug_struct("Loading")
                .field("loaded", &true)
                .finish_non_exhaustive(),
        }
    }
}

impl Loading {
    fn is_loaded(&self) -> bool {
        matches!(*self.state.borrow(), State::Loaded)
    }

    /// `Some(script)` if the page is loaded and `script` can go out; otherwise keeps it.
    fn submit(&self, slot: Slot, script: String) -> Option<String> {
        match &mut *self.state.borrow_mut() {
            State::Pending { kept, .. } => {
                kept.insert(slot, script);
                None
            }
            State::Loaded => Some(script),
        }
    }

    /// The page is gone: back to keeping scripts until the next load starts and finishes.
    fn lose(&self) {
        *self.state.borrow_mut() = State::pending();
    }

    /// A new load is requested: a `Loaded` page goes back to keeping scripts; a `Pending` one
    /// keeps what it already holds. Either way, the next `Finished` must follow a new `Started`.
    fn restart(&self) {
        let mut state = self.state.borrow_mut();
        match &mut *state {
            State::Pending { started, .. } => *started = false,
            State::Loaded => *state = State::pending(),
        }
    }

    /// A load started: the next `finish` is the one of this load. No effect on a `Loaded` page.
    fn start(&self) {
        if let State::Pending { started, .. } = &mut *self.state.borrow_mut() {
            *started = true;
        }
    }

    /// Whether an AI script of this load is part of a replay of an open panel. `replay` sets the
    /// mark to `open`; any other script that closes the panel clears it. Never on a loaded page.
    fn ai_rebuilt(&self, open: bool, replay: bool) -> bool {
        match &mut *self.state.borrow_mut() {
            State::Pending { replayed_open, .. } => {
                if replay {
                    *replayed_open = open;
                } else if !open {
                    *replayed_open = false;
                }
                *replayed_open
            }
            State::Loaded => false,
        }
    }

    /// Marks the page loaded and returns the kept scripts in slot order, if a `start` was seen
    /// since the last reset; otherwise nothing changes. Each script is sent on its own, so a
    /// throwing script cannot hide the next.
    fn finish(&self) -> Vec<String> {
        let mut state = self.state.borrow_mut();
        match &mut *state {
            State::Pending {
                kept,
                started: true,
                ..
            } => {
                let kept = std::mem::take(kept);
                *state = State::Loaded;
                kept.into_values().collect()
            }
            State::Pending { .. } | State::Loaded => Vec::new(),
        }
    }
}

/// The AI panel script. One encoded before the page has loaded is kept and only reaches a fresh
/// page (first load or rebuild). `replay`: the shell redraws the panel after a rebuild; if it is
/// open, that script and every later one of the same load are marked `rebuilt`, so the fresh page
/// does not move the keyboard focus into the panel (#741 AC4). Any other script, a
/// `Ctrl+Shift+A` open during a load included, is not marked and focuses the field (#765).
fn ai_script(
    loading: &Loading,
    view: &AiPanelView<'_>,
    replay: bool,
) -> Result<String, UiMessageError> {
    encode_ai(view, loading.ai_rebuilt(view.open, replay))
}

/// Whether a web-process death must reach `on_lost`. A `TerminatedByApi` that [`WryChrome::restart`]
/// asked for consumes `requested` and is not a loss. Any other reason is reported and leaves the
/// flag set: only Vigie calls the API, so a flag left behind by a signal that never came is
/// accepted rather than cleared on every other death.
fn lost_reported(reason: WebProcessTerminationReason, requested: &Cell<bool>) -> bool {
    !(reason == WebProcessTerminationReason::TerminatedByApi && requested.replace(false))
}

/// What the window's key handlers call: named, so the sinks cannot be swapped.
pub struct WindowKeySinks {
    /// Called on each `Ctrl+Shift+A` press.
    pub panel: Box<dyn Fn()>,
    /// Called on each `Ctrl+Shift+S` press.
    pub reveal: Box<dyn Fn()>,
    /// Called on each key press that goes to a page.
    pub page: Box<dyn Fn()>,
}

/// wry interface view, hosted in the shell's `ViewHost`.
pub struct WryChrome {
    view: WebView,
    loading: Rc<Loading>,
    /// Set by `restart`, consumed by the termination handler.
    termination_requested: Rc<Cell<bool>>,
    first_load: Rc<InitialLoadOnly>,
    host: ViewHost,
    /// Last area placed; tao resends `Resized` on window moves, which must not re-place the view.
    area: Cell<Option<PageArea>>,
}

impl WryChrome {
    /// Construit la vue dans `area`. Le jeton [`X11Environment`] (copie de celui du moteur)
    /// prouve que GTK est initialisé sur X11. `on_lost` is called, on the GTK thread, each time
    /// the view's web process dies, except a `TerminatedByApi` requested by
    /// [`WryChrome::restart`]; the view then keeps what is rendered until
    /// [`WryChrome::reload`] brings the page back (ADR-0012).
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] si wry échoue.
    ///
    /// `look` is the `(theme, accent, density)` the first document loads in.
    pub fn new(
        _env: X11Environment,
        host: ViewHost,
        area: PageArea,
        sink: Sink,
        on_lost: OnLost,
        (theme, accent, density): (Theme, Accent, Density),
    ) -> Result<Self, ChromeError> {
        let first_load = Rc::new(InitialLoadOnly::default());
        let loading = Rc::new(Loading::default());
        let gate = Rc::clone(&first_load);
        let view = WebViewBuilder::new()
            .with_html(chrome_document(theme, accent, density))
            .with_incognito(ViewConfig::SECURE.incognito)
            .with_devtools(ViewConfig::SECURE.devtools)
            .with_download_started_handler(|_, _| ViewConfig::SECURE.downloads)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_navigation_handler(move |uri| gate.admit(&uri))
            .with_ipc_handler(move |request| {
                sink(decode(request.body()));
            })
            .build_gtk(host.layout())
            .map_err(|e| build_error(&e))?;
        host.place(&view, bounds(Some(area)));
        let webview = view.webview();
        // Même réglage que les vues de page (`engine.rs`) : aucune résolution DNS anticipée.
        let settings = webview.settings().ok_or(ChromeError::Build {
            reason: "réglages de la vue indisponibles".to_owned(),
        })?;
        settings.set_enable_dns_prefetching(false);
        // Defence in depth (#1056, VISION principle 2): same as page views, the chrome never goes fullscreen.
        settings.set_enable_fullscreen(false);
        let on_load = Rc::clone(&loading);
        webview.connect_load_changed(move |wv, event| {
            if event == LoadEvent::Started {
                on_load.start();
                return;
            }
            if event != LoadEvent::Finished {
                return;
            }
            for script in on_load.finish() {
                // A failure is dropped, nothing retries it: that kind's part stays unrendered
                // until the next call of the same kind (render, history or keys).
                wv.run_javascript(&script, None::<&webkit2gtk::gio::Cancellable>, |_| {});
            }
        });
        let on_death = Rc::clone(&loading);
        let termination_requested = Rc::new(Cell::new(false));
        let requested = Rc::clone(&termination_requested);
        // The reason is not passed on (as for page views, ADR-0005).
        webview.connect_web_process_terminated(move |_, reason| {
            // A requested kill leaves `Loading` to `restart()`, whatever the signal's timing.
            if lost_reported(reason, &requested) {
                on_death.lose();
                on_lost();
            }
        });
        Ok(Self {
            view,
            loading,
            termination_requested,
            first_load,
            host,
            area: Cell::new(Some(area)),
        })
    }

    /// Loads the interface document again, after the web process died, in `theme`, `accent` and `density`
    /// (the session's choice: the adapter keeps none). Renders requested
    /// since the death are sent once the page has loaded. The page still cannot navigate by
    /// itself: one admission per successful call is added, and every navigation attempt consumes one.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] if wry fails.
    pub fn reload(
        &self,
        theme: Theme,
        accent: Accent,
        density: Density,
    ) -> Result<(), ChromeError> {
        // The previous page stays `Loaded` while the new load may hang or never emit `Finished`.
        self.loading.restart();
        self.first_load
            .rearm_for(|| {
                self.view
                    .load_html(&chrome_document(theme, accent, density))
            })
            .map_err(|e| build_error(&e))
    }

    /// Kills the (hung) web process, then loads the interface document again. The resulting
    /// `TerminatedByApi` does not call `on_lost` (ADR-0012 §1). Used by the shell when the
    /// reload deadline expired.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] if wry fails.
    pub fn restart(
        &self,
        theme: Theme,
        accent: Accent,
        density: Density,
    ) -> Result<(), ChromeError> {
        self.termination_requested.set(true);
        self.view.webview().terminate_web_process();
        self.reload(theme, accent, density)
    }

    /// Whether the interface page has finished loading: `false` from construction, from a
    /// web-process death and from [`WryChrome::reload`] until the next `Finished` that follows a `Started`. The shell
    /// uses it for its reload deadline (ADR-0012 §2). `true` is not "the reload succeeded":
    /// `WebKit` emits `Finished` after a failed load too.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loading.is_loaded()
    }

    /// Switches the open interface to `theme`, `accent` and `density`, without a reload. Before the page
    /// has loaded, the last request is kept and sent first.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn set_appearance(
        &self,
        theme: Theme,
        accent: Accent,
        density: Density,
    ) -> Result<(), ChromeError> {
        self.send(Slot::Appearance, encode_appearance(theme, accent, density)?)
    }

    /// Affiche les onglets et la barre d'URL (texte seul : ADR-0006 §3). Avant la fin du chargement,
    /// le dernier rendu est gardé et envoyé à ce moment.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] ou [`ChromeError::Script`].
    pub fn render(&self, rows: &[TabRow], bar: &AddressBar) -> Result<(), ChromeError> {
        // A render queued before the page loads keeps the value read now: no draft exists yet.
        let focus = self.focus_state();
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

    /// Renders the "Appearance" section: the checked controls and the notice. Before the page
    /// has loaded, the last view is kept and sent then.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn render_appearance(&self, view: &AppearanceView) -> Result<(), ChromeError> {
        self.send(Slot::AppearanceView, encode_appearance_view(view)?)
    }

    /// Renders the whole AI panel. Before the page has loaded, the last panel is kept and sent
    /// then, after the keys view.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn render_ai(&self, view: &AiPanelView<'_>) -> Result<(), ChromeError> {
        self.send(Slot::Ai, ai_script(&self.loading, view, false)?)
    }

    /// Redraws the AI panel on a rebuilt page: like [`WryChrome::render_ai`], but an open panel
    /// does not take the keyboard focus.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn replay_ai(&self, view: &AiPanelView<'_>) -> Result<(), ChromeError> {
        self.send(Slot::Ai, ai_script(&self.loading, view, true)?)
    }

    /// Appends answer text to the streaming turn. Dropped before the page has loaded: the next
    /// `render_ai` carries the full text.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Encode`] or [`ChromeError::Script`].
    pub fn append_ai(&self, text: &str) -> Result<(), ChromeError> {
        if !self.is_loaded() {
            return Ok(());
        }
        let script = encode_ai_append(text)?;
        self.view
            .evaluate_script(&script)
            .map_err(|e| script_error(&e))
    }

    fn send(&self, slot: Slot, script: String) -> Result<(), ChromeError> {
        match self.loading.submit(slot, script) {
            Some(script) => self
                .view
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
        if !self.is_loaded() {
            return Err(ChromeError::Script {
                reason: "vue pas encore chargée".to_owned(),
            });
        }
        self.view
            .evaluate_script_with_callback(js, callback)
            .map_err(|e| script_error(&e))
    }

    /// Reports each time the keyboard focus enters (`true`) or leaves (`false`) the interface
    /// view. Call it once: every call adds a listener.
    ///
    /// Returns the focus-in and focus-out handlers, for a caller that must disconnect them.
    /// GTK also emits focus-out when the toplevel window is deactivated, so `false` does not
    /// always mean the focus moved elsewhere in the window.
    #[must_use]
    pub fn on_focus(&self, sink: impl Fn(bool) + 'static) -> [gtk::glib::SignalHandlerId; 2] {
        let sink = Rc::new(sink);
        let on_in = Rc::clone(&sink);
        let webview = self.view.webview();
        let focus_in = gtk::prelude::WidgetExt::connect_focus_in_event(&webview, move |_, _| {
            on_in(true);
            gtk::glib::Propagation::Proceed
        });
        let focus_out = gtk::prelude::WidgetExt::connect_focus_out_event(&webview, move |_, _| {
            sink(false);
            gtk::glib::Propagation::Proceed
        });
        [focus_in, focus_out]
    }

    /// Calls `sink` on each key press of `window` while the interface view is not the focus
    /// widget, i.e. the key goes to a page. A modifier-only press is ignored (by keysym: `EventKey::is_modifier` stays false on X11 here): the chord's own
    /// Ctrl and Shift come before its letter and reach no page. Connect it after the chords: a
    /// chord press is swallowed by its own handler, which ends the emission before this one. The
    /// press goes on unchanged.
    #[must_use]
    pub fn on_page_key(
        &self,
        window: &impl gtk::prelude::IsA<gtk::Widget>,
        sink: impl Fn() + 'static,
    ) -> gtk::glib::SignalHandlerId {
        let webview = self.view.webview();
        gtk::prelude::WidgetExt::connect_key_press_event(window, move |_, key| {
            if !is_modifier_keyval(*key.keyval()) && !gtk::prelude::WidgetExt::is_focus(&webview) {
                sink();
            }
            gtk::glib::Propagation::Proceed
        })
    }

    /// Connects the window's four key handlers in their one valid order: [`on_replay`], the panel
    /// chord, the reveal chord, then [`Self::on_page_key`].
    ///
    /// `on_replay` stays first: a redirected replay returns `Propagation::Stop` and must reach no
    /// chord and no page sink. The page handler comes after the chords: a chord press is
    /// swallowed by its own handler, which ends the emission before the page handler, so a chord
    /// never posts page input (which would end the chord's focus request at once).
    ///
    /// Returns every handler, for a caller that must disconnect them.
    #[must_use]
    pub fn on_window_keys(
        &self,
        window: &(impl gtk::prelude::IsA<gtk::Window> + gtk::prelude::IsA<gtk::Widget>),
        sinks: WindowKeySinks,
    ) -> Vec<gtk::glib::SignalHandlerId> {
        let WindowKeySinks {
            panel,
            reveal,
            page,
        } = sinks;
        let mut ids = vec![on_replay(window)];
        ids.extend(on_panel_toggle(window, panel));
        ids.extend(on_chord(window, Chord::RevealToggle, reveal));
        ids.push(self.on_page_key(window, page));
        ids
    }

    /// Whether the interface view is its toplevel's focus widget. Unlike the focus events, this
    /// stays `Focused` while the window is merely deactivated.
    #[must_use]
    pub fn focus_state(&self) -> InterfaceFocus {
        focus_of(gtk::prelude::WidgetExt::is_focus(&self.view.webview()))
    }

    /// Gives the keyboard focus to the interface view (the AI panel opened by its chord).
    ///
    /// # Errors
    ///
    /// [`ChromeError::Focus`] if wry refuses the focus.
    pub fn focus(&self) -> Result<(), ChromeError> {
        self.view.focus().map_err(|e| focus_error(&e))
    }

    /// Raises the interface view above the page views at `area` and shows it.
    ///
    /// # Errors
    ///
    /// [`ChromeError::NotLoaded`] before the document has loaded, [`ChromeError::Detached`] if
    /// the view is no longer in the host layout. Nothing replays a refused reveal: the caller
    /// retries once the document has loaded.
    pub fn reveal(&self, area: PageArea) -> Result<(), ChromeError> {
        if !self.is_loaded() {
            return Err(ChromeError::NotLoaded);
        }
        self.host.raise(&self.view, bounds(Some(area)))?;
        self.area.set(Some(area));
        self.view.set_visible(true).map_err(|e| build_error(&e))
    }

    /// Hides the interface view; the page views are not touched. Needs no loaded document, so a
    /// crashed or reloading interface can still be taken off the page.
    ///
    /// # Errors
    ///
    /// [`ChromeError::Build`] if wry refuses to hide the view.
    pub fn conceal(&self) -> Result<(), ChromeError> {
        // `is_focus`, not `has_focus`: also true while the toplevel is inactive.
        let held = gtk::prelude::WidgetExt::is_focus(&self.view.webview());
        self.view.set_visible(false).map_err(|e| build_error(&e))?;
        if held {
            self.host.hand_focus_to_page(&self.view);
        }
        Ok(())
    }

    /// The area the interface view was last placed at.
    #[must_use]
    pub fn area(&self) -> Option<PageArea> {
        self.area.get()
    }

    /// Places the interface view.
    pub fn set_area(&self, area: PageArea) {
        if !area_changed(self.area.get(), area) {
            return;
        }
        self.area.set(Some(area));
        self.host.place(&self.view, bounds(Some(area)));
    }
}

fn script_error(e: &wry::Error) -> ChromeError {
    ChromeError::Script {
        reason: e.to_string(),
    }
}

fn focus_error(e: &wry::Error) -> ChromeError {
    ChromeError::Focus {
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
    fn modifier_keysyms_are_told_from_letters() {
        assert!(is_modifier_keyval(0xFFE3)); // Control_L
        assert!(is_modifier_keyval(0xFFE1)); // Shift_L
        for key in [0xFE08, 0xFE11, 0xFE01, 0xFE13, 0xFF7F, 0xFF7E, 0xFFEE] {
            assert!(is_modifier_keyval(key), "{key:#x}");
        }
        for key in [0xFE00, 0xFE14] {
            assert!(!is_modifier_keyval(key), "{key:#x}");
        }
        assert!(!is_modifier_keyval(0x73)); // s
        assert!(!is_modifier_keyval(0xFF09)); // Tab
    }

    #[test]
    fn reveal_errors_carry_no_gtk_text() {
        assert_eq!(
            ChromeError::NotLoaded.to_string(),
            "interface view not loaded"
        );
        assert_eq!(
            ChromeError::Detached.to_string(),
            "interface view is not a child of the host layout"
        );
    }

    #[test]
    fn a_refused_focus_is_a_focus_error_not_a_script_error() {
        let reason = wry::Error::MessageSender.to_string();
        assert_eq!(
            focus_error(&wry::Error::MessageSender),
            ChromeError::Focus { reason }
        );
    }
    use vigie_app::ai::ProviderKind;

    #[test]
    fn appearance_radios_match_the_closed_enums() {
        use vigie_app::appearance::{Accent, BackdropStyle, Density, ThemeChoice};
        let radio =
            |group: &str, name: &str| format!(r#"name="appearance-{group}" value="{name}""#);
        for v in ThemeChoice::ALL {
            assert!(
                CHROME_HTML.contains(&radio("theme", v.name())),
                "{}",
                v.name()
            );
        }
        for v in Accent::ALL {
            assert!(
                CHROME_HTML.contains(&radio("accent", v.name())),
                "{}",
                v.name()
            );
        }
        for v in BackdropStyle::ALL {
            assert!(
                CHROME_HTML.contains(&radio("backdrop", v.name())),
                "{}",
                v.name()
            );
        }
        for v in Density::ALL {
            assert!(
                CHROME_HTML.contains(&radio("density", v.name())),
                "{}",
                v.name()
            );
        }
        assert!(CHROME_HTML.contains(r#"<input type="checkbox" id="appearance-compact">"#));
    }

    #[test]
    fn asset_has_the_marker_once_inside_style() {
        assert_eq!(CHROME_HTML.matches(tokens_css::MARKER).count(), 1);
        let at = CHROME_HTML.find(tokens_css::MARKER).expect("marker");
        let open = CHROME_HTML.find("<style>").expect("style open");
        let close = CHROME_HTML.find("</style>").expect("style close");
        assert!(open < at && at < close);
    }

    #[test]
    fn composed_document_keeps_csp_and_script_bytes() {
        let doc = &chrome_document(Theme::Light, Accent::Blue, Density::Standard);
        assert!(!doc.contains(tokens_css::MARKER));
        assert!(doc.contains(&tokens_css::root_block(&TOKENS)));
        let csp = |h: &str| {
            let s = h
                .find("<meta http-equiv=\"Content-Security-Policy\"")
                .expect("csp");
            h.get(s..)
                .and_then(|t| t.find('>').map(|e| t.get(..=e)))
                .flatten()
                .map(str::to_owned)
        };
        assert!(csp(CHROME_HTML).is_some());
        assert_eq!(csp(doc), csp(CHROME_HTML));
        assert!(script_body(CHROME_HTML).is_some());
        assert_eq!(script_body(doc), script_body(CHROME_HTML));
    }

    #[test]
    fn chrome_providers_match_provider_names() {
        let line = CHROME_HTML
            .lines()
            .find_map(|l| l.strip_prefix("const PROVIDERS = {"))
            .expect("PROVIDERS line");
        let body = line.split('}').next().expect("closing brace");
        let keys: Vec<&str> = body
            .split(',')
            .map(|e| e.split(':').next().expect("key").trim())
            .collect();
        assert_eq!(keys, ProviderKind::ALL.map(ProviderKind::name));
    }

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

    /// Forbidden DOM/CSSOM constructions (ADR-0006 §3, ADR-0015 amendments #926, #968, #1030).
    /// Written without whitespace: the asset is matched with all of it removed.
    const FORBIDDEN: [&str; 37] = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "eval",
        "<iframe",
        "createContextualFragment",
        "\\",
        "cssText",
        "insertRule",
        "replaceSync",
        "DOMParser",
        "animate",
        "KeyframeEffect",
        "getAnimations",
        "setKeyframes",
        "setHTML",
        "parseHTML",
        "createAttribute",
        "setAttributeNode",
        "setNamedItem",
        "execCommand",
        "setAttributeNS",
        "sheet",
        "cssRules",
        "selectorText",
        "mediaText",
        "deleteRule",
        "appendRule",
        "atob",
        "decodeURI",
        "unescape",
        "fromCharCode",
        "fromCodePoint",
        "TextDecoder",
        "Function",
        "Reflect",
        ".write",
    ];

    fn without_whitespace(s: &str) -> String {
        s.chars()
            .filter(|c| !c.is_whitespace() && *c != '\u{feff}')
            .collect()
    }

    /// Body of the `<script data-vigie>` element, without the tags.
    fn script_body(html: &str) -> Option<&str> {
        html.split_once("<script data-vigie>")
            .and_then(|(_, t)| t.split_once("</script>"))
            .map(|(body, _)| body)
    }

    /// Violations in a chrome document: forbidden needles and string-keyed brackets.
    fn dangerous_dom_api(html: &str) -> Vec<String> {
        let doc = without_whitespace(html);
        let mut found: Vec<String> = FORBIDDEN
            .iter()
            .filter(|n| doc.contains(**n))
            .map(|n| (*n).to_owned())
            .collect();
        // Fail closed: exactly one `<script`, and it is the marked one; otherwise the
        // bracket rule would scan the wrong element or nothing.
        let one_marked = html.to_ascii_lowercase().matches("<script").count() == 1
            && html.matches("<script data-vigie>").count() == 1;
        let script = script_body(html).map(without_whitespace);
        let (true, Some(script)) = (one_marked, script) else {
            found.push("script marker".to_owned());
            return found;
        };
        for key in ["[\"", "['", "[`"] {
            if script.contains(key) {
                found.push(key.to_owned());
            }
        }
        found
    }

    #[test]
    fn dangerous_dom_api_names_every_needle() {
        for needle in FORBIDDEN {
            let html = format!("<script data-vigie>x.{needle}y</script>");
            assert!(
                dangerous_dom_api(&html).contains(&needle.to_owned()),
                "{needle}"
            );
        }
    }

    #[test]
    fn dangerous_dom_api_names_needles_outside_the_script() {
        for needle in ["<iframe", "\\"] {
            let html = format!("<style>a{needle}b</style><script data-vigie>x</script>");
            assert!(
                dangerous_dom_api(&html).contains(&needle.to_owned()),
                "{needle}"
            );
        }
    }

    #[test]
    fn dangerous_dom_api_fails_closed_without_the_marker() {
        assert!(dangerous_dom_api("<script>x</script>").contains(&"script marker".to_owned()));
    }

    #[test]
    fn dangerous_dom_api_catches_adversarial_forms() {
        for (body, needle) in [
            ("eval (x)", "eval"),
            ("el.animate ({})", "animate"),
            ("document . write(x)", ".write"),
            ("new  Function", "Function"),
            ("el['\\x73tyle']", "['"),
            ("el[\"animate\"](x)", "[\""),
            ("el[`style`]", "[`"),
            ("a.sheet.cssRules", "sheet"),
            ("eval?.(x)", "eval"),
            ("(0,eval)(x)", "eval"),
            ("window.eval.call(0,x)", "eval"),
            ("document?.write(x)", ".write"),
            ("Function(\"code\")()", "Function"),
            ("Function.call(0,\"c\")()", "Function"),
            ("Function?.(\"c\")()", "Function"),
            ("Function`c`", "Function"),
            ("const F=Function", "Function"),
            ("new Function(\"c\")", "Function"),
            ("document.writeln(x)", ".write"),
            ("document.write.call(document,x)", ".write"),
            ("ev\u{a0}al(x)", "eval"),
            ("ev\u{b}al(x)", "eval"),
            ("ev\u{2028}al(x)", "eval"),
            ("ev\u{2029}al(x)", "eval"),
            ("ev\u{3000}al(x)", "eval"),
            ("ani\u{feff}mate", "animate"),
            ("el.animate.call(el,{})", "animate"),
            ("Reflect.get(el,\"x\")", "Reflect"),
        ] {
            let html = format!("<script data-vigie>{body}</script>");
            assert!(
                dangerous_dom_api(&html).contains(&needle.to_owned()),
                "{body}"
            );
        }
    }

    #[test]
    fn dangerous_dom_api_requires_one_script_element() {
        for html in [
            "<script data-vigie>x</script><SCRIPT>y</SCRIPT>",
            "<Script>x</Script>",
            "<script data-vigie>x</script><script data-vigie>y</script>",
            "<p>none</p>",
        ] {
            assert!(
                dangerous_dom_api(html).contains(&"script marker".to_owned()),
                "{html}"
            );
        }
    }

    #[test]
    fn dangerous_dom_api_allows_numeric_indexing() {
        let html = "<script data-vigie>rows[i]; rows[0]</script>";
        assert_eq!(dangerous_dom_api(html), Vec::<String>::new());
    }

    #[test]
    fn asset_has_no_dangerous_dom_api() {
        assert_eq!(dangerous_dom_api(CHROME_HTML), Vec::<String>::new());
    }

    #[test]
    fn asset_has_no_external_resource() {
        for word in ["http://", "https://", " src=", "<link", "@import", "url("] {
            assert!(!CHROME_HTML.contains(word), "{word}");
        }
    }

    #[test]
    fn asset_csp_is_closed() {
        let start = CHROME_HTML
            .find("http-equiv=\"Content-Security-Policy\" content=\"")
            .expect("csp meta");
        let rest = CHROME_HTML.get(start..).expect("tail");
        let content = rest.split('"').nth(3).expect("csp content");
        assert_eq!(
            content,
            "default-src 'none'; style-src 'unsafe-inline'; font-src data:; \
             script-src 'sha256-chymCaCfRhR03XC/hzkFC6Ojr0ztN8eb+Cr/HdYajng='"
        );
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .fold(String::new(), |acc, b| format!("{acc}{b:02x}"))
    }

    const PROVENANCE: &str = include_str!("../assets/fonts/PROVENANCE.md");

    fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        let (_, tail) = text.split_once(start).expect("start marker");
        tail.split(end).next().expect("end marker")
    }

    #[test]
    fn embedded_fonts_match_provenance_digests() {
        let table = between(PROVENANCE, "<!-- sha256:start -->", "<!-- sha256:end -->");
        for (name, bytes) in [
            ("Inter-Regular.subset.woff2", FONT_REGULAR),
            ("Inter-Bold.subset.woff2", FONT_BOLD),
        ] {
            let row = table.lines().find(|l| l.contains(name)).expect(name);
            assert!(row.contains(&sha256_hex(bytes)), "{name}");
        }
    }

    #[test]
    fn composed_document_has_two_font_faces_and_only_those_urls() {
        let doc = &chrome_document(Theme::Light, Accent::Blue, Density::Standard);
        assert_eq!(doc.matches("@font-face").count(), 2);
        assert_eq!(
            doc.matches("font-family:\"Vigie Inter\";font-weight:400;")
                .count(),
            1
        );
        assert_eq!(
            doc.matches("font-family:\"Vigie Inter\";font-weight:700;")
                .count(),
            1
        );
        assert_eq!(doc.matches("url(").count(), 2);
        assert_eq!(doc.matches("url(data:font/woff2;base64,").count(), 2);
        let face = doc.find("@font-face").expect("face");
        assert!(face < doc.find(":root{").expect("root"));
    }

    #[test]
    fn composed_faces_decode_to_the_provenance_digests() {
        let table = between(PROVENANCE, "<!-- sha256:start -->", "<!-- sha256:end -->");
        let doc = &chrome_document(Theme::Light, Accent::Blue, Density::Standard);
        let payloads: Vec<&str> = doc
            .split("url(data:font/woff2;base64,")
            .skip(1)
            .filter_map(|t| t.split(')').next())
            .collect();
        assert_eq!(payloads.len(), 2);
        for (payload, name) in payloads
            .iter()
            .zip(["Inter-Regular.subset.woff2", "Inter-Bold.subset.woff2"])
        {
            let bytes = BASE64.decode(payload).expect("base64");
            let row = table.lines().find(|l| l.contains(name)).expect(name);
            assert!(row.contains(&sha256_hex(&bytes)), "{name}");
        }
    }

    #[test]
    fn corrupt_font_bytes_still_compose() {
        let doc = compose(b"garbage", b"");
        assert_eq!(doc.matches("@font-face").count(), 2);
    }

    #[test]
    fn body_uses_the_family_token() {
        assert!(CHROME_HTML.contains("font-family: var(--font-family);"));
        assert!(TOKENS.font_family.starts_with("\"Vigie Inter\""));
    }

    #[test]
    fn ui_characters_are_inside_the_recorded_ranges() {
        let ranges: Vec<(u32, u32)> =
            between(PROVENANCE, "<!-- ranges:start -->", "<!-- ranges:end -->")
                .lines()
                .filter_map(|l| l.trim().strip_prefix("U+"))
                .map(|r| {
                    let hex = |t: &str| u32::from_str_radix(t, 16).expect("hex");
                    match r.split_once('-') {
                        Some((a, b)) => (hex(a), hex(b)),
                        None => (hex(r), hex(r)),
                    }
                })
                .collect();
        assert!(ranges.contains(&(0x26A0, 0x26A0)));
        let sources = [
            CHROME_HTML,
            include_str!("../../vigie-app/src/tab_bar.rs"),
            include_str!("../../vigie-app/src/address_bar.rs"),
            include_str!("../../vigie-app/src/ai_panel.rs"),
            include_str!("../../vigie-app/src/history_view.rs"),
            include_str!("../../vigie-app/src/keys_view.rs"),
        ];
        for source in sources {
            // Code before the first test module, comment lines dropped.
            let code = source.split("#[cfg(test)]").next().unwrap_or_default();
            for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for c in line.chars().filter(|c| !c.is_ascii()) {
                    let cp = u32::from(c);
                    assert!(
                        ranges.iter().any(|&(a, b)| (a..=b).contains(&cp)),
                        "U+{cp:04X} {c:?} outside the subset"
                    );
                }
            }
        }
    }

    fn ai_section() -> &'static str {
        let start = CHROME_HTML.find("<section id=\"ai\"").expect("ai section");
        let rest = CHROME_HTML.get(start..).expect("tail");
        rest.split("</section>").next().expect("section end")
    }

    #[test]
    fn ai_section_starts_hidden() {
        // `opening = aiPanel.hidden && open` reads this attribute: without it the first render is not an opening.
        let tag = ai_section().split('>').next().unwrap_or_default();
        assert!(tag.split_whitespace().any(|a| a == "hidden"), "{tag}");
    }

    #[test]
    fn ai_status_is_a_live_line_outside_the_turn_list() {
        let section = ai_section();
        assert!(section.contains(r#"<p id="ai-status" role="status">"#));
        let turns = section
            .lines()
            .find(|l| l.contains("id=\"ai-turns\""))
            .expect("turns");
        assert!(!turns.contains("role=\"status\"") && !turns.contains("aria-live"));
        assert!(!CHROME_HTML.contains("aria-live"));
        assert!(turns.contains("tabindex=\"0\""));
        // Only a streaming turn is busy.
        assert!(CHROME_HTML.contains(
            "if (turn.state === \"streaming\") item.setAttribute(\"aria-busy\", \"true\");"
        ));
    }

    #[test]
    fn ai_tab_order_is_dom_order() {
        let section = ai_section();
        let ids = [
            "ai-provider",
            "ai-close",
            "ai-turns",
            "ai-prompt",
            "ai-send",
            "ai-stop",
            "ai-new",
            "ai-keys",
        ];
        let at: Vec<usize> = ids
            .iter()
            .map(|id| section.find(&format!("id=\"{id}\"")).expect(id))
            .collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
        assert!(!has_positive_tabindex(section));
    }

    fn has_positive_tabindex(html: &str) -> bool {
        html.to_ascii_lowercase()
            .split("tabindex=")
            .skip(1)
            .any(|rest| {
                let value = rest.trim_start_matches(['"', '\'']);
                let digits = value
                    .split(['"', '\'', ' ', '>'])
                    .next()
                    .unwrap_or_default();
                digits.parse::<i32>().is_ok_and(|n| n > 0)
            })
    }

    #[test]
    fn any_positive_tabindex_is_refused() {
        assert!(has_positive_tabindex(r#"<p tabindex="3">"#));
        assert!(has_positive_tabindex(
            r#"<p tabindex="0"><b tabindex="10">"#
        ));
        assert!(!has_positive_tabindex(
            r#"<p tabindex="0"><b tabindex="-1">"#
        ));
        assert!(has_positive_tabindex("<p tabindex='2'>"));
        assert!(has_positive_tabindex(r#"<p TabIndex="2">"#));
        assert!(has_positive_tabindex("<p tabindex=2>"));
    }

    // The text from `start` up to the first `end` after it, and what follows `end`.
    fn block_after<'a>(html: &'a str, start: &str, end: &str) -> Option<(&'a str, &'a str)> {
        html.get(html.find(start)?..)?.split_once(end)
    }

    #[test]
    fn unconsumed_escape_conceals_after_every_consumer() {
        // Anchored on the command it posts, not on a comment.
        let listener = CHROME_HTML
            .find(r#"cmd: "conceal""#)
            .and_then(|at| {
                CHROME_HTML
                    .get(..at)?
                    .rfind("document.addEventListener(\"keydown\"")
            })
            .and_then(|start| CHROME_HTML.get(start..)?.split_once("});"))
            .map(|(body, _)| body);
        let Some(listener) = listener else {
            panic!("conceal listener");
        };
        for part in [
            "defaultPrevented",
            "composing(event)",
            "event.repeat",
            "event.shiftKey || event.ctrlKey || event.altKey || event.metaKey",
            r#"cmd: "conceal""#,
        ] {
            assert!(listener.contains(part), "{part}");
        }
        assert_eq!(CHROME_HTML.matches(r#"cmd: "conceal""#).count(), 1);
        // Registered last: after the history panel (closeHistory) and AI stop consumers.
        let (Some(at), Some(last_consumer)) = (
            CHROME_HTML.find(listener),
            CHROME_HTML.rfind(r#"post({ cmd: "ai_stop" })"#),
        ) else {
            panic!("consumers and listener present");
        };
        assert!(at > last_consumer);
        // Each consumer marks the key as handled.
        for consumed in [
            "{ event.preventDefault(); if (!event.repeat) post({ cmd: \"ai_stop\" }); }",
            "if (input.value !== lastAddress) event.preventDefault();",
        ] {
            assert!(CHROME_HTML.contains(consumed), "{consumed}");
        }
    }

    #[test]
    fn escape_closes_the_innermost_open_panel_from_one_listener() {
        // No per-panel Escape handler is left: one listener, guarded, closes `visibleClose()`.
        for panel in ["panel", "appearancePanel", "keysPanel"] {
            let handler = format!("{panel}.addEventListener(\"keydown\"");
            assert!(!CHROME_HTML.contains(&handler), "{handler}");
        }
        let Some((_, rest)) =
            CHROME_HTML.split_once("if (appearanceShown || keysShown || !panel.hidden)")
        else {
            panic!("panel branch");
        };
        let Some((branch, _)) = rest.split_once("conceal") else {
            panic!("conceal after the panel branch");
        };
        assert!(branch.contains("event.preventDefault()"));
        assert!(branch.contains("visibleClose().click()"));
        // The guards sit before the branch: the same listener, so they cover both outcomes.
        let Some((guards, _)) =
            CHROME_HTML.split_once("if (appearanceShown || keysShown || !panel.hidden)")
        else {
            panic!("guards");
        };
        let Some((_, guards)) = guards.rsplit_once("document.addEventListener(\"keydown\"") else {
            panic!("listener");
        };
        for part in [
            "composing(event)",
            "event.repeat",
            "event.shiftKey",
            "event.ctrlKey",
            "event.altKey",
            "event.metaKey",
        ] {
            assert!(guards.contains(part), "{part}");
        }
    }

    #[test]
    fn ai_keys_ignore_ime_composition() {
        for guard in [
            "const composing = (event) => event.isComposing || event.keyCode === 229;",
            r#"event.key !== "Enter" || event.shiftKey || composing(event)"#,
            "!aiSending && !event.repeat",
            r#"event.key === "Escape" && !composing(event) && aiSending"#,
        ] {
            assert!(CHROME_HTML.contains(guard), "{guard}");
        }
    }

    #[test]
    fn appearance_radios_keep_their_ring_after_an_arrow_key() {
        // WebKit skips :focus-visible on the radio an arrow key focuses (#997): a class carries the ring.
        for needle in [
            "#appearance.kbd-focus input:focus { outline",
            r#"appearancePanel.classList.add("kbd-focus")"#,
            r#"document.addEventListener("pointerdown", () => { appearancePanel.classList.remove("kbd-focus"); }, true);"#,
        ] {
            assert!(CHROME_HTML.contains(needle), "{needle}");
        }
    }

    #[test]
    fn ai_behaviours_are_wired() {
        // Guards: deleting any of these behaviours must fail a test.
        for needle in [
            "aiPrompt.focus()",
            "#ai :focus-visible",
            "const aiAtBottom",
            "const aiFollow = () => { if (aiStick) aiTurns.scrollTop",
            "aiStick = stick || grew;",
            "aiFollow();\n};",
            "const status = ended ? endText : answer;",
            "if (ended && !open) aiPending = status;",
            "clearTimeout(aiAnnounce);",
            "const AI_ENDED",
            "const text = sending ? status : aiPending ?? status;",
        ] {
            assert!(CHROME_HTML.contains(needle), "{needle}");
        }
    }

    #[test]
    fn ai_append_defers_layout_to_the_frame() {
        // #802: a layout read per chunk (scrollTop, clientHeight) froze the page while an answer
        // streamed. The follow state comes from the scroll event; `aiAppend` itself touches no
        // layout, the one scroll write per frame goes through `aiFollow`.
        let (body, _) =
            block_after(CHROME_HTML, "window.vigie.aiAppend = ", "\n};").unwrap_or_default();
        assert!(body.contains("requestAnimationFrame") && body.contains("aiFollow()"));
        for layout in [
            "aiAtBottom",
            "clientHeight",
            "scrollHeight",
            "scrollTop",
            "getBoundingClientRect",
        ] {
            assert!(!body.contains(layout), "{layout}");
        }
        assert!(CHROME_HTML.contains("aiTurns.addEventListener(\"scroll\""));
    }

    #[test]
    fn ai_panel_keyboard_guards() {
        // Source-string checks: the focus and announcement paths need a real WebKit, see the PR.
        for needle in [
            "const opening = aiPanel.hidden && open;",
            "if (opening && state.rebuilt !== true) aiPrompt.focus();",
            "aiAnnounceText = null; aiPending = null; }, 100);",
            "const held = document.activeElement;",
            "aiPanel.contains(held) && (held.disabled",
            "if (grew || sending !== aiSending || (!sending && answer !== aiSentNotice)) {",
            "aiSentNotice = aiLastNotice;",
            "if (aiSent || text.trim() === \"\") return;",
            "setTimeout(() => { aiSent = false; }, SENT_MS)",
            "} else if (aiAnnounceText !== null) {",
            "else if (opening && aiPending !== null && !sending)",
            r#"event.key !== "Escape" || composing(event)"#,
        ] {
            assert!(CHROME_HTML.contains(needle), "{needle}");
        }
        assert!(!CHROME_HTML.contains("event.isComposing) return;"));
        // The status line is written once, behind the equality check, so a reopen never rewrites it.
        assert_eq!(
            CHROME_HTML.matches("aiStatus.textContent = text;").count(),
            1
        );
        assert!(
            CHROME_HTML.contains("if (aiStatus.textContent !== text) aiStatus.textContent = text;")
        );
    }

    const HELD_ENTER_GUARD: &str = r#"if (event.repeat && event.key === "Enter" && event.target.closest("button")) event.preventDefault();"#;

    #[test]
    fn held_enter_is_blocked_on_every_button_by_one_document_guard() {
        // Focus moves to a different button after Close (history, keys or open), so a per-button guard is not enough.
        assert_eq!(CHROME_HTML.matches(HELD_ENTER_GUARD).count(), 1);
        assert!(guard_listener_captures(CHROME_HTML, HELD_ENTER_GUARD));
    }

    // The guard must sit in a column-0 `document` keydown listener whose own closing carries the capture flag.
    fn guard_listener_captures(html: &str, guard: &str) -> bool {
        let start = format!("\ndocument.addEventListener(\"keydown\", (event) => {{\n  {guard}");
        block_after(html, &start, "\n}").is_some_and(|(_, after)| after.starts_with(", true);"))
    }

    #[test]
    fn a_guard_listener_without_capture_is_refused() {
        let guard = "if (x) y();";
        let open = format!("\ndocument.addEventListener(\"keydown\", (event) => {{\n  {guard}\n}}");
        assert!(guard_listener_captures(&format!("{open}, true);"), guard));
        let other = "\na.addEventListener(\"keydown\", (event) => {\n  y();\n}, true);";
        assert!(!guard_listener_captures(&format!("{open});{other}"), guard));
        // An indented listener is not the document-level one.
        let nested = format!("\n  {}", open.trim_start());
        assert!(!guard_listener_captures(
            &format!("{nested}, true);"),
            guard
        ));
    }

    /// The names inside the `Array.of(...)` call of `const <name> = Array.of(...)` in the script.
    fn script_list(name: &str) -> Vec<&'static str> {
        let list = between(CHROME_HTML, &format!("const {name} = Array.of("), ")");
        list.split(',')
            .map(|n| n.trim().trim_matches('"'))
            .collect()
    }

    #[test]
    fn script_allow_lists_equal_the_enums() {
        let themes: Vec<_> = Theme::ALL.iter().map(|t| t.name()).collect();
        let accents: Vec<_> = Accent::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(script_list("THEMES"), themes);
        assert_eq!(script_list("ACCENTS"), accents);
        let densities: Vec<_> = Density::ALL.iter().map(|d| d.name()).collect();
        assert_eq!(script_list("DENSITIES"), densities);
    }

    #[test]
    fn document_carries_every_block_and_the_requested_classes() {
        let doc = chrome_document(Theme::Dark, Accent::Teal, Density::Standard);
        assert!(doc.contains(&tokens_css::class_blocks()));
        assert!(doc.contains(&tokens_css::density_blocks()));
        assert_eq!(doc.matches("<html ").count(), 1);
        assert!(
            doc.contains("<html lang=\"fr\" class=\"theme-dark accent-teal density-standard\">")
        );
        assert_eq!(
            doc.matches(":root.theme-").count(),
            Theme::ALL.len() + Theme::ALL.len() * Accent::ALL.len()
        );
        assert!(script_body(CHROME_HTML).is_some());
        assert_eq!(script_body(&doc), script_body(CHROME_HTML));
    }

    #[test]
    fn appearance_is_kept_before_load_and_sent_first() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Render, "r".into()), None);
        assert_eq!(l.submit(Slot::Appearance, "a".into()), None);
        assert_eq!(l.submit(Slot::Appearance, "b".into()), None);
        l.start();
        assert_eq!(l.finish(), vec!["b".to_owned(), "r".to_owned()]);
    }

    #[test]
    fn csp_hash_matches_script() {
        use base64::Engine as _;
        use sha2::{Digest, Sha256};
        let Some(script) = script_body(CHROME_HTML) else {
            panic!("script marker missing");
        };
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script));
        assert!(
            CHROME_HTML.contains(&format!("script-src 'sha256-{digest}'")),
            "empreinte attendue : {digest}"
        );
    }

    #[test]
    fn every_ai_notice_code_has_a_message() {
        use vigie_app::ai_panel::{AiNotice as N, AiPanelView};
        use vigie_app::keys_view::KeyState;
        let p = ProviderKind::OpenAi;
        let notices = [
            N::ChooseProvider,
            N::KeyMissing(p),
            N::ConversationFull,
            N::KeychainLocked,
            N::KeychainUnavailable,
            N::KeyUnreadable(p),
            N::SettingsInvalid,
            N::InvalidKey(p),
            N::QuotaOrRateLimit(p),
            N::Unreachable(p),
            N::OllamaNotRunning,
            N::ModelUnknown(p),
            N::Rejected(p),
            N::ProviderFailure(p),
            N::StreamCut(p),
            N::Interrupted,
            N::MalformedAnswer(p),
            N::AnswerTooLong,
            N::Truncated,
            N::Refused(p),
        ];
        for notice in notices {
            let view = AiPanelView {
                open: true,
                selected: None,
                providers: ProviderKind::ALL.map(|k| (k, KeyState::Configured)),
                turns: vec![],
                sending: false,
                notice: Some(notice),
            };
            let script = encode_ai(&view, false).expect("encode");
            let code = script
                .split("\"code\":\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .expect("code");
            assert!(CHROME_HTML.contains(&format!("  {code}: \"")), "{code}");
        }
    }

    const OTHER: &str = "https://a.test/";

    #[test]
    fn only_initial_load_is_admitted() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit(CHROME_URI));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn foreign_first_call_disarms_the_gate() {
        let gate = InitialLoadOnly::default();
        assert!(!gate.admit(OTHER));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn near_misses_are_refused() {
        for uri in ["about:blank#x", "", "ABOUT:BLANK"] {
            assert!(!InitialLoadOnly::default().admit(uri), "{uri}");
        }
    }

    #[test]
    fn armed_twice_admits_two_loads() {
        let gate = InitialLoadOnly::default();
        gate.rearm();
        assert!(gate.admit(CHROME_URI));
        assert!(gate.admit(CHROME_URI));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn a_refusal_consumes_an_admission() {
        let gate = InitialLoadOnly::default();
        assert!(!gate.admit(OTHER));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn rearm_admits_exactly_one_more_load() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit(CHROME_URI));
        gate.rearm();
        assert!(gate.admit(CHROME_URI));
        assert!(!gate.admit(CHROME_URI));
        gate.rearm();
        assert!(!gate.admit(OTHER));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn failed_load_leaves_no_admission() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit(CHROME_URI)); // initial load done
        assert_eq!(gate.rearm_for(|| Err::<(), _>("boom")), Err("boom"));
        assert!(!gate.admit(CHROME_URI));
    }

    #[test]
    fn successful_load_admits_exactly_once() {
        let gate = InitialLoadOnly::default();
        assert!(gate.admit(CHROME_URI));
        assert_eq!(gate.rearm_for(|| Ok::<_, ()>(())), Ok(()));
        assert!(gate.admit(CHROME_URI));
        assert!(!gate.admit(CHROME_URI));
    }

    /// Arbitrary strings plus strings close to `about:blank` (suffix, prefix, case change).
    fn near_or_any_uri() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::strategy::Strategy;
        proptest::prop_oneof![
            ".*",
            ".+".prop_map(|s| format!("{CHROME_URI}{s}")),
            ".+".prop_map(|s| format!("{s}{CHROME_URI}")),
            "[aA][bB][oO][uU][tT]:[bB][lL][aA][nN][kK]",
        ]
    }

    #[derive(Debug, Clone)]
    enum Op {
        Rearm,
        Admit(String),
    }

    fn op() -> impl proptest::strategy::Strategy<Value = Op> {
        use proptest::strategy::Strategy;
        proptest::prop_oneof![
            proptest::strategy::Just(Op::Rearm),
            near_or_any_uri().prop_map(Op::Admit),
            proptest::strategy::Just(Op::Admit(CHROME_URI.to_owned())),
        ]
    }

    proptest::proptest! {
        #[test]
        fn gate_mirrors_a_counter(ops in proptest::collection::vec(op(), 0..40)) {
            let gate = InitialLoadOnly::default();
            let mut model = 1_u32;
            for op in ops {
                match op {
                    Op::Rearm => { gate.rearm(); model = model.saturating_add(1); }
                    Op::Admit(uri) => {
                        proptest::prop_assert_eq!(gate.admit(&uri), model > 0 && uri == CHROME_URI);
                        model = model.saturating_sub(1);
                    }
                }
            }
        }

        #[test]
        fn foreign_uri_is_refused_then_gate_stays_shut(uri in near_or_any_uri()) {
            proptest::prop_assume!(uri != CHROME_URI);
            let gate = InitialLoadOnly::default();
            proptest::prop_assert!(!gate.admit(&uri));
            proptest::prop_assert!(!gate.admit(CHROME_URI));
        }
    }

    #[test]
    fn lose_keeps_later_scripts_until_the_next_finish() {
        let l = loaded();
        assert!(l.is_loaded());
        l.lose();
        assert!(!l.is_loaded());
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        l.start();
        assert_eq!(l.finish(), ["r;"]);
    }

    #[test]
    fn restart_on_a_loaded_page_goes_pending_and_keeps_later_scripts() {
        let l = loaded();
        l.restart();
        assert!(!l.is_loaded());
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        l.start();
        assert_eq!(l.finish(), ["r;"]);
    }

    #[test]
    fn restart_twice_keeps_what_was_kept() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        l.start();
        l.restart();
        l.restart();
        assert!(!l.is_loaded());
        l.start();
        assert_eq!(l.finish(), ["r;"]);
    }

    #[test]
    fn lose_drops_what_was_kept_for_the_dead_page() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Render, "old;".into()), None);
        l.lose();
        l.start();
        assert_eq!(l.finish(), Vec::<String>::new());
    }

    #[test]
    fn render_before_load_is_kept_until_finished() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Render, "a;".into()), None);
        assert_eq!(l.submit(Slot::Render, "b;".into()), None);
        l.start();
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
        l.start();
        assert_eq!(l.finish(), ["r;", "h2;"]);
    }

    #[test]
    fn keys_follow_history_before_load() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Keys, "k;".into()), None);
        assert_eq!(l.submit(Slot::History, "h;".into()), None);
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        l.start();
        assert_eq!(l.finish(), ["r;", "h;", "k;"]);
    }

    #[test]
    fn ai_follows_keys_before_load() {
        let l = Loading::default();
        assert_eq!(l.submit(Slot::Ai, "a;".into()), None);
        assert_eq!(l.submit(Slot::Keys, "k;".into()), None);
        l.start();
        assert_eq!(l.finish(), ["k;", "a;"]);
    }

    fn loaded() -> Loading {
        let l = Loading::default();
        l.start();
        l.finish();
        l
    }

    fn open_ai() -> AiPanelView<'static> {
        use vigie_app::keys_view::KeyState;
        AiPanelView {
            open: true,
            selected: None,
            providers: ProviderKind::ALL.map(|k| (k, KeyState::Configured)),
            turns: vec![],
            sending: false,
            notice: None,
        }
    }

    /// #741 AC4: an open panel replayed onto a rebuilt page, and every AI script kept after it
    /// during the same load, is marked rebuilt (a stream end or a dock render after the replay).
    #[test]
    fn ai_script_kept_after_a_replay_stays_rebuilt_whatever_render_comes_last() {
        let l = loaded();
        l.restart();
        for replay in [true, false] {
            let script = ai_script(&l, &open_ai(), replay).expect("encode");
            assert!(script.contains("\"rebuilt\":true"), "{script}");
            assert_eq!(l.submit(Slot::Ai, script), None);
        }
        l.start();
        let flushed = l.finish();
        assert_eq!(flushed.len(), 1);
        assert!(flushed[0].contains("\"rebuilt\":true"), "{flushed:?}");
    }

    /// Close then open by chord after a replay, before `Finished`: the open takes the focus.
    #[test]
    fn a_chord_close_then_open_after_a_replay_is_not_rebuilt() {
        let l = loaded();
        l.restart();
        let closed = AiPanelView {
            open: false,
            ..open_ai()
        };
        ai_script(&l, &open_ai(), true).expect("encode");
        ai_script(&l, &closed, false).expect("encode");
        let script = ai_script(&l, &open_ai(), false).expect("encode");
        assert!(script.contains("\"rebuilt\":false"), "{script}");
    }

    /// The mark ends with the load, whichever way the load ends.
    #[test]
    fn the_replay_mark_does_not_survive_a_finish_or_a_lose_then_restart() {
        let ends: [fn(&Loading); 2] = [Loading::lose, |l| {
            l.start();
            l.finish();
        }];
        for end in ends {
            let l = Loading::default();
            ai_script(&l, &open_ai(), true).expect("encode");
            end(&l);
            l.restart();
            let script = ai_script(&l, &open_ai(), false).expect("encode");
            assert!(script.contains("\"rebuilt\":false"), "{script}");
        }
    }

    /// #765: a chord open during a load, first or reload, is not a replay and takes the focus.
    #[test]
    fn ai_script_that_is_not_a_replay_is_not_rebuilt_during_a_load() {
        let first = Loading::default();
        let reload = loaded();
        reload.restart();
        for l in [&first, &reload] {
            let script = ai_script(l, &open_ai(), false).expect("encode");
            assert!(script.contains("\"rebuilt\":false"), "{script}");
        }
    }

    /// A replay of a closed panel does not mark the later chord open.
    #[test]
    fn a_chord_open_after_a_replay_of_a_closed_panel_is_not_rebuilt() {
        let l = loaded();
        l.restart();
        let closed = AiPanelView {
            open: false,
            ..open_ai()
        };
        ai_script(&l, &closed, true).expect("encode");
        let script = ai_script(&l, &open_ai(), false).expect("encode");
        assert!(script.contains("\"rebuilt\":false"), "{script}");
    }

    /// The crash path: `lose()` then a replay and a reload.
    #[test]
    fn a_replay_after_lose_is_rebuilt_and_the_mark_ends_with_the_load() {
        let l = loaded();
        l.lose();
        let script = ai_script(&l, &open_ai(), true).expect("encode");
        assert!(script.contains("\"rebuilt\":true"), "{script}");
        l.start();
        l.finish();
        let after = ai_script(&l, &open_ai(), false).expect("encode");
        assert!(after.contains("\"rebuilt\":false"), "{after}");
    }

    #[test]
    fn ai_script_on_a_loaded_page_is_not_rebuilt() {
        let script = ai_script(&loaded(), &open_ai(), false).expect("encode");
        assert!(script.contains("\"rebuilt\":false"), "{script}");
    }

    #[test]
    fn stray_finish_after_restart_stays_pending() {
        let l = loaded();
        l.restart();
        assert_eq!(l.finish(), Vec::<String>::new());
        assert!(!l.is_loaded());
    }

    #[test]
    fn stray_finish_before_start_keeps_the_render() {
        let l = loaded();
        l.restart();
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        assert_eq!(l.finish(), Vec::<String>::new());
        l.start();
        assert_eq!(l.finish(), ["r;"]);
        assert!(l.is_loaded());
    }

    #[test]
    fn render_comes_out_once_after_start_then_finish() {
        let l = loaded();
        l.restart();
        assert_eq!(l.submit(Slot::Render, "r;".into()), None);
        l.start();
        assert_eq!(l.finish(), ["r;"]);
        assert_eq!(l.finish(), Vec::<String>::new());
    }

    #[test]
    fn finish_without_start_after_lose_is_not_loaded() {
        let l = loaded();
        l.lose();
        assert_eq!(l.finish(), Vec::<String>::new());
        assert!(!l.is_loaded());
    }

    #[test]
    fn second_finish_after_start_changes_nothing() {
        let l = loaded();
        l.start();
        assert_eq!(l.finish(), Vec::<String>::new());
        assert!(l.is_loaded());
    }

    #[test]
    fn lose_between_start_and_finish_is_not_loaded() {
        let l = Loading::default();
        l.start();
        l.lose();
        assert_eq!(l.finish(), Vec::<String>::new());
        assert!(!l.is_loaded());
    }

    #[test]
    fn requested_api_termination_is_not_a_loss() {
        let requested = Cell::new(true);
        assert!(!lost_reported(
            WebProcessTerminationReason::TerminatedByApi,
            &requested
        ));
        assert!(!requested.get());
    }

    #[test]
    fn unrequested_api_termination_is_a_loss() {
        let requested = Cell::new(false);
        assert!(lost_reported(
            WebProcessTerminationReason::TerminatedByApi,
            &requested
        ));
    }

    #[test]
    fn other_reasons_are_losses_and_leave_the_flag() {
        for reason in [
            WebProcessTerminationReason::Crashed,
            WebProcessTerminationReason::ExceededMemoryLimit,
        ] {
            let requested = Cell::new(true);
            assert!(lost_reported(reason, &requested));
            assert!(requested.get());
        }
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
