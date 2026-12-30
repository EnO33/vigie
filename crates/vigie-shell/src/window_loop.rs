//! The window's event loop state, split by concern so that each handler borrows only its own part.

use std::cell::Cell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopProxy};
use tao::platform::unix::WindowExtUnix;
use tao::window::Window;
use vigie_adapter_config::TomlSettings;
use vigie_adapter_wry::{
    Chord, ChromeError, InterfaceFocus, PointerWatch, WryChrome, WryPageEngine, on_chord,
    on_panel_toggle, watch_pointer,
};
use vigie_app::ai_panel::{AiPanel, AiPanelView};
use vigie_app::appearance::{Accent, AppearanceView, Density, Theme};
use vigie_app::browse::Browser;
use vigie_app::layout::ChromeMode;
use vigie_app::ports::{PageArea, PageEngineError};
use vigie_app::reveal::RevealEvent;
use vigie_app::ui_command::{AiCommand, UiCommand};
use vigie_domain::TabId;

use crate::ai::AiWorker;
use crate::ai_dock::dock_step;
use crate::ai_step::ai_step;
use crate::appearance::Look;
use crate::args::Args;
use crate::events::{
    KeysGate, RebuildBudget, ReloadTicket, ReloadWatch, ShellEvent, Shown, appearance_step,
    keys_step,
};
use crate::fit::{Frame, LayoutEpisode};
use crate::keys::KeysWorker;
use crate::ready::{ReadyMarker, emit, log_ai_event};
use crate::reveal::{Reveal, RevealPort, mode_change, reveal_step, sync_hover};
use crate::{
    Shell, ShellError, Surface, ai_worker_factory, apply_event, draw_ai, exit, forward,
    guard_first_load, logical_size, mark_ready, on_window_resized, poster, read_panel_keys,
    recover_chrome, reload_wanted, replay_interface, report, run_keys_step, timer_starter,
    unavailable_line,
};

/// [`Surface`] over the real window; boxed so the type can be named.
type WindowSurface<'a> = Surface<
    'a,
    WryPageEngine,
    Box<dyn FnMut(PageArea) + 'a>,
    Box<dyn FnOnce(&AiPanelView<'_>) -> Result<(), ChromeError> + 'a>,
    Box<dyn FnOnce(&mut WryPageEngine) -> Result<(), PageEngineError> + 'a>,
    Box<dyn FnOnce() + 'a>,
>;

/// What the window shows: the engine, the interface view, the window and the layout episode.
struct Screen {
    engine: WryPageEngine,
    chrome: WryChrome,
    window: Rc<Window>,
    episode: LayoutEpisode,
    /// The chrome area of the last layout: where a reveal puts the chrome.
    chrome_area: Rc<Cell<Option<PageArea>>>,
}

/// The interface view, as the reveal policy acts on it.
struct RevealViews<'a> {
    chrome: &'a WryChrome,
}

impl RevealPort for RevealViews<'_> {
    fn reveal(&mut self, area: PageArea) -> Result<(), ChromeError> {
        self.chrome.reveal(area)
    }
    fn conceal(&mut self) -> Result<(), ChromeError> {
        self.chrome.conceal()
    }
    fn focus_chrome(&mut self) -> Result<(), ChromeError> {
        self.chrome.focus()
    }
    fn chrome_focus(&self) -> InterfaceFocus {
        self.chrome.focus_state()
    }
}

impl Screen {
    /// The window's side of [`Surface`]: the real engine, chrome and window. `active` is the tab
    /// the page focus returns to.
    fn surface<'a>(
        &'a mut self,
        frame: Frame,
        active: Option<TabId>,
        reveal: &'a mut Reveal,
    ) -> WindowSurface<'a> {
        let (chrome, chrome_area) = (&self.chrome, &self.chrome_area);
        Surface {
            engine: &mut self.engine,
            size: logical_size(&self.window),
            frame,
            episode: &mut self.episode,
            set_chrome: Box::new(|a| {
                chrome.set_area(a);
                chrome_area.set(Some(a));
            }),
            render: Box::new(|v| chrome.render_ai(v)),
            focus: Box::new(move |e| active.map_or(Ok(()), |tab| e.focus_view(tab))),
            focus_interface: Box::new(move || {
                reveal.focus_chrome(&mut RevealViews { chrome }, &mut |m| report(m));
            }),
        }
    }

    /// Sets the theme and accent on the interface.
    fn set_look(&self) -> impl Fn(Theme, Accent, Density) -> Result<(), ChromeError> + Copy + '_ {
        |t, a, d| self.chrome.set_appearance(t, a, d)
    }

    /// Repaints the appearance section.
    fn render_look(&self) -> impl Fn(AppearanceView) -> Result<(), ChromeError> + Copy + '_ {
        |v| self.chrome.render_appearance(&v)
    }
}

/// The browser, what the interface shows of it, and the lines the host waits for.
struct Browse {
    browser: Browser,
    shown: Shown,
    marker: ReadyMarker,
    /// Where the history file lives; `None` when the environment gives no usable location.
    history_path: Option<PathBuf>,
}

impl Browse {
    /// A browser event: marks the ready line and applies the event.
    fn on_event(&mut self, engine: &mut WryPageEngine, event: ShellEvent) {
        mark_ready(&mut self.marker, &event, || emit(&mut io::stdout()));
        apply_event(
            &mut self.browser,
            engine,
            &mut self.shown,
            event,
            self.history_path.as_deref(),
        );
    }

    /// Brings the interface up to date with the browser; failures are reported.
    fn refresh_all(&mut self, screen: &Screen) {
        let chrome = &screen.chrome;
        self.shown.refresh_all(
            &self.browser,
            (
                |rows: &[_], bar: &_| chrome.render(rows, bar),
                |title: &str| screen.window.set_title(title),
            ),
            (
                |view: Option<&_>| chrome.render_history(view),
                |error| report(&unavailable_line(error)),
            ),
            report,
        );
    }
}

/// The AI panel, its worker and the keys view.
struct Ai {
    panel: AiPanel,
    /// No worker until the first send: no thread, no keychain, no connection.
    worker: Option<AiWorker>,
    new_worker: Box<dyn Fn() -> AiWorker>,
    default_read: bool,
    settings: TomlSettings,
    /// `None` when the thread could not start: browsing runs without the AI keys view.
    keys: Option<KeysWorker>,
    keys_gate: KeysGate,
    /// Whether the AI events are logged (the ready-marker mode).
    log_events: bool,
}

/// What recovers a lost or hung interface view.
struct RecoveryGuards {
    budget: RebuildBudget,
    watch: ReloadWatch,
    start_timer: Box<dyn Fn(ReloadTicket)>,
}

/// Everything the loop closure owns.
pub(crate) struct WindowLoop {
    screen: Screen,
    browse: Browse,
    look: Look,
    reveal: Reveal,
    /// The pointer watch: present only while compact is on.
    hover: Option<PointerWatch>,
    proxy: EventLoopProxy<ShellEvent>,
    ai: Ai,
    recovery: RecoveryGuards,
}

impl WindowLoop {
    /// Takes over the shell: guards the first load and hooks the panel chord (never disconnected).
    pub(crate) fn new(event_loop: &EventLoop<ShellEvent>, shell: Shell, args: &Args) -> Self {
        let Shell {
            window,
            window_title,
            engine,
            chrome,
            browser,
            marker,
            keys,
            settings,
            look,
            history_path,
        } = shell;
        // The first render is already out, and an opening failure of the history was already logged.
        let shown = Shown::recorded(&browser, window_title);
        let mut watch = ReloadWatch::default();
        let start_timer = timer_starter(event_loop.create_proxy());
        // The first load is guarded like any reload: a hang is recovered by the same path.
        guard_first_load(&mut watch, &start_timer);
        drop(on_panel_toggle(
            window.gtk_window(),
            poster(event_loop.create_proxy(), || {
                ShellEvent::Ui(Ok(UiCommand::Ai(AiCommand::Toggle)))
            }),
        ));
        drop(on_chord(
            window.gtk_window(),
            Chord::RevealToggle,
            poster(event_loop.create_proxy(), || ShellEvent::RevealChord),
        ));
        let focus_proxy = event_loop.create_proxy();
        // Never disconnected, like the chords.
        drop(chrome.on_focus(move |inside| {
            forward(
                |e| focus_proxy.send_event(e),
                ShellEvent::ChromeFocus(inside),
                report,
            );
        }));
        let policy = Reveal::new(look.mode());
        let mut this = Self {
            screen: Screen {
                engine,
                chrome,
                window,
                episode: LayoutEpisode::default(),
                chrome_area: Rc::new(Cell::new(None)),
            },
            browse: Browse {
                browser,
                shown,
                marker,
                history_path,
            },
            look,
            reveal: policy,
            hover: None,
            proxy: event_loop.create_proxy(),
            ai: Ai {
                panel: AiPanel::new(None),
                worker: None,
                new_worker: Box::new(ai_worker_factory(event_loop.create_proxy())),
                default_read: false,
                settings,
                keys,
                keys_gate: KeysGate::default(),
                log_events: args.ready_marker,
            },
            recovery: RecoveryGuards {
                budget: RebuildBudget::default(),
                watch,
                start_timer: Box::new(start_timer),
            },
        };
        // The first layout in the saved mode, and an overlay chrome off the page.
        this.on_resized();
        let (reveal, mut views) = this.reveal_parts();
        reveal.start(&mut views, &mut |m| report(m));
        this.sync_hover();
        this
    }

    /// Starts or drops the pointer watch to match the chrome mode. Each zone goes through the
    /// loop's event channel, like the chord.
    fn sync_hover(&mut self) {
        let (window, area) = (
            Rc::clone(&self.screen.window),
            Rc::clone(&self.screen.chrome_area),
        );
        let proxy = self.proxy.clone();
        sync_hover(
            &mut self.hover,
            self.look.mode() == ChromeMode::Overlay,
            || {
                let widths = {
                    let window = Rc::clone(&window);
                    move || {
                        let chrome = area.get().map_or(0, |a| a.width());
                        (chrome, logical_size(&window).width)
                    }
                };
                watch_pointer(window.gtk_window(), widths, move |zone| {
                    forward(|e| proxy.send_event(e), ShellEvent::Pointer(zone), report);
                })
            },
            &mut |m| report(m),
        );
    }

    /// The reveal policy and the view it acts on.
    fn reveal_parts(&mut self) -> (&mut Reveal, RevealViews<'_>) {
        let views = RevealViews {
            chrome: &self.screen.chrome,
        };
        (&mut self.reveal, views)
    }

    fn on_reveal_event(&mut self, event: RevealEvent) {
        let area = self.screen.chrome_area.get();
        let (reveal, mut views) = self.reveal_parts();
        reveal.event(event, area, &mut views, &mut |m| report(m));
    }

    /// `Err` hands back an event this handler does not claim.
    fn on_reveal(&mut self, event: ShellEvent) -> Result<(), ShellEvent> {
        if let Some(event) = reveal_step(event)? {
            self.on_reveal_event(event);
        }
        Ok(())
    }

    /// Tells the policy what the layout left of the AI panel (a window too small closes it).
    fn sync_panel(&mut self) {
        let (state, area) = (
            crate::ai_dock::wanted(&self.ai.panel),
            self.screen.chrome_area.get(),
        );
        let (reveal, mut views) = self.reveal_parts();
        reveal.panel(state, area, &mut views, &mut |m| report(m));
    }

    /// Raises a shown overlay chrome again: a page view mapped after it would cover it.
    fn raise_chrome(&mut self) {
        let area = self.screen.chrome_area.get();
        let (reveal, mut views) = self.reveal_parts();
        reveal.laid_out(area, &mut views, &mut |m| report(m));
    }

    /// One turn of the loop. The branch order is the contract: shutdown, interface recovery, user
    /// events (appearance, keys, dock, AI, browser), then window events.
    pub(crate) fn handle(&mut self, event: Event<'_, ShellEvent>) -> ControlFlow {
        let mut flow = ControlFlow::Wait;
        if matches!(event, Event::UserEvent(ShellEvent::Shutdown)) {
            exit(&mut self.ai.worker, &mut flow);
        } else if let Some(result) = self.recover(&event) {
            if let Err(error) = result {
                report(&error);
                flow = ControlFlow::ExitWithCode(i32::from(error.exit_status()));
            }
        } else if let Event::UserEvent(event) = event {
            self.on_user_event(event);
        } else if let Event::WindowEvent { event, .. } = event {
            if let WindowEvent::Resized(_) = event {
                self.on_resized();
            } else if matches!(event, WindowEvent::CloseRequested) {
                exit(&mut self.ai.worker, &mut flow);
            }
        }
        flow
    }

    fn recover(&mut self, event: &Event<'_, ShellEvent>) -> Option<Result<(), ShellError>> {
        let (screen, browse, look, ai, recovery, reveal) = (
            &self.screen,
            &mut self.browse,
            &self.look,
            &mut self.ai,
            &mut self.recovery,
            &mut self.reveal,
        );
        let wanted = reload_wanted(event, &mut recovery.watch, || screen.chrome.is_loaded());
        let (set_look, render_look) = (screen.set_look(), screen.render_look());
        recover_chrome(
            wanted,
            &mut recovery.budget,
            &mut recovery.watch,
            || look.recover(|t, a, d| screen.chrome.reload(t, a, d)),
            || look.recover(|t, a, d| screen.chrome.restart(t, a, d)),
            &recovery.start_timer,
            || {
                look.resend(set_look, render_look);
                ai.keys_gate.reloaded();
                browse.shown.reset();
                reveal.rebuilt();
                replay_interface(
                    &ai.panel,
                    || browse.refresh_all(screen),
                    |v| screen.chrome.replay_ai(v),
                );
            },
        )
    }

    fn on_resized(&mut self) {
        let surface = self.screen.surface(
            self.look.frame(),
            self.browse.browser.active_id(),
            &mut self.reveal,
        );
        on_window_resized(surface, &mut self.ai.panel);
        self.sync_panel();
        // The chrome follows the new layout: kept on top and full height while shown.
        self.raise_chrome();
    }

    fn on_user_event(&mut self, event: ShellEvent) {
        log_ai_event(self.ai.log_events, &event, &mut io::stderr()).ok(); // nowhere to report a failed write
        self.on_reveal(event)
            .or_else(|e| self.on_look(e))
            .or_else(|e| self.on_keys(e))
            .or_else(|e| self.on_dock(e))
            .or_else(|e| self.on_ai(e))
            .unwrap_or_else(|e| self.on_browse(e));
    }

    /// `Err` hands back an event this handler does not claim.
    fn on_look(&mut self, event: ShellEvent) -> Result<(), ShellEvent> {
        let step = appearance_step(event)?;
        let (set_look, render_look) = (self.screen.set_look(), self.screen.render_look());
        let before = self.look.mode();
        let moved = self.look.step(set_look, render_look, step, report);
        let mode = self.look.mode();
        if moved {
            self.on_resized();
        }
        // After the layout: a reveal puts the chrome at the new area.
        // The watch starts or stops on a compact transition only: a failed start is not retried
        // on every appearance event.
        if let Some(change) = mode_change(before, mode) {
            self.on_reveal_event(change);
            self.sync_hover();
        }
        Ok(())
    }

    /// `Err` hands back an event this handler does not claim.
    fn on_keys(&mut self, event: ShellEvent) -> Result<(), ShellEvent> {
        let step = keys_step(&mut self.ai.keys_gate, event)?;
        let chrome = &self.screen.chrome;
        let render_keys = |view: &_, n| chrome.render_keys(view, n).unwrap_or_else(|e| report(&e));
        run_keys_step(
            step,
            &self.ai.keys_gate,
            &mut self.ai.keys,
            &mut self.ai.panel,
            render_keys,
            |v| chrome.render_ai(v),
        );
        Ok(())
    }

    /// `Err` hands back an event this handler does not claim.
    fn on_dock(&mut self, event: ShellEvent) -> Result<(), ShellEvent> {
        let ai = &mut self.ai;
        let dock = dock_step(&mut ai.panel, &mut ai.default_read, &ai.settings, event)?;
        let surface = self.screen.surface(
            self.look.frame(),
            self.browse.browser.active_id(),
            &mut self.reveal,
        );
        crate::dock_panel(&dock, surface, &mut ai.panel);
        // After the layout: a refused open leaves no panel, so no keychain read.
        let chrome = &self.screen.chrome;
        read_panel_keys(&mut ai.panel, &mut ai.keys, |v| chrome.render_ai(v));
        self.sync_panel();
        self.raise_chrome();
        Ok(())
    }

    /// `Err` hands back an event this handler does not claim.
    fn on_ai(&mut self, event: ShellEvent) -> Result<(), ShellEvent> {
        let ai = &mut self.ai;
        let step = ai_step(&mut ai.panel, &mut ai.worker, &ai.new_worker, event)?;
        let chrome = &self.screen.chrome;
        draw_ai(
            step,
            &ai.panel,
            |v| chrome.render_ai(v),
            |t| chrome.append_ai(t),
        );
        Ok(())
    }

    /// The last link: the browser takes whatever no other handler claimed.
    fn on_browse(&mut self, event: ShellEvent) {
        self.browse.on_event(&mut self.screen.engine, event);
        self.browse.refresh_all(&self.screen);
        // A new or shown page view lands on top of the chrome.
        self.raise_chrome();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use vigie_adapter_wry::UiMessageError;
    use vigie_app::ai::MessageText;
    use vigie_app::ai_panel::AnswerEnd;
    use vigie_app::appearance::AppearanceCommand;
    use vigie_app::keys_view::{KeychainState, KeysView};
    use vigie_app::ports::{ColorSchemeError, PageEvent, PageEventKind, StreamEnd};
    use vigie_app::ui_command::{AiCommand, KeyCommand, UiCommand};
    use vigie_domain::TabId;

    use super::*;
    use crate::ai::{AiEvent, SendId};
    use crate::events::{KeysGeneration, ReloadTicket};
    use crate::test_support::FakeSettings;

    /// The first stage of the dispatch chain that claims `event`, in the loop's order.
    fn claimed_by(event: ShellEvent) -> &'static str {
        let Err(event) = reveal_step(event) else {
            return "reveal";
        };
        let Err(event) = appearance_step(event) else {
            return "look";
        };
        let Err(event) = keys_step(&mut KeysGate::default(), event) else {
            return "keys";
        };
        let (mut panel, mut read) = (AiPanel::new(None), false);
        let Err(event) = dock_step(&mut panel, &mut read, &FakeSettings::new(), event) else {
            return "dock";
        };
        let built = Cell::new(false);
        let make = || {
            built.set(true);
            AiWorker::with_parts(|_| {}, |_| {}, |_, _, _, _| Ok(StreamEnd::Done))
        };
        let stage = match ai_step(&mut panel, &mut None, make, event) {
            Ok(_) => "ai",
            Err(_) => "browse",
        };
        // Claiming by variant only: no claim test event starts the worker.
        assert!(!built.get());
        stage
    }

    fn ui(command: UiCommand) -> ShellEvent {
        ShellEvent::Ui(Ok(command))
    }

    fn keys_view() -> KeysView {
        KeysView {
            keychain: KeychainState::Available,
            rows: Vec::new(),
            notice: None,
        }
    }

    #[test]
    fn each_event_is_claimed_by_the_first_stage_in_dispatch_order() {
        let table = [
            (ui(UiCommand::Appearance(AppearanceCommand::Open)), "look"),
            (ui(UiCommand::Keys(KeyCommand::Open)), "keys"),
            (ui(UiCommand::Ai(AiCommand::Open)), "dock"),
            (ui(UiCommand::Ai(AiCommand::Toggle)), "dock"),
            (ui(UiCommand::Ai(AiCommand::Stop)), "ai"),
            (ui(UiCommand::NewTab), "browse"),
            (ui(UiCommand::AiPanelShown), "ai"),
            // A closed panel with no provider refuses the send: no worker is built.
            (
                ui(UiCommand::Ai(AiCommand::Send(
                    MessageText::parse("hi").unwrap(),
                ))),
                "ai",
            ),
            (ui(UiCommand::Ai(AiCommand::Close)), "dock"),
            (
                ShellEvent::Scheme(Err(ColorSchemeError::Unavailable)),
                "look",
            ),
            (
                ShellEvent::Keys(KeysGeneration::default(), keys_view()),
                "keys",
            ),
            (ShellEvent::PanelKeys(keys_view()), "keys"),
            (ShellEvent::Ai(AiEvent::Ready(SendId::from_raw(0))), "ai"),
            (
                ShellEvent::Ai(AiEvent::End(SendId::from_raw(0), AnswerEnd::Interrupted)),
                "ai",
            ),
            (
                ShellEvent::Page(PageEvent {
                    tab: TabId::from_raw(0),
                    kind: PageEventKind::LoadStarted,
                }),
                "browse",
            ),
            (
                ShellEvent::ChromeReloadDue(ReloadTicket::default()),
                "browse",
            ),
            (ShellEvent::Ui(Err(UiMessageError::InputTooLong)), "browse"),
            (ShellEvent::KeysStopped, "keys"),
            (ShellEvent::RevealChord, "reveal"),
            (ShellEvent::ChromeFocus(true), "reveal"),
            (ui(UiCommand::Conceal), "reveal"),
            (ShellEvent::ChromeLost, "browse"),
            (ShellEvent::Shutdown, "browse"),
        ];
        for (event, stage) in table {
            let name = format!("{event:?}");
            assert_eq!(claimed_by(event), stage, "{name}");
        }
    }
}
