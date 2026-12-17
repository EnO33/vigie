//! Throwaway prototype of today's layout: one `gtk::Fixed` in tao's `default_vbox()`, a 300 px
//! chrome view on the left, one page view on the right. Prints `VIGIE_SPIKE_READY` at the first
//! `PageLoadEvent::Finished` of the page view.

use std::io::Write;
use std::path::PathBuf;
use std::borrow::Cow;
use std::process::ExitCode;
use std::sync::Arc;

use gtk::prelude::{BoxExt, WidgetExt};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::unix::WindowExtUnix;
use tao::window::WindowBuilder;
use wry::dpi::{LogicalPosition, LogicalSize as WrySize};
use wry::http::Response;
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
    #[error("usage: spike-m3 --page <file> [--effects font --font-mechanism data|proto|proto-origin|file --font-file <file>]")]
    Usage,
    #[error("cannot read page {path}: {source}")]
    Page { path: PathBuf, source: std::io::Error },
    #[error("protocol handler: {0}")]
    Handler(String),
    #[error("http response: {0}")]
    Response(#[from] wry::http::Error),
    #[error("cannot read font {path}: {source}")]
    Font { path: PathBuf, source: std::io::Error },
    #[error("window has no default_vbox")]
    NoVbox,
}

#[derive(Clone, Copy, PartialEq)]
enum Mechanism {
    Data,
    Proto,
    ProtoOrigin,
    File,
}

struct FontArgs {
    mechanism: Mechanism,
    /// `--font-family`: what the test string asks for (default `FAMILY`; a reference render asks for a system family).
    family: String,
    file: PathBuf,
}

struct Args {
    page: PathBuf,
    font: Option<FontArgs>,
}

const FAMILY: &str = "VigieBundled";
const TEST_STRING: &str = "Vigie Hamburgefonstiv 0123 gjy";

/// Standard base64 (RFC 4648), written out to avoid a dependency for a throwaway prototype.
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk.first().copied().unwrap_or(0), chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(T.get(usize::try_from((n >> shift) & 63).unwrap_or(0)).copied().unwrap_or(b'A')));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The chrome's HTML for the font effect: the test string in the bundled family, and a report through IPC
/// once the font is settled (`document.fonts.check` and the status of every `FontFace`).
fn font_html(src_url: &str, family: &str) -> String {
    // #889: SPIKE_CSP, when set, is the CSP of the document (the product's, plus the probe's script hash).
    let csp = std::env::var("SPIKE_CSP")
        .map(|c| format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{c}\">"))
        .unwrap_or_default();
    format!(
        "<!doctype html><meta charset=utf-8>{csp}<style>@font-face{{font-family:'{FAMILY}';src:url('{src_url}')}}\
body{{margin:0;background:#fff;color:#000}}#t{{position:absolute;left:0;top:100px;width:300px;font:28px '{family}',serif;white-space:nowrap;overflow:hidden}}</style>\
<div id=t>{TEST_STRING}</div><script>\
const send=m=>window.ipc.postMessage(m);\
document.fonts.load(\"28px '{FAMILY}'\").then(()=>{{\
const st=[...document.fonts].map(f=>f.family+':'+f.status).join(',');\
send('font check='+document.fonts.check(\"28px '{FAMILY}'\")+' faces='+st);}}).catch(e=>send('font load-error '+e));\
</script>"
    )
}

/// `--effects` takes a comma-separated list; later stories add values, none exist yet.
fn parse(args: impl Iterator<Item = String>) -> Result<Args, ProtoError> {
    let mut args = args;
    let mut page = None;
    let mut font: Option<FontArgs> = None;
    let (mut mech, mut ffile, mut fam) = (None, None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(ProtoError::Usage)?;
        match flag.as_str() {
            "--page" => page = Some(PathBuf::from(value)),
            "--effects" if value.is_empty() => {}
            "--effects" if value == "font" => font = Some(FontArgs { mechanism: Mechanism::Data, family: String::new(), file: PathBuf::new() }),
            "--font-mechanism" => mech = Some(match value.as_str() {
                "data" => Mechanism::Data,
                "proto" => Mechanism::Proto,
                "proto-origin" => Mechanism::ProtoOrigin,
                "file" => Mechanism::File,
                _ => return Err(ProtoError::Usage),
            }),
            "--font-file" => ffile = Some(PathBuf::from(value)),
            "--font-family" => fam = Some(value),
            _ => return Err(ProtoError::Usage),
        }
    }
    if let Some(f) = font.as_mut() {
        f.mechanism = mech.ok_or(ProtoError::Usage)?;
        f.file = ffile.ok_or(ProtoError::Usage)?;
        f.family = fam.unwrap_or_else(|| FAMILY.to_owned());
    }
    Ok(Args { page: page.ok_or(ProtoError::Usage)?, font })
}

fn rect(x: u32, width: u32) -> Rect {
    Rect {
        position: LogicalPosition::new(f64::from(x), 0.0).into(),
        size: WrySize::new(f64::from(width), f64::from(HEIGHT)).into(),
    }
}

fn report(source: &str, body: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{source} {body}").and_then(|()| out.flush());
}

/// Serves the font on `vigie://font/inter.ttf`; anything else, or an unreadable font, is a 404 (never a panic).
fn serve(font: &Result<Vec<u8>, ProtoError>, path: &str) -> Result<Response<Cow<'static, [u8]>>, ProtoError> {
    let bytes = font.as_ref().map_err(|e| ProtoError::Handler(e.to_string()))?;
    if path != "/inter.ttf" {
        return Err(ProtoError::Handler(format!("no such path {path}")));
    }
    Ok(Response::builder().header("Content-Type", "font/ttf").body(Cow::Owned(bytes.clone()))?)
}

fn font_chrome<'a>(builder: WebViewBuilder<'a>, font: &FontArgs) -> WebViewBuilder<'a> {
    let loaded = std::fs::read(&font.file).map_err(|source| ProtoError::Font { path: font.file.clone(), source });
    if let Err(e) = &loaded {
        eprintln!("spike-m3: {e}: the test string falls back to a system font");
    }
    let (src, with_url) = match font.mechanism {
        Mechanism::Data => (format!("data:{};base64,{}", std::env::var("SPIKE_FONT_MIME").unwrap_or_else(|_| "font/ttf".to_owned()), base64(loaded.as_deref().unwrap_or_default())), false),
        Mechanism::File => (format!("file://{}", font.file.display()), false),
        Mechanism::Proto => ("vigie://font/inter.ttf".to_owned(), false),
        Mechanism::ProtoOrigin => ("vigie://font/inter.ttf".to_owned(), true),
    };
    let html = Arc::new(font_html(&src, &font.family));
    let page = Arc::clone(&html);
    let builder = if matches!(font.mechanism, Mechanism::Proto | Mechanism::ProtoOrigin) {
        builder.with_custom_protocol("vigie".to_owned(), move |_, request| {
            let path = request.uri().path().to_owned();
            let answer = if path == "/index.html" {
                Response::builder().header("Content-Type", "text/html").body(Cow::Owned(page.as_bytes().to_vec())).map_err(ProtoError::from)
            } else {
                serve(&loaded, &path)
            };
            answer.unwrap_or_else(|e| {
                eprintln!("spike-m3: protocol handler: {e}");
                let mut not_found = Response::new(Cow::Borrowed(&b""[..]));
                *not_found.status_mut() = wry::http::StatusCode::NOT_FOUND;
                not_found
            })
        })
    } else {
        builder
    };
    if with_url { builder.with_url("vigie://chrome/index.html") } else { builder.with_html(html.as_str().to_owned()) }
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

    let chrome = WebViewBuilder::new().with_bounds(rect(0, CHROME_WIDTH));
    let chrome = match &args.font {
        None => chrome.with_html(CHROME_HTML),
        Some(font) => font_chrome(chrome, font),
    };
    let _chrome = chrome.with_ipc_handler(|req| report("CHROME", req.body())).build_gtk(&fixed)?;
    let _page = WebViewBuilder::new()
        .with_ipc_handler(|req| report("PAGE", req.body()))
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
