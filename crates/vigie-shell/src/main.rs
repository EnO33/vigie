//! Racine de composition minimale : une fenêtre tao, une vue, une page (ADR-0005 §2, §5).

mod args;

use std::io::{self, Write};
use std::process::ExitCode;
use std::rc::Rc;

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::rwh_06::{HandleError, HasWindowHandle, WindowHandle};
use tao::window::{Window, WindowBuilder};
use vigie_adapter_wry::{WryPageEngine, X11Environment};
use vigie_app::browse::Browser;
use vigie_app::ports::{PageEvent, PageEventKind};

use crate::args::parse_args;

/// Fenêtre partagée entre le moteur (parent des vues) et la boucle (titre).
struct SharedWindow(Rc<Window>);

impl HasWindowHandle for SharedWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

/// Écrit un message sur stderr ; un échec d'écriture n'a nulle part où être signalé.
fn report(message: &dyn std::fmt::Display) {
    writeln!(io::stderr(), "vigie-shell : {message}").ok();
}

/// Contrat de `tools/spike-moteur/measure.sh` : une ligne seule sur stdout.
fn ready() {
    let mut out = io::stdout();
    writeln!(out, "VIGIE_SPIKE_READY").ok();
    out.flush().ok();
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            report(&error);
            return ExitCode::from(2);
        }
    };
    // Avant `EventLoop::new()` : tao panique sans display.
    let env = match X11Environment::check() {
        Ok(env) => env,
        Err(error) => {
            report(&error);
            return ExitCode::from(3);
        }
    };
    let event_loop = EventLoopBuilder::<PageEvent>::with_user_event().build();
    let window = match WindowBuilder::new().with_title("Vigie").build(&event_loop) {
        Ok(window) => Rc::new(window),
        Err(error) => {
            report(&error);
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    let mut engine = WryPageEngine::new(
        env,
        SharedWindow(Rc::clone(&window)),
        Rc::new(move |event| {
            // Boucle déjà fermée : plus personne à notifier.
            proxy.send_event(event).ok();
        }),
    );
    let mut browser = Browser::new();
    let opened = match &args.url {
        Some(url) => browser.open_page(&mut engine, url),
        None => browser.open_blank(&mut engine),
    };
    if let Err(error) = opened {
        report(&error);
        return ExitCode::FAILURE;
    }
    // Sans URL, rien ne se charge : la vue créée est l'état prêt.
    let mut ready_pending = args.ready_marker;
    if ready_pending && args.url.is_none() {
        ready();
        ready_pending = false;
    }
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::UserEvent(event) = event {
            if ready_pending && event.kind == PageEventKind::LoadFinished {
                ready();
                ready_pending = false;
            }
            browser.on_page_event(event);
            window.set_title(&browser.window_title());
        } else if let Event::WindowEvent { event, .. } = event {
            if let WindowEvent::Resized(size) = event {
                if let Err(error) = engine.resize(size) {
                    report(&error);
                }
            } else if matches!(event, WindowEvent::CloseRequested) {
                *flow = ControlFlow::Exit;
            }
        }
    })
}
