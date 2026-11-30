//! Racine de composition minimale : une fenêtre tao, une vue, une page (ADR-0005 §2, §5).

mod args;
mod ready;

use std::io::{self, Write};
use std::process::ExitCode;
use std::rc::Rc;

use tao::dpi::PhysicalSize;
use tao::error::OsError;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};
use tao::window::{Window, WindowBuilder};
use vigie_adapter_wry::{EnvironmentError, WryPageEngine, X11Environment};
use vigie_app::browse::{BrowseError, Browser};
use vigie_app::layout::layout;
use vigie_app::ports::{PageEngine, PageEvent};

use crate::args::{ArgsError, parse_args};
use crate::ready::{ReadyMarker, emit};

/// Erreur racine : une variante par code de sortie.
#[derive(Debug, thiserror::Error)]
enum ShellError {
    #[error(transparent)]
    Args(#[from] ArgsError),
    #[error(transparent)]
    Environment(#[from] EnvironmentError),
    #[error("création de la fenêtre : {0}")]
    Window(#[from] OsError),
    #[error(transparent)]
    Browse(#[from] BrowseError),
}

impl ShellError {
    fn exit_code(&self) -> ExitCode {
        match self {
            Self::Args(_) => ExitCode::from(2),
            Self::Environment(_) => ExitCode::from(3),
            Self::Window(_) | Self::Browse(_) => ExitCode::FAILURE,
        }
    }
}

/// Écrit un message sur stderr ; un échec d'écriture n'a nulle part où être signalé.
fn report(message: &dyn std::fmt::Display) {
    writeln!(io::stderr(), "vigie-shell : {message}").ok();
}

/// Place la zone des pages dans la fenêtre ; un échec est signalé sans arrêter le shell.
fn fit_pages(engine: &mut impl PageEngine, size: PhysicalSize<u32>) {
    match layout(size.width, size.height) {
        Ok(l) => {
            if let Err(error) = engine.set_page_area(l.pages) {
                report(&error);
            }
        }
        Err(error) => report(&error),
    }
}

/// Tout ce que la boucle d'événements possède.
struct Shell {
    event_loop: EventLoop<PageEvent>,
    window: Rc<Window>,
    engine: WryPageEngine<Rc<Window>>,
    browser: Browser,
    marker: ReadyMarker,
}

fn start() -> Result<Shell, ShellError> {
    let args = parse_args(std::env::args_os().skip(1))?;
    // Avant `EventLoop::new()` : tao panique sans display.
    let env = X11Environment::check()?;
    let event_loop = EventLoopBuilder::<PageEvent>::with_user_event().build();
    let mut browser = Browser::new();
    let window = Rc::new(
        WindowBuilder::new()
            .with_title(browser.window_title())
            .build(&event_loop)?,
    );
    let proxy = event_loop.create_proxy();
    let mut engine = WryPageEngine::new(
        env,
        Rc::clone(&window),
        Rc::new(move |event| {
            // Boucle déjà fermée : plus personne à notifier.
            proxy.send_event(event).ok();
        }),
    );
    match &args.url {
        Some(url) => browser.open_page(&mut engine, url)?,
        None => browser.open_blank(&mut engine)?,
    };
    // Les vues naissent à la taille par défaut de l'adaptateur, pas à celle de la fenêtre.
    fit_pages(&mut engine, window.inner_size());
    let mut marker = ReadyMarker::new(args.ready_marker);
    if marker.on_start(args.url.is_some()) {
        // Un échec d'écriture sur stdout n'a nulle part où être signalé.
        emit(&mut io::stdout()).ok();
    }
    Ok(Shell {
        event_loop,
        window,
        engine,
        browser,
        marker,
    })
}

fn main() -> ExitCode {
    let Shell {
        event_loop,
        window,
        mut engine,
        mut browser,
        mut marker,
    } = match start() {
        Ok(shell) => shell,
        Err(error) => {
            report(&error);
            return error.exit_code();
        }
    };
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::UserEvent(event) = event {
            if marker.on_event(&event.kind) {
                // Un échec d'écriture sur stdout n'a nulle part où être signalé.
                emit(&mut io::stdout()).ok();
            }
            if let Err(error) = browser.on_page_event(&mut engine, event) {
                report(&error);
            }
            window.set_title(&browser.window_title());
        } else if let Event::WindowEvent { event, .. } = event {
            if let WindowEvent::Resized(size) = event {
                fit_pages(&mut engine, size);
            } else if matches!(event, WindowEvent::CloseRequested) {
                *flow = ControlFlow::Exit;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use vigie_app::ports::{HistoryStep, PageArea, PageEngineError};
    use vigie_domain::{TabId, WebUrl};

    use super::*;

    /// Double qui enregistre les zones reçues ; le reste du port ne sert pas ici.
    #[derive(Default)]
    struct Recorder(Vec<PageArea>);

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
            self.0.push(area);
            Ok(())
        }
    }

    #[test]
    fn fit_pages_sends_the_layout_pages_area() {
        let mut engine = Recorder::default();
        fit_pages(&mut engine, PhysicalSize::new(1024, 768));
        assert_eq!(engine.0, [layout(1024, 768).unwrap().pages]);
    }

    #[test]
    fn fit_pages_sends_nothing_for_a_too_narrow_window() {
        let mut engine = Recorder::default();
        fit_pages(&mut engine, PhysicalSize::new(200, 768));
        assert_eq!(engine.0.len(), 0);
    }
}
