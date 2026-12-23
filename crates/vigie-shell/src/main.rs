//! Racine de composition : une fenêtre tao, la barre d'onglets et les vues de page (ADR-0006).

mod ai;
mod ai_dock;
mod ai_send;
mod ai_step;
mod appearance;
mod args;
mod clock;
mod deadline;
mod events;
mod history;
mod keys;
mod ready;
mod signals;

use std::io::{self, Write};
use std::mem::{Discriminant, discriminant};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use tao::dpi::{LogicalSize, PhysicalSize};
use tao::error::OsError;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::platform::unix::WindowExtUnix;
use tao::window::{Window, WindowBuilder};
use vigie_adapter_config::{TomlAppearanceStore, TomlSettings};
use vigie_adapter_keyring::KeyringStore;
use vigie_adapter_portal::{CALL_BOUND, PortalColorScheme};
use vigie_adapter_sqlite::data_path;
use vigie_adapter_wry::{
    ChromeError, EnvironmentError, ViewHost, WryChrome, WryPageEngine, X11Environment,
    on_panel_toggle,
};
use vigie_app::ai_panel::{AiPanel, AiPanelView};
use vigie_app::appearance::{AppearanceSession, ColorScheme};
use vigie_app::browse::{BrowseError, Browser};
use vigie_app::design::Px;
use vigie_app::keys_view::KeysView;
use vigie_app::layout::{LayoutError, PanelState, layout};
use vigie_app::ports::{
    ColorSchemeError, ColorSchemeSource, PageArea, PageEngine, PageEngineError, Settings,
};
use vigie_app::ui_command::{AiCommand, KeyCommand, UiCommand};

use crate::ai::AiWorker;
use crate::ai_dock::{Dock, Focus, close, dock_step, wanted};
use crate::ai_step::{AiStep, ai_step};
use crate::appearance::{Look, card_margin, paint};
use crate::args::{Args, ArgsError, parse_args};
use crate::deadline::spawn_after;
use crate::events::{
    KeysGate, KeysStep, RebuildBudget, ReloadTicket, ReloadWatch, ShellEvent, Shown,
    appearance_step, applied_lines, apply, keys_step,
};
use crate::history::{compose_history, unavailable_line};
use crate::keys::{
    KeysWorker, dispatch, dispatch_panel, spawn_keys_worker, unavailable, worker_or_unavailable,
};
use crate::ready::{ReadyMarker, emit, log_ai_event};
use crate::signals::{SignalsError, spawn_signal_watcher};

/// Erreur racine : une variante par code de sortie.
#[derive(Debug, thiserror::Error)]
enum ShellError {
    #[error(transparent)]
    Args(#[from] ArgsError),
    #[error(transparent)]
    Environment(#[from] EnvironmentError),
    #[error("création de la fenêtre : {0}")]
    Window(#[from] OsError),
    #[error("the window has no default box to host the views")]
    NoWindowBox,
    #[error(transparent)]
    Browse(#[from] BrowseError),
    #[error(transparent)]
    Engine(#[from] PageEngineError),
    #[error(transparent)]
    Chrome(#[from] ChromeError),
    #[error("mise en page : {0}")]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Signals(#[from] SignalsError),
    /// The interface view died more often than the rebuild budget allows (ADR-0012).
    #[error("interface lost: rebuild budget spent")]
    InterfaceLost,
}

impl ShellError {
    fn exit_status(&self) -> u8 {
        match self {
            Self::Args(_) => 2,
            Self::Environment(_) => 3,
            Self::Window(_)
            | Self::NoWindowBox
            | Self::Browse(_)
            | Self::Engine(_)
            | Self::Chrome(_)
            | Self::Layout(_)
            | Self::Signals(_)
            | Self::InterfaceLost => 1,
        }
    }

    fn exit_code(&self) -> ExitCode {
        ExitCode::from(self.exit_status())
    }
}

/// Écrit un message sur stderr ; un échec d'écriture n'a nulle part où être signalé.
pub(crate) fn report(message: &dyn std::fmt::Display) {
    writeln!(io::stderr(), "{}{message}", ready::LINE_PREFIX).ok();
}

/// Hands an event to the loop; reports each failed send.
fn forward<E>(
    send: impl FnOnce(ShellEvent) -> Result<(), E>,
    event: ShellEvent,
    on_closed: impl FnOnce(&dyn std::fmt::Display),
) {
    if send(event).is_err() {
        on_closed(&"boucle d'événements fermée");
    }
}

/// The window's inner size in logical (CSS) pixels: the unit of `layout` and of the chrome CSS.
/// Physical pixels exist only here, at the tao boundary.
fn logical_size(window: &Window) -> LogicalSize<u32> {
    to_logical(window.inner_size(), window.scale_factor())
}

/// Physical to logical size; `dpi` rounds, so no cast is needed.
fn to_logical(physical: PhysicalSize<u32>, scale: f64) -> LogicalSize<u32> {
    physical.to_logical(scale)
}

/// Fits the bar and the pages in the window; a failure is reported without stopping the shell.
/// A layout error is reported once per episode: `episode` holds its kind until a valid size.
fn fit(
    engine: &mut impl PageEngine,
    set_chrome: impl FnOnce(PageArea),
    size: LogicalSize<u32>,
    state: PanelState,
    margin: Px,
    episode: &mut Option<Discriminant<LayoutError>>,
    mut report: impl FnMut(&dyn std::fmt::Display),
) -> Option<PanelState> {
    match layout(size.width, size.height, state, margin) {
        Ok(l) => {
            *episode = None;
            if let Err(error) = engine.set_page_area(l.pages) {
                report(&error);
            }
            set_chrome(l.chrome);
            Some(l.panel)
        }
        Err(error) => {
            let kind = discriminant(&error);
            if *episode != Some(kind) {
                report(&error);
            }
            *episode = Some(kind);
            None
        }
    }
}

/// Fits the window and reports a failure on stderr. Returns the panel state actually applied.
fn on_resize(
    engine: &mut impl PageEngine,
    set_chrome: impl FnOnce(PageArea),
    size: LogicalSize<u32>,
    state: PanelState,
    margin: Px,
    episode: &mut Option<Discriminant<LayoutError>>,
) -> Option<PanelState> {
    fit(engine, set_chrome, size, state, margin, episode, report)
}

/// Whether the layout did not apply `Open` to a panel that is open: it closed it (#726), or
/// the window is too narrow for any layout.
fn forced_closed(panel: &AiPanel, applied: Option<PanelState>) -> bool {
    panel.is_open() && applied != Some(PanelState::Open)
}

/// Makes the panel flag follow the layout actually applied: an open the window cannot hold is
/// refused (ADR-0013).
fn follow_layout(panel: &mut AiPanel, applied: Option<PanelState>) {
    if forced_closed(panel, applied) {
        panel.set_open(false);
    }
}

/// Redraws the interface after a rebuild: the tabs first, then the whole AI panel (the keys
/// come back when the interface asks for them).
fn replay_interface(
    panel: &AiPanel,
    refresh_tabs: impl FnOnce(),
    render: impl FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
) {
    refresh_tabs();
    draw_ai(AiStep::Render, panel, render, |_| Ok(()));
}

/// How long an interface being loaded may take to finish loading before it counts as lost.
/// Not measured: the page is inline, so the time is a web process spawn (ADR-0012 §2).
const RELOAD_DEADLINE: Duration = Duration::from_secs(10);

/// What an event asks of the interface view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovery {
    /// Not a matter of the interface view.
    NotChrome,
    /// A deadline that is void, or whose page is loaded.
    Void,
    /// The web process died: reload.
    Lost,
    /// The current deadline expired on an unloaded page: restart the web process.
    Hung,
}

/// The one recovery path of the interface view: spends a rebuild, then restarts the web
/// process for `Hung` or reloads for `Lost`, starts the timer of the new load's deadline and
/// calls `on_rebuilt`. `None`: not a matter of the interface view. `Void` asks for nothing.
fn recover_chrome(
    recovery: Recovery,
    budget: &mut RebuildBudget,
    watch: &mut ReloadWatch,
    reload: impl FnOnce() -> Result<(), ChromeError>,
    restart: impl FnOnce() -> Result<(), ChromeError>,
    start_timer: impl FnOnce(ReloadTicket),
    on_rebuilt: impl FnOnce(),
) -> Option<Result<(), ShellError>> {
    match recovery {
        Recovery::NotChrome => None,
        Recovery::Void => Some(Ok(())),
        Recovery::Lost => Some(rebuild_chrome(
            budget,
            watch,
            reload,
            start_timer,
            on_rebuilt,
        )),
        Recovery::Hung => Some(rebuild_chrome(
            budget,
            watch,
            restart,
            start_timer,
            on_rebuilt,
        )),
    }
}

/// Spends a rebuild for `rebuild`, then arms and starts the new load's deadline.
fn rebuild_chrome(
    budget: &mut RebuildBudget,
    watch: &mut ReloadWatch,
    rebuild: impl FnOnce() -> Result<(), ChromeError>,
    start_timer: impl FnOnce(ReloadTicket),
    on_rebuilt: impl FnOnce(),
) -> Result<(), ShellError> {
    if !budget.allow() {
        return Err(ShellError::InterfaceLost);
    }
    rebuild()?;
    start_timer(watch.arm());
    on_rebuilt();
    Ok(())
}

/// Arms the deadline of the first load and starts its timer.
fn guard_first_load(watch: &mut ReloadWatch, start_timer: impl FnOnce(ReloadTicket)) {
    start_timer(watch.arm());
}

/// Classifies `event` for the recovery of the interface view.
fn reload_wanted(
    event: &Event<'_, ShellEvent>,
    watch: &mut ReloadWatch,
    loaded: impl FnOnce() -> bool,
) -> Recovery {
    let Event::UserEvent(event) = event else {
        return Recovery::NotChrome;
    };
    match event {
        ShellEvent::ChromeLost => Recovery::Lost,
        ShellEvent::ChromeReloadDue(ticket) if watch.expired(*ticket, loaded()) => Recovery::Hung,
        ShellEvent::ChromeReloadDue(_) => Recovery::Void,
        ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::KeysStopped
        | ShellEvent::Ai(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown => Recovery::NotChrome,
    }
}

/// Starts the timer that reports `ticket`'s deadline to the loop.
fn start_deadline_timer<E>(
    delay: Duration,
    ticket: ReloadTicket,
    send: impl FnOnce(ShellEvent) -> Result<(), E> + Send + 'static,
) {
    let armed = spawn_after(delay, move || {
        forward(send, ShellEvent::ChromeReloadDue(ticket), report);
    });
    // Not fatal: without the timer the session runs unguarded.
    if let Err(error) = armed {
        report(&format_args!("reload deadline: {error}"));
    }
}

/// Gives the AI panel a key snapshot and redraws it. A key command's `notice` is reported to
/// the panel once, here: only an answer to a command carries one, so a refresh, a reopen or a
/// replay never does.
fn feed_panel(
    panel: &mut AiPanel,
    view: &KeysView,
    render: impl FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
) {
    panel.set_keys(view.clone());
    if let Some(notice) = view.notice {
        panel.key_action(notice);
    }
    draw_ai(AiStep::Render, panel, render, |_| Ok(()));
}

/// When the panel is open, asks the keychain worker for its key states (its own route).
fn read_panel_keys(
    panel: &mut AiPanel,
    keys: &mut Option<KeysWorker>,
    render: impl FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
) {
    if panel.is_open()
        && let Some(view) = dispatch_panel(keys, report)
    {
        feed_panel(panel, &view, render);
    }
}

/// Carries out a decided "AI keys" step; `render` draws a view for the given opening, and
/// `render_panel` the AI panel once it has the snapshot.
fn run_keys_step(
    step: KeysStep,
    gate: &KeysGate,
    keys: &mut Option<KeysWorker>,
    panel: &mut AiPanel,
    render: impl Fn(&KeysView, u64),
    render_panel: impl FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
) {
    match step {
        KeysStep::Send(generation, command) => {
            if let Some(view) = dispatch(keys, generation, command, report) {
                render(&view, gate.opening(generation));
                feed_panel(panel, &view, render_panel);
            }
        }
        KeysStep::Render(generation, view) => {
            render(&view, gate.opening(generation));
            feed_panel(panel, &view, render_panel);
        }
        KeysStep::Panel(view) => feed_panel(panel, &view, render_panel),
        KeysStep::WorkerStopped { open, generation } => {
            // Already dropped by a failed send: that path rendered its own view.
            if keys.take().is_some() {
                report(&"keys: worker stopped");
                // Which command was lost is unknown: show the unavailable view.
                if open && let Some(view) = unavailable(KeyCommand::Open, &mut report) {
                    render(&view, gate.opening(generation));
                }
            }
        }
        KeysStep::Ignore => {}
    }
}

/// Starts the reload deadline timer of a ticket; its expiry reaches the loop through `proxy`.
fn timer_starter(proxy: EventLoopProxy<ShellEvent>) -> impl Fn(ReloadTicket) {
    move |ticket| {
        let proxy = proxy.clone();
        start_deadline_timer(RELOAD_DEADLINE, ticket, move |e| proxy.send_event(e));
    }
}

/// Calls `write` on the page event that completes the ready marker.
fn mark_ready(
    marker: &mut ReadyMarker,
    event: &ShellEvent,
    write: impl FnOnce() -> io::Result<()>,
) {
    if let ShellEvent::Page(page) = event
        && marker.on_event(&page.kind)
    {
        // Un échec d'écriture sur stdout n'a nulle part où être signalé.
        write().ok();
    }
}

/// Builds the AI worker on demand; its events reach the loop through `proxy`.
fn ai_worker_factory(proxy: EventLoopProxy<ShellEvent>) -> impl Fn() -> AiWorker {
    move || {
        let proxy = proxy.clone();
        AiWorker::new(
            move |event| forward(|e| proxy.send_event(e), event.into(), report),
            |line| report(&line),
        )
    }
}

/// Draws a decided AI step; a failure is reported, not fatal.
fn draw_ai(
    step: AiStep,
    panel: &AiPanel,
    render: impl FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
    append: impl FnOnce(&str) -> Result<(), ChromeError>,
) {
    match step {
        AiStep::Render => render(&panel.view()),
        AiStep::Append(text) => append(&text),
        AiStep::Nothing => Ok(()),
    }
    .unwrap_or_else(|e| report(&e));
}

/// Applies a browser event and reports what it printed; the caller refreshes the interface.
fn apply_event(
    browser: &mut Browser,
    engine: &mut dyn PageEngine,
    shown: &mut Shown,
    event: ShellEvent,
    history_path: Option<&std::path::Path>,
) {
    let recovering = matches!(&event, ShellEvent::Ui(Ok(UiCommand::HistoryRecover)));
    let applied = apply(browser, engine, event);
    // A recovery's own line is the one for this attempt: no second one from the status.
    if recovering {
        shown.settle_history_status(browser);
    }
    for line in applied_lines(recovering, applied, history_path) {
        report(&line);
    }
}

/// What an open, a close or a resize needs from the window, as closures so it runs without one.
struct Surface<'a, E, C, R, F, G> {
    engine: &'a mut E,
    size: LogicalSize<u32>,
    /// Margin around the pages: the card's, or none.
    margin: Px,
    episode: &'a mut Option<Discriminant<LayoutError>>,
    set_chrome: C,
    render: R,
    /// Gives the keyboard focus back to the page view.
    focus: F,
    /// Hands the keyboard to the interface view.
    focus_interface: G,
}

/// Fits the window to the panel's state; a layout that closed an open panel closes it for real,
/// as a close from the panel does.
fn on_window_resized<E, C, R, F, G>(mut surface: Surface<'_, E, C, R, F, G>, panel: &mut AiPanel)
where
    E: PageEngine,
    C: FnMut(PageArea),
    R: FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
    F: FnOnce(&mut E) -> Result<(), PageEngineError>,
    G: FnOnce() -> Result<(), ChromeError>,
{
    let applied = on_resize(
        surface.engine,
        &mut surface.set_chrome,
        surface.size,
        wanted(panel),
        surface.margin,
        surface.episode,
    );
    if forced_closed(panel, applied) {
        on_dock(&close(panel), surface, panel);
    }
}

/// Applies an open or a close: the layout, the panel view, then the focus the dock asks for
/// (back to the page, or to the interface once the panel is open). A failure is reported, not fatal.
fn on_dock<E, C, R, F, G>(
    dock: &Dock,
    Surface {
        engine,
        size,
        margin,
        episode,
        set_chrome,
        render,
        focus,
        focus_interface,
    }: Surface<'_, E, C, R, F, G>,
    panel: &mut AiPanel,
) where
    E: PageEngine,
    C: FnOnce(PageArea),
    R: FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError>,
    F: FnOnce(&mut E) -> Result<(), PageEngineError>,
    G: FnOnce() -> Result<(), ChromeError>,
{
    let applied = on_resize(engine, set_chrome, size, dock.state, margin, episode);
    follow_layout(panel, applied);
    draw_ai(AiStep::Render, panel, render, |_| Ok(()));
    // A refused open (window too narrow) leaves the focus where it was, e.g. in the URL bar:
    // nothing appeared, so the keyboard does not move. A resize that closes an open panel is
    // different: the focused panel is gone, so the page takes the focus (`Focus::Page`).
    match dock.focus {
        Focus::Keep => {}
        Focus::Page => {
            if let Err(error) = focus(engine) {
                report(&error);
            }
        }
        Focus::Interface => {
            if panel.is_open()
                && let Err(error) = focus_interface()
            {
                report(&error);
            }
        }
    }
}

/// The window's side of [`Surface`]: the real engine, chrome and window. A macro, not a
/// function: the closures keep their own types.
macro_rules! surface {
    ($engine:expr, $browser:expr, $chrome:expr, $window:expr, $look:expr) => {
        Surface {
            engine: &mut $engine,
            size: logical_size(&$window),
            margin: $look.margin(),
            episode: &mut $look.episode,
            set_chrome: |a| $chrome.set_area(a),
            render: |v: &AiPanelView<'_>| $chrome.render_ai(v),
            focus: |e: &mut WryPageEngine| {
                $browser.active_id().map_or(Ok(()), |tab| e.focus_view(tab))
            },
            focus_interface: || $chrome.focus(),
        }
    };
}

/// Brings the interface up to date with the browser; failures are reported. A macro, like
/// [`surface!`]: the closures stay inline in the loop that owns the window.
macro_rules! refresh_all {
    ($shown:expr, $browser:expr, $chrome:expr, $window:expr) => {
        $shown.refresh_all(
            &$browser,
            (
                |rows: &[_], bar: &_| $chrome.render(rows, bar),
                |title: &str| $window.set_title(title),
            ),
            (
                |view: Option<&_>| $chrome.render_history(view),
                |error| report(&unavailable_line(error)),
            ),
            report,
        )
    };
}

/// A browser event: marks the ready line and applies the event. A
/// macro, like [`surface!`]: the closures stay inline in the loop that owns the window.
macro_rules! browse {
    ($marker:expr, $browser:expr, $engine:expr, $shown:expr, $event:expr, $history:expr) => {
        mark_ready(&mut $marker, &$event, || emit(&mut io::stdout()));
        apply_event(
            &mut $browser,
            &mut $engine,
            &mut $shown,
            $event,
            $history.as_deref(),
        );
    };
}

/// Tout ce que la boucle d'événements possède.
/// Any drop order of `window`, `engine` and `chrome` is safe: `run_drop_order` in the wry adapter's
/// `tests/x11.rs` checks every permutation.
struct Shell {
    event_loop: EventLoop<ShellEvent>,
    window: Rc<Window>,
    /// The title the window was built with, before the first tab opened.
    window_title: String,
    engine: WryPageEngine,
    chrome: WryChrome,
    browser: Browser,
    marker: ReadyMarker,
    /// `None` when the thread could not start: browsing runs without the AI keys view.
    keys: Option<KeysWorker>,
    /// Read for the default AI provider on the first panel opening.
    settings: TomlSettings,
    look: Look,
    /// Where the history file lives; `None` when the environment gives no usable location.
    history_path: Option<std::path::PathBuf>,
}

/// Starts following the OS scheme and returns the first reading. Every result also reaches the
/// loop as `ShellEvent::Scheme`, the first one included: applying the same reading twice is a
/// no-op for the session.
fn follow_scheme(proxy: EventLoopProxy<ShellEvent>) -> Result<ColorScheme, ColorSchemeError> {
    let first = Box::new(PortalColorScheme::new(CALL_BOUND)).follow(Box::new(move |r| {
        follow_flow(&proxy.send_event(ShellEvent::Scheme(r)))
    }));
    initial_scheme(first)
}

/// Keep following while the loop takes the readings; stop once it is gone.
fn follow_flow<E>(sent: &Result<(), E>) -> std::ops::ControlFlow<()> {
    match sent {
        Ok(()) => std::ops::ControlFlow::Continue(()),
        Err(_) => std::ops::ControlFlow::Break(()),
    }
}

/// A missed startup wait is Light without a notice; only an `Err` earns one (ADR-0016 §6).
fn initial_scheme(
    first: Option<Result<ColorScheme, ColorSchemeError>>,
) -> Result<ColorScheme, ColorSchemeError> {
    first.unwrap_or(Ok(ColorScheme::Light))
}

fn start(args: &Args) -> Result<Shell, ShellError> {
    // Avant `EventLoop::new()` : tao panique sans display.
    let env = X11Environment::check()?;
    let event_loop = EventLoopBuilder::<ShellEvent>::with_user_event().build();
    // Early, so a signal during startup also ends in a clean exit.
    let signal_proxy = event_loop.create_proxy();
    spawn_signal_watcher(move || {
        forward(|e| signal_proxy.send_event(e), ShellEvent::Shutdown, report);
    })?;
    // Lue une seule fois, avant la fenêtre ; une configuration invalide n'est pas fatale.
    let settings = TomlSettings::from_env();
    let search = settings.search_engine().unwrap_or_else(|e| {
        report(&e);
        None
    });
    let browser = Browser::new().with_search_engine(search);
    let (xdg, home) = (std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"));
    let history_path = data_path(xdg.as_deref(), home.as_deref());
    let mut browser = compose_history(browser, &settings, xdg.as_deref(), home.as_deref(), report);
    let window_title = browser.window_title();
    let window = Rc::new(
        WindowBuilder::new()
            .with_title(&window_title)
            .build(&event_loop)?,
    );
    let host = ViewHost::new(
        env.clone(),
        window.default_vbox().ok_or(ShellError::NoWindowBox)?,
    );
    let store = TomlAppearanceStore::from_env();
    let session = AppearanceSession::new(
        appearance::load_logged(&store, &mut io::stderr()),
        follow_scheme(event_loop.create_proxy()),
    );
    let first = session.shown();
    let size = logical_size(&window);
    let areas = layout(
        size.width,
        size.height,
        PanelState::Closed,
        card_margin(first.card),
    )?;
    let (page_proxy, ui_proxy, lost_proxy) = (
        event_loop.create_proxy(),
        event_loop.create_proxy(),
        event_loop.create_proxy(),
    );
    // The keychain is not queried here: the first `keys_open` does, on the worker.
    let keys = worker_or_unavailable(
        spawn_keys_worker(KeyringStore::new(), event_loop.create_proxy()),
        report,
    );
    let mut engine = WryPageEngine::new(
        env.clone(),
        host.clone(),
        Rc::new(move |event| {
            forward(
                |e| page_proxy.send_event(e),
                ShellEvent::Page(event),
                report,
            );
        }),
    );
    // La zone des pages avant la première vue (#81).
    engine.set_page_area(areas.pages)?;
    match &args.url {
        Some(url) => browser.open_page(&mut engine, url)?,
        None => browser.open_blank(&mut engine)?,
    };
    let chrome = WryChrome::new(
        env,
        host.clone(),
        areas.chrome,
        Rc::new(move |command| {
            forward(|e| ui_proxy.send_event(e), ShellEvent::Ui(command), report);
        }),
        Rc::new(move || {
            forward(|e| lost_proxy.send_event(e), ShellEvent::ChromeLost, report);
        }),
        first.theme,
        first.accent,
    )?;
    // The first batch: the document already loads in this theme, `setAppearance` is idempotent.
    paint(&host, first);
    chrome.set_appearance(first.theme, first.accent)?;
    chrome.render_appearance(&session.view())?;
    chrome.render(&browser.tab_bar(), &browser.address_bar())?;
    let mut marker = ReadyMarker::new(args.ready_marker);
    if marker.on_start(args.url.is_some()) {
        // Un échec d'écriture sur stdout n'a nulle part où être signalé.
        emit(&mut io::stdout()).ok();
    }
    Ok(Shell {
        event_loop,
        window,
        window_title,
        engine,
        chrome,
        browser,
        marker,
        keys,
        settings,
        look: Look::new(session, store, host),
        history_path,
    })
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            report(&error);
            return ShellError::from(error).exit_code();
        }
    };
    // Diagnostic mode: no window, no event loop.
    match args.ai_send {
        Some(provider) => ai_send::run(provider),
        None => run_window(&args),
    }
}

/// What the chord does: posts the AI panel toggle to the loop.
fn toggle_poster(proxy: EventLoopProxy<ShellEvent>) -> impl Fn() + 'static {
    move || {
        forward(
            |e| proxy.send_event(e),
            ShellEvent::Ui(Ok(UiCommand::Ai(AiCommand::Toggle))),
            report,
        );
    }
}

/// Guards the first load, hooks the panel chord (never disconnected), returns the deadline timer.
fn arm(
    event_loop: &EventLoop<ShellEvent>,
    window: &Window,
    watch: &mut ReloadWatch,
) -> impl Fn(ReloadTicket) + use<> {
    let start_timer = timer_starter(event_loop.create_proxy());
    guard_first_load(watch, &start_timer);
    drop(on_panel_toggle(
        window.gtk_window(),
        toggle_poster(event_loop.create_proxy()),
    ));
    start_timer
}

fn failed(error: &ShellError) -> ExitCode {
    report(error);
    error.exit_code()
}

/// The two chrome calls the appearance wiring needs: set the theme and accent, repaint the section.
/// A macro, not a function: closures are not mutated, and `run_window` is at the line limit.
macro_rules! look_io {
    ($chrome:expr) => {
        (
            |t, a| $chrome.set_appearance(t, a),
            |v| $chrome.render_appearance(&v),
        )
    };
}

type Guards = (KeysGate, RebuildBudget, ReloadWatch);

fn run_window(args: &Args) -> ExitCode {
    let Shell {
        event_loop,
        window,
        window_title,
        mut engine,
        chrome,
        mut browser,
        mut marker,
        mut keys,
        settings,
        mut look,
        history_path,
    } = match start(args) {
        Ok(shell) => shell,
        Err(error) => return failed(&error),
    };
    // The first render is already out, and an opening failure of the history was already logged.
    let mut shown = Shown::recorded(&browser, window_title);
    let (mut keys_gate, mut budget, mut watch) = Guards::default();
    // The first load is guarded like any reload: a hang is recovered by the same path.
    let start_timer = arm(&event_loop, &window, &mut watch);
    let (mut default_read, ai_lines) = (false, args.ready_marker); // 'static closure: no borrow of `args`
    // No worker until the first send: no thread, no keychain, no connection.
    let (mut ai, mut ai_worker) = (AiPanel::new(None), None::<AiWorker>);
    let new_ai_worker = ai_worker_factory(event_loop.create_proxy());
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let render_keys = |view: &_, n| chrome.render_keys(view, n).unwrap_or_else(|e| report(&e));
        let render_ai = |v: &AiPanelView<'_>| chrome.render_ai(v);
        let (set_look, render_look) = look_io!(chrome);
        if matches!(event, Event::UserEvent(ShellEvent::Shutdown)) {
            // Dropping the worker cancels a running send; do it before the loop exits.
            ai_worker = None;
            *flow = ControlFlow::Exit;
        } else if let Some(result) = recover_chrome(
            reload_wanted(&event, &mut watch, || chrome.is_loaded()),
            &mut budget,
            &mut watch,
            || look.recover(|t, a| chrome.reload(t, a)),
            || look.recover(|t, a| chrome.restart(t, a)),
            &start_timer,
            || {
                look.resend(set_look, render_look);
                keys_gate.reloaded();
                shown.reset();
                replay_interface(
                    &ai,
                    || refresh_all!(shown, browser, chrome, window),
                    |v| chrome.replay_ai(v),
                );
            },
        ) {
            if let Err(error) = result {
                report(&error);
                *flow = ControlFlow::ExitWithCode(i32::from(error.exit_status()));
            }
        } else if let Event::UserEvent(event) = event {
            log_ai_event(ai_lines, &event, &mut io::stderr()).ok(); // nowhere to report a failed write
            let event = match appearance_step(event) {
                Ok(step) => {
                    if look.step(set_look, render_look, step, report) {
                        on_window_resized(surface!(engine, browser, chrome, window, look), &mut ai);
                    }
                    return;
                }
                Err(event) => event,
            };
            let event = match keys_step(&mut keys_gate, event) {
                Ok(step) => {
                    run_keys_step(step, &keys_gate, &mut keys, &mut ai, render_keys, render_ai);
                    return;
                }
                Err(event) => event,
            };
            let event = match dock_step(&mut ai, &mut default_read, &settings, event) {
                Ok(dock) => {
                    on_dock(
                        &dock,
                        surface!(engine, browser, chrome, window, look),
                        &mut ai,
                    );
                    // After the layout: a refused open leaves no panel, so no keychain read.
                    read_panel_keys(&mut ai, &mut keys, render_ai);
                    return;
                }
                Err(event) => event,
            };
            let event = match ai_step(&mut ai, &mut ai_worker, &new_ai_worker, event) {
                Ok(step) => {
                    draw_ai(step, &ai, render_ai, |t| chrome.append_ai(t));
                    return;
                }
                Err(event) => event,
            };
            browse!(marker, browser, engine, shown, event, history_path);
            refresh_all!(shown, browser, chrome, window);
        } else if let Event::WindowEvent { event, .. } = event {
            if let WindowEvent::Resized(_) = event {
                on_window_resized(surface!(engine, browser, chrome, window, look), &mut ai);
            } else if matches!(event, WindowEvent::CloseRequested) {
                // Dropping the worker cancels a running send; do it before the loop exits.
                ai_worker = None;
                *flow = ControlFlow::Exit;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use crate::events::KeysGeneration;
    use vigie_app::ai::ProviderKind;
    use vigie_app::ports::{HistoryStep, PageArea, PageEngineError};
    use vigie_domain::{TabId, WebUrl};

    use super::*;

    #[test]
    fn a_missed_startup_wait_is_light_and_an_error_is_kept() {
        assert_eq!(initial_scheme(None), Ok(ColorScheme::Light));
        assert_eq!(
            initial_scheme(Some(Ok(ColorScheme::Dark))),
            Ok(ColorScheme::Dark)
        );
        assert_eq!(
            initial_scheme(Some(Err(ColorSchemeError::Unavailable))),
            Err(ColorSchemeError::Unavailable)
        );
    }

    #[test]
    fn following_stops_only_when_the_loop_is_gone() {
        use std::ops::ControlFlow;
        assert_eq!(follow_flow(&Ok::<(), ()>(())), ControlFlow::Continue(()));
        assert_eq!(follow_flow(&Err(())), ControlFlow::Break(()));
    }

    #[test]
    fn a_scale_2_window_lays_out_in_logical_pixels() {
        let size = to_logical(PhysicalSize::new(2048, 1536), 2.0);
        assert_eq!((size.width, size.height), (1024, 768));
    }

    #[test]
    fn scale_1_changes_nothing() {
        let size = to_logical(PhysicalSize::new(1024, 768), 1.0);
        assert_eq!((size.width, size.height), (1024, 768));
    }

    proptest::proptest! {
        #[test]
        fn layout_never_overflows_the_logical_window(
            w in 1_u32..=8192, h in 1_u32..=8192, scale in 1.0_f64..=3.0,
        ) {
            let size = to_logical(PhysicalSize::new(w, h), scale);
            if let Ok(l) = layout(size.width, size.height, PanelState::Closed, Px::new(0)) {
                let p = l.pages;
                proptest::prop_assert!(p.x().saturating_add(p.width()) <= size.width);
                proptest::prop_assert!(p.y().saturating_add(p.height()) <= size.height);
                let c = l.chrome;
                proptest::prop_assert!(c.x().saturating_add(c.width()) <= size.width);
                proptest::prop_assert!(c.y().saturating_add(c.height()) <= size.height);
            }
        }
    }

    /// Double qui enregistre les zones reçues ; le reste du port ne sert pas ici.
    #[derive(Default)]
    struct Recorder(Vec<PageArea>, bool);

    impl PageEngine for Recorder {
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
        fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError> {
            if self.1 {
                return Err(PageEngineError::Engine {
                    reason: "down".into(),
                });
            }
            self.0.push(area);
            Ok(())
        }
    }

    fn due(event: ShellEvent, watch: &mut ReloadWatch, loaded: bool) -> Recovery {
        reload_wanted(&Event::UserEvent(event), watch, || loaded)
    }

    /// What `recover_chrome` did: closures called in order, started ticket, result.
    type Done = (
        Vec<&'static str>,
        Option<ReloadTicket>,
        Option<Result<(), ShellError>>,
    );

    fn recovered(recovery: Recovery, budget: &mut RebuildBudget, watch: &mut ReloadWatch) -> Done {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut started = None;
        let result = recover_chrome(
            recovery,
            budget,
            watch,
            || {
                calls.borrow_mut().push("reload");
                Ok(())
            },
            || {
                calls.borrow_mut().push("restart");
                Ok(())
            },
            |t| {
                calls.borrow_mut().push("start_timer");
                started = Some(t);
            },
            || calls.borrow_mut().push("rebuilt"),
        );
        (calls.into_inner(), started, result)
    }

    #[test]
    fn lost_reloads_and_hung_restarts() {
        for (recovery, expected) in [(Recovery::Lost, "reload"), (Recovery::Hung, "restart")] {
            let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
            let old = watch.arm();
            let (called, started, result) = recovered(recovery, &mut budget, &mut watch);
            assert!(matches!(result, Some(Ok(()))));
            assert_eq!(called, vec![expected, "start_timer", "rebuilt"]);
            // One rebuild spent: two remain out of three.
            assert!(budget.allow());
            assert!(budget.allow());
            assert!(!budget.allow());
            let ticket = started.unwrap();
            assert!(!watch.expired(old, false));
            assert!(watch.expired(ticket, false));
        }
    }

    #[test]
    fn rebuild_runs_before_the_timer_starts() {
        let calls = std::cell::RefCell::new(Vec::new());
        let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
        let result = rebuild_chrome(
            &mut budget,
            &mut watch,
            || {
                calls.borrow_mut().push("rebuild");
                Ok(())
            },
            |_| calls.borrow_mut().push("start_timer"),
            || calls.borrow_mut().push("rebuilt"),
        );
        assert!(result.is_ok());
        assert_eq!(
            calls.into_inner(),
            vec!["rebuild", "start_timer", "rebuilt"]
        );
    }

    #[test]
    fn failed_rebuild_starts_no_timer() {
        let started = std::cell::Cell::new(false);
        let rebuilt = std::cell::Cell::new(false);
        let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
        let result = rebuild_chrome(
            &mut budget,
            &mut watch,
            || {
                Err(ChromeError::Build {
                    reason: "boom".into(),
                })
            },
            |_| started.set(true),
            || rebuilt.set(true),
        );
        assert!(matches!(result, Err(ShellError::Chrome(_))));
        assert!(!started.get());
        assert!(!rebuilt.get());
    }

    #[test]
    fn void_recovers_nothing_but_is_handled() {
        let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
        let (called, started, result) = recovered(Recovery::Void, &mut budget, &mut watch);
        assert!(matches!(result, Some(Ok(()))));
        assert!(called.is_empty() && started.is_none());
        assert!(budget.allow() && budget.allow() && budget.allow());
    }

    #[test]
    fn not_chrome_is_left_to_the_loop() {
        let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
        let (called, started, result) = recovered(Recovery::NotChrome, &mut budget, &mut watch);
        assert!(result.is_none() && called.is_empty() && started.is_none());
        assert!(budget.allow() && budget.allow() && budget.allow());
    }

    #[test]
    fn recovery_with_a_spent_budget_loses_the_interface_and_starts_nothing() {
        let (mut budget, mut watch) = (RebuildBudget::default(), ReloadWatch::default());
        while budget.allow() {}
        let ran = std::cell::Cell::new(false);
        let result = recover_chrome(
            Recovery::Hung,
            &mut budget,
            &mut watch,
            || Ok(()),
            || {
                ran.set(true);
                Ok(())
            },
            |_| ran.set(true),
            || (),
        );
        assert!(matches!(result, Some(Err(ShellError::InterfaceLost))));
        assert!(!ran.get());
    }

    #[test]
    fn the_first_load_is_guarded_by_a_deadline() {
        let mut watch = ReloadWatch::default();
        let mut started = None;
        guard_first_load(&mut watch, |t| started = Some(t));
        // An expired first deadline on an unloaded page is a hang.
        let event = ShellEvent::ChromeReloadDue(started.unwrap());
        assert_eq!(due(event, &mut watch, false), Recovery::Hung);
    }

    #[test]
    fn a_render_step_draws_the_view_for_its_opening() {
        use vigie_app::keys_view::{KeychainState, KeysView};
        let view = KeysView {
            keychain: KeychainState::Available,
            rows: Vec::new(),
            notice: None,
        };
        let gate = KeysGate::default();
        let drawn = std::cell::Cell::new(None);
        let step = KeysStep::Render(KeysGeneration::default(), view);
        run_keys_step(
            step,
            &gate,
            &mut None,
            &mut AiPanel::new(None),
            |_, opening| drawn.set(Some(opening)),
            |_| Ok(()),
        );
        assert_eq!(drawn.get(), Some(1));
    }

    fn snapshot(notice: Option<vigie_app::keys_view::KeyNotice>) -> KeysView {
        use vigie_app::keys_view::{KeyRow, KeyState, KeychainState};
        KeysView {
            keychain: KeychainState::Available,
            rows: vec![KeyRow {
                provider: ProviderKind::Anthropic,
                state: KeyState::Configured,
            }],
            notice,
        }
    }

    /// A panel whose last send was refused by the provider for its stored key.
    fn panel_with_invalid_key() -> AiPanel {
        use vigie_app::ai_panel::AnswerEnd;
        use vigie_app::ports::LlmError;
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        p.set_keys(snapshot(None));
        p.send("q").unwrap();
        p.end(AnswerEnd::Failed(
            vigie_app::send_to_model::SendError::Provider(LlmError::InvalidKey),
        ));
        assert!(p.view().notice.is_some());
        p
    }

    #[test]
    fn a_key_command_answer_reaches_the_panel_once() {
        use vigie_app::keys_view::KeyNotice;
        let mut p = panel_with_invalid_key();
        let drawn = std::cell::Cell::new(0);
        let render = |_: &AiPanelView<'_>| {
            drawn.set(drawn.get() + 1);
            Ok(())
        };
        // A snapshot with no notice (open, refresh, replay) clears nothing.
        feed_panel(&mut p, &snapshot(None), render);
        assert!(p.view().notice.is_some());
        // The saved key makes the stored notice stale.
        feed_panel(
            &mut p,
            &snapshot(Some(KeyNotice::Saved(ProviderKind::Anthropic))),
            render,
        );
        assert_eq!(p.view().notice, None);
        assert_eq!(drawn.get(), 2);
    }

    #[test]
    fn the_panel_key_request_answers_the_panel_not_the_keys_view() {
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        p.set_open(true);
        let drawn = std::cell::Cell::new(0);
        // No worker: the unavailable snapshot is still given to the panel, and drawn.
        read_panel_keys(&mut p, &mut None, |_| {
            drawn.set(drawn.get() + 1);
            Ok(())
        });
        assert_eq!(drawn.get(), 1);
    }

    #[test]
    fn a_closed_panel_does_not_read_the_keychain() {
        let mut p = AiPanel::new(Some(ProviderKind::Anthropic));
        let drawn = std::cell::Cell::new(0);
        // Without a worker an open panel would draw the unavailable snapshot: no draw, no dispatch.
        read_panel_keys(&mut p, &mut None, |_| {
            drawn.set(drawn.get() + 1);
            Ok(())
        });
        assert_eq!(drawn.get(), 0);
    }

    #[test]
    fn a_late_view_answer_still_updates_the_panel() {
        let gate = KeysGate::default();
        let mut p = panel_with_invalid_key();
        let step = KeysStep::Panel(snapshot(Some(vigie_app::keys_view::KeyNotice::Saved(
            ProviderKind::Anthropic,
        ))));
        run_keys_step(step, &gate, &mut None, &mut p, |_, _| {}, |_| Ok(()));
        assert_eq!(p.view().notice, None);
    }

    #[test]
    fn the_timer_sends_the_deadline_of_its_ticket() {
        let mut watch = ReloadWatch::default();
        let ticket = watch.arm();
        let (tx, rx) = std::sync::mpsc::channel();
        start_deadline_timer(Duration::from_millis(1), ticket, move |e| tx.send(e));
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(got, ShellEvent::ChromeReloadDue(t) if t == ticket));
    }

    #[test]
    fn a_lost_chrome_is_lost_without_reading_the_load_state() {
        let mut watch = ReloadWatch::default();
        let event = Event::UserEvent(ShellEvent::ChromeLost);
        let read = std::cell::Cell::new(false);
        let wanted = reload_wanted(&event, &mut watch, || {
            read.set(true);
            false
        });
        assert_eq!(wanted, Recovery::Lost);
        assert!(!read.get());
    }

    #[test]
    fn a_current_deadline_is_hung_only_on_an_unloaded_page() {
        let mut watch = ReloadWatch::default();
        let hung = watch.arm();
        assert_eq!(
            due(ShellEvent::ChromeReloadDue(hung), &mut watch, false),
            Recovery::Hung
        );
        let loaded = watch.arm();
        assert_eq!(
            due(ShellEvent::ChromeReloadDue(loaded), &mut watch, true),
            Recovery::Void
        );
        // A loaded page disarmed the watch: the same ticket is void now.
        assert_eq!(
            due(ShellEvent::ChromeReloadDue(loaded), &mut watch, false),
            Recovery::Void
        );
    }

    #[test]
    fn a_stale_deadline_is_void() {
        let mut watch = ReloadWatch::default();
        let stale = watch.arm();
        let _current = watch.arm();
        assert_eq!(
            due(ShellEvent::ChromeReloadDue(stale), &mut watch, false),
            Recovery::Void
        );
    }

    #[test]
    fn other_events_are_not_chrome() {
        let mut watch = ReloadWatch::default();
        assert_eq!(
            due(ShellEvent::Shutdown, &mut watch, false),
            Recovery::NotChrome
        );
        assert_eq!(
            due(ShellEvent::KeysStopped, &mut watch, false),
            Recovery::NotChrome
        );
        let other = Event::<ShellEvent>::MainEventsCleared;
        assert_eq!(
            reload_wanted(&other, &mut watch, || false),
            Recovery::NotChrome
        );
    }

    #[test]
    fn a_failed_reload_is_a_chrome_error_and_is_not_reported_rebuilt() {
        let mut rebuilt = false;
        let result = recover_chrome(
            Recovery::Lost,
            &mut RebuildBudget::default(),
            &mut ReloadWatch::default(),
            || {
                Err(ChromeError::Build {
                    reason: "x".to_owned(),
                })
            },
            || Ok(()),
            |_| (),
            || rebuilt = true,
        );
        assert!(matches!(result, Some(Err(ShellError::Chrome(_)))));
        assert!(!rebuilt);
    }

    #[test]
    fn interface_lost_exits_with_failure() {
        assert_eq!(ShellError::InterfaceLost.exit_code(), ExitCode::FAILURE);
        assert_eq!(ShellError::InterfaceLost.exit_status(), 1);
    }

    #[test]
    fn interface_lost_message_has_no_page_data() {
        assert_eq!(
            ShellError::InterfaceLost.to_string(),
            "interface lost: rebuild budget spent"
        );
    }

    #[test]
    fn no_window_box_exits_with_failure_and_no_page_data() {
        assert_eq!(ShellError::NoWindowBox.exit_code(), ExitCode::FAILURE);
        assert_eq!(ShellError::NoWindowBox.exit_status(), 1);
        assert_eq!(
            ShellError::NoWindowBox.to_string(),
            "the window has no default box to host the views"
        );
    }

    #[test]
    fn forward_reports_each_failed_send() {
        let blank = || ShellEvent::Ui(Err(vigie_adapter_wry::UiMessageError::Malformed));
        let mut reports = Vec::new();
        forward(
            |_| Ok::<(), ()>(()),
            blank(),
            |m| reports.push(m.to_string()),
        );
        assert_eq!(reports.len(), 0);
        forward(|_| Err(()), blank(), |m| reports.push(m.to_string()));
        assert_eq!(reports, ["boucle d'événements fermée"]);
    }

    #[test]
    fn fit_sends_the_layout_areas() {
        let mut engine = Recorder::default();
        let mut chrome = None;
        fit(
            &mut engine,
            |a| {
                chrome = Some(a);
            },
            LogicalSize::new(1024, 768),
            PanelState::Closed,
            Px::new(0),
            &mut None,
            |_| {},
        );
        let l = layout(1024, 768, PanelState::Closed, Px::new(0)).unwrap();
        assert_eq!(engine.0, [l.pages]);
        assert_eq!(chrome, Some(l.chrome));
    }

    #[test]
    fn a_resize_with_the_panel_open_keeps_it_open() {
        let mut engine = Recorder::default();
        let mut chrome = None;
        let applied = on_resize(
            &mut engine,
            |a| chrome = Some(a),
            LogicalSize::new(1024, 768),
            PanelState::Open,
            Px::new(0),
            &mut None,
        );
        let l = layout(1024, 768, PanelState::Open, Px::new(0)).unwrap();
        assert_eq!(applied, Some(PanelState::Open));
        assert_eq!(engine.0, [l.pages]);
        assert_eq!(chrome, Some(l.chrome));
        assert!(!forced_closed(&open_panel(), applied));
    }

    #[test]
    fn a_window_below_the_panel_minimum_force_closes_an_open_panel() {
        let mut engine = Recorder::default();
        let applied = on_resize(
            &mut engine,
            |_| {},
            LogicalSize::new(480, 768),
            PanelState::Open,
            Px::new(0),
            &mut None,
        );
        assert_eq!(applied, Some(PanelState::Closed));
        assert!(forced_closed(&open_panel(), applied));
        assert!(!forced_closed(&AiPanel::new(None), applied));
        assert!(forced_closed(&open_panel(), None));
    }

    #[test]
    fn a_refused_open_leaves_the_panel_closed() {
        let mut engine = Recorder::default();
        let mut p = open_panel();
        let applied = on_resize(
            &mut engine,
            |_| {},
            LogicalSize::new(480, 768),
            PanelState::Open,
            Px::new(0),
            &mut None,
        );
        follow_layout(&mut p, applied);
        assert!(!p.is_open());
        let mut fits = open_panel();
        follow_layout(&mut fits, Some(PanelState::Open));
        assert!(fits.is_open());
        follow_layout(&mut fits, None);
        assert!(!fits.is_open());
    }

    #[test]
    fn the_replay_draws_the_tabs_then_the_whole_panel() {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut p = open_panel();
        p.select(Some(ProviderKind::Ollama));
        replay_interface(
            &p,
            || calls.borrow_mut().push("tabs".to_owned()),
            |v| {
                calls.borrow_mut().push(format!("ai:{}", v.open));
                Ok(())
            },
        );
        assert_eq!(*calls.borrow(), ["tabs", "ai:true"]);
    }

    /// What a surface did: layout areas, drawn `open` flags, whether the page got the focus.
    #[derive(Default)]
    struct Seen {
        chrome: Vec<PageArea>,
        drawn: Vec<bool>,
        focused: bool,
        interface_focused: bool,
    }

    macro_rules! surface_of {
        ($engine:expr, $width:expr, $episode:expr, $seen:expr) => {
            Surface {
                engine: &mut $engine,
                size: LogicalSize::new($width, 768),
                margin: Px::new(0),
                episode: &mut $episode,
                set_chrome: |a| $seen.borrow_mut().chrome.push(a),
                render: |v: &AiPanelView<'_>| {
                    $seen.borrow_mut().drawn.push(v.open);
                    Ok(())
                },
                focus: |_: &mut Recorder| {
                    $seen.borrow_mut().focused = true;
                    Ok(())
                },
                focus_interface: || {
                    $seen.borrow_mut().interface_focused = true;
                    Ok(())
                },
            }
        };
    }

    #[test]
    fn an_open_that_fits_lays_out_draws_and_keeps_the_focus() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = AiPanel::new(None);
        p.set_open(true);
        let dock = Dock {
            state: PanelState::Open,
            focus: Focus::Keep,
        };
        on_dock(&dock, surface_of!(engine, 1024, ep, seen), &mut p);
        let l = layout(1024, 768, PanelState::Open, Px::new(0)).unwrap();
        let seen = seen.into_inner();
        assert_eq!(
            (seen.chrome, seen.drawn, seen.focused),
            (vec![l.chrome], vec![true], false)
        );
        assert_eq!(engine.0, [l.pages]);
        assert!(p.is_open());
    }

    #[test]
    fn an_open_that_fits_hands_the_keyboard_to_the_interface() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = AiPanel::new(None);
        p.set_open(true);
        let dock = Dock {
            state: PanelState::Open,
            focus: Focus::Interface,
        };
        on_dock(&dock, surface_of!(engine, 1024, ep, seen), &mut p);
        assert!(seen.into_inner().interface_focused);
    }

    #[test]
    fn an_open_the_window_cannot_hold_is_refused_without_a_focus_change() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = AiPanel::new(None);
        p.set_open(true);
        let dock = Dock {
            state: PanelState::Open,
            focus: Focus::Interface,
        };
        on_dock(&dock, surface_of!(engine, 480, ep, seen), &mut p);
        let seen = seen.into_inner();
        assert_eq!(
            (seen.drawn, seen.focused, seen.interface_focused),
            (vec![false], false, false)
        );
        assert!(!p.is_open());
    }

    #[test]
    fn a_close_gives_the_focus_back_to_the_page() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = open_panel();
        let dock = close(&mut p);
        on_dock(&dock, surface_of!(engine, 1024, ep, seen), &mut p);
        let seen = seen.into_inner();
        assert_eq!((seen.drawn, seen.focused), (vec![false], true));
    }

    #[test]
    fn a_resize_below_the_minimum_closes_the_open_panel_and_focuses_the_page() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = open_panel();
        on_window_resized(surface_of!(engine, 480, ep, seen), &mut p);
        let seen = seen.into_inner();
        assert!(!p.is_open());
        assert_eq!((seen.drawn, seen.focused), (vec![false], true));
    }

    #[test]
    fn a_resize_that_fits_leaves_the_panel_and_the_focus_alone() {
        let (mut engine, mut ep, seen) = (
            Recorder::default(),
            None,
            std::cell::RefCell::<Seen>::default(),
        );
        let mut p = open_panel();
        on_window_resized(surface_of!(engine, 1024, ep, seen), &mut p);
        let seen = seen.into_inner();
        assert!(p.is_open());
        assert_eq!(
            (seen.drawn.len(), seen.focused, seen.chrome.len()),
            (0, false, 1)
        );
    }

    #[test]
    fn apply_event_applies_the_event_to_the_browser() {
        let mut browser = Browser::new();
        let before = browser.active_id();
        let mut shown = Shown::recorded(&browser, String::new());
        let event = ShellEvent::Ui(Ok(UiCommand::NewTab));
        apply_event(
            &mut browser,
            &mut Recorder::default(),
            &mut shown,
            event,
            None,
        );
        assert_ne!(browser.active_id(), before);
    }

    fn open_panel() -> AiPanel {
        let mut p = AiPanel::new(None);
        p.set_open(true);
        p
    }

    #[test]
    fn fit_sends_nothing_for_a_too_narrow_window() {
        let mut engine = Recorder::default();
        let mut called = false;
        fit(
            &mut engine,
            |_| {
                called = true;
            },
            LogicalSize::new(200, 768),
            PanelState::Closed,
            Px::new(0),
            &mut None,
            |_| {},
        );
        assert_eq!(engine.0.len(), 0);
        assert!(!called);
    }

    #[test]
    fn narrow_window_is_reported_once_per_episode() {
        let mut engine = Recorder::default();
        let mut episode = None;
        let mut lines = 0;
        for width in [200, 200, 250, 280, 299, 1024, 200] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, 768),
                PanelState::Closed,
                Px::new(0),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn a_different_layout_error_is_reported_within_an_episode() {
        let mut engine = Recorder::default();
        let mut episode = None;
        let mut lines = 0;
        for (width, height) in [(1024, 0), (250, 768)] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, height),
                PanelState::Closed,
                Px::new(0),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn episode_resets_after_a_valid_size_between_two_kinds() {
        let mut engine = Recorder::default();
        let mut episode = None;
        let mut lines = 0;
        for (width, height) in [(250, 768), (1024, 0), (1024, 768), (1024, 0)] {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(width, height),
                PanelState::Closed,
                Px::new(0),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 3);
    }

    #[test]
    fn an_engine_error_is_reported_every_time() {
        let mut engine = Recorder(Vec::new(), true);
        let mut episode = None;
        let mut lines = 0;
        for _ in 0..2 {
            fit(
                &mut engine,
                |_| {},
                LogicalSize::new(1024, 768),
                PanelState::Closed,
                Px::new(0),
                &mut episode,
                |_| lines += 1,
            );
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn on_resize_applies_the_layout() {
        let mut engine = Recorder::default();
        let mut chrome = None;
        on_resize(
            &mut engine,
            |a| chrome = Some(a),
            LogicalSize::new(1024, 768),
            PanelState::Closed,
            Px::new(0),
            &mut None,
        );
        assert_eq!(engine.0.len(), 1);
        assert!(chrome.is_some());
    }

    #[test]
    fn each_step_draws_only_its_own_call() {
        let cases = [
            (AiStep::Render, vec!["render".to_owned()]),
            (AiStep::Append("abc".into()), vec!["append abc".to_owned()]),
            (AiStep::Nothing, vec![]),
        ];
        for (step, expected) in cases {
            let calls = std::cell::RefCell::new(Vec::new());
            draw_ai(
                step,
                &AiPanel::new(None),
                |_| {
                    calls.borrow_mut().push("render".to_owned());
                    Ok(())
                },
                |t| {
                    calls.borrow_mut().push(format!("append {t}"));
                    Ok(())
                },
            );
            assert_eq!(*calls.borrow(), expected);
        }
    }

    #[test]
    fn a_draw_failure_is_not_fatal() {
        draw_ai(
            AiStep::Render,
            &AiPanel::new(None),
            |_| {
                Err(ChromeError::Script {
                    reason: "boom".into(),
                })
            },
            |_| Ok(()),
        );
    }

    #[test]
    fn the_ready_marker_is_written_once_on_the_completing_page_event() {
        let writes = std::cell::Cell::new(0);
        let tab = TabId::from_raw(1);
        let page = |kind| ShellEvent::Page(vigie_app::ports::PageEvent { tab, kind });
        let mut marker = ReadyMarker::new(true);
        let write = || {
            writes.set(writes.get() + 1);
            Ok(())
        };
        mark_ready(
            &mut marker,
            &page(vigie_app::ports::PageEventKind::LoadStarted),
            write,
        );
        assert_eq!(writes.get(), 0);
        mark_ready(
            &mut marker,
            &page(vigie_app::ports::PageEventKind::LoadFinished),
            write,
        );
        assert_eq!(writes.get(), 1);
        mark_ready(&mut marker, &ShellEvent::Shutdown, write);
        assert_eq!(writes.get(), 1);
    }
}
