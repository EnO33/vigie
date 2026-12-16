//! Throwaway prototype of today's layout: one `gtk::Fixed` in tao's `default_vbox()`, a 300 px
//! chrome view on the left, one page view on the right. Prints `VIGIE_SPIKE_READY` at the first
//! `PageLoadEvent::Finished` of the page view.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use gtk::prelude::{BoxExt, WidgetExt};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::unix::WindowExtUnix;
use tao::window::WindowBuilder;
use wry::dpi::{LogicalPosition, LogicalSize as WrySize};
use wry::{PageLoadEvent, Rect, WebViewBuilder, WebViewBuilderExtUnix};

const CHROME_WIDTH: u32 = 300;
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const CHROME_HTML: &str = "<!doctype html><body style=\"margin:0;background:#336699\"></body>";

#[derive(Debug, thiserror::Error)]
enum ProtoError {
    #[error("gtk: {0}")]
    Gtk(#[from] gtk::glib::BoolError),
    #[error("webview: {0}")]
    WebView(#[from] wry::Error),
    #[error("window: {0}")]
    Window(#[from] tao::error::OsError),
    #[error("usage: spike-m3 --page <file> [--effects <list>]")]
    Usage,
    #[error("cannot read page {path}: {source}")]
    Page { path: PathBuf, source: std::io::Error },
    #[error("window has no default_vbox")]
    NoVbox,
}

struct Args {
    page: PathBuf,
}

/// `--effects` takes a comma-separated list; later stories add values, none exist yet.
fn parse(args: impl Iterator<Item = String>) -> Result<Args, ProtoError> {
    let mut args = args;
    let mut page = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(ProtoError::Usage)?;
        match flag.as_str() {
            "--page" => page = Some(PathBuf::from(value)),
            "--effects" if value.is_empty() => {}
            _ => return Err(ProtoError::Usage),
        }
    }
    Ok(Args { page: page.ok_or(ProtoError::Usage)? })
}

fn rect(x: u32, width: u32) -> Rect {
    Rect {
        position: LogicalPosition::new(f64::from(x), 0.0).into(),
        size: WrySize::new(f64::from(width), f64::from(HEIGHT)).into(),
    }
}

fn run() -> Result<(), ProtoError> {
    let args = parse(std::env::args().skip(1))?;
    let html = std::fs::read_to_string(&args.page)
        .map_err(|source| ProtoError::Page { path: args.page.clone(), source })?;
    gtk::init()?;
    let event_loop = EventLoopBuilder::new().build();
    let window = WindowBuilder::new()
        .with_title("spike-m3")
        .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
        .with_resizable(false)
        .build(&event_loop)?;
    let vbox = window.default_vbox().ok_or(ProtoError::NoVbox)?;
    let fixed = gtk::Fixed::new();
    vbox.pack_start(&fixed, true, true, 0);
    fixed.show();

    let _chrome = WebViewBuilder::new()
        .with_html(CHROME_HTML)
        .with_bounds(rect(0, CHROME_WIDTH))
        .build_gtk(&fixed)?;
    let _page = WebViewBuilder::new()
        .with_html(html)
        .with_bounds(rect(CHROME_WIDTH, WIDTH - CHROME_WIDTH))
        .with_on_page_load_handler(|event, _| {
            if matches!(event, PageLoadEvent::Finished) {
                let mut out = std::io::stdout().lock();
                // A failed write cannot be reported anywhere more useful than the missing marker.
                let _ = writeln!(out, "VIGIE_SPIKE_READY").and_then(|()| out.flush());
            }
        })
        .build_gtk(&fixed)?;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *flow = ControlFlow::Exit;
        }
    });
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("spike-m3: {e}");
            ExitCode::from(2)
        }
    }
}
