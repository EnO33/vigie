//! Scénarios X11 sur le thread principal (GTK l'exige), sans harnais (ADR-0005 §7).

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gtk::gdk::prelude::GdkContextExt;
use gtk::glib::prelude::ObjectExt;
use gtk::prelude::{Cast, ContainerExt};
use tao::event_loop::EventLoop;
use tao::platform::unix::WindowExtUnix;
use tao::window::{Window, WindowBuilder};
use vigie_adapter_wry::UiMessageError;
use vigie_adapter_wry::{
    ChromeError, EnvironmentError, OnLost, ViewHost, WryChrome, WryPageEngine, X11Environment,
};
use vigie_app::address_bar::AddressBar;
use vigie_app::ai::{ProviderKind, Role};
use vigie_app::ai_panel::{AiPanelView, TurnState, TurnView};
use vigie_app::appearance::{
    Accent, Appearance, AppearanceCommand, AppearanceNotice, AppearanceView, Density, Theme,
    ThemeChoice, WindowBackground,
};
use vigie_app::browse::HistoryStatus;
use vigie_app::design::{Px, Rgb, TOKENS, tokens};
use vigie_app::history_view::{HistoryLabel, HistoryRow, HistoryView};
use vigie_app::keys_view::{KeyNotice, KeyRow, KeyState, KeychainState, KeysView};
use vigie_app::layout::{ChromeMode, Layout, PanelState, layout};
use vigie_app::ports::{
    HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind, WindowSurface,
};
use vigie_app::tab_bar::{TabLabel, TabRow};
use vigie_app::ui_command::{AiCommand, ApiKeyInput, KeyCommand, UiCommand};
use vigie_domain::{
    AddressInput, HistoryEntryId, HistoryQuery, PageTitle, TabId, TabStrip, WebUrl,
};
use webkit2gtk::glib::{LogLevels, log_set_always_fatal};
use webkit2gtk::{DownloadExt, SettingsExt, WebContextExt, WebViewExt};

type Events = Rc<RefCell<Vec<PageEvent>>>;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Le serveur local a reçu le `POST /pinged` d'un `<a ping>`.
static PINGED: AtomicBool = AtomicBool::new(false);

/// Story #1111: a full-window page above everything that swallows mouse and pointer events in the
/// capture phase.
const HOSTILE_MOUSE: &str = concat!(
    "<title>hostile</title><div style=\"position:fixed;inset:0;z-index:2147483647\"></div>",
    "<script>for (const t of [\"mousemove\", \"mouseover\", \"mouseout\", \"pointermove\"])",
    "document.addEventListener(t, e => { e.preventDefault(); e.stopImmediatePropagation() }, true)</script>"
);

fn page(path: &str) -> &'static str {
    match path {
        "/refused" => concat!(
            "<title>f</title><script>",
            "location = \"ftp://127.0.0.1:1/\";",
            "setTimeout(() => { document.title = location.href }, 500)",
            "</script>"
        ),
        "/popup" => concat!(
            "<title>p</title><a id=l target=_blank href=\"https://a.test/blank\">x</a><script>",
            "document.getElementById(\"l\").click();",
            "window.open(\"https://a.test/\")",
            "</script>"
        ),
        "/ping" => concat!(
            "<a id=l ping=\"/pinged\" href=\"/a\">x</a>",
            "<script>document.getElementById(\"l\").click()</script>"
        ),
        "/close" => "<script>setTimeout(() => window.close(), 200)</script>",
        "/iso" => concat!(
            "<script>try { window.postMessage(\"x\", \"*\") } catch (e) {}",
            "document.title = [typeof window.ipc, typeof (window.webkit && window.webkit.messageHandlers)].join(\",\")",
            "</script>"
        ),
        "/ipc" => concat!(
            "<script>window.ipc?.postMessage('{\"cmd\":\"new_tab\"}');",
            "window.webkit?.messageHandlers?.ipc?.postMessage('{\"cmd\":\"new_tab\"}');",
            "window.ipc?.postMessage('{\"cmd\":\"key_set\",\"provider\":\"openai\",\"key\":\"sk-vigie-witness-page\"}');",
            "window.webkit?.messageHandlers?.ipc?.postMessage('{\"cmd\":\"key_set\",\"provider\":\"openai\",\"key\":\"sk-vigie-witness-page\"}');",
            "document.title = \"done\"</script>"
        ),
        "/nav" => concat!(
            "<title>n</title><script>",
            "setTimeout(() => history.pushState({}, \"\", \"/b\"), 300);",
            "setTimeout(() => { location.hash = \"x\" }, 600);",
            "setTimeout(() => history.back(), 900)",
            "</script>"
        ),
        "/spa" => concat!(
            "<title>s</title><img src=/slow><script>",
            "setTimeout(() => history.pushState({}, \"\", \"/route2\"), 300)",
            "</script>"
        ),
        // #282 pages: sub-resource `/slow` loading, then a navigation that may not commit, then a
        // `pushState` 300 ms later.
        "/p-nocontent" => concat!(
            "<img src=/slow><script>setTimeout(() => { location.href = \"/nocontent\" }, 300);",
            "setTimeout(() => history.pushState({}, \"\", \"/route2\"), 600)</script>"
        ),
        "/p-attach" => concat!(
            "<img src=/slow><script>setTimeout(() => { location.href = \"/attach\" }, 300);",
            "setTimeout(() => history.pushState({}, \"\", \"/route2\"), 600)</script>"
        ),
        "/stopper" => concat!(
            "<img src=/slow><script>location.href = \"/slow\";",
            "setTimeout(() => window.stop(), 300);",
            "setTimeout(() => history.pushState({}, \"\", \"/route2\"), 600)</script>"
        ),
        // #138: a committed page that itself starts a navigation to the slow `/slow`.
        "/goslow" => "<title>g</title><script>location = \"/slow\"</script>",
        "/hang-page" => concat!(
            "<img src=/hang><script>",
            "setTimeout(() => history.pushState({}, \"\", \"/route3\"), 1500)</script>"
        ),
        "/blank" => "<script>setTimeout(() => { location = \"about:blank\" }, 300)</script>",
        // Story #945: paints to its edges above everything and asks for fullscreen on load and on click.
        "/hostile-card" => concat!(
            "<title>h</title><style>html,body{margin:0;background:#f00}",
            "#c{position:fixed;inset:0;z-index:2147483647;background:#f00}</style><div id=c></div>",
            "<script>const fs = () => document.documentElement.requestFullscreen?.().catch(() => {});",
            // The title reports what the page sees (#1050); `requestFullscreen?.()` is optional-called so the listener survives a missing API.
            "const e = document.documentElement; const report = () => { document.title = \"fs:\" + typeof e.requestFullscreen",
            " + \":\" + typeof e.webkitRequestFullscreen + \":\" + typeof e.webkitRequestFullScreen",
            " + \":\" + (document.fullscreenEnabled === true) + \":\" + document.fullscreenElement };",
            "fs(); addEventListener(\"click\", () => { fs(); setTimeout(report, 300) })</script>"
        ),
        // #1055: a playing video asks for WebKit's own fullscreen on a real click; the title reports the result.
        "/video-card" => concat!(
            "<title>v</title><style>html,body{margin:0}video{width:100vw;height:100vh}</style>",
            "<video id=v src=/video.avi loop muted></video><script>const v = document.getElementById(\"v\");",
            "const report = () => { document.title = \"vfs:\" + v.webkitDisplayingFullscreen + \":\" + (!v.paused && v.currentTime > 0) };",
            "addEventListener(\"click\", () => { v.play().catch(() => {});",
            "try { v.webkitEnterFullscreen() } catch (e) {} setTimeout(() => { try { v.webkitEnterFullscreen() } catch (e) {} }, 500);",
            "setTimeout(report, 1500) })</script>"
        ),
        "/input-card" => INPUT_CARD,
        "/hostile" => r#"<script>document.title = "a\u0001b\u202e  c"</script>"#,
        "/untitle" => concat!(
            "<script>document.title = \"A\";",
            "setTimeout(() => { document.title = \"\" }, 300)</script>"
        ),
        "/untitle-hostile" => concat!(
            "<script>document.title = \"A\";",
            "setTimeout(() => { document.title = \"\\u0001\\u202e  \" }, 300)</script>"
        ),
        "/hostile-mouse" => HOSTILE_MOUSE,
        "/link" => concat!(
            "<title>l</title><a id=l href=\"/link\">x</a><script>",
            "if (!window.name) { window.name = \"1\";",
            "setTimeout(() => document.getElementById(\"l\").click(), 300) }",
            "</script>"
        ),
        _ => "<title>Vigie test</title><p>ok</p>",
    }
}

/// Serveur local, une réponse par connexion, jamais d'accès externe.
fn serve() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        // One thread per connection: `/slow` must not block the other requests.
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buf = [0_u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned();
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                if req.starts_with("POST /pinged") {
                    PINGED.store(true, Ordering::SeqCst);
                }
                if path == "/slow" {
                    std::thread::sleep(Duration::from_secs(2));
                }
                // #282: answers after longer than `TIMEOUT`, so `is-loading` never ends in a test.
                if path == "/hang" {
                    std::thread::sleep(TIMEOUT.saturating_add(Duration::from_secs(2)));
                }
                if path == "/nocontent" {
                    stream
                        .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                        .ok();
                    return;
                }
                if path == "/video.avi" {
                    serve_video(&mut stream, &req);
                    return;
                }
                let body = page(path);
                let disposition = if path == "/attach" {
                    "Content-Disposition: attachment; filename=a.html\r\n"
                } else {
                    ""
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n{disposition}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).ok();
            });
        }
    });
    Ok(port)
}

/// #1055: `WebKit`'s media pipeline only accepts a `206` answer to its `Range` requests.
fn serve_video(stream: &mut std::net::TcpStream, req: &str) {
    let video: &[u8] = include_bytes!("../../../tools/engine/video.avi");
    let last = video.len().saturating_sub(1);
    let range = req
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("range: bytes=")
                .map(str::to_owned)
        })
        .and_then(|r| {
            let (from, to) = r.split_once('-')?;
            Some((
                from.trim().parse().ok()?,
                to.trim().parse().unwrap_or(last).min(last),
            ))
        });
    let (status, from, to) = match range {
        Some((from, to)) if from <= to => ("206 Partial Content", from, to),
        _ => ("200 OK", 0, last),
    };
    let body = video.get(from..=to).unwrap_or_default();
    // The label is a supported container name; GStreamer sniffs the real format.
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {from}-{to}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        video.len(),
        body.len()
    );
    stream.write_all(head.as_bytes()).ok();
    stream.write_all(body).ok();
}

/// Itère la boucle GTK jusqu'à `done` ou la fin du délai ; renvoie si `done` est vrai.
fn pump(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        gtk::main_iteration_do(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    done()
}

fn has(events: &Events, kind: &PageEventKind) -> bool {
    events.borrow().iter().any(|e| &e.kind == kind)
}

/// Waits until the page reports `title` through a `TitleChanged` event.
fn wait_title(events: &Events, title: &str, what: &str) -> Result<(), String> {
    let kind = PageEventKind::TitleChanged(PageTitle::parse(title).map_err(|e| e.to_string())?);
    check(pump(TIMEOUT, || has(events, &kind)), what)
}

fn count(events: &Events, kind: &PageEventKind) -> usize {
    events.borrow().iter().filter(|e| &e.kind == kind).count()
}

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_owned()) }
}

fn url(port: u16, path: &str) -> Result<WebUrl, String> {
    WebUrl::parse(&at(port, path)).map_err(|e| e.to_string())
}

struct Fx {
    engine: WryPageEngine,
    window: Window,
    events: Events,
    port: u16,
    t: TabId,
}

fn ok(r: Result<(), PageEngineError>) -> Result<(), String> {
    r.map_err(|err| err.to_string())
}

/// The view host of a tao window: one `gtk::Layout` in its default box.
fn host_of(env: &X11Environment, window: &Window) -> Result<ViewHost, String> {
    let window_box = window
        .default_vbox()
        .ok_or("window without a default box")?;
    Ok(ViewHost::new(env.clone(), window_box))
}

fn run_engine(env: X11Environment) -> Result<(), String> {
    let port = serve()?;
    let event_loop = EventLoop::new();
    let window: Window = WindowBuilder::new()
        .build(&event_loop)
        .map_err(|err| err.to_string())?;
    let events: Events = Rc::default();
    let sink = Rc::clone(&events);
    let host = host_of(&env, &window)?;
    let engine = WryPageEngine::new(env, host, Rc::new(move |ev| sink.borrow_mut().push(ev)));
    let t = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|err| err.to_string())?;
    let mut fx = Fx {
        engine,
        window,
        events,
        port,
        t,
    };
    settings_before_load(&mut fx)?;
    initial_and_load(&mut fx)?;
    history_and_reload(&mut fx)?;
    url_changes(&mut fx)?;
    failed_loads(&mut fx)?;
    push_state_while_loading(&mut fx)?;
    page_navigation_never_shows_early(&mut fx)?;
    if std::env::var_os("VIGIE_MEASURE_282").is_some() {
        measure_282(&mut fx)?;
    }
    adversarial(&mut fx)?;
    downloads_refused(&mut fx)?;
    hardening(&mut fx)?;
    let mask = fatal_mask();
    self_closed_view(&mut fx)?;
    check(
        fatal_mask() == mask,
        "self_closed_view left the fatal mask changed",
    )?;
    fatal_mask_restored()?;
    visibility_and_area(&mut fx)?;
    hosted_in_one_layout(&mut fx)?;
    closed_view(&mut fx)
}

fn initial_and_load(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    // F4 : pas de chargement initial.
    ok(engine.create_view(t))?;
    ok(engine.set_page_area(PageArea::new(0, 0, 800, 600).map_err(|e| e.to_string())?))?;
    pump(Duration::from_secs(1), || false);
    check(events.borrow().is_empty(), "événement sans load")?;
    check(
        engine.create_view(t) == Err(PageEngineError::ViewAlreadyExists(t)),
        "double create_view",
    )?;
    // A history step with no entry is refused, not silently accepted.
    check(
        engine.history(t, HistoryStep::Back)
            == Err(PageEngineError::NoHistoryEntry(t, HistoryStep::Back)),
        "Back without entry",
    )?;
    check(
        engine.history(t, HistoryStep::Forward)
            == Err(PageEngineError::NoHistoryEntry(t, HistoryStep::Forward)),
        "Forward without entry",
    )?;
    let a = url(*port, "/a")?;
    ok(engine.load(t, &a))?;
    let title = PageTitle::parse("Vigie test").map_err(|err| err.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(title.clone()))
                && has(events, &PageEventKind::LoadFinished)
        }),
        "chargement /a",
    )?;
    let kinds: Vec<_> = events.borrow().iter().map(|ev| ev.kind.clone()).collect();
    let started = kinds.iter().position(|k| k == &PageEventKind::LoadStarted);
    let changed = kinds
        .iter()
        .position(|k| k == &PageEventKind::UrlChanged(a.clone()));
    let finished = kinds.iter().position(|k| k == &PageEventKind::LoadFinished);
    check(
        matches!((started, changed, finished), (Some(first), Some(second), Some(last)) if first < second && second < last),
        "ordre LoadStarted < UrlChanged < LoadFinished",
    )?;
    // #292 §3: measured order of the title against the address on a blank view's first load.
    log_events("first load: title versus url", events);
    let titled = kinds
        .iter()
        .position(|k| k == &PageEventKind::TitleChanged(title.clone()));
    check(
        matches!((changed, titled), (Some(url_at), Some(title_at)) if url_at < title_at),
        "UrlChanged expected before TitleChanged on a blank view's first load",
    )?;
    check(
        events.borrow().iter().all(|ev| ev.tab == t),
        "onglet des événements",
    )
}

fn history_and_reload(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    let (a, b) = (url(*port, "/a")?, url(*port, "/b")?);
    ok(engine.load(t, &b))?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::UrlChanged(b.clone()))
        }),
        "chargement /b",
    )?;
    check(
        pump(TIMEOUT, || count(events, &PageEventKind::LoadFinished) >= 2),
        "fin de /b",
    )?;
    events.borrow_mut().clear();
    ok(engine.history(t, HistoryStep::Back))?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::UrlChanged(a.clone()))
        }),
        "Back",
    )?;
    ok(engine.history(t, HistoryStep::Forward))?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::UrlChanged(b.clone()))
        }),
        "Forward",
    )?;
    check(
        pump(TIMEOUT, || count(events, &PageEventKind::LoadFinished) >= 2),
        "fin du Forward",
    )?;
    events.borrow_mut().clear();
    ok(engine.reload(t))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "reload",
    )?;
    let kinds: Vec<_> = events.borrow().iter().map(|ev| ev.kind.clone()).collect();
    let started = kinds.iter().position(|k| k == &PageEventKind::LoadStarted);
    let finished = kinds.iter().position(|k| k == &PageEventKind::LoadFinished);
    check(
        matches!((started, finished), (Some(first), Some(last)) if first < last),
        "LoadStarted < LoadFinished order on reload",
    )?;
    // #184: a reload, a load of the address already shown and a link click to it each commit again.
    pump(Duration::from_millis(500), || false);
    log_events("reload", events);
    check(
        url_changed(events) == [b.as_str().to_owned()],
        "reload: UrlChanged expected once",
    )?;
    events.borrow_mut().clear();
    ok(engine.load(t, &b))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "same address",
    )?;
    pump(Duration::from_millis(500), || false);
    log_events("same address", events);
    check(
        url_changed(events) == [b.as_str().to_owned()],
        "same address: UrlChanged expected once",
    )?;
    events.borrow_mut().clear();
    let link = url(*port, "/link")?;
    ok(engine.load(t, &link))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "/link",
    )?;
    // The page clicks its own link once (`window.name` guards against a loop).
    check(
        pump(TIMEOUT, || url_changed(events).len() >= 2),
        "link click to the current page",
    )?;
    pump(Duration::from_millis(500), || false);
    log_events("link click", events);
    check(
        url_changed(events) == [link.as_str().to_owned(), link.as_str().to_owned()],
        "link click: UrlChanged expected twice",
    )
}

fn log_events(what: &str, events: &Events) {
    writeln!(
        std::io::stderr(),
        "{what}: {:?}",
        events
            .borrow()
            .iter()
            .map(|e| e.kind.clone())
            .collect::<Vec<_>>()
    )
    .ok();
}

/// Timestamped event dump on stderr.
fn log(what: &str, start: Instant, events: &Events) {
    writeln!(
        std::io::stderr(),
        "{:>5}ms {what}: {:?}",
        start.elapsed().as_millis(),
        events
            .borrow()
            .iter()
            .map(|e| e.kind.clone())
            .collect::<Vec<_>>()
    )
    .ok();
}

/// Address of `path` on the local test server.
fn at(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn url_changed(events: &Events) -> Vec<String> {
    events
        .borrow()
        .iter()
        .filter_map(|ev| match &ev.kind {
            PageEventKind::UrlChanged(u) => Some(u.as_str().to_owned()),
            PageEventKind::LoadStarted
            | PageEventKind::LoadFinished
            | PageEventKind::TitleChanged(_)
            | PageEventKind::TitleCleared
            | PageEventKind::UrlCleared
            | PageEventKind::RendererLost
            | PageEventKind::NewWindowRequested(_)
            | PageEventKind::ViewClosed => None,
        })
        .collect()
}

/// #126 : `UrlChanged` en même document, une fois par URI, jamais avant `Committed` pour un
/// chargement hôte, jamais pour `about:blank`. Le journal est écrit sur stderr.
fn url_changes(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    let port = *port;
    let start = Instant::now();
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/a")?))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "/a",
    )?;
    // Cas 1 : chargement hôte, même page, autre fragment.
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/a#f")?))?;
    check(
        pump(TIMEOUT, || url_changed(events) == [at(port, "/a#f")]),
        "fragment hôte",
    )
    .inspect_err(|_| log("échec fragment hôte", start, events))?;
    log("fragment hôte", start, events);
    // pushState, fragment, back par la page ; une seule notification par URI.
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/nav")?))?;
    let expected = [
        at(port, "/nav"),
        at(port, "/b"),
        at(port, "/b#x"),
        at(port, "/b"),
    ];
    check(
        pump(TIMEOUT, || url_changed(events).len() >= expected.len()),
        "pushState/fragment/back",
    )?;
    pump(Duration::from_millis(500), || false);
    log("nav", start, events);
    check(
        url_changed(events) == expected,
        "UrlChanged en double ou manquant",
    )?;
    // Cas 2 : historique hôte, même document puis entre documents (entrées créées par l'hôte :
    // WebKit saute les entrées `pushState` sans geste utilisateur).
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/a")?))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "/a",
    )?;
    let same_doc = [
        at(port, "/a"),
        at(port, "/a#g"),
        at(port, "/a"),
        at(port, "/a#g"),
    ];
    ok(engine.load(t, &url(port, "/a#g")?))?;
    for step in [None, Some(HistoryStep::Back), Some(HistoryStep::Forward)] {
        let seen = url_changed(events).len();
        if let Some(step) = step {
            ok(engine.history(t, step))?;
        }
        check(
            pump(TIMEOUT, || url_changed(events).len() > seen),
            "historique même document",
        )
        .inspect_err(|_| log("échec historique même document", start, events))?;
    }
    check(url_changed(events) == same_doc, "historique même document")?;
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/c")?))?;
    check(
        pump(TIMEOUT, || url_changed(events) == [at(port, "/c")]),
        "/c",
    )?;
    ok(engine.history(t, HistoryStep::Back))?;
    check(
        pump(TIMEOUT, || {
            url_changed(events) == [at(port, "/c"), at(port, "/a#g")]
        }),
        "Back entre documents",
    )
    .inspect_err(|_| log("échec Back entre documents", start, events))?;
    pump(Duration::from_millis(500), || false);
    log("historique hôte", start, events);
    check(url_changed(events).len() == 2, "doublon à l'historique")?;
    url_changes_slow(fx, start)
}

/// A server that answers one connection, then stops listening: the next connection is refused.
fn serve_once() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0_u8; 2048];
            let _read = stream.read(&mut buf).unwrap_or(0);
            let body = page("/");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).ok();
        }
    });
    Ok(port)
}

/// #270: a failed reload and a failed load of a new address. Pins what the adapter emits, hence
/// whether `Browser` records a visit (ADR-0008 H11c). The raw sequence is written on stderr.
fn failed_loads(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine, events, t, ..
    } = fx;
    let t = *t;
    let dead = serve_once()?;
    let page_url = url(dead, "/")?;
    ok(engine.load(t, &page_url))?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::UrlChanged(page_url.clone()))
        }),
        "failed_loads: first load",
    )?;
    // The title of the first page arrives after `UrlChanged`: let it land before the sequences.
    pump(Duration::from_secs(1), || false);
    let m = Meter {
        t0: Rc::new(std::cell::Cell::new(None)),
        seen: std::cell::Cell::new(0),
    };
    probe_signals(dead, &m.t0);
    let result = failed_loads_run(engine, events, t, dead, &page_url, &m);
    // The probes stay connected to the page view: silence them for the rest of the suite.
    m.t0.set(None);
    result
}

/// Waits for the second `LoadFinished`, lets late events land, then returns the kind sequence.
fn settled_kinds(m: &Meter, events: &Events) -> Vec<PageEventKind> {
    pump(TIMEOUT, || count(events, &PageEventKind::LoadFinished) >= 2);
    m.wait(events, 500);
    events.borrow().iter().map(|e| e.kind.clone()).collect()
}

fn failed_loads_run(
    engine: &mut WryPageEngine,
    events: &Events,
    t: TabId,
    dead: u16,
    page_url: &WebUrl,
    m: &Meter,
) -> Result<(), String> {
    use PageEventKind::{LoadFinished, LoadStarted, TitleCleared, UrlChanged};
    m.begin("failed reload (server stopped)", events);
    ok(engine.reload(t))?;
    let got = settled_kinds(m, events);
    log_events("failed reload", events);
    check(
        got == [
            LoadStarted,
            LoadFinished,
            LoadStarted,
            TitleCleared,
            UrlChanged(page_url.clone()),
            LoadFinished,
        ],
        &format!("failed reload: unexpected sequence {got:?}"),
    )?;
    m.begin("failed load of a new address", events);
    let other = url(dead, "/other")?;
    ok(engine.load(t, &other))?;
    let got_new = settled_kinds(m, events);
    log_events("failed new address", events);
    check(
        got_new
            == [
                LoadStarted,
                LoadFinished,
                UrlChanged(other.clone()),
                LoadStarted,
                UrlChanged(other),
                LoadFinished,
            ],
        &format!("failed new address: unexpected sequence {got_new:?}"),
    )
}

/// Fin du scénario `url_changes` : chargement hôte lent puis `about:blank`.
fn url_changes_slow(fx: &mut Fx, start: Instant) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    let port = *port;
    // Chargement hôte lent : rien avant Committed.
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/slow")?))?;
    pump(Duration::from_millis(1500), || false);
    log("slow à 1,5 s", start, events);
    check(url_changed(events).is_empty(), "UrlChanged avant Committed")?;
    check(
        pump(TIMEOUT, || url_changed(events) == [at(port, "/slow")]),
        "UrlChanged après Committed",
    )?;
    pump(Duration::from_millis(500), || false);
    check(
        url_changed(events) == [at(port, "/slow")],
        "doublon après Committed",
    )?;
    log("slow committed", start, events);
    // about:blank commits with no web address: `UrlCleared`, never `UrlChanged` (#292).
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/blank")?))?;
    // 2e LoadFinished : la page a bien navigué vers about:blank.
    check(
        pump(TIMEOUT, || count(events, &PageEventKind::LoadFinished) >= 2),
        "navigation vers about:blank",
    )?;
    pump(Duration::from_millis(500), || false);
    log("about:blank", start, events);
    check(
        url_changed(events) == [at(port, "/blank")],
        "UrlChanged pour about:blank",
    )?;
    check(
        count(events, &PageEventKind::UrlCleared) == 1,
        "UrlCleared expected once for about:blank",
    )
}

/// #137 : a page `pushState` shows while a sub-resource still loads; a host `load()` (same or
/// other origin) never shows before its `Committed`. Timestamped log on stderr.
fn push_state_while_loading(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    let port = *port;
    let other = |p: &str| format!("http://localhost:{port}{p}");
    // AC1: pushState at 300 ms, sub-resource until 2 s: shown before LoadFinished, within 1 s.
    events.borrow_mut().clear();
    let mut start = Instant::now();
    ok(engine.load(t, &url(port, "/spa")?))?;
    check(
        pump(Duration::from_millis(1300), || {
            url_changed(events).contains(&at(port, "/route2"))
        }),
        "pushState not shown during sub-resource load",
    )
    .inspect_err(|_| log("pushState missing", start, events))?;
    log("pushState shown", start, events);
    check(
        !has(events, &PageEventKind::LoadFinished),
        "pushState shown only after LoadFinished",
    )?;
    // AC2: host loads during the sub-resource load; `/slow` answers after 2 s.
    for (what, target) in [
        ("same origin", at(port, "/slow")),
        ("other origin", other("/slow")),
    ] {
        events.borrow_mut().clear();
        ok(engine.load(t, &url(port, "/spa")?))?;
        pump(Duration::from_millis(500), || false);
        let before = url_changed(events);
        let target_url = WebUrl::parse(&target).map_err(|e| e.to_string())?;
        ok(engine.load(t, &target_url))?;
        start = Instant::now();
        pump(Duration::from_millis(1200), || false);
        log(&format!("host load {what} at 1,2 s"), start, events);
        check(
            !url_changed(events).contains(&target),
            "UrlChanged before Committed for a host load",
        )?;
        check(
            pump(TIMEOUT, || url_changed(events).contains(&target)),
            "UrlChanged after Committed for a host load",
        )?;
        log(&format!("host load {what} committed"), start, events);
        check(
            url_changed(events).len() > before.len(),
            "no new UrlChanged",
        )?;
    }
    // Residual limit (#137): host same-document Back while the sub-resource still loads. Logged,
    // not asserted: `HostNavigation` hides the notification until `is-loading` turns false.
    events.borrow_mut().clear();
    ok(engine.load(t, &url(port, "/spa")?))?;
    pump(Duration::from_millis(500), || false);
    ok(engine.load(t, &url(port, "/spa#x")?))?;
    pump(Duration::from_millis(300), || false);
    events.borrow_mut().clear();
    start = Instant::now();
    ok(engine.history(t, HistoryStep::Back))?;
    pump(TIMEOUT, || {
        url_changed(events).len() > 1 && has(events, &PageEventKind::LoadFinished)
    });
    log("host Back during sub-resource load", start, events);
    Ok(())
}

/// #138: a page-initiated navigation (`location = "/slow"`) never shows its address before the
/// engine commits it; the bar keeps the committed page's address meanwhile.
fn page_navigation_never_shows_early(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let (t, port) = (*t, *port);
    events.borrow_mut().clear();
    let start = Instant::now();
    ok(engine.load(t, &url(port, "/goslow")?))?;
    check(
        pump(TIMEOUT, || url_changed(events) == [at(port, "/goslow")]),
        "/goslow not committed",
    )?;
    // `/slow` answers 2 s after the request: still pending here.
    pump(Duration::from_millis(1200), || false);
    log("page navigation 1.2 s after /goslow", start, events);
    check(
        url_changed(events) == [at(port, "/goslow")],
        "UrlChanged before Committed for a page-initiated navigation",
    )?;
    check(
        pump(TIMEOUT, || url_changed(events).contains(&at(port, "/slow"))),
        "UrlChanged after Committed for a page-initiated navigation",
    )?;
    // Settle: a late duplicate must not slip past the sequence check.
    pump(Duration::from_millis(500), || false);
    log("page navigation committed", start, events);
    // The discriminating assertion: WebKit sends no `uri` notify before the response, so the
    // early check above cannot fail alone. A guard bypass shows the busy URI early and then the
    // commit repeats it (`[/goslow, /slow, /slow]`); only this exact sequence catches that.
    check(
        url_changed(events) == [at(port, "/goslow"), at(port, "/slow")],
        "unexpected UrlChanged sequence",
    )
}

/// `file:` refusé, titre hostile nettoyé.
fn adversarial(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    events.borrow_mut().clear();
    ok(engine.load(t, &url(*port, "/refused")?))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "page /refused did not finish loading",
    )?;
    // La navigation vers une cible refusée ne démarre aucun second chargement ;
    // la vue reste sur la page (son `location.href`, recopié dans le titre).
    let here = PageTitle::parse(url(*port, "/refused")?.as_str()).map_err(|err| err.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(here.clone()))
        }),
        "view left page /refused",
    )?;
    check(
        count(events, &PageEventKind::LoadStarted) == 1,
        "navigation refusée a démarré un chargement",
    )?;
    events.borrow_mut().clear();
    ok(engine.load(t, &url(*port, "/hostile")?))?;
    let expected = PageTitle::parse("a\u{1}b\u{202e}  c").map_err(|err| err.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(expected.clone()))
        }),
        "titre hostile nettoyé",
    )?;
    // #290: an empty, or fully cleaned-away, title clears the tab title after the first one.
    for path in ["/untitle", "/untitle-hostile"] {
        events.borrow_mut().clear();
        ok(engine.load(t, &url(*port, path)?))?;
        let a = PageTitle::parse("A").map_err(|err| err.to_string())?;
        check(
            pump(TIMEOUT, || {
                has(events, &PageEventKind::TitleChanged(a.clone()))
            }),
            "titre A",
        )?;
        // WebKit also notifies an empty title at each load start: only a clear after `A` counts.
        events.borrow_mut().clear();
        check(
            pump(TIMEOUT, || has(events, &PageEventKind::TitleCleared)),
            &format!("{path}: titre vidé"),
        )?;
    }
    Ok(())
}

/// Les `WebKitWebView` vivantes : wry les place dans leurs propres fenêtres GTK.
fn webviews() -> Vec<webkit2gtk::WebView> {
    fn walk(w: &gtk::Widget, out: &mut Vec<webkit2gtk::WebView>) {
        if let Ok(v) = w.clone().downcast::<webkit2gtk::WebView>() {
            out.push(v);
        } else if let Ok(c) = w.clone().downcast::<gtk::Container>() {
            for ch in &c.children() {
                walk(ch, out);
            }
        }
    }
    let mut out = Vec::new();
    for w in &gtk::Window::list_toplevels() {
        walk(w, &mut out);
    }
    out
}

/// Kills the web process; fails unless exactly one exists (`web_pids` matches the truncated
/// kernel `comm`).
fn kill_web_process() -> Result<(), String> {
    let pids = web_pids()?;
    // WebKitGTK exposes no per-view pid: killing is only safe when there is exactly one.
    let [pid] = pids.as_slice() else {
        return Err(format!("expected exactly one web process, found {pids:?}"));
    };
    let status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .map_err(|e| e.to_string())?;
    check(status.success(), "kill -9")
}

fn hardening(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    // Isolation de l'hôte : aucun pont ipc/webkit, le titre est la seule voie.
    events.borrow_mut().clear();
    ok(engine.load(t, &url(*port, "/iso")?))?;
    let expected = PageTitle::parse("undefined,undefined").map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(expected.clone()))
        }),
        "isolation : ipc ou messageHandlers présent",
    )?;
    // Hyperlink auditing: `set_enable_hyperlink_auditing(false)` has no effect (WebKitGTK 2.54.3),
    // so the `<a ping>` request goes out when the fixture fires a scripted `element.click()` (not a
    // user gesture). This is an accepted known limit: the test asserts the ping IS received. See ADR-0005 Amendment 2 (#79).
    ok(engine.load(t, &url(*port, "/ping")?))?;
    check(
        pump(TIMEOUT, || PINGED.load(Ordering::SeqCst)),
        "ping not received: observed behaviour changed, or WebKit drops pings from scripted clicks; check with a real gesture before revising ADR-0005 Amendment 2 (#79)",
    )?;
    // Nouvelles fenêtres : signalées, refusées, aucune vue créée.
    events.borrow_mut().clear();
    // Réglage de test seulement : sans geste utilisateur, WebKit bloque `window.open` avant le handler.
    for wv in webviews() {
        if let Some(s) = wv.settings() {
            s.set_javascript_can_open_windows_automatically(true);
        }
    }
    ok(engine.load(t, &url(*port, "/popup")?))?;
    check(
        pump(TIMEOUT, || {
            has(
                events,
                &PageEventKind::NewWindowRequested(WebUrl::parse("https://a.test/").ok()),
            )
        }),
        &format!("NewWindowRequested absent : {:?}", events.borrow()),
    )?;
    check(
        pump(TIMEOUT, || {
            has(
                events,
                &PageEventKind::NewWindowRequested(WebUrl::parse("https://a.test/blank").ok()),
            )
        }),
        "lien target=_blank non signalé",
    )?;
    pump(Duration::from_secs(1), || false);
    check(webviews().len() == 1, "vue créée")?;
    // Perte du rendu : RendererLost, hôte vivant, reload possible.
    events.borrow_mut().clear();
    kill_web_process()?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::RendererLost)),
        "RendererLost absent",
    )?;
    events.borrow_mut().clear();
    ok(engine.reload(t))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "reload après RendererLost",
    )
}

/// ADR-0005 §5: every view is ephemeral and has no developer tools.
fn private_view(wv: &webkit2gtk::WebView, what: &str) -> Result<(), String> {
    check(wv.is_ephemeral(), &format!("{what}: not ephemeral"))?;
    let settings = wv
        .settings()
        .ok_or_else(|| format!("{what}: view without settings"))?;
    check(
        !settings.enables_developer_extras(),
        &format!("{what}: developer extras enabled"),
    )
}

/// A download that `WebKit` starts must be cancelled before it gets a destination: asserted on
/// the `Download` itself. `trigger` provokes the download in the view owning `context`.
fn download_refused(
    context: &webkit2gtk::WebContext,
    what: &str,
    trigger: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    #[derive(Default)]
    struct Seen {
        started: bool,
        /// Destination read when the download failed, i.e. after `decide-destination`.
        destination: Option<String>,
        /// `(cancelled by the user, error text)`.
        failure: Option<(bool, String)>,
    }
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let on_start = Rc::clone(&seen);
    // Order in wry 0.58.2: download-started -> decide-destination (where it cancels) -> failed.
    let id = context.connect_download_started(move |_, download| {
        on_start.borrow_mut().started = true;
        let on_fail = Rc::clone(&on_start);
        download.connect_failed(move |d, e| {
            let mut state = on_fail.borrow_mut();
            state.destination = d.destination().map(|p| p.to_string());
            state.failure = Some((
                e.matches(webkit2gtk::DownloadError::CancelledByUser),
                e.to_string(),
            ));
        });
    });
    let sent = trigger();
    let reached = sent.is_ok() && pump(TIMEOUT, || seen.borrow().failure.is_some());
    context.disconnect(id);
    sent?;
    let state = seen.borrow();
    check(
        state.started,
        &format!("{what}: download-started never fired"),
    )?;
    check(reached, &format!("{what}: download never failed"))?;
    check(
        state.destination.is_none(),
        &format!("{what}: download got a destination {:?}", state.destination),
    )?;
    match &state.failure {
        Some((true, _)) => Ok(()),
        Some((false, error)) => Err(format!(
            "{what}: download failed, but not as cancelled: {error}"
        )),
        None => Err(format!("{what}: download never failed")),
    }
}

/// A `Content-Disposition: attachment` response starts a download that wry must cancel.
fn downloads_refused(fx: &mut Fx) -> Result<(), String> {
    let wv = webviews().into_iter().next().ok_or("view not found")?;
    let context = wv.context().ok_or("view without a web context")?;
    let target = url(fx.port, "/attach")?;
    download_refused(&context, "page view", || ok(fx.engine.load(fx.t, &target)))
}

/// The interface view refuses downloads too (ADR-0005 §5). Its navigation handler blocks a
/// navigation to an attachment, so the download is started through `download_uri`.
fn interface_downloads_refused(wv: &webkit2gtk::WebView, port: u16) -> Result<(), String> {
    let context = wv.context().ok_or("view without a web context")?;
    let target = url(port, "/attach")?;
    download_refused(&context, "interface view", || {
        wv.download_uri(target.as_str())
            .map(drop)
            .ok_or_else(|| "download_uri returned no download".to_owned())
    })
}

/// Les réglages sont posés dès `create_view`, avant tout `load`.
fn settings_before_load(fx: &mut Fx) -> Result<(), String> {
    let t = TabStrip::new()
        .open(url(fx.port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(fx.engine.create_view(t))?;
    let wv = webviews().into_iter().next().ok_or("view not found")?;
    check(wv.settings().is_some(), "pas de réglages")?;
    private_view(&wv, "page view")?;
    // WebKitGTK 2.54.3: DNS prefetching and hyperlink auditing are deprecated, so their getters prove
    // nothing. Hyperlink auditing has no effect; DNS prefetch is still not verified.
    // See ADR-0005 Amendment 2 (#79).
    ok(fx.engine.close_view(t))
}

/// Makes `GLib` ERROR/CRITICAL fatal and restores the previous mask on drop.
/// Limit: glib-rs truncates the saved mask to the bits `LogLevels` names, so
/// `G_LOG_FLAG_RECURSION` is not restored (not verified to matter).
struct FatalMask(LogLevels);

impl FatalMask {
    fn set(levels: LogLevels) -> Self {
        Self(log_set_always_fatal(levels))
    }
}

impl Drop for FatalMask {
    fn drop(&mut self) {
        log_set_always_fatal(self.0);
    }
}

/// The `GLib` always-fatal mask currently in force.
fn fatal_mask() -> LogLevels {
    let current = log_set_always_fatal(LogLevels::LEVEL_ERROR);
    log_set_always_fatal(current);
    current
}

/// `FatalMask` restores the mask it found, on success and on an early `?` return.
fn fatal_mask_restored() -> Result<(), String> {
    let before = fatal_mask();
    let fatal = LogLevels::LEVEL_ERROR | LogLevels::LEVEL_CRITICAL;
    let during = {
        let _mask = FatalMask::set(fatal);
        fatal_mask()
    };
    check(
        during.contains(fatal),
        "FatalMask did not make the levels fatal",
    )?;
    check(fatal_mask() == before, "mask not restored after drop")?;
    let early = || -> Result<(), String> {
        let _mask = FatalMask::set(fatal);
        Err("early return".to_owned())
    };
    check(early().is_err(), "early return expected")?;
    check(
        fatal_mask() == before,
        "mask not restored after early return",
    )
}

/// A page that closes itself (`window.close()`, wry destroys the view): exactly one `ViewClosed`,
/// then `UnknownView` on every command, and no `GLib` CRITICAL (fatal here).
fn self_closed_view(fx: &mut Fx) -> Result<(), String> {
    // Deux ouvertures : le second identifiant diffère de celui de `fx.t`.
    let mut strip = TabStrip::new();
    strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let t2 = strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let before = webviews().len();
    ok(fx.engine.create_view(t2))?;
    check(
        pump(TIMEOUT, || webviews().len() > before),
        "vue t2 absente",
    )?;
    ok(fx.engine.load(t2, &url(fx.port, "/close")?))?;
    check(
        pump(TIMEOUT, || webviews().len() == before),
        "la page ne s'est pas fermée",
    )?;
    let _mask = FatalMask::set(LogLevels::LEVEL_ERROR | LogLevels::LEVEL_CRITICAL);
    // #329: the page's own close is reported once and the view is forgotten.
    let closed = |f: &Fx| {
        f.events
            .borrow()
            .iter()
            .filter(|e| e.tab == t2 && e.kind == PageEventKind::ViewClosed)
            .count()
    };
    check(
        pump(TIMEOUT, || closed(fx) > 0),
        "ViewClosed missing after window.close()",
    )?;
    pump(Duration::from_millis(500), || false);
    check(closed(fx) == 1, "ViewClosed must be emitted exactly once")?;
    let gone = Err(PageEngineError::UnknownView(t2));
    let a = url(fx.port, "/a")?;
    check(fx.engine.load(t2, &a) == gone, "load after self-close")?;
    check(
        fx.engine.history(t2, HistoryStep::Back) == gone,
        "history after self-close",
    )?;
    check(fx.engine.reload(t2) == gone, "reload after self-close")?;
    check(
        fx.engine.show_view(t2) == gone,
        "show_view after self-close",
    )?;
    check(
        fx.engine.hide_view(t2) == gone,
        "hide_view after self-close",
    )?;
    check(
        fx.engine.close_view(t2) == gone,
        "close_view after self-close",
    )?;
    // Un rendu signalé perdu pendant la destruction de la vue ne doit plus remonter : la
    // déconnexion précède `destroy`.
    let created = new_view(fx, t2)?;
    gtk::prelude::WidgetExt::connect_destroy(&created, |w| {
        w.emit_by_name::<()>(
            "web-process-terminated",
            &[&webkit2gtk::WebProcessTerminationReason::Crashed],
        );
    });
    ok(fx.engine.close_view(t2))?;
    pump(Duration::from_secs(1), || false);
    check(closed(fx) == 1, "host close_view must not emit ViewClosed")?;
    check(
        fx.events
            .borrow()
            .iter()
            .all(|e| !(e.tab == t2 && e.kind == PageEventKind::RendererLost)),
        "RendererLost pour un onglet fermé",
    )
}

/// Position and size of a view inside the host.
fn allocation(w: &webkit2gtk::WebView) -> (i32, i32, i32, i32) {
    let a = gtk::prelude::WidgetExt::allocation(w);
    (a.x(), a.y(), a.width(), a.height())
}

/// The tao window's focus widget is `w`.
fn focused_is(window: &Window, w: &webkit2gtk::WebView) -> bool {
    gtk::prelude::GtkWindowExt::focused_widget(window.gtk_window())
        == Some(w.clone().upcast::<gtk::Widget>())
}

/// The view's toplevel is the tao window: one toplevel for every view (ADR-0011).
fn in_tao_window(w: &webkit2gtk::WebView, window: &Window) -> bool {
    gtk::prelude::WidgetExt::toplevel(w)
        == Some(window.gtk_window().clone().upcast::<gtk::Widget>())
}

/// Ids already used by the other cases (`fx.t` is id 0): a fresh strip skips them.
const FX_VIEWS: usize = 3;

/// A strip whose next ids do not collide with the views `run_engine` keeps open.
fn strip_after_fx() -> Result<TabStrip, String> {
    let mut strip = TabStrip::new();
    for _ in 0..FX_VIEWS {
        strip.open_blank().map_err(|e| e.to_string())?;
    }
    Ok(strip)
}

/// Resizes the tao window and waits until the toplevel has the new size.
fn resize_window(fx: &Fx, width: u32, height: u32) -> Result<(), String> {
    fx.window
        .set_inner_size(tao::dpi::PhysicalSize::new(width, height));
    let size = || {
        let a = gtk::prelude::WidgetExt::allocation(fx.window.gtk_window());
        (a.width(), a.height())
    };
    let want = (
        i32::try_from(width).map_err(|e| e.to_string())?,
        i32::try_from(height).map_err(|e| e.to_string())?,
    );
    check(
        pump(TIMEOUT, || size() == want),
        &format!("window did not resize to {want:?}: {:?}", size()),
    )
}

fn new_view(fx: &mut Fx, tab: TabId) -> Result<webkit2gtk::WebView, String> {
    let known = webviews();
    ok(fx.engine.create_view(tab))?;
    webviews()
        .into_iter()
        .find(|w| !known.contains(w))
        .ok_or_else(|| format!("view {tab:?} not found"))
}

/// Views live in the tao window and keep their bounds across a window resize and `set_page_area`.
fn hosted_in_one_layout(fx: &mut Fx) -> Result<(), String> {
    let mut strip = strip_after_fx()?;
    let (a, b) = (
        strip.open_blank().map_err(|e| e.to_string())?,
        strip.open_blank().map_err(|e| e.to_string())?,
    );
    // The view is created at one area, then moved to another: wry's own placement at creation
    // cannot hide the lost bounds of `set_page_area` (ADR-0011 F3).
    let created_at = PageArea::new(0, 0, 200, 200).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(created_at))?;
    let wa = new_view(fx, a)?;
    check(
        in_tao_window(&wa, &fx.window),
        "page view outside the tao window",
    )?;
    let area = PageArea::new(300, 0, 500, 400).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(area))?;
    ok(fx.engine.show_view(a))?;
    check(
        pump(TIMEOUT, || allocation(&wa) == (300, 0, 500, 400)),
        &format!("initial area: {:?}", allocation(&wa)),
    )?;
    // Relayout of the host without a new `set_page_area`.
    resize_window(fx, 900, 700)?;
    check(
        allocation(&wa) == (300, 0, 500, 400),
        &format!("area lost on resize: {:?}", allocation(&wa)),
    )?;
    // Creating a view must not take the keyboard focus from the focused one.
    gtk::prelude::WidgetExt::grab_focus(&wa);
    check(
        pump(TIMEOUT, || focused_is(&fx.window, &wa)),
        "view did not take focus",
    )?;
    // A hidden view and a visible one both end up at the new area.
    let wb = new_view(fx, b)?;
    check(
        focused_is(&fx.window, &wa),
        "create_view cleared the window focus",
    )?;
    let moved = PageArea::new(300, 0, 450, 350).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(moved))?;
    ok(fx.engine.show_view(b))?;
    check(
        pump(TIMEOUT, || {
            allocation(&wa) == (300, 0, 450, 350) && allocation(&wb) == (300, 0, 450, 350)
        }),
        &format!("new area: {:?} {:?}", allocation(&wa), allocation(&wb)),
    )?;
    // The page takes the keyboard focus back on request (the AI panel closed).
    ok(fx.engine.focus_view(b))?;
    check(
        pump(TIMEOUT, || focused_is(&fx.window, &wb)),
        "focus_view did not focus the page view",
    )?;
    window_can_shrink(fx, &wa)?;
    ok(fx.engine.close_view(a))?;
    check(
        fx.engine.focus_view(a) == Err(PageEngineError::UnknownView(a)),
        "focus_view of a closed view must fail",
    )?;
    ok(fx.engine.close_view(b))?;
    many_views(fx)
}

/// A page area larger than the window must not raise the window's minimum size (ADR-0011,
/// amendment 1): with a `gtk::Fixed` host the minimum follows the views and the window cannot shrink.
fn window_can_shrink(fx: &mut Fx, view: &webkit2gtk::WebView) -> Result<(), String> {
    let big = PageArea::new(300, 0, 1280, 800).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(big))?;
    resize_window(fx, 1400, 900)?;
    resize_window(fx, 700, 500)?;
    let min = gtk::prelude::WidgetExt::preferred_size(fx.window.gtk_window()).0;
    check(
        min.width < 700 && min.height < 500,
        &format!("window minimum size {}x{}", min.width, min.height),
    )?;
    check(
        pump(TIMEOUT, || allocation(view) == (300, 0, 1280, 800)),
        &format!("view allocation: {:?}", allocation(view)),
    )
}

/// Ten views, nine closed, then a resize: no panic, the survivor keeps its bounds.
fn many_views(fx: &mut Fx) -> Result<(), String> {
    let mut strip = strip_after_fx()?;
    let mut tabs = Vec::new();
    for _ in 0..10 {
        tabs.push(strip.open_blank().map_err(|e| e.to_string())?);
    }
    let created_at = PageArea::new(0, 0, 200, 200).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(created_at))?;
    let mut last = None;
    for t in &tabs {
        last = Some(new_view(fx, *t)?);
    }
    let area = PageArea::new(300, 0, 400, 300).map_err(|e| e.to_string())?;
    ok(fx.engine.set_page_area(area))?;
    let survivor = last.ok_or("no view")?;
    for t in tabs.iter().take(9) {
        ok(fx.engine.close_view(*t))?;
    }
    let survivor_tab = tabs.last().copied().ok_or("no tab")?;
    ok(fx.engine.show_view(survivor_tab))?;
    resize_window(fx, 800, 600)?;
    check(
        allocation(&survivor) == (300, 0, 400, 300),
        &format!("survivor: {:?}", allocation(&survivor)),
    )?;
    ok(fx.engine.close_view(survivor_tab))
}

/// `show_view`, `hide_view` et `set_page_area` agissent sur la vraie `WebKitWebView`.
fn visibility_and_area(fx: &mut Fx) -> Result<(), String> {
    let mut strip = TabStrip::new();
    strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let t3 = strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let unknown = Err(PageEngineError::UnknownView(t3));
    check(fx.engine.show_view(t3) == unknown, "show_view inconnue")?;
    check(fx.engine.hide_view(t3) == unknown, "hide_view inconnue")?;
    let wv = new_view(fx, t3)?;
    let engine = &mut fx.engine;
    check(
        !gtk::prelude::WidgetExt::is_visible(&wv),
        "vue visible avant show_view",
    )?;
    // No X window per view (ADR-0011): the widget itself must be unmapped.
    let mapped = |w: &webkit2gtk::WebView| gtk::prelude::WidgetExt::is_mapped(w);
    check(!mapped(&wv), "view mapped before show_view")?;
    ok(engine.hide_view(t3))?;
    check(
        !gtk::prelude::WidgetExt::is_visible(&wv),
        "hide_view sans effet",
    )?;
    ok(engine.show_view(t3))?;
    check(
        pump(TIMEOUT, || mapped(&wv)),
        "view not mapped after show_view",
    )?;
    check(
        gtk::prelude::WidgetExt::is_visible(&wv),
        "show_view sans effet",
    )?;
    let area = PageArea::new(300, 0, 500, 400).map_err(|e| e.to_string())?;
    ok(engine.set_page_area(area))?;
    check(
        pump(TIMEOUT, || {
            let (_, _, w, h) = allocation(&wv);
            (w, h) == (500, 400)
        }),
        &format!("zone des pages non appliquée : {:?}", allocation(&wv)),
    )?;
    let wide = PageArea::new(300, 0, 724, 768).map_err(|e| e.to_string())?;
    ok(engine.set_page_area(wide))?;
    check(
        pump(TIMEOUT, || allocation(&wv) == (300, 0, 724, 768)),
        &format!("unexpected allocation : {:?}", allocation(&wv)),
    )?;
    ok(engine.close_view(t3))?;
    show_one_of_two(fx)
}

/// `show_view(a)`, `hide_view(a)`, `show_view(b)` : seule `b` reste visible.
fn show_one_of_two(fx: &mut Fx) -> Result<(), String> {
    let mut strip = strip_after_fx()?;
    let a = strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let b = strip.open(url(fx.port, "/b")?).map_err(|e| e.to_string())?;
    let wa = new_view(fx, a)?;
    let wb = new_view(fx, b)?;
    let engine = &mut fx.engine;
    ok(engine.show_view(a))?;
    ok(engine.hide_view(a))?;
    ok(engine.show_view(b))?;
    let visible = gtk::prelude::WidgetExt::is_visible;
    let mapped = gtk::prelude::WidgetExt::is_mapped;
    check(
        pump(TIMEOUT, || visible(&wb) && mapped(&wb)) && !visible(&wa) && !mapped(&wa),
        "only b must be visible and mapped",
    )?;
    ok(engine.close_view(a))?;
    ok(engine.close_view(b))
}

fn closed_view(fx: &mut Fx) -> Result<(), String> {
    let t = fx.t;
    let a = url(fx.port, "/a")?;
    let engine = &mut fx.engine;
    ok(engine.close_view(t))?;
    let gone = Err(PageEngineError::UnknownView(t));
    check(engine.load(t, &a) == gone, "load après close")?;
    check(
        engine.history(t, HistoryStep::Back) == gone,
        "history après close",
    )?;
    check(engine.reload(t) == gone, "reload après close")?;
    check(engine.show_view(t) == gone, "show_view après close")?;
    check(engine.hide_view(t) == gone, "hide_view après close")?;
    check(engine.close_view(t) == gone, "close après close")
}

type Received = Rc<RefCell<Vec<Result<UiCommand, UiMessageError>>>>;

fn no_address() -> AddressBar {
    AddressBar {
        text: None,
        notice: None,
    }
}

fn row(strip: &mut TabStrip, title: &str) -> Result<TabRow, String> {
    let page = WebUrl::parse("https://example.com/").map_err(|e| e.to_string())?;
    let id = strip.open(page).map_err(|e| e.to_string())?;
    strip
        .set_title(id, PageTitle::parse(title).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let tab = strip.tabs().last().ok_or("onglet absent")?;
    Ok(TabRow {
        id,
        label: TabLabel::from(tab),
        active: false,
        renderer_lost: false,
    })
}

/// Évalue `js` dans la vue d'interface et renvoie son résultat (JSON) ; réessaie tant que la vue
/// n'est pas chargée (`evaluate_with_callback` le refuse alors).
fn chrome_js(chrome: &WryChrome, js: &str) -> Result<String, String> {
    let out = Arc::new(Mutex::new(None));
    let start = Instant::now();
    loop {
        let slot = Arc::clone(&out);
        let sent = chrome.evaluate_with_callback(js, move |v| {
            if let Ok(mut s) = slot.lock() {
                *s = Some(v);
            }
        });
        match sent {
            Ok(()) => break,
            Err(e) => {
                check(start.elapsed() < TIMEOUT, &e.to_string())?;
                pump(Duration::from_millis(50), || false);
            }
        }
    }
    check(
        pump(TIMEOUT, || out.lock().is_ok_and(|s| s.is_some())),
        "pas de résultat du script",
    )?;
    let value = out.lock().map_err(|e| e.to_string())?.take();
    value.ok_or_else(|| "résultat absent".to_owned())
}

/// Fenêtre de 300×600 et interface, qui envoie ses messages à `sink`.
fn open_chrome(
    env: X11Environment,
    sink: Rc<dyn Fn(Result<UiCommand, UiMessageError>)>,
    on_lost: OnLost,
) -> Result<(WryChrome, Rc<Window>, ViewHost), String> {
    let (chrome, window, host, ()) = open_chrome_in(env, sink, on_lost, None, |_, _| {
        Ok((
            PageArea::new(0, 0, 300, 600).map_err(|e| e.to_string())?,
            (),
        ))
    })?;
    Ok((chrome, window, host))
}

/// Like `open_chrome`, with the window resized to `inner` when given and the chrome area
/// computed once from the window's inner size; `area_of` also returns what else it derived.
fn open_chrome_in<A>(
    env: X11Environment,
    sink: Rc<dyn Fn(Result<UiCommand, UiMessageError>)>,
    on_lost: OnLost,
    inner: Option<(u32, u32)>,
    area_of: impl FnOnce(u32, u32) -> Result<(PageArea, A), String>,
) -> Result<(WryChrome, Rc<Window>, ViewHost, A), String> {
    let look = (Theme::Light, Accent::Blue, Density::Standard);
    open_chrome_looking(env, sink, on_lost, inner, look, area_of)
}

/// `open_chrome_in` with the `(theme, accent, density)` the first document is built in.
fn open_chrome_looking<A>(
    env: X11Environment,
    sink: Rc<dyn Fn(Result<UiCommand, UiMessageError>)>,
    on_lost: OnLost,
    inner: Option<(u32, u32)>,
    look: (Theme, Accent, Density),
    area_of: impl FnOnce(u32, u32) -> Result<(PageArea, A), String>,
) -> Result<(WryChrome, Rc<Window>, ViewHost, A), String> {
    let event_loop = EventLoop::new();
    let mut builder = WindowBuilder::new();
    if let Some((width, height)) = inner {
        builder = builder.with_inner_size(tao::dpi::PhysicalSize::new(width, height));
    }
    let window = Rc::new(builder.build(&event_loop).map_err(|err| err.to_string())?);
    let size = window.inner_size();
    let (area, derived) = area_of(size.width, size.height)?;
    let host = host_of(&env, &window)?;
    let chrome =
        WryChrome::new(env, host.clone(), area, sink, on_lost, look).map_err(|e| e.to_string())?;
    Ok((chrome, window, host, derived))
}

fn to_i32(v: u32) -> Result<i32, String> {
    i32::try_from(v).map_err(|e| e.to_string())
}

/// The bundled Inter face loads under the chrome CSP (`font-src data:`, story #894).
fn run_chrome_font(env: &X11Environment) -> Result<(), String> {
    let (chrome, _window, _host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
    let start = Instant::now();
    loop {
        let loaded = chrome_js(
            &chrome,
            "(document.fonts.load('14px \"Vigie Inter\"'), document.fonts.load('bold 14px \"Vigie Inter\"'), \
             ['400', '700'].every(w => [...document.fonts].some(f => f.family.includes('Vigie Inter') \
             && f.weight === w && f.status === 'loaded')))",
        )?;
        if loaded == "true" {
            return Ok(());
        }
        check(start.elapsed() < TIMEOUT, "bundled font did not load")?;
        pump(Duration::from_millis(100), || false);
    }
}

/// Active-tab indicator (story #937): the active row carries an inset accent bar of
/// `--indicator-width`, the inactive row none, and the label does not move when the
/// active tab changes. Computed style, not a pixel read: no screenshot API in this harness.
fn run_chrome_active_indicator(env: &X11Environment) -> Result<(), String> {
    let (chrome, _window, _host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
    let mut strip = TabStrip::new();
    let mut rows = vec![row(&mut strip, "first")?, row(&mut strip, "second")?];
    let t = tokens(Theme::Light, Accent::Blue);
    let bar = format!(
        "rgb({}, {}, {}) {}px 0px 0px 0px inset",
        t.accent.r(),
        t.accent.g(),
        t.accent.b(),
        t.indicator_width.get()
    );
    let probe = "[...document.querySelectorAll('li')].map(li => getComputedStyle(li).boxShadow).join('|') \
                 + '#' + document.querySelector('li button.tab').getBoundingClientRect().left";
    let mut left: Option<String> = None;
    for active in [0, 1] {
        for (i, r) in rows.iter_mut().enumerate() {
            r.active = i == active;
        }
        chrome
            .render(&rows, &no_address())
            .map_err(|e| e.to_string())?;
        let expected = rows
            .iter()
            .map(|r| if r.active { bar.as_str() } else { "none" })
            .collect::<Vec<_>>()
            .join("|");
        let expected = format!("\"{expected}#");
        let mut got = String::new();
        wait_until("indicator on the active row", || {
            got = chrome_js(&chrome, probe)?;
            Ok(got.starts_with(&expected))
        })?;
        let x = got.rsplit('#').next().unwrap_or_default().to_owned();
        check(
            left.as_ref().is_none_or(|l| *l == x),
            "indicator moved the tab label",
        )?;
        left = Some(x);
    }
    Ok(())
}

fn rgb(c: Rgb) -> String {
    format!("rgb({}, {}, {})", c.r(), c.g(), c.b())
}

/// Appearance (story #935): the switch recolours the open page, an unknown name changes
/// nothing, and a reload loads the theme and accent it is given.
fn run_chrome_appearance(env: &X11Environment) -> Result<(), String> {
    let (chrome, _window, _host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
    let bg = || {
        chrome_js(
            &chrome,
            "getComputedStyle(document.body).backgroundColor + '|' + document.documentElement.className",
        )
    };
    let sidebar = tokens(Theme::Dark, Accent::Teal).sidebar_bg;
    let dark = format!(
        "\"rgb({}, {}, {})|theme-dark accent-teal density-standard\"",
        sidebar.r(),
        sidebar.g(),
        sidebar.b()
    );
    // Called right after the build, without waiting for the first load to end.
    chrome
        .set_appearance(Theme::Dark, Accent::Teal, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("dark background after set_appearance", || Ok(bg()? == dark))?;
    // Computed `--accent` and `color-scheme` follow the tokens, for a light and a dark theme.
    let scheme_probe = "getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() + '|' + \
                        getComputedStyle(document.documentElement).colorScheme";
    for (theme, accent) in [(Theme::Dark, Accent::Teal), (Theme::Light, Accent::Orange)] {
        let t = tokens(theme, accent);
        chrome
            .set_appearance(theme, accent, Density::Standard)
            .map_err(|e| e.to_string())?;
        let expected = format!("\"{}|{}\"", t.accent, t.scheme.name());
        wait_until("computed accent and color-scheme", || {
            Ok(chrome_js(&chrome, scheme_probe)? == expected)
        })?;
    }
    chrome
        .set_appearance(Theme::Dark, Accent::Teal, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("dark background again", || Ok(bg()? == dark))?;
    chrome_js(
        &chrome,
        "window.vigie.setAppearance({theme: 'evil', accent: 'teal'}); 1",
    )?;
    check(bg()? == dark, "unknown theme changed the page")?;
    chrome
        .reload(Theme::Dark, Accent::Teal, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("last appearance after reload", || {
        Ok(chrome.is_loaded() && bg()? == dark)
    })
}

/// Recovery after a failed `setAppearance` (story #943): the chrome is built Light/Blue and gets
/// no `set_appearance` (the failed one). `reload` and `restart` take the session's Dark/Violet:
/// the document must come back with that className and the Dark sidebar background.
fn run_chrome_recovery_appearance(env: &X11Environment) -> Result<(), String> {
    let sidebar = tokens(Theme::Dark, Accent::Violet).sidebar_bg;
    let expected = format!(
        "\"rgb({}, {}, {})|theme-dark accent-violet density-dense\"",
        sidebar.r(),
        sidebar.g(),
        sidebar.b()
    );
    for restart in [false, true] {
        // Built Light/Blue/Dense: the first document must carry exactly this look (density
        // included) before any `set_appearance`.
        let (chrome, _window, _host, ()) = open_chrome_looking(
            env.clone(),
            Rc::new(|_| {}),
            Rc::new(|| {}),
            None,
            (Theme::Light, Accent::Blue, Density::Dense),
            |_, _| {
                Ok((
                    PageArea::new(0, 0, 300, 600).map_err(|e| e.to_string())?,
                    (),
                ))
            },
        )?;
        let bg = || {
            chrome_js(
                &chrome,
                "getComputedStyle(document.body).backgroundColor + '|' + document.documentElement.className",
            )
        };
        wait_until("first load", || Ok(chrome.is_loaded()))?;
        let light = tokens(Theme::Light, Accent::Blue).sidebar_bg;
        check(
            bg()?
                == format!(
                    "\"rgb({}, {}, {})|theme-light accent-blue density-dense\"",
                    light.r(),
                    light.g(),
                    light.b()
                ),
            "first document is not exactly the built Light/Blue/Dense look",
        )?;
        if restart {
            chrome.restart(Theme::Dark, Accent::Violet, Density::Dense)
        } else {
            chrome.reload(Theme::Dark, Accent::Violet, Density::Dense)
        }
        .map_err(|e| e.to_string())?;
        wait_until("session appearance after recovery", || {
            Ok(chrome.is_loaded() && bg()? == expected)
        })?;
    }
    Ok(())
}

/// Density (story #1113), in one document, with the sidebar beside the AI panel (1024 × 768): the class switch needs no reload, an unknown name
/// changes nothing, Dense fits more tab rows at the same font size, and every visible control is
/// at least `TARGET_MIN` square in each density under each theme.
fn run_chrome_density(env: &X11Environment) -> Result<(), String> {
    let (chrome, _window, _host, ()) = open_chrome_in(
        env.clone(),
        Rc::new(|_| {}),
        Rc::new(|| {}),
        Some((1024, 768)),
        |_, _| {
            Ok((
                PageArea::new(0, 0, 1024, 768).map_err(|e| e.to_string())?,
                (),
            ))
        },
    )?;
    let mut strip = TabStrip::new();
    let mut rows = Vec::new();
    for n in 0..30 {
        rows.push(row(&mut strip, &format!("tab {n}"))?);
    }
    chrome
        .render(&rows, &no_address())
        .map_err(|e| e.to_string())?;
    let class = || chrome_js(&chrome, "document.documentElement.className");
    let apply = |theme: Theme, density: Density| -> Result<(), String> {
        chrome
            .set_appearance(theme, Accent::Blue, density)
            .map_err(|e| e.to_string())?;
        let want = format!(
            "\"theme-{} accent-blue density-{}\"",
            theme.name(),
            density.name()
        );
        wait_until("density class applied", || Ok(class()? == want))
    };
    // Fully visible rows and the font size of a tab label.
    let rows_probe = "(() => { const li = [...document.querySelectorAll('#tabs li')]; \
                      const n = li.filter(l => { const r = l.getBoundingClientRect(); \
                      return r.top >= 0 && r.bottom <= window.innerHeight; }).length; \
                      return n + '|' + getComputedStyle(document.querySelector('#tabs button.tab')).fontSize; })()";
    let mut seen = Vec::new();
    for density in Density::ALL {
        apply(Theme::Light, *density)?;
        let got = chrome_js(&chrome, rows_probe)?;
        let (n, font) = got
            .trim_matches('"')
            .split_once('|')
            .ok_or("no probe result")?;
        seen.push((
            n.parse::<u32>().map_err(|e| e.to_string())?,
            font.to_owned(),
        ));
    }
    let (standard, dense) = (
        seen.first().ok_or("no standard")?,
        seen.get(1).ok_or("no dense")?,
    );
    check(
        dense.0 > standard.0,
        &format!("dense fits {} rows, standard {}", dense.0, standard.0),
    )?;
    check(dense.1 == standard.1, "tab font size changed with density")?;
    // An unknown density name changes nothing, and does not throw.
    apply(Theme::Light, Density::Dense)?;
    chrome_js(
        &chrome,
        "window.vigie.setAppearance({theme: 'dark', accent: 'teal', density: 'huge'}); 1",
    )?;
    check(
        class()? == "\"theme-light accent-blue density-dense\"",
        "unknown density changed the page",
    )?;
    // Every visible control, with every panel open: the first offender is named by selector.
    chrome_js(
        &chrome,
        "document.querySelectorAll('section').forEach(s => { s.hidden = false; }); 1",
    )?;
    let target_min = vigie_app::design::TARGET_MIN.get();
    let probe = format!(
        "(() => {{ for (const e of document.querySelectorAll(\
         'button, input, select, textarea, [role=button]')) {{ \
         const r = e.getBoundingClientRect(); if (r.width === 0 && r.height === 0) continue; \
         if (r.width < {target_min} || r.height < {target_min}) \
         return e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + (e.className ? '.' + e.className : '') \
         + '[' + (e.type ?? '') + '] ' + r.width + 'x' + r.height; }} return 'ok'; }})()"
    );
    for theme in Theme::ALL {
        for density in Density::ALL {
            apply(*theme, *density)?;
            let got = chrome_js(&chrome, &probe)?;
            check(
                got == "\"ok\"",
                &format!(
                    "{} {}: control under {target_min}px: {got}",
                    theme.name(),
                    density.name()
                ),
            )?;
        }
    }
    Ok(())
}

/// Control faces (stories #936, #989), for every theme: `#new`, `#address`, `#ai-provider` and
/// `#ai-prompt` compute a background equal to the theme's `control` token, not a user-agent
/// face. `#ai-provider` uses `appearance: base-select` (the engine draws the popup from CSS) and
/// its options take the `control` face, the checked one the `user-turn` face and accent bar.
fn run_chrome_control_faces(env: &X11Environment) -> Result<(), String> {
    let (chrome, _window, _host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
    let probe = "(() => { const s = document.getElementById('ai-provider'); \
                 const f = id => getComputedStyle(document.getElementById(id)).backgroundColor; \
                 return document.documentElement.className + '|' + \
                 ['new', 'address', 'ai-provider', 'ai-prompt'].map(f).join('|') + '|' + \
                 getComputedStyle(s).appearance + '|' + \
                 getComputedStyle(s.options[1]).backgroundColor + '|' + \
                 getComputedStyle(s.options[s.options.length - 1]).backgroundColor + '|' + \
                 document.getElementById('ai-prompt').value + '|' + \
                 getComputedStyle(s, '::picker(select)').backgroundColor + '|' + \
                 getComputedStyle(s.options[s.selectedIndex]).boxShadow + '|' + \
                 getComputedStyle(s.options[s.selectedIndex]).color + '|' + \
                 getComputedStyle(s.options[s.selectedIndex]).backgroundColor + '|' + \
                 document.activeElement.id; })()";
    chrome_js(
        &chrome,
        "(() => { document.getElementById('ai-prompt').value = 'draft'; \
         document.getElementById('ai-provider').append(new Option('y', 'y')); return 1; })()",
    )?;
    // One document for every theme: the faces must follow a live switch.
    // The first theme again at the end: the reverse switch is checked too. The select holds the
    // focus throughout (a live switch must not drop it).
    for &theme in Theme::ALL.iter().chain(Theme::ALL.first()) {
        let accent = Accent::Blue;
        let t = tokens(theme, accent);
        chrome_js(
            &chrome,
            "document.getElementById('ai').hidden = false; document.getElementById('ai-provider').focus(); 1",
        )?;
        let face = rgb(t.control);
        let bar = format!(
            "{} {}px 0px 0px 0px inset",
            rgb(t.accent),
            t.indicator_width.get()
        );
        let expected = format!(
            "\"theme-{} accent-{} density-standard|{face}|{face}|{face}|{face}|base-select|{face}|{face}|draft|{face}|{bar}|{}|{}|ai-provider\"",
            theme.name(),
            accent.name(),
            rgb(t.text),
            rgb(t.user_turn)
        );
        chrome
            .set_appearance(theme, accent, Density::Standard)
            .map_err(|e| e.to_string())?;
        wait_until("appearance applied", || {
            Ok(chrome_js(&chrome, "document.documentElement.className")?
                == format!(
                    "\"theme-{} accent-{} density-standard\"",
                    theme.name(),
                    accent.name()
                ))
        })?;
        // Added after the switch, once per theme: the probe must not grow the select per poll.
        chrome_js(
            &chrome,
            "(() => { const s = document.getElementById('ai-provider'); \
             s.append(new Option('x', 'x')); return 1; })()",
        )?;
        let mut seen = String::new();
        wait_until(&format!("{} control faces", theme.name()), || {
            seen = chrome_js(&chrome, probe)?;
            Ok(seen == expected)
        })
        .map_err(|e| format!("{e}: saw {seen}, expected {expected}"))?;
    }
    Ok(())
}

/// Button cues (story #995), with a real `XTest` pointer: hovered, the border is the accent;
/// pressed, the background is `user-turn`; a disabled button keeps its border.
fn run_chrome_button_cues(env: &X11Environment) -> Result<(), String> {
    let (chrome, window, _host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
    chrome
        .set_appearance(Theme::Dark, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    let t = tokens(Theme::Dark, Accent::Blue);
    let (accent, border, pressed) = (rgb(t.accent), rgb(t.border), rgb(t.user_turn));
    let state = |id: &str| {
        chrome_js(
            &chrome,
            &format!(
                "(() => {{ const s = getComputedStyle(document.getElementById('{id}')); \
                 return s.borderTopColor + '|' + s.backgroundColor; }})()"
            ),
        )
        .map(|v| v.trim_matches('"').to_owned())
    };
    let rest = state("new")?;
    check(rest.starts_with(&border), "button at rest keeps the border")?;
    let (x, y) = screen_centre(&chrome, &window, "new")?;
    xtest(&["move", &x.to_string(), &y.to_string()])?;
    wait_until("hovered button border is the accent", || {
        Ok(state("new")?.starts_with(&accent))
    })?;
    xtest(&["down"])?;
    let held = wait_until("pressed button takes the user-turn face", || {
        Ok(state("new")?.ends_with(&pressed))
    });
    xtest(&["up"])?;
    held?;
    chrome_js(&chrome, "document.getElementById('new').disabled = true; 1")?;
    let (dx, dy) = screen_centre(&chrome, &window, "new")?;
    xtest(&["move", &dx.saturating_add(1).to_string(), &dy.to_string()])?;
    pump(Duration::from_millis(300), || false);
    let kept = state("new")?.starts_with(&border);
    xtest(&["move", "0", "0"])?; // park the pointer: later chrome windows must not open under it
    check(kept, "disabled button keeps its border under the pointer")
}

/// Corrupt font (story #894), method: the two product `@font-face` rules are deleted from the live
/// document and a `FontFace("Vigie Inter", garbage)` is added, whose load must end in `error`.
/// Then the fallback must draw text (width > 0), and a tab click must still reach the sink.
fn run_chrome_corrupt_font(env: &X11Environment) -> Result<(), String> {
    let (mut ui, _port) = open_ui(env)?;
    let tab = row(&mut ui.strip, "un onglet")?;
    let id = tab.id;
    ui.chrome
        .render(&[tab], &no_address())
        .map_err(|e| e.to_string())?;
    wait_rows(&ui, 1)?;
    consume_interface_shown(&ui, Duration::from_millis(300), "interface shown")?;
    eval_ok(
        &ui,
        "for (const s of document.styleSheets) { \
           for (let i = s.cssRules.length - 1; i >= 0; i--) { \
             if (s.cssRules[i] instanceof CSSFontFaceRule) s.deleteRule(i); } } \
         window.brokenFace = new FontFace('Vigie Inter', 'url(data:font/woff2;base64,AAAA)'); \
         document.fonts.add(window.brokenFace); \
         window.brokenFace.load().catch(() => {}); 1",
    )?;
    wait_until("corrupt face did not end in error", || {
        Ok(chrome_js(&ui.chrome, "window.brokenFace.status")? == "\"error\"")
    })?;
    let width = chrome_js(
        &ui.chrome,
        "(() => { const s = document.createElement('span'); \
           s.style.fontFamily = getComputedStyle(document.body).fontFamily; \
           s.textContent = 'Nouvel onglet'; document.body.appendChild(s); \
           const w = s.getBoundingClientRect().width; s.remove(); return w; })()",
    )?;
    check(
        width.parse::<f64>().is_ok_and(|w| w > 0.0),
        "fallback drew no text",
    )?;
    eval_ok(&ui, "document.querySelector('#tabs button.tab').click(); 1")?;
    expect_sent(
        &ui,
        &[Ok(UiCommand::Activate(id))],
        "tab click with a corrupt font",
    )
}

/// Every drop order of window, page engine (one live view) and chrome, with `GLib` ERROR/CRITICAL
/// fatal: the shell exit drops them as closure captures, so no order may be relied on. A window
/// dropped first can emit `ViewClosed` for the view during shutdown; the sink ignores it.
fn run_drop_order(env: &X11Environment) -> Result<(), String> {
    const ORDERS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in ORDERS {
        let (chrome, window, host) = open_chrome(env.clone(), Rc::new(|_| {}), Rc::new(|| {}))?;
        let mut engine = WryPageEngine::new(env.clone(), host, Rc::new(|_| {}));
        let tab = TabStrip::new()
            .open(url(serve()?, "/")?)
            .map_err(|e| e.to_string())?;
        let before = webviews().len();
        ok(engine.create_view(tab))?;
        check(
            pump(TIMEOUT, || webviews().len() > before),
            "view missing before the drop",
        )?;
        let _mask = FatalMask::set(LogLevels::LEVEL_ERROR | LogLevels::LEVEL_CRITICAL);
        let (mut window, mut engine, mut chrome) = (Some(window), Some(engine), Some(chrome));
        for step in order {
            match step {
                0 => drop(window.take()),
                1 => drop(engine.take()),
                _ => drop(chrome.take()),
            }
        }
        pump(Duration::from_millis(300), || false);
    }
    Ok(())
}

/// Interface seule, affichée 10 s : à lancer sous `strace -f -e trace=connect` (0 `connect` `AF_INET*`).
fn run_chrome_idle(env: X11Environment) -> Result<(), String> {
    let (chrome, _window, _host) = open_chrome(env, Rc::new(|_| {}), Rc::new(|| {}))?;
    let mut strip = TabStrip::new();
    chrome
        .render(&[row(&mut strip, "un onglet")?], &no_address())
        .map_err(|e| e.to_string())?;
    pump(Duration::from_secs(10), || false);
    Ok(())
}

/// Fenêtre, interface et ce qu'elle a envoyé au puits.
struct Ui {
    chrome: WryChrome,
    received: Received,
    window: Rc<Window>,
    host: ViewHost,
    strip: TabStrip,
}

fn dom_count(ui: &Ui, selector: &str) -> Result<String, String> {
    chrome_js(
        &ui.chrome,
        &format!("document.querySelectorAll({selector:?}).length"),
    )
}

/// `render` est asynchrone : attend `n` lignes.
fn wait_rows(ui: &Ui, n: usize) -> Result<(), String> {
    wait_until("lignes rendues", || {
        Ok(dom_count(ui, "li")? == n.to_string())
    })
}

/// Pumps the event loop until `done` returns `true`; `what` is the error on timeout.
fn wait_until(what: &str, mut done: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    let start = Instant::now();
    while !done()? {
        check(start.elapsed() < TIMEOUT, what)?;
        pump(Duration::from_millis(50), || false);
    }
    Ok(())
}

fn no_message(ui: &Ui, what: &str) -> Result<(), String> {
    pump(Duration::from_millis(500), || false);
    check(
        ui.received.borrow().is_empty(),
        &format!("{what}: {:?}", ui.received.borrow()),
    )
}

/// Serves the test pages and opens the interface window.
fn open_ui(env: &X11Environment) -> Result<(Ui, u16), String> {
    open_ui_with(env, Rc::new(|| {}))
}

/// Like `open_ui`, with the callback run when the interface's web process dies.
fn open_ui_with(env: &X11Environment, on_lost: OnLost) -> Result<(Ui, u16), String> {
    let port = serve()?;
    let received: Received = Rc::default();
    let sink = Rc::clone(&received);
    let (chrome, window, host) = open_chrome(
        env.clone(),
        Rc::new(move |m| sink.borrow_mut().push(m)),
        on_lost,
    )?;
    let ui = Ui {
        chrome,
        received,
        window,
        host,
        strip: TabStrip::new(),
    };
    Ok((ui, port))
}

/// Ids of the `WebKit` web processes that are children of this process.
fn web_pids() -> Result<Vec<u32>, String> {
    let me = std::process::id().to_string();
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc")
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // "pid (comm) state ppid ...": comm may hold spaces, so cut at the last ')'.
        let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r) else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        let (state, parent) = (fields.next(), fields.next());
        if state == Some("Z") {
            continue;
        }
        let comm = stat.split_once('(').map_or("", |(_, r)| r);
        if parent == Some(me.as_str()) && comm.starts_with("WebKitWebProces") {
            out.push(pid);
        }
    }
    Ok(out)
}

/// Pre-kill state: two tabs (the second active), an address, the history panel open.
fn replay(ui: &mut Ui, marker: &str) -> Result<(), String> {
    let rows = [
        row(&mut ui.strip, marker)?,
        TabRow {
            active: true,
            ..row(&mut ui.strip, "b")?
        },
    ];
    let bar = AddressBar {
        text: Some(vigie_app::address_bar::AddressText::from_raw(
            "https://a.test/",
        )),
        notice: None,
    };
    ui.chrome.render(&rows, &bar).map_err(|e| e.to_string())?;
    let panel = HistoryView {
        status: HistoryStatus::Disabled,
        rows: Vec::new(),
        searched: false,
        query: HistoryQuery::new("").map_err(|e| e.to_string())?,
        recovery: vigie_app::history_view::RecoveryOffer::Hidden,
    };
    ui.chrome
        .render_history(Some(&panel))
        .map_err(|e| e.to_string())
}

/// The state `replay` sends, as the DOM shows it.
fn replayed(ui: &Ui) -> Result<bool, String> {
    let dom = chrome_js(
        &ui.chrome,
        "[document.querySelectorAll('li').length,           document.querySelectorAll('li.active').length,           document.getElementById('address').value,           document.getElementById('history').hidden,           document.getElementById('history-status').textContent].join('|')",
    )?;
    Ok(dom == "\"2|1|https://a.test/|false|Historique désactivé\"")
}

/// An interface that counts its `on_lost` calls.
fn open_counting(env: &X11Environment) -> Result<(Ui, Rc<std::cell::Cell<u32>>, u16), String> {
    let lost = Rc::new(std::cell::Cell::new(0_u32));
    let count = Rc::clone(&lost);
    let (ui, port) = open_ui_with(
        env,
        Rc::new(move || count.set(count.get().saturating_add(1))),
    )?;
    Ok((ui, lost, port))
}

/// Waits for a web process that is not in `known`, then `kill -9`s it and adds it to `known`
/// (a zombie victim stays listed in `/proc` and must not be picked again).
fn kill_new_web_process(known: &mut Vec<u32>) -> Result<(), String> {
    let mut victim = None;
    wait_until("no new web process", || {
        victim = web_pids()?.into_iter().find(|p| !known.contains(p));
        Ok(victim.is_some())
    })?;
    let pid = victim.ok_or("no victim")?;
    known.push(pid);
    let status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .map_err(|e| e.to_string())?;
    check(status.success(), "kill -9")
}

/// Adversarial: a crash during the initial load, then a second one right after the reload.
fn run_chrome_crash_loops(env: &X11Environment) -> Result<(), String> {
    let mut known = web_pids()?;
    let (mut ui, lost, _) = open_counting(env)?;
    replay(&mut ui, "a")?;
    // Not enforced: the kill fires once the pid appears; a fast machine may already have finished.
    kill_new_web_process(&mut known)?;
    check(pump(TIMEOUT, || lost.get() == 1), "first ChromeLost")?;
    replay(&mut ui, "a")?;
    ui.chrome
        .reload(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    // The reloaded process dies at once, possibly before `Finished`.
    kill_new_web_process(&mut known)?;
    check(pump(TIMEOUT, || lost.get() == 2), "second ChromeLost")?;
    replay(&mut ui, "a")?;
    ui.chrome
        .reload(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("state replayed after two crashes", || replayed(&ui))
}

/// #646: `restart` replaces the web process, reloads the page, and raises no `ChromeLost`.
fn run_chrome_restart(env: &X11Environment) -> Result<(), String> {
    let (mut ui, lost, _) = open_counting(env)?;
    replay(&mut ui, "a")?;
    wait_until("state replayed", || replayed(&ui))?;
    let before = web_pids()?;
    ui.chrome
        .restart(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    replay(&mut ui, "a")?;
    wait_until("state replayed after restart", || replayed(&ui))?;
    check(
        web_pids()?.iter().any(|p| !before.contains(p)),
        "restart spawned a new web process",
    )?;
    check(lost.get() == 0, "restart does not raise ChromeLost")
}

/// #692: two loads issued back to back, without pumping GTK between them, still leave the
/// interface loaded, raise no `ChromeLost`, and keep the page unable to navigate.
fn double_load(
    env: &X11Environment,
    first: fn(&WryChrome) -> Result<(), ChromeError>,
    second: fn(&WryChrome) -> Result<(), ChromeError>,
) -> Result<(), String> {
    let (mut ui, lost, port) = open_counting(env)?;
    replay(&mut ui, "a")?;
    wait_until("state replayed", || replayed(&ui))?;
    first(&ui.chrome).map_err(|e| e.to_string())?;
    second(&ui.chrome).map_err(|e| e.to_string())?;
    replay(&mut ui, "a")?;
    wait_until("state replayed after two loads", || replayed(&ui))?;
    check(lost.get() == 0, "no ChromeLost")?;
    // `about:blank` is the one URI the gate can admit: only the counter refuses it. `href` reads
    // `about:blank` either way, so a marker that a real navigation would wipe tells them apart.
    eval_ok(&ui, "window.stay = 1; location = \"about:blank\"; 1")?;
    pump(Duration::from_secs(1), || false);
    check(
        chrome_js(&ui.chrome, "typeof window.stay")? == "\"number\"",
        "the page navigated to about:blank (admission left over)",
    )?;
    // Probed second: each refused navigation consumes one admission, so a leftover would hide.
    eval_ok(&ui, &format!("location = \"http://127.0.0.1:{port}/\"; 1"))?;
    pump(Duration::from_secs(1), || false);
    check(
        chrome_js(&ui.chrome, "location.href")? == "\"about:blank\"",
        "the page navigated",
    )
}

fn run_chrome_double_restart_reload(env: &X11Environment) -> Result<(), String> {
    double_load(
        env,
        |c| c.restart(Theme::Light, Accent::Blue, Density::Standard),
        |c| c.reload(Theme::Light, Accent::Blue, Density::Standard),
    )
}

fn run_chrome_double_reload(env: &X11Environment) -> Result<(), String> {
    double_load(
        env,
        |c| c.reload(Theme::Light, Accent::Blue, Density::Standard),
        |c| c.reload(Theme::Light, Accent::Blue, Density::Standard),
    )
}

/// #576: no `web-process-terminated` handler disconnect is needed for the interface view. Run
/// proof: after the `WryChrome` is dropped, `kill -9` of its web process, and the drop itself,
/// do not call `on_lost` (a late call would reach a shell that is gone).
fn run_chrome_drop_disconnects(env: &X11Environment) -> Result<(), String> {
    let mut known = web_pids()?;
    let (ui, lost, _) = open_counting(env)?;
    let Ui {
        chrome,
        window,
        host,
        ..
    } = ui;
    drop(chrome);
    kill_new_web_process(&mut known)?;
    pump(Duration::from_secs(2), || false);
    drop((window, host));
    pump(Duration::from_millis(500), || false);
    check(
        lost.get() == 0,
        "ChromeLost after the interface was dropped",
    )
}

/// The history panel open on the query `rust`: after a rebuild the field shows `rust` again and
/// the rows are the ones for `rust`, not the latest entries under an empty-looking field.
fn run_chrome_history_query_recovery(env: &X11Environment) -> Result<(), String> {
    let mut known = web_pids()?;
    let (ui, lost, _) = open_counting(env)?;
    let panel = HistoryView {
        status: HistoryStatus::Enabled,
        rows: vec![HistoryRow {
            id: HistoryEntryId::from_raw(1),
            url: vigie_app::address_bar::AddressText::from_raw("https://rust.example/"),
            label: HistoryLabel::from_raw("rust"),
        }],
        searched: true,
        query: HistoryQuery::new("rust").map_err(|e| e.to_string())?,
        recovery: vigie_app::history_view::RecoveryOffer::Hidden,
    };
    let shown = |page: &Ui| -> Result<bool, String> {
        let dom = chrome_js(
            &page.chrome,
            "document.getElementById('history-query').value + '|' + document.querySelectorAll('#history-rows li').length",
        )?;
        Ok(dom == "\"rust|1\"")
    };
    ui.chrome
        .render_history(Some(&panel))
        .map_err(|e| e.to_string())?;
    wait_until("query shown before the kill", || shown(&ui))?;
    kill_new_web_process(&mut known)?;
    check(
        pump(TIMEOUT, || lost.get() == 1),
        "ChromeLost never reported",
    )?;
    // The shell replays the browser's view after the rebuild.
    ui.chrome
        .render_history(Some(&panel))
        .map_err(|e| e.to_string())?;
    ui.chrome
        .reload(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("query restored after the rebuild", || shown(&ui))
}

/// #576: a render that arrives after the user typed in the field never overwrites the typing.
fn run_chrome_history_query_keeps_typing(env: &X11Environment) -> Result<(), String> {
    let (ui, _, _) = open_counting(env)?;
    let panel = |query: &str| -> Result<HistoryView, String> {
        Ok(HistoryView {
            status: HistoryStatus::Enabled,
            rows: Vec::new(),
            searched: true,
            query: HistoryQuery::new(query).map_err(|e| e.to_string())?,
            recovery: vigie_app::history_view::RecoveryOffer::Hidden,
        })
    };
    let field = |page: &Ui| {
        chrome_js(
            &page.chrome,
            "document.getElementById('history-query').value",
        )
    };
    ui.chrome
        .render_history(Some(&panel("rus")?))
        .map_err(|e| e.to_string())?;
    wait_until("query shown", || Ok(field(&ui)? == "\"rus\""))?;
    eval_ok(
        &ui,
        "var q = document.getElementById('history-query'); q.value = 'rust'; q.dispatchEvent(new Event('input')); 1",
    )?;
    // The late render for the older query `rus`.
    ui.chrome
        .render_history(Some(&panel("rus")?))
        .map_err(|e| e.to_string())?;
    pump(Duration::from_secs(1), || false);
    check(
        field(&ui)? == "\"rust\"",
        "typing overwritten by a late render",
    )
}

/// ADR-0012: a real `kill -9` of the interface's web process; the page comes back.
fn run_chrome_recovery(env: &X11Environment) -> Result<(), String> {
    let mut known = web_pids()?;
    let (mut ui, lost, port) = open_counting(env)?;
    replay(&mut ui, "a")?;
    wait_rows(&ui, 2)?;
    check(replayed(&ui)?, "state before the kill")?;
    // Proof of a new page: the old one carries a marker.
    eval_ok(&ui, "window.oldPage = 1; 1")?;
    kill_new_web_process(&mut known)?;
    check(
        pump(TIMEOUT, || lost.get() > 0),
        "ChromeLost never reported",
    )?;
    pump(Duration::from_secs(1), || false);
    check(lost.get() == 1, "ChromeLost exactly once")?;
    // Criterion 2: renders before the reload are kept, the last of each kind wins.
    let other = [row(&mut ui.strip, "x")?];
    ui.chrome
        .render(&other, &no_address())
        .map_err(|e| e.to_string())?;
    replay(&mut ui, "a")?;
    // A keys answer for an opening of the dead page: kept, then dropped by the new page (it is
    // not on the keys view, or its opening differs): either way no row is shown.
    ui.chrome
        .render_keys(
            &keys_view_of(KeychainState::Available, KeyState::Configured, None),
            1,
        )
        .map_err(|e| e.to_string())?;
    check(
        ui.chrome.evaluate_with_callback("1", |_| {}).is_err(),
        "evaluate refused while the page is gone",
    )?;
    ui.received.borrow_mut().clear();
    ui.chrome
        .reload(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    wait_until("state replayed after the reload", || replayed(&ui))?;
    // The new document announces itself again (ADR-0012 recovery reload).
    consume_interface_shown(
        &ui,
        Duration::from_millis(300),
        "interface shown after the reload",
    )?;
    check(
        chrome_js(&ui.chrome, "typeof window.oldPage")? == "\"undefined\"",
        "the old page is still there",
    )?;
    check(lost.get() == 1, "no second ChromeLost")?;
    check(
        dom_count(&ui, "#keys-rows li")? == "0",
        "a keys answer from the dead page was shown",
    )?;
    // Criterion 3: IPC works again.
    ui.received.borrow_mut().clear();
    eval_ok(&ui, "document.getElementById('new').click(); 1")?;
    expect_sent(&ui, &[Ok(UiCommand::NewTab)], "new tab after the reload")?;
    // Criterion 4: the page still cannot navigate by itself.
    // A local address: nothing leaves the machine.
    eval_ok(&ui, &format!("location = \"http://127.0.0.1:{port}/\"; 1"))?;
    pump(Duration::from_secs(1), || false);
    check(
        chrome_js(&ui.chrome, "location.href")? == "\"about:blank\"",
        "the reloaded page navigated",
    )
}

/// One pixel of the toplevel as an `Rgb`, read from the X window.
fn pixel(window: &Window, x: i32, y: i32) -> Result<Rgb, String> {
    let gdk = gtk::prelude::WidgetExt::window(window.gtk_window()).ok_or("window not realized")?;
    let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::Rgb24, 1, 1)
        .map_err(|e| e.to_string())?;
    {
        let cr = gtk::cairo::Context::new(&surface).map_err(|e| e.to_string())?;
        cr.set_source_window(&gdk, -f64::from(x), -f64::from(y));
        cr.paint().map_err(|e| e.to_string())?;
    }
    surface.flush();
    let data = surface.data().map_err(|e| e.to_string())?;
    // Rgb24 is one native-endian u32, 0x00RRGGBB.
    let bytes: [u8; 4] = data
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or("short surface")?;
    let [_, red, green, blue] = u32::from_ne_bytes(bytes).to_be_bytes();
    Ok(Rgb::new(red, green, blue))
}

fn near(got: Rgb, want: Rgb) -> bool {
    got.r().abs_diff(want.r()) <= 2
        && got.g().abs_diff(want.g()) <= 2
        && got.b().abs_diff(want.b()) <= 2
}

/// The window background (story #941): tint and gradient show in the card margin, a second
/// `paint` replaces the first, and the chrome pixels do not change. Run at the default size and
/// in a window narrow enough for `layout` to clamp the margin, with a page view painting red
/// at the pages area so a probe inside the pages would read red, not the tint.
fn run_window_surface(env: &X11Environment) -> Result<(), String> {
    window_surface_at(env, None)?;
    window_surface_at(env, Some((313, 600)))
}

fn window_surface_at(env: &X11Environment, inner: Option<(u32, u32)>) -> Result<(), String> {
    let port = serve()?;
    let (chrome, window, host, areas) = open_chrome_in(
        env.clone(),
        Rc::new(|_| {}),
        Rc::new(|| {}),
        inner,
        |width, height| {
            let areas = layout(
                width,
                height,
                PanelState::Closed,
                TOKENS.card_margin,
                ChromeMode::Docked,
            )
            .map_err(|e| e.to_string())?;
            Ok((areas.chrome, areas))
        },
    )?;
    let size = window.inner_size();
    // Last pixel of the margin left of the pages area (`layout` may clamp the margin).
    check(areas.pages.x() > areas.chrome.width(), "no card margin")?;
    if inner.is_some() {
        let margin = areas.pages.x().saturating_sub(areas.chrome.width());
        check(
            margin < TOKENS.card_margin.get(),
            "the margin was not clamped",
        )?;
    }
    let mut engine = WryPageEngine::new(env.clone(), host.clone(), Rc::new(|_| {}));
    let tab = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(engine.set_page_area(areas.pages))?;
    ok(engine.create_view(tab))?;
    ok(engine.show_view(tab))?;
    ok(engine.load(tab, &url(port, "/hostile-card")?))?;
    let x = to_i32(areas.pages.x())?.saturating_sub(1);
    let (top, bottom) = (0, to_i32(size.height)?.saturating_sub(1));
    // Mid-height is beside the page (the top and bottom rows are in the vertical margin).
    let middle = to_i32(size.height)? / 2;
    let chrome_probe = (to_i32(areas.chrome.width())? / 2, middle);
    // The chrome document paints over its whole area once loaded: read it only then.
    wait_until("chrome loaded", || Ok(chrome.is_loaded()))?;
    wait_until("page painted red", || {
        Ok(check_page_red(&window, &areas.pages).is_ok())
    })?;
    let tint = Rgb::new(0x20, 0x80, 0xc0);
    host.paint(WindowBackground {
        start: tint,
        end: None,
    });
    wait_until("tint in the margin", || {
        [top, middle, bottom].into_iter().try_fold(true, |all, y| {
            Ok::<_, String>(all && near(pixel(&window, x, y)?, tint))
        })
    })?;
    // An unpainted chrome shows the window background, here the tint.
    let chrome_before = wait_chrome_painted(&window, chrome_probe, Some(tint))?;
    let (start, end) = (Rgb::new(0xff, 0xb3, 0x47), Rgb::new(0x47, 0x76, 0xe6));
    host.paint(WindowBackground {
        start,
        end: Some(end),
    });
    wait_until("gradient in the margin", || {
        Ok(near(pixel(&window, x, top)?, start) && near(pixel(&window, x, bottom)?, end))
    })?;
    // Settle the "after" sample too: a late chrome repaint is not a paint reaching the chrome.
    let chrome_after = wait_chrome_painted(&window, chrome_probe, None)?;
    check(
        near(chrome_after, chrome_before),
        "chrome pixel changed by paint",
    )
}

/// Wait until the chrome pixel at `probe` is painted and holds still, and return it. `is_loaded` is
/// not "first paint done": a pixel counts only when it is not `unpainted` (the window background an
/// unpainted chrome shows, if known) and three samples, about 150 ms apart (100 ms settle plus the
/// wait's 50 ms pump), all agree within `near` with the first of the streak (no slow drift).
/// shortcut: a repaint after about 300 ms of stillness is missed, upgrade to a rAF signal from the chrome.
fn wait_chrome_painted(
    window: &Window,
    probe: (i32, i32),
    unpainted: Option<Rgb>,
) -> Result<Rgb, String> {
    let mut last: Option<(Rgb, u8)> = None; // (first sample of the streak, samples after it)
    wait_until("chrome pixel painted and stable", || {
        let now = pixel(window, probe.0, probe.1)?;
        last = Some(match last {
            Some((first, n)) if near(first, now) => (first, n.saturating_add(1)),
            _ => (now, 0),
        });
        let still = last.map_or(0, |(_, n)| n);
        // Settle period between samples; the wait's own 50 ms pump is too short to tell stable from slow.
        pump(Duration::from_millis(100), || false);
        Ok(still >= 2 && !unpainted.is_some_and(|bg| near(now, bg)))
    })?;
    last.map(|(rgb, _)| rgb)
        .ok_or_else(|| "no chrome sample".to_owned())
}

/// The colour the hostile and input test pages paint over the page area.
const PAGE_RED: Rgb = Rgb::new(0xff, 0, 0);

/// Positive control of `run_hostile_card`: the hostile page loaded and painted its red over the page area.
fn check_page_red(window: &Window, pages: &PageArea) -> Result<(), String> {
    let x = to_i32(pages.x())?.saturating_add(to_i32(pages.width())? / 2);
    let y = to_i32(pages.y())?.saturating_add(to_i32(pages.height())? / 2);
    check(
        near(pixel(window, x, y)?, PAGE_RED),
        "the hostile page did not load and paint red",
    )
}

/// What the `/hostile-card` page reports when the Fullscreen API, prefixed or not, is missing (#1050, #1056).
const HOSTILE_REFUSED: &str = "fs:undefined:undefined:undefined:false:null";

/// Hostile page and the card margin (story #945): a page at `z-index: 2147483647` that paints to its
/// edges and tries `requestFullscreen()` on load and on click (the API is undefined since #1050) leaves a margin pixel and a chrome
/// pixel unchanged, and a click on the chrome still reaches the chrome.
fn run_hostile_card(env: &X11Environment) -> Result<(), String> {
    let port = serve()?;
    let commands: Rc<RefCell<Vec<UiCommand>>> = Rc::default();
    let seen = Rc::clone(&commands);
    let (chrome, window, host, areas) = open_chrome_in(
        env.clone(),
        Rc::new(move |m| {
            if let Ok(c) = m {
                seen.borrow_mut().push(c);
            }
        }),
        Rc::new(|| {}),
        None,
        |width, height| {
            let areas = layout(
                width,
                height,
                PanelState::Closed,
                TOKENS.card_margin,
                ChromeMode::Docked,
            )
            .map_err(|e| e.to_string())?;
            Ok((areas.chrome, areas))
        },
    )?;
    let size = window.inner_size();
    let events: Events = Rc::default();
    let page_sink = Rc::clone(&events);
    let mut engine = WryPageEngine::new(
        env.clone(),
        host.clone(),
        Rc::new(move |ev| page_sink.borrow_mut().push(ev)),
    );
    let tab = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(engine.set_page_area(areas.pages))?;
    ok(engine.create_view(tab))?;
    ok(engine.show_view(tab))?;
    ok(engine.load(tab, &url(port, "/hostile-card")?))?;
    let margin = to_i32(TOKENS.card_margin.get())?;
    // Top margin above the page, left of its centre; a chrome pixel off every control.
    let page_x = to_i32(areas.pages.x())?;
    let page_w = to_i32(areas.pages.width())?;
    let page_y = to_i32(areas.pages.y())?;
    let margin_px = (page_x.saturating_add(page_w / 2), margin / 2);
    let chrome_px = (
        to_i32(areas.chrome.width())? / 2,
        to_i32(size.height)?.saturating_sub(10),
    );
    // The chrome document paints over its whole area once loaded: read it only then, and against
    // a known window background so that an unpainted chrome is not taken for a painted one.
    wait_until("chrome loaded", || Ok(chrome.is_loaded()))?;
    let tint = Rgb::new(0x20, 0x80, 0xc0);
    host.paint(WindowBackground {
        start: tint,
        end: None,
    });
    wait_until("tint in the margin", || {
        Ok(near(pixel(&window, margin_px.0, margin_px.1)?, tint))
    })?;
    let chrome_before = wait_chrome_painted(&window, chrome_px, Some(tint))?;
    let (start, end) = (Rgb::new(0xff, 0xb3, 0x47), Rgb::new(0x47, 0x76, 0xe6));
    host.paint(WindowBackground {
        start,
        end: Some(end),
    });
    wait_until("gradient start in the margin", || {
        Ok(near(pixel(&window, margin_px.0, margin_px.1)?, start))
    })?;
    let margin_before = pixel(&window, margin_px.0, margin_px.1)?;
    wait_until("page painted red", || {
        Ok(check_page_red(&window, &areas.pages).is_ok())
    })?;
    let (ox, oy) = window_origin(&window)?;
    // User gesture on the page: `requestFullscreen()` fires again.
    let click_x = ox.saturating_add(page_x.saturating_add(page_w / 2));
    let click_y = oy.saturating_add(page_y.saturating_add(to_i32(areas.pages.height())? / 2));
    xtest(&["click", &click_x.to_string(), &click_y.to_string()])?;
    // #1050: the Fullscreen API is disabled, so the page sees it as missing; it reports 300 ms after the click.
    let refused = PageTitle::parse(HOSTILE_REFUSED).map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(&events, &PageEventKind::TitleChanged(refused.clone()))
        }),
        "the page still sees the Fullscreen API",
    )?;
    check(
        near(pixel(&window, margin_px.0, margin_px.1)?, margin_before),
        "margin pixel changed under the hostile page",
    )?;
    check(
        near(pixel(&window, chrome_px.0, chrome_px.1)?, chrome_before),
        "chrome pixel changed under the hostile page",
    )?;
    let (cx, cy) = screen_centre(&chrome, &window, "new")?;
    xtest(&["click", &cx.to_string(), &cy.to_string()])?;
    let reached = pump(TIMEOUT, || commands.borrow().contains(&UiCommand::NewTab));
    xtest(&["move", "0", "0"])?;
    check(reached, "a click on the chrome did not reach the chrome")
}

/// A chrome created before its page, the product order, over a hostile or input page.
struct RevealFixture {
    chrome: WryChrome,
    window: Rc<Window>,
    engine: WryPageEngine,
    areas: Layout,
    commands: Rc<RefCell<Vec<UiCommand>>>,
    events: Events,
}

fn overlay_areas(width: u32, height: u32, margin: Px) -> Result<Layout, String> {
    layout(
        width,
        height,
        PanelState::Closed,
        margin,
        ChromeMode::Overlay,
    )
    .map_err(|e| e.to_string())
}

fn reveal_fixture(env: &X11Environment, margin: Px, path: &str) -> Result<RevealFixture, String> {
    let port = serve()?;
    let commands: Rc<RefCell<Vec<UiCommand>>> = Rc::default();
    let seen = Rc::clone(&commands);
    let (chrome, window, host, areas) = open_chrome_in(
        env.clone(),
        Rc::new(move |m| {
            if let Ok(c) = m {
                seen.borrow_mut().push(c);
            }
        }),
        Rc::new(|| {}),
        None,
        |width, height| {
            let areas = overlay_areas(width, height, margin)?;
            Ok((areas.chrome, areas))
        },
    )?;
    let events: Events = Rc::default();
    let page_sink = Rc::clone(&events);
    let mut engine = WryPageEngine::new(
        env.clone(),
        host.clone(),
        Rc::new(move |ev| page_sink.borrow_mut().push(ev)),
    );
    let tab = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(engine.set_page_area(areas.pages))?;
    ok(engine.create_view(tab))?;
    ok(engine.show_view(tab))?;
    ok(engine.load(tab, &url(port, path)?))?;
    wait_until("chrome loaded", || Ok(chrome.is_loaded()))?;
    wait_until("page painted red", || {
        Ok(check_page_red(&window, &areas.pages).is_ok())
    })?;
    Ok(RevealFixture {
        chrome,
        window,
        engine,
        areas,
        commands,
        events,
    })
}

/// The pixel of `window` inside the chrome area and the page area, off every control, shows the page's red.
fn shows_page(window: &Window, areas: &Layout) -> Result<bool, String> {
    Ok(near(stack_sample(window, areas)?, PAGE_RED))
}

fn stack_point(areas: &Layout) -> Result<(i32, i32), String> {
    let x = to_i32(areas.chrome.x())?.saturating_add(to_i32(areas.chrome.width())? / 2);
    let y = to_i32(areas.pages.y())?
        .saturating_add(to_i32(areas.pages.height())?)
        .saturating_sub(10);
    Ok((x, y))
}

fn stack_sample(window: &Window, areas: &Layout) -> Result<Rgb, String> {
    let (x, y) = stack_point(areas)?;
    pixel(window, x, y)
}

/// Three-way reading of the stacking sample, for failure messages: the page's red, or another
/// colour (chrome, window background or half-painted: the colour tells which), or a failed read.
fn describe_stack(window: &Window, areas: &Layout) -> String {
    match stack_sample(window, areas) {
        Ok(c) if near(c, PAGE_RED) => "page".to_owned(),
        Ok(c) => format!("not the page: {c}"),
        Err(e) => format!("sample failed: {e}"),
    }
}

/// Click the chrome's "new" button and wait for `NewTab`. `step` names the scenario step in the
/// failure; the stacking is sampled right after the click, the state the click met, and the
/// sample cannot fail the step.
fn click_new_diagnosed(
    chrome: &WryChrome,
    window: &Window,
    areas: &Layout,
    commands: &RefCell<Vec<UiCommand>>,
    step: &str,
) -> Result<(), String> {
    let fail = |e: String| format!("{step}: {e}");
    // The sample must hold still before the click is judged. No unpainted colour is known here and
    // a still page-red also passes: the click outcome and `describe_stack` tell those cases apart.
    wait_chrome_painted(window, stack_point(areas).map_err(fail)?, None).map_err(fail)?;
    click_chrome(chrome, window, &areas.chrome, "new").map_err(fail)?;
    let at_click = describe_stack(window, areas);
    if pump(TIMEOUT, || commands.borrow().contains(&UiCommand::NewTab)) {
        return Ok(());
    }
    let after = describe_stack(window, areas);
    Err(format!(
        "{step}: click on the chrome did not reach it (at click: {at_click}; after timeout: {after})"
    ))
}

fn wait_shows_page(window: &Window, areas: &Layout, want: bool, what: &str) -> Result<(), String> {
    wait_until(what, || {
        shows_page(window, areas).map(|shown| shown == want)
    })
}

/// Root coordinates of the window origin: (0, 0) without a window manager, decorated under one.
fn window_origin(window: &Window) -> Result<(i32, i32), String> {
    let (_, x, y) = gtk::prelude::WidgetExt::window(window.gtk_window())
        .ok_or("window not realized")?
        .origin();
    Ok((x, y))
}

/// Centre of the chrome element `id` in root coordinates, assuming the chrome view sits at the
/// window origin (callers add the view offset, as `click_chrome` does).
fn screen_centre(chrome: &WryChrome, window: &Window, id: &str) -> Result<(i32, i32), String> {
    let (ox, oy) = window_origin(window)?;
    let c = chrome_js(
        chrome,
        &format!(
            "(() => {{ const r = document.getElementById('{id}').getBoundingClientRect(); \
             return Math.round(r.x + r.width / 2) + ',' + Math.round(r.y + r.height / 2); }})()"
        ),
    )?;
    let (x, y) = c.trim_matches('"').split_once(',').ok_or("no centre")?;
    let at = |v: &str, o: i32| -> Result<i32, String> {
        Ok(v.parse::<i32>()
            .map_err(|e| e.to_string())?
            .saturating_add(o))
    };
    Ok((at(x, ox)?, at(y, oy)?))
}

/// `XTest` click on the centre of the chrome element `id`, placed at `area`.
fn click_chrome(
    chrome: &WryChrome,
    window: &Window,
    area: &PageArea,
    id: &str,
) -> Result<(), String> {
    let (x, y) = screen_centre(chrome, window, id)?;
    xtest(&[
        "click",
        &x.saturating_add(to_i32(area.x())?).to_string(),
        &y.saturating_add(to_i32(area.y())?).to_string(),
    ])
}

/// `XTest` click in the page's input, at 3/4 of the width and 1/10 of the height of the page area.
fn click_page_input(window: &Window, pages: &PageArea) -> Result<(), String> {
    let (ox, oy) = window_origin(window)?;
    let x = ox.saturating_add(
        to_i32(pages.x())?.saturating_add(to_i32(pages.width())?.saturating_mul(3) / 4),
    );
    let y = oy.saturating_add(to_i32(pages.y())?.saturating_add(to_i32(pages.height())? / 10));
    xtest(&["click", &x.to_string(), &y.to_string()])
}

/// Clicks the chrome's address input and waits until it has the keyboard focus.
fn focus_chrome_input(chrome: &WryChrome, window: &Window, area: &PageArea) -> Result<(), String> {
    click_chrome(chrome, window, area, "address")?;
    wait_until("chrome input focus", || {
        chrome_js(chrome, "document.activeElement.id").map(|v| v == "\"address\"")
    })
}

fn address_text(chrome: &WryChrome) -> Result<String, String> {
    chrome_js(chrome, "document.getElementById('address').value")
}

/// The window's chrome and page views, found by their size so another window's views are ignored.
fn views_of(
    window: &Window,
    chrome: &PageArea,
) -> Result<(webkit2gtk::WebView, webkit2gtk::WebView), String> {
    let chrome_width = to_i32(chrome.width())?;
    let (pages, chromes): (Vec<_>, Vec<_>) = webviews()
        .into_iter()
        .filter(|w| in_tao_window(w, window))
        .partition(|w| allocation(w).2 > chrome_width);
    Ok((
        chromes.into_iter().next().ok_or("chrome view not found")?,
        pages.into_iter().next().ok_or("page view not found")?,
    ))
}

/// Reveal and conceal (story #1108): the chrome view, created before the page view, is raised above it
/// and hidden again; a click goes to whichever is on top and the page view's allocation never changes.
/// Also the guards: a chrome that is not loaded or not in the layout refuses `reveal`, and `conceal`
/// works on a chrome that is reloading.
fn run_chrome_reveal(env: &X11Environment) -> Result<(), String> {
    let RevealFixture {
        chrome,
        window,
        engine: _engine,
        areas,
        commands,
        events,
    } = reveal_fixture(env, Px::new(0), "/hostile-card")?;
    let (chrome_view, page_view) = views_of(&window, &areas.chrome)?;
    pump(Duration::from_millis(800), || false);
    wait_shows_page(&window, &areas, true, "page under the chrome area")?;
    let page_before = allocation(&page_view);
    check(
        chrome.area() == Some(areas.chrome),
        "area() at construction",
    )?;
    // `reveal` records the area it was given: use one that differs from the construction area.
    check(areas.pages != areas.chrome, "fixture areas must differ")?;
    chrome.reveal(areas.pages).map_err(|e| e.to_string())?;
    check(chrome.area() == Some(areas.pages), "area() after reveal(B)")?;
    chrome.conceal().map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, true, "page back on top")?;
    for round in 0..10 {
        let start = Instant::now();
        chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
        wait_shows_page(&window, &areas, false, "chrome above the page")?;
        if round == 0 {
            log("reveal to chrome pixel", start, &Events::default());
        }
        check(
            allocation(&page_view) == page_before,
            "reveal moved the page view",
        )?;
        chrome.conceal().map_err(|e| e.to_string())?;
        wait_shows_page(&window, &areas, true, "page back on top")?;
        check(
            allocation(&page_view) == page_before,
            "conceal moved the page view",
        )?;
    }
    let refused = PageTitle::parse(HOSTILE_REFUSED).map_err(|e| e.to_string())?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    click_chrome(&chrome, &window, &areas.chrome, "new")?;
    let reached = pump(TIMEOUT, || commands.borrow().contains(&UiCommand::NewTab));
    check(reached, "a click on the revealed chrome did not reach it")?;
    check(
        !has(&events, &PageEventKind::TitleChanged(refused.clone())),
        "a click on the revealed chrome reached the page",
    )?;
    // The page area beside the chrome is still the page: concealed, the click goes to the page.
    chrome.conceal().map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, true, "page back on top")?;
    let (cx, cy) = (
        to_i32(areas.chrome.x())?.saturating_add(to_i32(areas.chrome.width())? / 2),
        to_i32(areas.chrome.y())?.saturating_add(to_i32(areas.chrome.height())? / 2),
    );
    let (ox, oy) = window_origin(&window)?;
    commands.borrow_mut().clear();
    xtest(&[
        "click",
        &ox.saturating_add(cx).to_string(),
        &oy.saturating_add(cy).to_string(),
    ])?;
    let page_got_it = pump(TIMEOUT, || {
        has(&events, &PageEventKind::TitleChanged(refused.clone()))
    });
    xtest(&["move", "0", "0"])?;
    check(
        page_got_it,
        "a click on the concealed chrome area did not reach the page",
    )?;
    check(
        commands.borrow().is_empty(),
        "a click on the concealed chrome area reached the chrome",
    )?;
    check(
        allocation(&page_view) == page_before,
        "the clicks moved the page view",
    )?;
    // Guards. A reloading chrome (not loaded) refuses `reveal` and can still be concealed.
    chrome
        .restart(Theme::Light, Accent::Blue, Density::Standard)
        .map_err(|e| e.to_string())?;
    check(!chrome.is_loaded(), "restart did not unload the chrome")?;
    check(
        chrome.reveal(areas.chrome) == Err(ChromeError::NotLoaded),
        "reveal on an unloaded chrome",
    )?;
    chrome.conceal().map_err(|e| e.to_string())?;
    wait_until("chrome reloaded", || Ok(chrome.is_loaded()))?;
    // A chrome that left the layout refuses `reveal`.
    gtk::prelude::WidgetExt::parent(&chrome_view)
        .and_then(|p| p.downcast::<gtk::Container>().ok())
        .ok_or("chrome view has no container")?
        .remove(&chrome_view);
    check(
        chrome.reveal(areas.chrome) == Err(ChromeError::Detached),
        "reveal on a detached chrome",
    )
}

/// Reveal over the hostile page with the card margin on (story #1108): the chrome pixel stays the
/// chrome's, the click and the keys go to the chrome, and after a resize to 1500 x 900 a new `reveal`
/// covers the new height while the page fills its new area.
fn run_chrome_reveal_card(env: &X11Environment) -> Result<(), String> {
    let fixture = reveal_fixture(env, TOKENS.card_margin, "/hostile-card")?;
    let RevealFixture {
        chrome,
        window,
        mut engine,
        areas,
        commands,
        events: _events,
    } = fixture;
    pump(Duration::from_millis(800), || false);
    wait_shows_page(&window, &areas, true, "page under the chrome area")?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    click_chrome(&chrome, &window, &areas.chrome, "new")?;
    check(
        pump(TIMEOUT, || commands.borrow().contains(&UiCommand::NewTab)),
        "a click on the chrome did not reach it",
    )?;
    focus_chrome_input(&chrome, &window, &areas.chrome)?;
    xtest(&["type", "abc"])?;
    wait_until("keys in the chrome input", || {
        address_text(&chrome).map(|v| v.trim_matches('"') == "abc")
    })?;
    wait_shows_page(&window, &areas, false, "chrome still above the page")?;
    // Resize while revealed, then reveal at the new area.
    let (width, height) = (1500, 900);
    window.set_inner_size(tao::dpi::PhysicalSize::new(width, height));
    wait_until("window resized", || {
        let size = window.inner_size();
        Ok(size.width == width && size.height == height)
    })?;
    let resized = overlay_areas(width, height, TOKENS.card_margin)?;
    ok(engine.set_page_area(resized.pages))?;
    chrome.reveal(resized.chrome).map_err(|e| e.to_string())?;
    let (chrome_view, page_view) = views_of(&window, &resized.chrome)?;
    wait_until("views placed at the new areas", || {
        let (c, p) = (allocation(&chrome_view), allocation(&page_view));
        Ok(c.3 == to_i32(resized.chrome.height())?
            && p.2 == to_i32(resized.pages.width())?
            && p.3 == to_i32(resized.pages.height())?)
    })?;
    wait_shows_page(&window, &resized, false, "chrome covers the new height")?;
    wait_until("page red at the new area", || {
        Ok(check_page_red(&window, &resized.pages).is_ok())
    })
}

/// Stacking after a page view changes (story #1126): with the chrome revealed, a tab switch or a new
/// page view followed by `reveal` leaves the chrome drawn above the pages and clickable.
fn run_chrome_reveal_stacking(env: &X11Environment) -> Result<(), String> {
    let RevealFixture {
        chrome,
        window,
        mut engine,
        areas,
        commands,
        events: _events,
    } = reveal_fixture(env, Px::new(0), "/hostile-card")?;
    let port = serve()?;
    // Same strip order as the fixture's: its tab is the first id, these are the next two.
    let mut strip = TabStrip::new();
    strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    let switched = strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    let added = strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    let hostile = url(port, "/hostile-card")?;
    ok(engine.create_view(switched))?;
    ok(engine.load(switched, &hostile))?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    // A tab switch while revealed, then `reveal` again.
    ok(engine.show_view(switched))?;
    pump(Duration::from_millis(800), || false);
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the shown tab")?;
    click_new_diagnosed(&chrome, &window, &areas, &commands, "after a tab switch")?;
    // A page view created while revealed, then `reveal` again.
    commands.borrow_mut().clear();
    ok(engine.create_view(added))?;
    ok(engine.load(added, &hostile))?;
    ok(engine.show_view(added))?;
    pump(Duration::from_millis(800), || false);
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the new view")?;
    click_new_diagnosed(&chrome, &window, &areas, &commands, "after a new view")
}

/// Focus after `conceal` (story #1126): the chrome holds the keyboard, is concealed, and typed keys
/// reach the page's focused input.
fn run_chrome_conceal_focus(env: &X11Environment) -> Result<(), String> {
    let RevealFixture {
        chrome,
        window,
        mut engine,
        areas,
        commands: _commands,
        events,
    } = reveal_fixture(env, Px::new(0), "/input-card")?;
    // A hidden view stacked above the page must not take the keyboard.
    let port = serve()?;
    let mut strip = TabStrip::new();
    strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    let hidden = strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    ok(engine.create_view(hidden))?;
    ok(engine.hide_view(hidden))?;
    click_page_input(&window, &areas.pages)?;
    wait_title(&events, "down:1", "page input click before the reveal")?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    focus_chrome_input(&chrome, &window, &areas.chrome)?;
    chrome.conceal().map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, true, "page on top")?;
    xtest(&["type", "xyz"])?;
    let title = PageTitle::parse("in:xyz").map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(&events, &PageEventKind::TitleChanged(title.clone()))
        }),
        "keys typed after conceal did not reach the page",
    )
}

/// Page input (story #1248): a click in a page view and a key typed while the interface view is not
/// the focus widget each reach their sink; a modifier-only press and a key typed in the interface
/// do not.
fn run_chrome_page_input(env: &X11Environment) -> Result<(), String> {
    let port = serve()?;
    let (chrome, window, host, areas) = open_chrome_in(
        env.clone(),
        Rc::new(|_| {}),
        Rc::new(|| {}),
        None,
        |width, height| {
            let areas = overlay_areas(width, height, Px::new(0))?;
            Ok((areas.chrome, areas))
        },
    )?;
    let clicks = Rc::new(std::cell::Cell::new(0_usize));
    let keys = Rc::new(std::cell::Cell::new(0_usize));
    let events: Events = Rc::default();
    let page_sink = Rc::clone(&events);
    let mut engine = WryPageEngine::new(
        env.clone(),
        host,
        Rc::new(move |ev| page_sink.borrow_mut().push(ev)),
    );
    let seen_click = Rc::clone(&clicks);
    engine.on_page_click(move || seen_click.set(seen_click.get().saturating_add(1)));
    let seen_key = Rc::clone(&keys);
    let _key = chrome.on_page_key(window.gtk_window(), move || {
        seen_key.set(seen_key.get().saturating_add(1));
    });
    let tab = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(engine.set_page_area(areas.pages))?;
    ok(engine.create_view(tab))?;
    ok(engine.show_view(tab))?;
    ok(engine.load(tab, &url(port, "/input-card")?))?;
    wait_until("chrome loaded", || Ok(chrome.is_loaded()))?;
    wait_until("page painted red", || {
        Ok(check_page_red(&window, &areas.pages).is_ok())
    })?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    // Press only once the window holds the keyboard: an earlier press would be lost under load.
    wait_until("window holds the keyboard", || {
        Ok(gtk::prelude::GtkWindowExt::has_toplevel_focus(
            window.gtk_window(),
        ))
    })?;
    // Keys typed in the interface are not page input; a click on it is not a page click.
    focus_chrome_input(&chrome, &window, &areas.chrome)?;
    xtest(&["type", "ab"])?;
    pump(Duration::from_millis(300), || false);
    check(
        keys.get() == 0,
        "a key typed in the interface counted as page input",
    )?;
    check(clicks.get() == 0, "a chrome click counted as a page click")?;
    // A modifier alone reaches no page, even with the keyboard on one.
    gtk::prelude::GtkWindowExt::set_focus(window.gtk_window(), None::<&gtk::Widget>);
    pump(Duration::from_millis(300), || false);
    xtest(&["modifier", "ctrl"])?;
    pump(Duration::from_millis(300), || false);
    check(
        keys.get() == 0,
        "a modifier-only press counted as page input",
    )?;
    xtest(&["key", "tab"])?;
    wait_until("page key not reported", || Ok(keys.get() > 0))?;
    click_page_input(&window, &areas.pages)?;
    wait_until("page click not reported", || Ok(clicks.get() > 0))
}

/// Focus when `raise` re-parents the chrome (story #1126, AC3): the chrome input holds the keyboard,
/// a page view is created and shown after it, `reveal` moves the chrome to the top, and typed keys
/// still reach the chrome input.
fn run_chrome_reveal_reparent_focus(env: &X11Environment) -> Result<(), String> {
    let RevealFixture {
        chrome,
        window,
        mut engine,
        areas,
        commands: _commands,
        events: _events,
    } = reveal_fixture(env, Px::new(0), "/hostile-card")?;
    let port = serve()?;
    let mut strip = TabStrip::new();
    strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    let added = strip.open(url(port, "/")?).map_err(|e| e.to_string())?;
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the page")?;
    focus_chrome_input(&chrome, &window, &areas.chrome)?;
    ok(engine.create_view(added))?;
    ok(engine.show_view(added))?;
    pump(Duration::from_millis(800), || false);
    chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
    wait_shows_page(&window, &areas, false, "chrome above the new view")?;
    xtest(&["type", "abc"])?;
    wait_until("keys in the chrome input after re-parenting", || {
        address_text(&chrome).map(|v| v.trim_matches('"') == "abc")
    })
}

/// Page with one big input that reports its clicks (not its focus: `conceal` also focuses it) and
/// its value in the title.
const INPUT_CARD: &str = concat!(
    "<title>i</title><style>html,body{margin:0;background:#f00}",
    "input{position:fixed;left:60%;top:5%;width:30%;height:10%}</style><input id=i>",
    "<script>let n = 0; i.onmousedown = () => { document.title = \"down:\" + ++n };",
    "i.oninput = () => { document.title = \"in:\" + i.value }</script>"
);

/// Under openbox (story #1108): click the chrome input and type `abc`, click the page input and type
/// `xyz`, conceal, reveal, 4 rounds: all 24 keystrokes reach the clicked view.
fn run_chrome_reveal_wm(env: &X11Environment) -> Result<(), String> {
    let RevealFixture {
        chrome,
        window,
        engine: _engine,
        areas,
        commands: _commands,
        events,
    } = reveal_fixture(env, Px::new(0), "/input-card")?;
    for round in 1..=4 {
        chrome.reveal(areas.chrome).map_err(|e| e.to_string())?;
        wait_shows_page(&window, &areas, false, "chrome above the page")?;
        focus_chrome_input(&chrome, &window, &areas.chrome)?;
        xtest(&["type", "abc"])?;
        let typed = "abc".repeat(round);
        wait_until("chrome keys", || {
            address_text(&chrome).map(|v| v.trim_matches('"') == typed)
        })?;
        chrome.conceal().map_err(|e| e.to_string())?;
        wait_shows_page(&window, &areas, true, "page on top")?;
        click_page_input(&window, &areas.pages)?;
        // `conceal` hands focus back to the input from round 2 on, so count the clicks instead.
        wait_title(&events, &format!("down:{round}"), "page input click")?;
        xtest(&["type", "xyz"])?;
        wait_title(&events, &format!("in:{}", "xyz".repeat(round)), "page keys")?;
    }
    Ok(())
}

fn run_chrome(env: &X11Environment) -> Result<(), String> {
    let (mut ui, port) = open_ui(env)?;
    let chrome_view = webviews()
        .into_iter()
        .next()
        .ok_or("interface view missing")?;
    check(
        in_tao_window(&chrome_view, &ui.window),
        "interface view outside the tao window",
    )?;
    private_view(&chrome_view, "interface view")?;
    interface_downloads_refused(&chrome_view, port)?;
    // Aucune pause : `render` juste après `new` doit s'afficher (le shell fait de même).
    // First render with tabs: the document announces itself once, before any scenario. A separate
    // strip keeps the tab ids the scenarios expect.
    let first = row(&mut TabStrip::new(), "first")?;
    ui.chrome
        .render(&[first], &no_address())
        .map_err(|e| e.to_string())?;
    wait_rows(&ui, 1)?;
    consume_interface_shown(&ui, Duration::from_millis(300), "interface shown")?;
    hostile_labels(&mut ui)?;
    history_panel(&ui)?;
    history_rendering(&ui)?;
    keys_view(&ui)?;
    appearance_section(&ui)?;
    focus_with_both_panels(&ui)?;
    let rows = close_click(&mut ui)?;
    malformed_and_navigation(&ui, &rows)?;
    address_typing(&ui)?;
    address_rendering(&ui)?;
    address_after_send(&ui)?;
    address_notices(&ui)?;
    address_limits(&ui)?;
    tab_change_resets_draft(&ui)?;
    notice_not_rewritten(&ui)?;
    set_area_resizes(&ui)?;
    set_area_skips_unchanged(&ui)?;
    chrome_focus_takes_the_keyboard(&ui, &chrome_view)?;
    escape_conceals_only_when_unconsumed(&ui)?;
    focus_sink_sees_in_then_out(&ui, &chrome_view)?;
    panel_chord_reaches_the_handler(&ui)?;
    window_keys_order(&ui)?;
    pointer_watch_reports_zone_changes(&ui)?;
    pointer_watch_ignores_foreign_window(&ui)?;
    let (mut engine, tab, events) = page_cannot_reach_bridge(env, &mut ui, port)?;
    abandoned_draft(&ui)?;
    // After `abandoned_draft`: it clicks the page view, which must not hold the hostile page.
    hostile_page_cannot_hide_the_edge(&ui, port, &mut engine, tab, &events)?;
    // Last: its turn adds a `li`, which the row counts above would see.
    ai_rendering(&ui)?;
    ai_picker_keys(&ui)
}

/// Moves the pointer to `(dx, dy)` logical px from the window origin `(ox, oy)` (logical px, as
/// `gdk::Window::origin` reports): `XTest` takes device px, so `(o + d) * sf`.
/// The "outside" move needs a screen wider than `(w + 20) * sf`: a smaller one clamps the pointer
/// back over the window (`GDK_SCALE=2` needs e.g. `xvfb-run -s "-screen 0 2560x1600x24"`).
fn pointer_at(origin: (i32, i32), sf: i32, dx: i32, dy: i32) -> Result<(), String> {
    xtest(&[
        "move",
        &origin.0.saturating_add(dx).saturating_mul(sf).to_string(),
        &origin.1.saturating_add(dy).saturating_mul(sf).to_string(),
    ])
}

/// `watch_pointer` reports zone changes only, with a real `XTest` pointer, with and without
/// animations (reduced motion), and stops when dropped.
fn pointer_watch_reports_zone_changes(ui: &Ui) -> Result<(), String> {
    use vigie_app::reveal::PointerZone::{Chrome, Edge, Outside, Page};
    let window = ui.window.gtk_window();
    let gdk_window = gtk::prelude::WidgetExt::window(window).ok_or("window not realized")?;
    let origin = window_origin(&ui.window)?;
    let (w, h) = (gdk_window.width(), gdk_window.height());
    // XTest moves in device px; the watch reports logical px (GDK_SCALE=2 doubles the former).
    let sf = gdk_window.scale_factor();
    let settings = gtk::Settings::default().ok_or("no gtk settings")?;
    let original = gtk::prelude::GtkSettingsExt::is_gtk_enable_animations(&settings);
    let result = (|| {
        for animations in [true, false] {
            gtk::prelude::GtkSettingsExt::set_gtk_enable_animations(&settings, animations);
            // Start in the page zone: the first read is reported too.
            pointer_at(origin, sf, 700, 10)?;
            pump(Duration::from_millis(100), || false);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let sink = Rc::clone(&seen);
            let watch = vigie_adapter_wry::watch_pointer(
                window,
                move || (200, u32::try_from(w).unwrap_or(0)),
                move |zone| sink.borrow_mut().push(zone),
            )
            .map_err(|e| e.to_string())?;
            wait_until("initial zone Page", || {
                Ok(seen.borrow().as_slice() == [Page])
            })?;
            for (dx, dy, zone) in [
                (1, 10, Edge),
                (150, 10, Chrome),
                (700, 10, Page),
                (w.saturating_add(20), 10, Outside),
            ] {
                pointer_at(origin, sf, dx, dy)?;
                wait_until(&format!("zone {zone:?}"), || {
                    Ok(seen.borrow().last() == Some(&zone))
                })?;
                // Staying still reports nothing more.
                pump(Duration::from_millis(100), || false);
            }
            let before = seen.borrow().len();
            pointer_at(origin, sf, 1, h.saturating_add(50))?;
            pump(Duration::from_millis(100), || false);
            check(
                seen.borrow().len() == before,
                "below the window must stay Outside",
            )?;
            check(
                seen.borrow().ends_with(&[Edge, Chrome, Page, Outside]),
                &format!("zones reported: {:?}", seen.borrow()),
            )?;
            drop(watch);
            pointer_at(origin, sf, 1, 10)?;
            pump(Duration::from_millis(100), || false);
            check(
                seen.borrow().len() == before,
                "reported after the watch was dropped",
            )?;
            pointer_at(origin, sf, 0, 0)?;
        }
        Ok(())
    })();
    // Restore even when a step failed, so later scenarios see the original setting.
    gtk::prelude::GtkSettingsExt::set_gtk_enable_animations(&settings, original);
    result
}

/// A window of another X client over the left edge hides the pointer from the watch: `Outside`,
/// never `Edge`; once it is gone the same position reads `Edge` again.
fn pointer_watch_ignores_foreign_window(ui: &Ui) -> Result<(), String> {
    use std::io::BufRead;
    use vigie_app::reveal::PointerZone::{Edge, Outside};
    let window = ui.window.gtk_window();
    let gdk_window = gtk::prelude::WidgetExt::window(window).ok_or("window not realized")?;
    let origin = window_origin(&ui.window)?;
    let (w, h) = (gdk_window.width(), gdk_window.height());
    let sf = gdk_window.scale_factor();
    pointer_at(origin, sf, 700, 10)?;
    pump(Duration::from_millis(100), || false);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let _watch = vigie_adapter_wry::watch_pointer(
        window,
        move || (200, u32::try_from(w).unwrap_or(0)),
        move |zone| sink.borrow_mut().push(zone),
    )
    .map_err(|e| e.to_string())?;
    // A separate process: GDK must not know the covering window.
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/engine/cover_window.py");
    let mut cover = std::process::Command::new("python3")
        .arg("-I")
        .arg(&script)
        .args([
            (origin.0.saturating_mul(sf)).to_string(),
            (origin.1.saturating_mul(sf)).to_string(),
            (50_i32.saturating_mul(sf)).to_string(),
            (h.saturating_mul(sf)).to_string(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let stdout = cover.stdout.take().ok_or("no cover stdout")?;
        let mut line = String::new();
        std::io::BufReader::new(stdout)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        check(line.trim() == "ready", "cover window mapped")?;
        pointer_at(origin, sf, 1, 10)?;
        wait_until("covered edge reads Outside", || {
            Ok(seen.borrow().last() == Some(&Outside))
        })?;
        pump(Duration::from_millis(200), || false);
        check(
            !seen.borrow().contains(&Edge),
            &format!("Edge under a foreign window: {:?}", seen.borrow()),
        )?;
        drop(cover.stdin.take()); // closing stdin unmaps the cover
        wait_until("uncovered edge reads Edge", || {
            Ok(seen.borrow().last() == Some(&Edge))
        })?;
        check(
            *seen.borrow() == [Outside, Edge],
            &format!("zones reported: {:?}", seen.borrow()),
        )
    })();
    drop(cover.stdin.take());
    drop(cover.wait());
    pointer_at(origin, sf, 0, 0)?;
    result
}

/// A page that swallows every mouse event and covers the window with the maximal `z-index` still
/// cannot stop the host-side watch from seeing the pointer at the left edge.
fn hostile_page_cannot_hide_the_edge(
    ui: &Ui,
    port: u16,
    engine: &mut WryPageEngine,
    tab: TabId,
    events: &Events,
) -> Result<(), String> {
    use vigie_app::reveal::PointerZone::{Edge, Page};
    ok(engine.load(tab, &url(port, "/hostile-mouse")?))?;
    let title = PageTitle::parse("hostile").map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(title.clone()))
        }),
        "hostile page loaded",
    )?;
    let window = ui.window.gtk_window();
    let gdk_window = gtk::prelude::WidgetExt::window(window).ok_or("window not realized")?;
    let (w, h) = (gdk_window.width(), gdk_window.height());
    let origin = window_origin(&ui.window)?;
    let sf = gdk_window.scale_factor();
    // Compact layout: the hostile page spans the whole window, so it lies under x = 1.
    let full = PageArea::new(
        0,
        0,
        u32::try_from(w).map_err(|e| e.to_string())?,
        u32::try_from(h).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let normal = PageArea::new(300, 0, 700, 600).map_err(|e| e.to_string())?;
    ok(engine.set_page_area(full))?;
    let result = (|| {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&seen);
        let watch = vigie_adapter_wry::watch_pointer(
            window,
            move || (300, u32::try_from(w).unwrap_or(0)),
            move |z| {
                sink.borrow_mut().push(z);
            },
        )
        .map_err(|e| e.to_string())?;
        for (dx, zone) in [(600_i32, Page), (1, Edge)] {
            pointer_at(origin, sf, dx, 10)?;
            wait_until(&format!("hostile page: zone {zone:?}"), || {
                Ok(seen.borrow().last() == Some(&zone))
            })?;
        }
        drop(watch);
        Ok(())
    })();
    // Restore the area and park the pointer even when a step failed, so later scenarios are
    // unaffected.
    ok(engine.set_page_area(normal))?;
    xtest(&["move", "0", "0"])?;
    result
}

/// `on_window_keys` connects the chords before the page-key handler: a chord press posts no
/// page input, a plain key posts nothing else (story #1256).
fn window_keys_order(ui: &Ui) -> Result<(), String> {
    use std::cell::Cell;
    let counter = || Rc::new(Cell::new(0_u32));
    let (panel, reveal, page) = (counter(), counter(), counter());
    let bump = |c: &Rc<Cell<u32>>| -> Box<dyn Fn()> {
        let c = Rc::clone(c);
        Box::new(move || c.set(c.get().saturating_add(1)))
    };
    let handlers = ui.chrome.on_window_keys(
        ui.window.gtk_window(),
        vigie_adapter_wry::WindowKeySinks {
            panel: bump(&panel),
            reveal: bump(&reveal),
            page: bump(&page),
        },
    );
    let result = (|| {
        // The keys must go to a page: the interface view is not the focus widget.
        gtk::prelude::GtkWindowExt::set_focus(ui.window.gtk_window(), None::<&gtk::Widget>);
        gtk::prelude::WidgetExt::window(ui.window.gtk_window())
            .ok_or("window not realized")?
            .focus(0);
        pump(Duration::from_millis(300), || false);
        let seen = || (reveal.get(), panel.get(), page.get());
        xtest(&["chord", "ctrl,shift", "s"])?;
        wait_until("reveal chord", || Ok(reveal.get() == 1))?;
        pump(Duration::from_millis(100), || false);
        check(seen() == (1, 0, 0), "reveal chord reached the page sink")?;
        xtest(&["chord", "ctrl,shift", "a"])?;
        wait_until("panel chord", || Ok(panel.get() == 1))?;
        pump(Duration::from_millis(100), || false);
        check(seen() == (1, 1, 0), "panel chord reached the page sink")?;
        xtest(&["type", "x"])?;
        wait_until("plain key", || Ok(page.get() == 1))?;
        pump(Duration::from_millis(100), || false);
        check(seen() == (1, 1, 1), "plain key reached a chord sink")
    })();
    for id in handlers {
        ObjectExt::disconnect(ui.window.gtk_window(), id);
    }
    result
}

/// `on_panel_toggle` calls back on `Ctrl+Shift+A` only, with real `XTest` keys on the toplevel.
fn panel_chord_reaches_the_handler(ui: &Ui) -> Result<(), String> {
    let count = Rc::new(std::cell::Cell::new(0_u32));
    let seen = Rc::clone(&count);
    let mut handlers = vigie_adapter_wry::on_panel_toggle(ui.window.gtk_window(), move || {
        seen.set(seen.get().saturating_add(1));
    });
    let reveals = Rc::new(std::cell::Cell::new(0_u32));
    let seen_reveals = Rc::clone(&reveals);
    handlers.extend(vigie_adapter_wry::on_chord(
        ui.window.gtk_window(),
        vigie_adapter_wry::Chord::RevealToggle,
        move || seen_reveals.set(seen_reveals.get().saturating_add(1)),
    ));
    let result = send_chords(ui, &count, &reveals);
    // Later scenarios send keys to the chrome view: leave no handler behind.
    for id in handlers {
        ObjectExt::disconnect(ui.window.gtk_window(), id);
    }
    result
}

fn send_chords(
    ui: &Ui,
    count: &std::cell::Cell<u32>,
    reveals: &std::cell::Cell<u32>,
) -> Result<(), String> {
    // No window manager under Xvfb: take the X input focus by hand, or the keys go nowhere.
    gtk::prelude::WidgetExt::window(ui.window.gtk_window())
        .ok_or("window not realized")?
        .focus(0);
    pump(Duration::from_millis(300), || false);
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/engine/xtest_input.py");
    for (mods, key, expected) in [
        ("ctrl,shift", "a", 1),
        ("ctrl", "a", 1),
        ("ctrl,shift", "b", 1),
        ("ctrl,shift,super", "a", 1),
        ("ctrl,shift", "a", 2),
    ] {
        let status = std::process::Command::new("python3")
            .arg("-I")
            .arg(&script)
            .args(["chord", mods, key])
            .status()
            .map_err(|e| e.to_string())?;
        check(status.success(), "xtest_input.py")?;
        // A rejected chord changes nothing, so a short settle stands in for the event.
        if count.get() == expected {
            pump(Duration::from_millis(100), || false);
        } else {
            wait_until(
                &format!("chord {mods}+{key}: count {}", count.get()),
                || Ok(count.get() == expected),
            )?;
        }
        check(
            count.get() == expected,
            &format!("chord {mods}+{key}: count {}", count.get()),
        )?;
        check(reveals.get() == 0, "panel chord reached the reveal handler")?;
    }
    let status = std::process::Command::new("python3")
        .arg("-I")
        .arg(&script)
        .args(["chord", "ctrl,shift", "s"])
        .status()
        .map_err(|e| e.to_string())?;
    check(status.success(), "xtest_input.py")?;
    wait_until("reveal chord", || Ok(reveals.get() == 1))?;
    check(count.get() == 2, "reveal chord reached the panel handler")
}

/// `WryChrome::focus` makes the interface view the window's focus widget.
fn chrome_focus_takes_the_keyboard(ui: &Ui, view: &webkit2gtk::WebView) -> Result<(), String> {
    gtk::prelude::GtkWindowExt::set_focus(ui.window.gtk_window(), None::<&gtk::Widget>);
    check(
        !gtk::prelude::WidgetExt::is_focus(view),
        "focus not cleared before the call",
    )?;
    ui.chrome.focus().map_err(|e| e.to_string())?;
    wait_until("interface view not focused", || {
        Ok(gtk::prelude::WidgetExt::is_focus(view))
    })
}

/// Dispatches a cancelable `Escape` keydown on `selector` and waits for exactly `expected`.
fn escape_on(
    ui: &Ui,
    selector: &str,
    init: &str,
    expected: &[Result<UiCommand, UiMessageError>],
    what: &str,
) -> Result<(), String> {
    ui.received.borrow_mut().clear();
    eval_ok(
        ui,
        &format!(
            "document.querySelector({selector:?}).dispatchEvent(new KeyboardEvent('keydown', {{key: 'Escape', {init} bubbles: true, cancelable: true}})); 1"
        ),
    )?;
    expect_sent(ui, expected, what)
}

/// Holds a real Escape: the X server auto-repeats it, so the page sees one press and repeats.
/// Needs the caller's `window.probe` (counts `window.firsts` and `window.repeats`).
fn hold_escape(ui: &Ui) -> Result<(), String> {
    ui.chrome.focus().map_err(|e| e.to_string())?;
    // Hypothesis (#1185, not verified): a press sent before the document has the focus is lost.
    wait_focus(ui, true)?;
    ui.received.borrow_mut().clear();
    eval_ok(ui, "window.firsts = 0; window.repeats = 0; 1")?;
    xtest(&["hold-escape"])?;
    // The press itself (repeat == false) must have reached the document, not only its repeats.
    wait_js(
        ui,
        "String(window.firsts >= 1)",
        "\"true\"",
        "the first, non-repeated Escape keydown was lost",
    )
}

/// Dispatches a plain cancelable `Escape` keydown on `selector`; closing a panel posts its own message.
fn dispatch_escape(ui: &Ui, selector: &str) -> Result<(), String> {
    ui.received.borrow_mut().clear();
    eval_ok(
        ui,
        &format!(
            "document.querySelector({selector:?}).dispatchEvent(new KeyboardEvent('keydown', {{key: 'Escape', bubbles: true, cancelable: true}})); 1"
        ),
    )
}

/// Escape closed `panel` (hidden) and did not conceal.
fn escape_closed_panel(ui: &Ui, panel: &str, what: &str) -> Result<(), String> {
    wait_js(
        ui,
        &format!("String(document.getElementById('{panel}').hidden)"),
        "\"true\"",
        what,
    )?;
    pump(Duration::from_millis(300), || false);
    check(
        !ui.received.borrow().contains(&Ok(UiCommand::Conceal)),
        &format!("{what}: concealed"),
    )
}

/// A late keys render must not take focus from the address bar.
fn late_keys_render_keeps_focus(ui: &Ui) -> Result<(), String> {
    eval_ok(
        ui,
        "document.getElementById('keys-open').onclick(); document.getElementById('address').focus(); window.vigie.renderKeys({opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'not_configured'}]}); 1",
    )?;
    wait_js(
        ui,
        "document.activeElement.id",
        "\"address\"",
        "a late keys render stole focus from the address bar",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').onclick(); 1")
}

/// Reopening keys while a save is in flight must not hand focus to a row of the previous opening.
fn reopen_keys_drops_stale_row_focus(ui: &Ui) -> Result<(), String> {
    let one_row = "{opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'not_configured'}]}";
    eval_ok(
        ui,
        &format!(
            "document.getElementById('keys-open').onclick(); window.vigie.renderKeys({one_row}); document.querySelector('#keys-rows .save').focus(); document.querySelector('#keys-rows .save').click(); document.getElementById('keys-open').onclick(); window.vigie.renderKeys({one_row}); 1"
        ),
    )?;
    wait_js(
        ui,
        "document.activeElement.id",
        "\"keys-close\"",
        "a stale save focus jumped to a row after reopening",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').onclick(); 1")
}

/// After Save the panel disables the focused button: focus must stay in the panel, so a real Escape closes it.
fn escape_after_save(ui: &Ui) -> Result<(), String> {
    eval_ok(
        ui,
        "document.getElementById('keys-open').onclick(); window.vigie.renderKeys({opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'not_configured'}]}); 1",
    )?;
    eval_ok(
        ui,
        "{ const f = document.querySelector('#keys-rows input'); f.value = 'sk-test'; document.querySelector('#keys-rows .save').focus(); document.querySelector('#keys-rows .save').click(); } 1",
    )?;
    ui.chrome.focus().map_err(|e| e.to_string())?;
    ui.received.borrow_mut().clear();
    xtest(&["escape"])?;
    escape_closed_panel(ui, "keys", "Escape after Save did not close the keys panel")?;
    wait_js(
        ui,
        "document.activeElement.id",
        "\"keys-open\"",
        "focus did not return to the keys opener",
    )?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Panels consume Escape, a draft does not, and a real held Escape conceals once.
fn escape_in_panels_and_held(ui: &Ui) -> Result<(), String> {
    // Escape closes an open appearance or keys panel, focuses its opener, and does not conceal.
    for (open, panel, opener) in [
        ("appearance-open", "appearance", "appearance-open"),
        ("keys-open", "keys", "keys-open"),
    ] {
        eval_ok(
            ui,
            &format!("document.getElementById('{open}').onclick(); 1"),
        )?;
        ui.received.borrow_mut().clear();
        let focus = format!("document.querySelector('#{panel} button').focus(); 1");
        eval_ok(ui, &focus)?;
        eval_ok(
            ui,
            "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true})); 1",
        )?;
        escape_closed_panel(ui, panel, "Escape did not close the panel")?;
        wait_js(
            ui,
            "document.activeElement.id",
            &format!("\"{opener}\""),
            "focus did not return to the opener",
        )?;
        ui.received.borrow_mut().clear();
    }
    late_keys_render_keeps_focus(ui)?;
    reopen_keys_drops_stale_row_focus(ui)?;
    escape_after_save(ui)?;
    // A draft in the AI prompt does not consume Escape and survives it.
    render_ai_panel(ui, true, false)?;
    eval_ok(
        ui,
        "{ const p = document.getElementById('ai-prompt'); p.value = 'draft'; p.focus(); } 1",
    )?;
    escape_on(
        ui,
        "#ai-prompt",
        "",
        &[Ok(UiCommand::Conceal)],
        "escape with an AI draft conceals",
    )?;
    wait_js(
        ui,
        "document.getElementById('ai-prompt').value",
        "\"draft\"",
        "the draft changed",
    )?;
    eval_ok(ui, "document.getElementById('ai-prompt').value = ''; 1")?;
    render_ai_panel(ui, false, false)?;
    // The server auto-repeats a really held Escape: the probe proves repeated keydowns reached the document.
    eval_ok(
        ui,
        "window.repeats = 0; window.probe = (e) => { if (e.key === 'Escape') { if (e.repeat) window.repeats += 1; else window.firsts += 1; } }; document.addEventListener('keydown', window.probe, true); 1",
    )?;
    // A held Escape in the open history panel closes it and does not conceal.
    eval_ok(
        ui,
        "document.getElementById('history-open').onclick(); document.getElementById('history-query').focus(); 1",
    )?;
    hold_escape(ui)?;
    wait_js(
        ui,
        "String(window.repeats > 0)",
        "\"true\"",
        "no repeated Escape keydown reached the document",
    )?;
    escape_closed_panel(
        ui,
        "history",
        "a held Escape did not close the history panel",
    )?;
    // A held Escape in the unedited address bar conceals exactly once.
    eval_ok(
        ui,
        "document.getElementById('address').value = lastAddress; 1",
    )?;
    ui.chrome.focus().map_err(|e| e.to_string())?;
    focus_field(ui)?;
    hold_escape(ui)?;
    wait_js(
        ui,
        "String(window.repeats > 0)",
        "\"true\"",
        "no repeated Escape keydown reached the document",
    )?;
    expect_sent(ui, &[Ok(UiCommand::Conceal)], "a held escape conceals once")?;
    escape_panel_cases(ui)?;
    eval_ok(
        ui,
        "document.removeEventListener('keydown', window.probe, true); 1",
    )?;
    // Later scenarios start from a quiet queue: the closed panels may still post state messages.
    pump(Duration::from_millis(300), || false);
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Story #1136: Escape closes the innermost open panel wherever the focus is, once per press.
fn escape_panel_cases(ui: &Ui) -> Result<(), String> {
    // Focus in the unedited address bar, or on the body: the panel closes, the chrome stays.
    for (open, panel, target) in [
        ("history-open", "history", "#address"),
        ("keys-open", "keys", "body"),
        ("appearance-open", "appearance", "#address"),
    ] {
        eval_ok(
            ui,
            &format!(
                "document.getElementById('address').value = lastAddress; document.getElementById('{open}').onclick(); 1"
            ),
        )?;
        dispatch_escape(ui, target)?;
        escape_closed_panel(ui, panel, "Escape outside the panel did not close it")?;
    }
    // A modified Escape leaves the panel open and does not conceal.
    eval_ok(ui, "document.getElementById('history-open').onclick(); 1")?;
    for init in [
        "shiftKey: true,",
        "ctrlKey: true,",
        "altKey: true,",
        "metaKey: true,",
        "repeat: true,",
    ] {
        escape_on(ui, "#address", init, &[], init)?;
        wait_js(
            ui,
            "String(document.getElementById('history').hidden)",
            "\"false\"",
            init,
        )?;
    }
    // A held Escape on two stacked panels closes only the innermost one.
    eval_ok(
        ui,
        "document.getElementById('appearance-open').onclick(); 1",
    )?;
    hold_escape(ui)?;
    wait_js(
        ui,
        "String(window.repeats > 0)",
        "\"true\"",
        "no repeated Escape keydown reached the document",
    )?;
    escape_closed_panel(
        ui,
        "appearance",
        "a held Escape did not close the appearance panel",
    )?;
    wait_js(
        ui,
        "String(document.getElementById('history').hidden)",
        "\"false\"",
        "a held Escape closed two panels",
    )?;
    eval_ok(ui, "document.getElementById('history-close').onclick(); 1")?;
    // Escape in the keys panel drops a half-pasted key, as Close does.
    eval_ok(
        ui,
        "document.getElementById('keys-open').onclick(); window.vigie.renderKeys({opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'not_configured'}]}); document.querySelector('#keys-rows input').value = 'sk-half'; 1",
    )?;
    dispatch_escape(ui, "#keys-close")?;
    escape_closed_panel(ui, "keys", "Escape did not close the keys panel")?;
    wait_js(
        ui,
        "String(document.getElementById('keys-rows').children.length)",
        "\"0\"",
        "Escape left the half-pasted key in the DOM",
    )?;
    // A re-render keeps the focus on the same row control.
    eval_ok(
        ui,
        "document.getElementById('keys-open').onclick(); window.vigie.renderKeys({opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'configured'}]}); document.querySelector('#keys-rows .remove').focus(); window.vigie.renderKeys({opening: keysOpening, keychain: 'available', rows: [{provider: 'openai', state: 'configured'}]}); 1",
    )?;
    wait_js(
        ui,
        "document.activeElement.className",
        "\"remove\"",
        "focus left the key row control after a re-render",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').onclick(); 1")?;
    // One stop per press while an answer streams.
    render_ai_panel(ui, true, true)?;
    eval_ok(ui, "document.getElementById('ai-prompt').focus(); 1")?;
    hold_escape(ui)?;
    wait_js(
        ui,
        "String(window.repeats > 0)",
        "\"true\"",
        "no repeated Escape keydown reached the document",
    )?;
    pump(Duration::from_millis(300), || false);
    let stops = ui
        .received
        .borrow()
        .iter()
        .filter(|m| *m == &Ok(UiCommand::Ai(AiCommand::Stop)))
        .count();
    check(stops == 1, &format!("a held Escape posted {stops} stops"))?;
    render_ai_panel(ui, false, false)?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Renders an empty AI panel, open or closed, so `#ai` really shows (the harness renders nothing back).
fn render_ai_panel(ui: &Ui, open: bool, sending: bool) -> Result<(), String> {
    let view = AiPanelView {
        open,
        selected: None,
        providers: ProviderKind::ALL.map(|p| (p, KeyState::NotConfigured)),
        turns: vec![],
        sending,
        notice: None,
    };
    ui.chrome.render_ai(&view).map_err(|e| e.to_string())
}

/// Only an `Escape` that no control consumed, and that is not part of an IME composition, posts `conceal`.
fn escape_conceals_only_when_unconsumed(ui: &Ui) -> Result<(), String> {
    escape_on(
        ui,
        "#new",
        "",
        &[Ok(UiCommand::Conceal)],
        "escape on a control conceals once",
    )?;
    // A typed, unsubmitted address keeps its Escape.
    eval_ok(
        ui,
        "{ const i = document.getElementById('address'); i.focus(); i.value = 'typed-draft'; } 1",
    )?;
    escape_on(
        ui,
        "#address",
        "",
        &[],
        "escape in an edited address does not conceal",
    )?;
    // An IME composition ends with Escape: not a command.
    for (init, what) in [
        (
            "isComposing: true,",
            "escape with isComposing does not conceal",
        ),
        ("keyCode: 229,", "escape with keyCode 229 does not conceal"),
    ] {
        escape_on(ui, "#address", init, &[], what)?;
    }
    // A modified Escape, an auto-repeated one: no `conceal`.
    for (init, what) in [
        ("shiftKey: true,", "shift+escape does not conceal"),
        ("ctrlKey: true,", "ctrl+escape does not conceal"),
        ("altKey: true,", "alt+escape does not conceal"),
        ("metaKey: true,", "meta+escape does not conceal"),
        ("repeat: true,", "a repeated escape does not conceal"),
    ] {
        escape_on(ui, "#new", init, &[], what)?;
    }
    escape_in_panels_and_held(ui)?;
    // `ai_stop` without `conceal` is covered by `ai_picker_keys` (real Escape, `no_message`).
    eval_ok(
        ui,
        "document.getElementById('address').value = lastAddress; 1",
    )?;
    Ok(())
}

/// `on_focus` reports `true` when the interface view gains the GTK focus and `false` when it loses it.
fn focus_sink_sees_in_then_out(ui: &Ui, view: &webkit2gtk::WebView) -> Result<(), String> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let _handlers = ui
        .chrome
        .on_focus(move |focused| sink.borrow_mut().push(focused));
    gtk::prelude::GtkWindowExt::set_focus(ui.window.gtk_window(), None::<&gtk::Widget>);
    pump(Duration::from_millis(300), || false);
    seen.borrow_mut().clear();
    ui.chrome.focus().map_err(|e| e.to_string())?;
    wait_until("focus-in not reported", || {
        Ok(seen.borrow().as_slice() == [true])
    })?;
    gtk::prelude::GtkWindowExt::set_focus(ui.window.gtk_window(), None::<&gtk::Widget>);
    wait_until("focus-out not reported", || {
        Ok(seen.borrow().as_slice() == [true, false])
    })?;
    check(
        !gtk::prelude::WidgetExt::is_focus(view),
        "focus not dropped",
    )
}

/// Run under openbox (`VIGIE_X11_WM=1`): the interface keeps focus when the window is deactivated.
fn run_chrome_wm(env: &X11Environment) -> Result<(), String> {
    let (mut ui, port) = open_ui(env)?;
    let (mut engine, tab, events) = page_cannot_reach_bridge(env, &mut ui, port)?;
    wait_active(&ui, true, "Vigie window never became active")?;
    abandoned_draft(&ui)?;
    click_moves_gtk_focus(&ui)?;
    deactivated_window_keeps_draft(&ui)?;
    hostile_page_stays_windowed(&mut engine, tab, &events, &ui, port, &HOSTILE)?;
    hostile_page_stays_windowed(&mut engine, tab, &events, &ui, port, &VIDEO)
}

/// One page that tries to fullscreen the window on a real click, and the title it reports after the click.
struct Hostile {
    path: &'static str,
    loaded: &'static str,
    refused: &'static str,
}

const HOSTILE: Hostile = Hostile {
    path: "/hostile-card",
    loaded: "h",
    refused: HOSTILE_REFUSED,
};

/// #1055: the video plays (`true`) yet `WebKit`'s own fullscreen is not entered (`false`).
const VIDEO: Hostile = Hostile {
    path: "/video-card",
    loaded: "v",
    refused: "vfs:false:true",
};

/// #1050: a real click on a page that calls `requestFullscreen()` must not fullscreen the toplevel,
/// resize it or move the page view, the chrome stays as it was and a click on it still works.
/// Needs a window manager. Reuses the tab of `page_cannot_reach_bridge`, so the page view is the
/// only one on the page area.
fn hostile_page_stays_windowed(
    engine: &mut WryPageEngine,
    tab: TabId,
    events: &Events,
    ui: &Ui,
    port: u16,
    card: &Hostile,
) -> Result<(), String> {
    ok(engine.load(tab, &url(port, card.path)?))?;
    let view = || {
        webviews()
            .into_iter()
            .find(|w| w.uri().is_some_and(|u| u.contains(card.path)))
            .ok_or_else(|| "hostile page view not found".to_owned())
    };
    let loaded = PageTitle::parse(card.loaded).map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(loaded.clone()))
        }),
        "hostile page loaded",
    )?;
    let size = ui.window.inner_size();
    let before = allocation(&view()?);
    let chrome_px = (100, to_i32(size.height)?.saturating_sub(10));
    let chrome_before = pixel(&ui.window, chrome_px.0, chrome_px.1)?;
    // The interface view is the one that is not the page view, wherever the page area sits.
    let chrome_view = webviews()
        .into_iter()
        .find(|w| !w.uri().is_some_and(|u| u.contains(card.path)))
        .ok_or("interface view not found")?;
    check(
        chrome_view
            .settings()
            .is_some_and(|s| !SettingsExt::enables_fullscreen(&s)),
        "the interface view allows fullscreen",
    )?;
    click_in_window(ui, 650, 300)?;
    // The page reports what it sees 300 ms after the click: the API is missing.
    let refused = PageTitle::parse(card.refused).map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(refused.clone()))
        }),
        "the click did not reach the page, the page still sees the Fullscreen API, or the video did not play",
    )?;
    let gdk_window =
        gtk::prelude::WidgetExt::window(ui.window.gtk_window()).ok_or("window not realized")?;
    check(
        !gdk_window
            .state()
            .contains(gtk::gdk::WindowState::FULLSCREEN),
        "the page fullscreened the toplevel",
    )?;
    check(ui.window.inner_size() == size, "the window changed size")?;
    check(
        allocation(&view()?) == before,
        "the page view moved or resized",
    )?;
    check(
        pixel(&ui.window, chrome_px.0, chrome_px.1)? == chrome_before,
        "chrome pixel changed under the hostile page",
    )?;
    // The page click took GTK focus from the chrome; a real click on the chrome must give it back.
    check(
        !focused_is(&ui.window, &chrome_view),
        "the page click did not move GTK focus off the interface view",
    )?;
    click_in_window(ui, 100, 24)?;
    wait_until("the chrome click did not land", || {
        Ok(focused_is(&ui.window, &chrome_view))
    })
}

const XTEST: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/engine/xtest_input.py"
);

/// Un geste `XTest` (`click X Y`, `type TEXTE`, `enter`) vers l'affichage courant.
fn xtest(args: &[&str]) -> Result<(), String> {
    let status = std::process::Command::new("python3")
        .arg("-I")
        .arg(XTEST)
        .args(args)
        .status()
        .map_err(|e| e.to_string())?;
    check(status.success(), "geste XTest")
}

/// Rend `state` (JSON) dans la vue, comme le fait `WryChrome::render` ; synchrone.
fn render_state(ui: &Ui, state: &str) -> Result<(), String> {
    chrome_js(&ui.chrome, &format!("vigie.render({state}); 1")).map(|_| ())
}

fn address_value(ui: &Ui) -> Result<String, String> {
    chrome_js(&ui.chrome, "document.getElementById('address').value")
}

fn notice_text(ui: &Ui) -> Result<String, String> {
    chrome_js(&ui.chrome, "document.getElementById('notice').textContent")
}

/// Envoie `Entrée` et laisse le temps à un éventuel message d'arriver.
fn press_enter() -> Result<(), String> {
    xtest(&["enter"])?;
    pump(Duration::from_millis(500), || false);
    Ok(())
}

/// Clic `XTest` dans le champ (en haut de la colonne, relatif à l'origine de la fenêtre).
fn focus_field(ui: &Ui) -> Result<(), String> {
    click_in_window(ui, 100, 24)?;
    wait_js(
        ui,
        "document.activeElement.id",
        "\"address\"",
        "le champ n'a pas le focus",
    )?;
    // Let the click's caret placement land before anything is typed.
    pump(Duration::from_millis(200), || false);
    Ok(())
}

/// Gives the field real GTK focus by a click (independent of earlier scenarios), then sets `text`.
fn draft(ui: &Ui, text: &str) -> Result<(), String> {
    focus_field(ui)?;
    chrome_js(
        &ui.chrome,
        &format!(
            "{{ const i = document.getElementById('address'); i.focus(); i.value = {text:?}; i.dispatchEvent(new Event('input')); }} 1"
        ),
    )
    .map(|_| ())
}

/// Frappe et Entrée par `XTest` : un seul `Go`, et rien avant Entrée.
fn address_typing(ui: &Ui) -> Result<(), String> {
    render_state(
        ui,
        r#"{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":null}"#,
    )?;
    focus_field(ui)?;
    xtest(&["type", "example.com"])?;
    pump(Duration::from_millis(300), || false);
    check(address_value(ui)? == "\"example.com\"", "texte tapé")?;
    no_message(ui, "message avant Entrée")?;
    press_enter()?;
    let expected = AddressInput::new("example.com").map_err(|e| e.to_string())?;
    check(
        ui.received.borrow().as_slice() == [Ok(UiCommand::Go(expected))],
        "un seul Go example.com",
    )?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Retire le focus du champ d'adresse.
fn blur_field(ui: &Ui) -> Result<(), String> {
    chrome_js(&ui.chrome, "document.getElementById('address').blur(); 1").map(|_| ())
}

/// Après un envoi : sans notice le brouillon redevient propre (focus gardé), avec une notice il
/// est gardé tant que le champ a le focus. Chaque cas échoue si la règle `sent` de `chrome.html`
/// saute. (c): re-submitting the address already shown redraws nothing, and a draft typed
/// afterwards survives a later render. (d): a resubmitted refused text abandoned by a blur is
/// dropped. (e): editing the field back to the submitted text still lets the answer through.
fn address_after_send(ui: &Ui) -> Result<(), String> {
    let state = |notice: &str| {
        format!(
            r#"{{"tabs":[],"address":"https://a.test/","focused":true,"truncated":false,"notice":{notice}}}"#
        )
    };
    // (a) envoi, le champ garde le focus, rendu sans notice : adresse affichée.
    render_state(ui, &state("null"))?;
    focus_field(ui)?;
    xtest(&["type", "x"])?;
    press_enter()?;
    ui.received.borrow_mut().clear();
    render_state(ui, &state("null"))?;
    check(
        address_value(ui)? == "\"https://a.test/\"",
        "après envoi sans notice, brouillon remplacé malgré le focus",
    )?;
    // (b) envoi, focus perdu, rendu avec notice : brouillon gardé.
    render_state(ui, &state("null"))?;
    focus_field(ui)?;
    xtest(&["type", "x"])?;
    press_enter()?;
    check(
        matches!(ui.received.borrow().as_slice(), [Ok(UiCommand::Go(_))]),
        "a Go was sent before the answer render",
    )?;
    ui.received.borrow_mut().clear();
    render_state(ui, &state("\"no_search_engine\""))?;
    check(
        address_value(ui)? != "\"https://a.test/\"",
        "après envoi avec notice, brouillon perdu",
    )?;
    // Leaving the field drops the refused draft at the next render (#279, #313).
    blur_field(ui)?;
    render_state(ui, &state("\"no_search_engine\""))?;
    check(
        address_value(ui)? == "\"https://a.test/\"",
        "refused draft kept after blur",
    )?;
    // (d) resubmitting the same refused text redraws nothing: `sent` must not outlive the blur.
    render_state(ui, &state("null"))?;
    focus_field(ui)?;
    xtest(&["type", "x"])?;
    press_enter()?;
    render_state(ui, &state("\"no_search_engine\""))?;
    press_enter()?;
    ui.received.borrow_mut().clear();
    blur_field(ui)?;
    render_state(ui, &state("\"no_search_engine\""))?;
    check(
        address_value(ui)? == "\"https://a.test/\"",
        "abandoned resubmitted draft kept",
    )?;
    // (e) type a character and delete it after a submit: the answer shows the new address.
    render_state(ui, &state("null"))?;
    focus_field(ui)?;
    xtest(&["type", "x"])?;
    press_enter()?;
    ui.received.borrow_mut().clear();
    chrome_js(
        &ui.chrome,
        "{ const i = document.getElementById('address'); const t = i.value; \
         i.value = t + 'y'; i.dispatchEvent(new Event('input')); \
         i.value = t; i.dispatchEvent(new Event('input')); } 1",
    )?;
    render_state(ui, &state("null"))?;
    check(
        address_value(ui)? == "\"https://a.test/\"",
        "submitted text restored by editing hides the new address",
    )?;
    // (c) the address already shown is submitted (nothing redraws), then the user types:
    // a later render with no notice (a title change) keeps the new draft.
    render_state(ui, &state("null"))?;
    focus_field(ui)?;
    press_enter()?;
    check(
        matches!(ui.received.borrow().as_slice(), [Ok(UiCommand::Go(_))]),
        "(c) no Go sent",
    )?;
    ui.received.borrow_mut().clear();
    xtest(&["type", "xyz"])?;
    pump(Duration::from_millis(300), || false);
    render_state(ui, &state("null"))?;
    check(
        address_value(ui)?.contains("xyz"),
        "draft typed after a submit overwritten by a render",
    )?;
    Ok(())
}

/// Brouillon, adresse tronquée, notice, texte hostile et codes de notice.
fn address_rendering(ui: &Ui) -> Result<(), String> {
    let at = |address: &str, extra: &str| {
        format!(
            r#"{{"tabs":[],"address":{address},"focused":true,"truncated":false,"notice":null{extra}}}"#
        )
    };
    // Brouillon : gardé avec le focus, remplacé sans focus.
    render_state(ui, &at("null", ""))?;
    draft(ui, "brouillon")?;
    render_state(ui, &at("\"https://a.test/\"", ""))?;
    check(
        address_value(ui)? == "\"brouillon\"",
        "brouillon gardé avec le focus",
    )?;
    blur_field(ui)?;
    render_state(ui, &at("\"https://a.test/\"", ""))?;
    check(
        address_value(ui)? == "\"https://a.test/\"",
        "adresse affichée sans focus",
    )?;
    // Tabs render while typing (same active tab): focus and value untouched.
    render_state(
        ui,
        r#"{"tabs":[{"id":"1","label":"t","active":true,"lost":false}],"address":"https://a.test/","focused":true,"truncated":false,"notice":null}"#,
    )?;
    draft(ui, "abc")?;
    render_state(
        ui,
        r#"{"tabs":[{"id":"1","label":"t","active":true,"lost":false}],"address":"https://a.test/","focused":true,"truncated":false,"notice":null}"#,
    )?;
    check(
        chrome_js(&ui.chrome, "document.activeElement.id")? == "\"address\"",
        "focus gardé",
    )?;
    check(address_value(ui)? == "\"abc\"", "valeur gardée")?;
    // Adresse tronquée : Entrée muet tant que le champ n'est pas modifié.
    blur_field(ui)?;
    render_state(
        ui,
        r#"{"tabs":[],"address":"https://a.test/long","focused":true,"truncated":true,"notice":null}"#,
    )?;
    focus_field(ui)?;
    press_enter()?;
    check(
        ui.received.borrow().is_empty(),
        "Go envoyé pour une adresse tronquée",
    )?;
    xtest(&["type", "x"])?;
    press_enter()?;
    check(
        ui.received.borrow().len() == 1,
        "pas de Go après modification",
    )?;
    ui.received.borrow_mut().clear();
    // Notice après envoi : brouillon gardé et phrase affichée.
    render_state(
        ui,
        r#"{"tabs":[],"address":"https://a.test/","focused":true,"truncated":false,"notice":"no_search_engine"}"#,
    )?;
    check(
        {
            let v = address_value(ui)?;
            v.contains('x') && v != "\"https://a.test/\""
        },
        "brouillon gardé avec la notice",
    )?;
    check(
        notice_text(ui)?.contains("[search] template"),
        "phrase de notice",
    )?;
    check(
        notice_text(ui)?.contains("~/.config/vigie/config.toml"),
        "fichier de config",
    )?;
    Ok(())
}

/// Texte hostile en adresse, les cinq codes, `null` et code inconnu.
fn address_notices(ui: &Ui) -> Result<(), String> {
    blur_field(ui)?;
    render_state(
        ui,
        r#"{"tabs":[],"address":"<img src=x onerror=alert(1)>","focused":true,"truncated":false,"notice":null}"#,
    )?;
    check(dom_count(ui, "img")? == "0", "élément img créé")?;
    check(
        address_value(ui)? == "\"<img src=x onerror=alert(1)>\"",
        "texte brut dans le champ",
    )?;
    for code in [
        "empty",
        "forbidden_scheme",
        "malformed",
        "no_search_engine",
        "input_too_long",
    ] {
        render_state(
            ui,
            &format!(
                r#"{{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":"{code}"}}"#
            ),
        )?;
        check(notice_text(ui)? != "\"\"", code)?;
    }
    for notice in ["null", "\"constructor\"", "\"<b>x</b>\""] {
        render_state(
            ui,
            &format!(
                r#"{{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":{notice}}}"#
            ),
        )?;
        check(notice_text(ui)? == "\"\"", notice)?;
    }
    Ok(())
}

/// Sets the field to `value` (focused, as after a paste) and presses Enter.
fn paste_and_enter(ui: &Ui, value: &str) -> Result<(), String> {
    render_state(
        ui,
        r#"{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":null}"#,
    )?;
    chrome_js(
        &ui.chrome,
        &format!(
            "{{ const i = document.getElementById('address'); i.focus(); i.value = {value}; }} 1"
        ),
    )?;
    focus_field(ui)?;
    ui.received.borrow_mut().clear();
    press_enter()
}

/// Draft limits (#145): `maxlength` is `MAX_LEN + 2`, a lone surrogate never reaches the core.
fn address_limits(ui: &Ui) -> Result<(), String> {
    check(
        chrome_js(&ui.chrome, "document.getElementById('address').maxLength")? == "8194",
        "maxlength 8194",
    )?;
    check(
        chrome_js(&ui.chrome, "typeof ''.toWellFormed")? == "\"function\"",
        "toWellFormed available",
    )?;
    // Typing past the limit: the field stops at 8,194 characters, the core refuses, draft kept.
    render_state(
        ui,
        r#"{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":null}"#,
    )?;
    focus_field(ui)?;
    chrome_js(
        &ui.chrome,
        "document.getElementById('address').value = 'a'.repeat(8192); 1",
    )?;
    xtest(&["type", "bc"])?;
    pump(Duration::from_millis(300), || false);
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('address').value.length",
        )? == "8194",
        "field cut to 8194",
    )?;
    ui.received.borrow_mut().clear();
    press_enter()?;
    check(
        matches!(
            ui.received.borrow().first(),
            Some(Err(UiMessageError::InputTooLong))
        ),
        "8194 characters give InputTooLong",
    )?;
    // A scripted 10,000-character value (no maxlength) is still refused, never dropped.
    paste_and_enter(ui, "'a'.repeat(10000)")?;
    check(
        matches!(
            ui.received.borrow().first(),
            Some(Err(UiMessageError::InputTooLong))
        ),
        "long value gives InputTooLong",
    )?;
    // 8,192 ASCII + emoji through the editing path (applies `maxlength`): WebKit drops the whole
    // pair, so the margin of 2 keeps more than `MAX_LEN` bytes and the core refuses with a notice.
    render_state(
        ui,
        r#"{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":null}"#,
    )?;
    chrome_js(
        &ui.chrome,
        "{ const i = document.getElementById('address'); i.value = ''; i.focus(); document.execCommand('insertText', false, 'a'.repeat(8192) + '\\u{1F600}xyz'); } 1",
    )?;
    ui.received.borrow_mut().clear();
    press_enter()?;
    check(
        matches!(
            ui.received.borrow().first(),
            Some(Err(UiMessageError::InputTooLong))
        ),
        "emoji insertText gives InputTooLong",
    )?;
    // A scripted lone surrogate (no `maxlength`) is made well-formed, still InputTooLong.
    paste_and_enter(ui, "'a'.repeat(8192) + '\\ud83d'")?;
    check(
        matches!(
            ui.received.borrow().first(),
            Some(Err(UiMessageError::InputTooLong))
        ),
        "emoji paste gives InputTooLong, not Malformed",
    )?;
    // Exactly 8,192 ASCII characters: accepted.
    paste_and_enter(ui, "'a'.repeat(8192)")?;
    check(
        matches!(ui.received.borrow().first(), Some(Ok(UiCommand::Go(_)))),
        "8192 accepted",
    )?;
    // 8,193 refused; 4,097 `é` (8,194 bytes) refused by the core.
    for value in ["'a'.repeat(8193)", "'\\u00e9'.repeat(4097)"] {
        paste_and_enter(ui, value)?;
        check(
            matches!(
                ui.received.borrow().first(),
                Some(Err(UiMessageError::InputTooLong))
            ),
            value,
        )?;
    }
    ui.received.borrow_mut().clear();
    Ok(())
}

/// A change of active tab replaces a dirty draft, whatever the focus.
fn tab_change_resets_draft(ui: &Ui) -> Result<(), String> {
    let at = |id: u32, address: &str| {
        format!(
            r#"{{"tabs":[{{"id":"{id}","label":"t","active":true,"lost":false}}],"address":{address},"focused":true,"truncated":false,"notice":null}}"#
        )
    };
    render_state(ui, &at(1, "\"https://a.test/\""))?;
    draft(ui, "brouillon")?;
    render_state(ui, &at(2, "null"))?;
    check(
        address_value(ui)? == "\"\"",
        "blank new tab empties the draft",
    )?;
    draft(ui, "again")?;
    render_state(ui, &at(2, "null"))?;
    check(
        address_value(ui)? == "\"again\"",
        "same tab keeps the draft",
    )
}

/// An identical notice does not touch the live region.
fn notice_not_rewritten(ui: &Ui) -> Result<(), String> {
    let state = r#"{"tabs":[],"address":null,"focused":true,"truncated":false,"notice":"empty"}"#;
    render_state(ui, state)?;
    chrome_js(
        &ui.chrome,
        "window.mutations = 0; window.observer = new MutationObserver((r) => { window.mutations += r.length; }); window.observer.observe(document.getElementById('notice'), { childList: true, characterData: true, subtree: true }); 1",
    )?;
    render_state(ui, state)?;
    pump(Duration::from_millis(100), || false);
    let mutations = chrome_js(&ui.chrome, "window.mutations")?;
    chrome_js(&ui.chrome, "window.observer.disconnect(); 1")?;
    check(mutations == "0", "notice rewritten")
}

/// `set_area` change la taille réelle de la vue (lue dans la page).
fn set_area_resizes(ui: &Ui) -> Result<(), String> {
    let area = PageArea::new(0, 0, 250, 400).map_err(|e| e.to_string())?;
    ui.chrome.set_area(area);
    let start = Instant::now();
    while chrome_js(&ui.chrome, "innerWidth + 'x' + innerHeight")? != "\"250x400\"" {
        check(start.elapsed() < TIMEOUT, "taille de la vue après set_area")?;
        pump(Duration::from_millis(50), || false);
    }
    Ok(())
}

/// `set_area(A)` again does not place the view; `set_area(B)` does. The view is moved out of band
/// after the first placement: only a real `ViewHost::place` can bring it back.
fn set_area_skips_unchanged(ui: &Ui) -> Result<(), String> {
    let a = PageArea::new(0, 0, 250, 400).map_err(|e| e.to_string())?;
    let b = PageArea::new(0, 0, 300, 350).map_err(|e| e.to_string())?;
    let [view] = webviews().try_into().map_err(|_| "expected one view")?;
    let layout = gtk::prelude::WidgetExt::parent(&view)
        .and_then(|p| p.downcast::<gtk::Layout>().ok())
        .ok_or("view is not in a gtk::Layout")?;
    ui.chrome.set_area(a);
    check(
        pump(TIMEOUT, || allocation(&view) == (0, 0, 250, 400)),
        &format!("placed at A: {:?}", allocation(&view)),
    )?;
    gtk::prelude::LayoutExt::move_(&layout, &view, 40, 30);
    check(
        pump(TIMEOUT, || allocation(&view).0 == 40),
        "out-of-band move not applied",
    )?;
    ui.chrome.set_area(a);
    pump(Duration::from_millis(300), || false);
    check(
        allocation(&view) == (40, 30, 250, 400),
        &format!("same area placed again: {:?}", allocation(&view)),
    )?;
    ui.chrome.set_area(b);
    check(
        pump(TIMEOUT, || allocation(&view) == (0, 0, 300, 350)),
        &format!("new area not placed: {:?}", allocation(&view)),
    )?;
    check(ui.chrome.area() == Some(b), "area() after set_area")
}

/// Waits until the interface sent exactly `expected`, then clears the sink.
/// The fixed 300 ms pump is deliberate: it proves no extra command follows, which no condition can.
fn expect_sent(
    ui: &Ui,
    expected: &[Result<UiCommand, UiMessageError>],
    what: &str,
) -> Result<(), String> {
    expect_sent_quiet(ui, expected, Duration::from_millis(300), what)
}

/// `expect_sent` with an explicit quiet window after the last expected message.
fn expect_sent_quiet(
    ui: &Ui,
    expected: &[Result<UiCommand, UiMessageError>],
    quiet: Duration,
    what: &str,
) -> Result<(), String> {
    check(
        pump(TIMEOUT, || ui.received.borrow().len() >= expected.len()),
        &format!("{what}: {:?}", ui.received.borrow()),
    )?;
    pump(quiet, || false);
    check(
        ui.received.borrow().as_slice() == expected,
        &format!("{what}: {:?}", ui.received.borrow()),
    )?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Consumes the document's single `InterfaceShown` (sent once its first tab list is laid out) and
/// proves nothing else follows within `quiet`. Call it right after the first render with tabs and
/// after each recovery reload: the other helpers stay generic.
fn consume_interface_shown(ui: &Ui, quiet: Duration, what: &str) -> Result<(), String> {
    expect_sent_quiet(ui, &[Ok(UiCommand::InterfaceShown)], quiet, what)
}

fn eval_ok(ui: &Ui, js: &str) -> Result<(), String> {
    chrome_js(&ui.chrome, js).map(|_| ())
}

/// The "too long" notice must not outlive the query that caused it.
fn history_long_query(ui: &Ui) -> Result<(), String> {
    let status = "document.getElementById('history-status').textContent";
    eval_ok(
        ui,
        "vigie.renderHistory({open:true,status:'unavailable',reason:'corrupt',rows:[]}); 1",
    )?;
    eval_ok(
        ui,
        "var q = document.getElementById('history-query'); q.value = 'a' + 'é'.repeat(300); \
         q.dispatchEvent(new Event('input')); 1",
    )?;
    pump(Duration::from_millis(400), || false);
    check(
        chrome_js(&ui.chrome, status)? == "\"Recherche trop longue.\"",
        "too long notice",
    )?;
    check(ui.received.borrow().is_empty(), "oversized query sent")?;
    eval_ok(
        ui,
        "var q = document.getElementById('history-query'); q.value = 'a'; \
         q.dispatchEvent(new Event('input')); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistorySearch(
            HistoryQuery::new("a").map_err(|e| e.to_string())?,
        ))],
        "history_search a",
    )?;
    check(
        chrome_js(&ui.chrome, status)? == "\"Historique indisponible : fichier endommagé\"",
        "status restored",
    )
}

/// An enabled panel without rows says why: no history, or no match for the query.
fn history_empty_states(ui: &Ui) -> Result<(), String> {
    let status = "document.getElementById('history-status').textContent";
    // The text follows the view's `searched` flag, not the field: the shell may skip a render.
    for (searched, text) in [(false, "Aucun historique."), (true, "Aucun résultat.")] {
        eval_ok(
            ui,
            &format!(
                "document.getElementById('history-query').value = 'unrelated'; \
                 vigie.renderHistory({{open:true,status:'enabled',reason:null,rows:[],searched:{searched}}}); 1"
            ),
        )?;
        check(chrome_js(&ui.chrome, status)? == format!("{text:?}"), text)?;
        check(dom_count(ui, "#history-rows li")? == "0", "list not empty")?;
    }
    eval_ok(ui, "document.getElementById('history-query').value = ''; 1")
}

/// Two-step clear confirmation, then the status messages.
fn history_clear_and_statuses(ui: &Ui) -> Result<(), String> {
    // Clear: one click times out silently, two clicks send one message.
    eval_ok(ui, "document.getElementById('history-clear').click(); 1")?;
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('history-clear').textContent",
        )? == "\"Confirmer l'effacement\"",
        "confirmation asked",
    )?;
    wait_js(
        ui,
        "document.getElementById('history-clear').textContent",
        "\"Tout effacer\"",
        "button back to initial state",
    )?;
    check(
        ui.received.borrow().is_empty(),
        "history_clear sent without confirmation",
    )?;
    eval_ok(
        ui,
        "document.getElementById('history-clear').click(); document.getElementById('history-clear').click(); 1",
    )?;
    expect_sent(ui, &[Ok(UiCommand::HistoryClear)], "single history_clear")?;
    // Statuses: message shown, list empty even when the view still carries entries.
    for (state, text) in [
        (
            "{open:true,status:'disabled',reason:null,rows:[{id:'9',url:'https://old.example/',label:'old'}]}",
            "Historique désactivé",
        ),
        (
            "{open:true,status:'unavailable',reason:'corrupt',rows:[{id:'9',url:'https://old.example/',label:'old'}]}",
            "Historique indisponible : fichier endommagé",
        ),
        (
            "{open:true,status:'unavailable',reason:'busy',rows:[{id:'9',url:'https://old.example/',label:'old'}]}",
            "Historique indisponible : base occupée par une autre instance",
        ),
        (
            "{open:true,status:'unavailable',reason:'<i>x</i>',rows:[{id:'9',url:'https://old.example/',label:'old'}]}",
            "Historique indisponible",
        ),
    ] {
        eval_ok(ui, &format!("vigie.renderHistory({state}); 1"))?;
        check(
            chrome_js(
                &ui.chrome,
                "document.getElementById('history-status').textContent",
            )? == format!("{text:?}"),
            text,
        )?;
        check(dom_count(ui, "#history-rows li")? == "0", "list not empty")?;
    }
    Ok(())
}

/// Panel `recovery` value, its note, and whether the button shows.
const RECOVERY_NOTES: [(&str, &str, bool); 6] = [
    (
        "{failed:'set_aside'}",
        "Impossible de mettre l'ancien historique de côté ; rien n'a été modifié.",
        true,
    ),
    (
        "{failed:'names_exhausted'}",
        "Trop d'anciens historiques mis de côté : déplacez-en puis réessayez.",
        true,
    ),
    (
        "{failed:'reopen',reason:'<b>disque plein</b>'}",
        "Ancien historique mis de côté ; nouvel historique indisponible : <b>disque plein</b>",
        false,
    ),
    (
        "{failed:'reopen_new',reason:'<b>disque plein</b>'}",
        "Nouvel historique indisponible : <b>disque plein</b>",
        true,
    ),
    ("'recovered_new'", "Nouvel historique créé.", false),
    (
        "'recovered'",
        "Nouvel historique créé ; l'ancien fichier est conservé à côté (il contient encore vos anciennes adresses : supprimez-le vous-même si vous n'en avez plus besoin).",
        false,
    ),
];

/// Recovery button: two-step confirmation, one message, reset on render, and the per-state texts.
fn history_recovery_panel(ui: &Ui) -> Result<(), String> {
    let render = |recovery: &str, button: bool| {
        eval_ok(
            ui,
            &format!(
                "vigie.renderHistory({{open:true,status:'unavailable',reason:'corrupt',rows:[],recovery:{recovery},recovery_button:{button}}}); 1"
            ),
        )
    };
    let text = |id: &str| {
        chrome_js(
            &ui.chrome,
            &format!("document.getElementById('{id}').textContent"),
        )
    };
    let button = "document.getElementById('history-recover')";
    let hidden = || chrome_js(&ui.chrome, &format!("String({button}.hidden)"));
    ui.received.borrow_mut().clear();
    render("'hidden'", false)?;
    check(
        hidden()? == "\"true\"",
        "recovery button shown while hidden",
    )?;
    render("'offered'", true)?;
    check(
        hidden()? == "\"false\"",
        "recovery button missing when offered",
    )?;
    eval_ok(ui, &format!("{button}.click(); 1"))?;
    check(
        ui.received.borrow().is_empty(),
        "recover sent on first click",
    )?;
    check(
        text("history-recover")? == "\"Confirmer : mettre l'ancien fichier de côté\"",
        "confirmation label",
    )?;
    // A new render resets a pending confirmation.
    render("'offered'", true)?;
    check(
        text("history-recover")? == "\"Repartir d'un historique vide\"",
        "reset by render",
    )?;
    // Without an old file, the confirmation does not claim to set one aside.
    render("{failed:'reopen_new',reason:'x'}", true)?;
    eval_ok(ui, &format!("{button}.click(); 1"))?;
    check(
        text("history-recover")? == "\"Confirmer : ouvrir un nouvel historique\"",
        "reopen_new confirmation label",
    )?;
    // The second click on the reopen_new button still posts the command.
    ui.received.borrow_mut().clear();
    eval_ok(ui, &format!("{button}.click(); 1"))?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRecover)],
        "history_recover from reopen_new",
    )?;
    render("{failed:'reopen_new',reason:'x'}", true)?;
    eval_ok(ui, &format!("{button}.click(); 1"))?;
    render("'offered'", true)?;
    eval_ok(ui, &format!("{button}.click(); 1"))?;
    check(
        text("history-recover")? == "\"Confirmer : mettre l'ancien fichier de côté\"",
        "label back to the default after reopen_new",
    )?;
    render("'offered'", true)?;
    // The third click does not post again.
    eval_ok(
        ui,
        &format!("{button}.click(); {button}.click(); {button}.click(); 1"),
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRecover)],
        "single history_recover",
    )?;
    render("'offered'", true)?;
    eval_ok(ui, &format!("{button}.click(); {button}.click(); 1"))?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRecover)],
        "history_recover again after a render",
    )?;
    for (recovery, note, shown) in RECOVERY_NOTES {
        render(recovery, shown)?;
        check(text("history-recovery-note")? == format!("{note:?}"), note)?;
        check(hidden()? == format!("\"{}\"", !shown), "button visibility")?;
        check(
            dom_count(ui, "#history-recovery-note b")? == "0",
            "element built from a reason",
        )?;
    }
    history_recovery_resets(ui)?;
    ui.received.borrow_mut().clear();
    render("'hidden'", false)?;
    check(text("history-recovery-note")? == "\"\"", "note not cleared")
}

/// The "sent" latch ends on a timer, and any other panel action drops a pending confirmation.
fn history_recovery_resets(ui: &Ui) -> Result<(), String> {
    let render = |recovery: &str, button: bool| {
        eval_ok(
            ui,
            &format!(
                "vigie.renderHistory({{open:true,status:'unavailable',reason:'corrupt',rows:[],recovery:{recovery},recovery_button:{button}}}); 1"
            ),
        )
    };
    let text = |id: &str| {
        chrome_js(
            &ui.chrome,
            &format!("document.getElementById('{id}').textContent"),
        )
    };
    let button = "document.getElementById('history-recover')";
    // The label returns to the default after the other failures too.
    for failed in ["{failed:'set_aside'}", "{failed:'names_exhausted'}"] {
        render("{failed:'reopen_new',reason:'x'}", true)?;
        eval_ok(ui, &format!("{button}.click(); 1"))?;
        render(failed, true)?;
        eval_ok(ui, &format!("{button}.click(); 1"))?;
        check(
            text("history-recover")? == "\"Confirmer : mettre l'ancien fichier de côté\"",
            "label back to the default after set_aside / names_exhausted",
        )?;
    }
    // "sent" must not outlive a repeated failure that the shell does not re-render.
    render("{failed:'set_aside'}", true)?;
    eval_ok(ui, &format!("{button}.click(); {button}.click(); 1"))?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRecover)],
        "recover before failure",
    )?;
    pump(Duration::from_millis(2500), || false);
    check(
        text("history-recover")? == "\"Repartir d'un historique vide\"",
        "label back without a render",
    )?;
    eval_ok(ui, &format!("{button}.click(); {button}.click(); 1"))?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRecover)],
        "recover again without a render",
    )?;
    // Every other panel action drops a pending confirmation.
    for action in [
        "document.getElementById('history-close').click()",
        "document.getElementById('history-clear').click()",
        "entryCommand('history_remove', '1')",
        "var q = document.getElementById('history-query'); q.value = 'a'; q.dispatchEvent(new Event('input'))",
    ] {
        render("'offered'", true)?;
        eval_ok(ui, &format!("{button}.click(); 1"))?;
        ui.received.borrow_mut().clear();
        eval_ok(ui, &format!("{action}; 1"))?;
        pump(Duration::from_millis(400), || false);
        check(
            text("history-recover")? == "\"Repartir d'un historique vide\"",
            action,
        )?;
        check(
            !ui.received
                .borrow()
                .contains(&Ok(UiCommand::HistoryRecover)),
            "recover sent by another action",
        )?;
    }
    Ok(())
}

/// Ids above 2^53 reach the core exactly, for a history entry and for a tab.
fn ids_above_2_53(ui: &Ui) -> Result<(), String> {
    eval_ok(
        ui,
        "vigie.renderHistory({open:true,status:'enabled',reason:null,rows:[\
         {id:'9007199254740993',url:'https://a.example/',label:'big'}]}); \
         document.querySelector('#history-rows button.remove').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRemove(HistoryEntryId::from_raw(
            9_007_199_254_740_993,
        )))],
        "history_remove above 2^53",
    )?;
    // Same for a tab command, rendered from Rust so `encode_render` is covered too.
    let big = TabId::from_raw(9_007_199_254_740_993);
    ui.chrome
        .render(
            &[TabRow {
                id: big,
                label: TabLabel::from_raw("t"),
                active: false,
                renderer_lost: false,
            }],
            &no_address(),
        )
        .map_err(|e| e.to_string())?;
    wait_js(
        ui,
        "document.querySelectorAll('#tabs button.close').length",
        "1",
        "big tab not rendered",
    )?;
    eval_ok(
        ui,
        "document.querySelector('#tabs button.close').click(); 1",
    )?;
    expect_sent(ui, &[Ok(UiCommand::Close(big))], "close above 2^53")?;
    // Leave the tab list as the other scenarios expect it (the strip is empty here).
    ui.chrome
        .render(&[], &no_address())
        .map_err(|e| e.to_string())
}

fn history_panel(ui: &Ui) -> Result<(), String> {
    ui.received.borrow_mut().clear();
    eval_ok(ui, "document.getElementById('history-open').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistorySearch(
            HistoryQuery::new("").map_err(|e| e.to_string())?,
        ))],
        "empty history_search on open",
    )?;
    check(
        chrome_js(&ui.chrome, "String(document.getElementById('tabs').hidden)")? == "\"true\"",
        "tab list hidden",
    )?;
    let hostile = "{open:true,status:'enabled',reason:null,rows:[\
        {id:'7',url:'https://xn--bcher-kva.example/',label:'<img src=x onerror=alert(1)>'},\
        {id:'8',url:'https://a.example/',label:'\\u202e<b>x</b>'}]}";
    eval_ok(ui, &format!("vigie.renderHistory({hostile}); 1"))?;
    check(dom_count(ui, "img,b")? == "0", "element built from a label")?;
    check(dom_count(ui, "#history-rows li")? == "2", "two rows")?;
    check(
        chrome_js(
            &ui.chrome,
            "document.querySelector('#history-rows button.entry').textContent",
        )? == "\"<img src=x onerror=alert(1)>https://xn--bcher-kva.example/\"",
        "literal text and punycode host",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#history-rows button.entry')[1].firstChild.childNodes.length)",
        )? == "\"1\"",
        "label is a single text node",
    )?;
    // A pending debounced search must not follow an entry command.
    eval_ok(
        ui,
        "document.getElementById('history-query').value = 'x'; \
         document.getElementById('history-query').dispatchEvent(new Event('input')); \
         document.querySelector('#history-rows button.entry').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryOpen(HistoryEntryId::from_raw(7)))],
        "history_open 7 alone",
    )?;
    // An id above 2^53 must reach the core exactly (#100, #525).
    eval_ok(
        ui,
        "vigie.renderHistory({open:true,status:'enabled',reason:null,rows:[\
         {id:'9007199254740993',url:'https://a.example/',label:'big'}]}); \
         document.querySelector('#history-rows button.entry').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryOpen(HistoryEntryId::from_raw(
            9_007_199_254_740_993,
        )))],
        "history_open above 2^53",
    )?;
    ids_above_2_53(ui)?;
    // The entry buttons ignore clicks until the next render.
    eval_ok(ui, &format!("vigie.renderHistory({hostile}); 1"))?;
    // A removal keeps the pending search: the field and the list must agree afterwards.
    eval_ok(
        ui,
        "document.getElementById('history-query').dispatchEvent(new Event('input')); \
         document.querySelector('#history-rows button.remove').click(); 1",
    )?;
    expect_sent(
        ui,
        &[
            Ok(UiCommand::HistoryRemove(HistoryEntryId::from_raw(7))),
            Ok(UiCommand::HistorySearch(
                HistoryQuery::new("x").map_err(|e| e.to_string())?,
            )),
        ],
        "history_remove 7 then the pending search",
    )?;
    history_entry_guards(ui)?;
    history_gesture_guards(ui)?;
    history_long_query(ui)?;
    history_clear_and_statuses(ui)?;
    history_empty_states(ui)?;
    history_recovery_panel(ui)?;
    eval_ok(ui, "document.getElementById('history-close').click(); 1")?;
    expect_sent(ui, &[Ok(UiCommand::HistoryClose)], "history_close")?;
    check(
        chrome_js(&ui.chrome, "String(document.getElementById('tabs').hidden)")? == "\"false\"",
        "tab list back",
    )?;
    tab_row_focus(ui)?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.getElementById('history').hidden)",
        )? == "\"true\"",
        "panel hidden",
    )
}

/// `renderHistory` script for `n` rows (ids 1..=n).
fn history_rows(n: u32) -> String {
    let items: Vec<String> = (1..=n)
        .map(|i| format!("{{id:'{i}',url:'https://a.example/{i}',label:'r{i}'}}"))
        .collect();
    format!(
        "vigie.renderHistory({{open:true,status:'enabled',reason:null,rows:[{}]}}); 1",
        items.join(",")
    )
}

/// Mouse double click, held key, failed open, IME Escape (issue #451).
fn history_gesture_guards(ui: &Ui) -> Result<(), String> {
    let rows = history_rows;
    // Issue #451: a real double click (detail 2) after the render must not hit the next row.
    eval_ok(ui, &rows(3))?;
    eval_ok(
        ui,
        "var b = document.querySelector('#history-rows button.remove'); b.dispatchEvent(new MouseEvent('click', {detail: 1, bubbles: true})); vigie.renderHistory({open:true,status:'enabled',reason:null,rows:[{id:'2',url:'https://a.example/2',label:'r2'},{id:'3',url:'https://a.example/3',label:'r3'}]}); document.querySelector('#history-rows button.remove').dispatchEvent(new MouseEvent('click', {detail: 2, bubbles: true})); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRemove(HistoryEntryId::from_raw(1)))],
        "one history_remove after a mouse double click",
    )?;
    // A held key repeats keydown: none of them may activate the button.
    eval_ok(ui, &rows(3))?;
    eval_ok(
        ui,
        "var b = document.querySelector('#history-rows button.remove'); b.focus(); window.heldPrevented = []; for (var i = 0; i < 3; i++) { var e = new KeyboardEvent('keydown', {key: 'Enter', repeat: true, bubbles: true, cancelable: true}); b.dispatchEvent(e); window.heldPrevented.push(e.defaultPrevented); } 1",
    )?;
    check(
        chrome_js(&ui.chrome, "String(window.heldPrevented)")? == "\"true,true,true\"",
        "repeated keydown suppressed",
    )?;
    // Held navigation keys keep their default (focus move, scroll).
    let nav = "var e = new KeyboardEvent('keydown', {key: 'Tab', repeat: true, bubbles: true, cancelable: true}); document.querySelector('#history-rows button.remove').dispatchEvent(e); String(e.defaultPrevented)";
    check(
        chrome_js(&ui.chrome, nav)? == "\"false\"",
        "repeated Tab keydown not suppressed",
    )?;
    let fresh = "var e = new KeyboardEvent('keydown', {key: 'Enter', bubbles: true, cancelable: true}); document.querySelector('#history-rows button.remove').dispatchEvent(e); String(e.defaultPrevented)";
    check(
        chrome_js(&ui.chrome, fresh)? == "\"false\"",
        "fresh keydown not suppressed",
    )?;
    // A failed open renders nothing back: rows accept a click again after the delay.
    eval_ok(ui, &rows(3))?;
    ui.received.borrow_mut().clear();
    eval_ok(
        ui,
        "var b = document.querySelector('#history-rows button.entry'); b.click(); b.click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryOpen(HistoryEntryId::from_raw(1)))],
        "history_open before the failure",
    )?;
    pump(Duration::from_millis(2100), || false);
    eval_ok(
        ui,
        "document.querySelector('#history-rows button.entry').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryOpen(HistoryEntryId::from_raw(1)))],
        "rows answer again without a render",
    )?;
    // Escape during an IME composition keeps the panel open.
    eval_ok(ui, &rows(1))?;
    eval_ok(
        ui,
        "document.getElementById('history-query').dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', isComposing: true, bubbles: true})); 1",
    )?;
    pump(Duration::from_millis(300), || false);
    check(ui.received.borrow().is_empty(), "no command on IME Escape")?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.getElementById('history').hidden)",
        )? == "\"false\"",
        "panel open after IME Escape",
    )?;
    Ok(())
}

/// Focus on a tab-row button survives a render (issue #568).
fn tab_row_focus(ui: &Ui) -> Result<(), String> {
    let tabs = |n: u32, lost_last: bool| {
        let rows: Vec<String> = (1..=n)
            .map(|i| {
                format!(
                    r#"{{"id":"{i}","label":"t{i}","active":{},"lost":{}}}"#,
                    i == 1,
                    lost_last && i == n
                )
            })
            .collect();
        format!(
            r#"{{"tabs":[{}],"address":null,"focused":true,"truncated":false,"notice":null}}"#,
            rows.join(",")
        )
    };
    let active = "document.activeElement.className + '|' + (document.activeElement.closest('#tabs li') ? [...document.querySelectorAll('#tabs li')].indexOf(document.activeElement.closest('li')) : '')";
    // 1. Same rows: same kind on the same row.
    render_state(ui, &tabs(3, false))?;
    eval_ok(
        ui,
        "document.querySelectorAll('#tabs button.close')[1].focus(); 1",
    )?;
    render_state(ui, &tabs(3, false))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"close|1\"",
        "close focus kept on row 1",
    )?;
    eval_ok(
        ui,
        "document.querySelectorAll('#tabs button.tab')[2].focus(); 1",
    )?;
    render_state(ui, &tabs(3, false))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"tab|2\"",
        "tab focus kept on row 2",
    )?;
    render_state(ui, &tabs(3, true))?;
    eval_ok(
        ui,
        "document.querySelector('#tabs button.reload').focus(); 1",
    )?;
    render_state(ui, &tabs(3, true))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"reload|2\"",
        "reload focus kept on row 2",
    )?;
    // 2. One row fewer: clamped; no reload left: that row's tab button.
    render_state(ui, &tabs(2, false))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"tab|1\"",
        "reload falls back to the tab button of the clamped row",
    )?;
    eval_ok(
        ui,
        "document.querySelectorAll('#tabs button.close')[1].focus(); 1",
    )?;
    render_state(ui, &tabs(1, false))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"close|0\"",
        "close focus clamped to the last row",
    )?;
    // 3. Focus outside the list does not move.
    eval_ok(ui, "document.getElementById('address').focus(); 1")?;
    render_state(ui, &tabs(2, false))?;
    check(
        chrome_js(&ui.chrome, "document.activeElement.id")? == "\"address\"",
        "address focus untouched",
    )?;
    // Held Enter on a tab-row button must not repeat the click (one command per gesture).
    render_state(ui, &tabs(2, true))?;
    let key = |name: &str, repeat: bool| {
        format!(
            "var e = new KeyboardEvent('keydown', {{key: '{name}', repeat: {repeat}, bubbles: true, cancelable: true}}); document.querySelector('#tabs button.close').dispatchEvent(e); String(e.defaultPrevented)"
        )
    };
    check(
        chrome_js(&ui.chrome, &key("Enter", true))? == "\"true\"",
        "repeated Enter on a tab-row button suppressed",
    )?;
    check(
        chrome_js(&ui.chrome, &key("Tab", true))? == "\"false\"",
        "repeated Tab on a tab row not suppressed",
    )?;
    check(
        chrome_js(&ui.chrome, &key("Enter", false))? == "\"false\"",
        "fresh Enter on a tab row not suppressed",
    )?;
    // Adversarial: zero rows with a close button focused must not throw.
    eval_ok(
        ui,
        "document.querySelector('#tabs button.close').focus(); 1",
    )?;
    render_state(ui, &tabs(0, false))?;
    eval_ok(ui, "1")?;
    Ok(())
}

/// Double clicks, focus after a removal, Escape (issue #445).
fn history_entry_guards(ui: &Ui) -> Result<(), String> {
    let rows = history_rows;
    let active = "document.activeElement.id + '|' + document.activeElement.className + '|' + \
                  (document.activeElement.closest('li') ? [...document.querySelectorAll('#history-rows li')].indexOf(document.activeElement.closest('li')) : '')";
    eval_ok(ui, &rows(3))?;
    eval_ok(
        ui,
        "var b = document.querySelectorAll('#history-rows button.remove')[1]; b.focus(); b.click(); b.click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryRemove(HistoryEntryId::from_raw(2)))],
        "one history_remove after a double click",
    )?;
    eval_ok(ui, &rows(2))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"|remove|1\"",
        "focus on new second Supprimer",
    )?;
    eval_ok(
        ui,
        "var b = document.querySelector('#history-rows button.entry'); b.click(); b.click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryOpen(HistoryEntryId::from_raw(1)))],
        "one history_open after a double click",
    )?;
    eval_ok(ui, &rows(1))?;
    eval_ok(
        ui,
        "document.querySelector('#history-rows button.remove').focus(); 1",
    )?;
    eval_ok(ui, &rows(0))?;
    check(
        chrome_js(&ui.chrome, active)? == "\"history-query||\"",
        "focus on search when empty",
    )?;
    eval_ok(
        ui,
        "document.getElementById('history-query').dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true})); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistoryClose)],
        "history_close on Escape",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.getElementById('history').hidden) + document.activeElement.id",
        )? == "\"truehistory-open\"",
        "panel hidden, opener focused",
    )?;
    eval_ok(ui, "document.getElementById('history-open').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::HistorySearch(
            HistoryQuery::new("").map_err(|e| e.to_string())?,
        ))],
        "reopen",
    )
}

/// `render_history` output reaches the real `vigie.renderHistory`: wire codes and texts agree.
fn history_rendering(ui: &Ui) -> Result<(), String> {
    let open = HistoryView {
        status: HistoryStatus::Disabled,
        rows: Vec::new(),
        searched: false,
        query: HistoryQuery::new("").map_err(|e| e.to_string())?,
        recovery: vigie_app::history_view::RecoveryOffer::Hidden,
    };
    for (view, js, expected) in [
        (
            Some(&open),
            "document.getElementById('history-status').textContent",
            "\"Historique désactivé\"",
        ),
        (
            None,
            "String(document.getElementById('history').hidden)",
            "\"true\"",
        ),
    ] {
        ui.chrome.render_history(view).map_err(|e| e.to_string())?;
        let start = Instant::now();
        while chrome_js(&ui.chrome, js)? != expected {
            check(start.elapsed() < TIMEOUT, "history panel not rendered")?;
            pump(Duration::from_millis(50), || false);
        }
    }
    Ok(())
}

/// `render_ai` and `append_ai` reach the real `vigie.renderAi` / `vigie.aiAppend`.
fn ai_rendering(ui: &Ui) -> Result<(), String> {
    let view = AiPanelView {
        open: true,
        selected: None,
        providers: ProviderKind::ALL.map(|p| (p, KeyState::NotConfigured)),
        turns: vec![TurnView {
            role: Role::Assistant,
            text: "he",
            state: TurnState::Streaming,
        }],
        sending: true,
        notice: None,
    };
    ui.chrome.render_ai(&view).map_err(|e| e.to_string())?;
    let turns = "document.getElementById('ai-turns').textContent";
    wait_until("AI panel not rendered", || {
        Ok(chrome_js(&ui.chrome, turns)? == "\"he\"")
    })?;
    ui.chrome.append_ai("llo").map_err(|e| e.to_string())?;
    wait_until("AI text not appended", || {
        Ok(chrome_js(&ui.chrome, turns)? == "\"hello\"")
    })?;
    // `replay_ai` reaches the page as well (the shell's rebuild path).
    let replayed = AiPanelView {
        turns: vec![TurnView {
            role: Role::Assistant,
            text: "again",
            state: TurnState::Streaming,
        }],
        ..view
    };
    ui.chrome.replay_ai(&replayed).map_err(|e| e.to_string())?;
    wait_until("AI panel not replayed", || {
        Ok(chrome_js(&ui.chrome, turns)? == "\"again\"")
    })
}

/// Story #1009, with a real `XTest` Escape: while an answer streams, Escape in the open provider
/// picker closes the picker only; Escape outside it stops the answer. A re-render with the picker
/// open leaves the focus inside `#ai`.
fn ai_picker_keys(ui: &Ui) -> Result<(), String> {
    let view = AiPanelView {
        open: true,
        selected: None,
        providers: ProviderKind::ALL.map(|p| (p, KeyState::NotConfigured)),
        turns: vec![],
        sending: true,
        notice: None,
    };
    ui.chrome.render_ai(&view).map_err(|e| e.to_string())?;
    wait_until("AI panel not sending", || {
        Ok(chrome_js(&ui.chrome, "String(aiSending)")? == "\"true\"")
    })?;
    ui.chrome.focus().map_err(|e| e.to_string())?;
    ui.received.borrow_mut().clear();
    let open = "document.getElementById('ai-provider').matches(':open')";
    eval_ok(ui, "document.getElementById('ai-provider').focus(); 1")?;
    xtest(&["type", " "])?;
    wait_until("picker not open", || {
        Ok(chrome_js(&ui.chrome, open)? == "true")
    })?;
    xtest(&["escape"])?;
    wait_until("picker not closed", || {
        Ok(chrome_js(&ui.chrome, open)? == "false")
    })?;
    no_message(ui, "Escape in the open picker posted a message")?;
    // Re-render with the picker open: the focus must stay in the panel.
    eval_ok(ui, "document.getElementById('ai-provider').focus(); 1")?;
    xtest(&["type", " "])?;
    wait_until("picker not reopened", || {
        Ok(chrome_js(&ui.chrome, open)? == "true")
    })?;
    ui.chrome.render_ai(&view).map_err(|e| e.to_string())?;
    pump(Duration::from_millis(300), || false);
    check(
        chrome_js(
            &ui.chrome,
            "String(document.getElementById('ai').contains(document.activeElement))",
        )? == "\"true\"",
        "focus left the AI panel after a re-render",
    )?;
    // Picker closed, focus in the panel: Escape still stops the answer.
    xtest(&["escape"])?;
    wait_until("picker not closed again", || {
        Ok(chrome_js(&ui.chrome, open)? == "false")
    })?;
    no_message(ui, "Escape in the reopened picker posted a message")?;
    eval_ok(ui, "document.getElementById('ai-prompt').focus(); 1")?;
    xtest(&["escape"])?;
    expect_sent(ui, &[Ok(UiCommand::Ai(AiCommand::Stop))], "ai_stop")
}

const WITNESS: &str = "sk-vigie-witness-0123456789";

fn keys_view_of(keychain: KeychainState, openai: KeyState, notice: Option<KeyNotice>) -> KeysView {
    let row = |provider, state| KeyRow { provider, state };
    KeysView {
        keychain,
        rows: vec![
            row(ProviderKind::Anthropic, KeyState::NotConfigured),
            row(ProviderKind::OpenAi, openai),
            row(ProviderKind::Mistral, KeyState::NotConfigured),
            row(ProviderKind::Ollama, KeyState::NoKeyNeeded),
        ],
        notice,
    }
}

/// The opening the page is on: what the shell stamps on an answer to the current opening.
fn page_opening(ui: &Ui) -> Result<u64, String> {
    chrome_js(&ui.chrome, "String(keysOpening)")?
        .trim_matches('"')
        .parse()
        .map_err(|_| "opening count unreadable".to_owned())
}

fn render_keys_wait(ui: &Ui, view: &KeysView, js: &str, expected: &str) -> Result<(), String> {
    ui.chrome
        .render_keys(view, page_opening(ui)?)
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    while chrome_js(&ui.chrome, js)? != expected {
        check(start.elapsed() < TIMEOUT, "keys view not rendered")?;
        pump(Duration::from_millis(50), || false);
    }
    Ok(())
}

/// Types `value` in the second key field (index 1) and clicks its "Save" button.
fn type_and_save(ui: &Ui, value: &str) -> Result<(), String> {
    eval_ok(
        ui,
        &format!(
            "var f = document.querySelectorAll('#keys-rows input')[1]; f.value = {value:?}; \
             f.parentNode.querySelector('button.save').click(); 1"
        ),
    )
}

const FIELD_VALUES: &str =
    "JSON.stringify([...document.querySelectorAll('#keys-rows input')].map((i) => i.value))";
const KEYS_NOTICE: &str = "document.getElementById('keys-notice').textContent";

/// Checks that the three key inputs are empty.
fn inputs_empty(ui: &Ui, what: &str) -> Result<(), String> {
    check(
        chrome_js(&ui.chrome, FIELD_VALUES)? == r#""[\"\",\"\",\"\"]""#,
        what,
    )
}

/// Both panels forced shown (only reachable through a late render): closing one puts focus on the
/// close button of the other, never on a hidden opener.
fn focus_with_both_panels(ui: &Ui) -> Result<(), String> {
    let both = "keysShown = true; panel.hidden = false; layout(); 1";
    let active = "document.activeElement.id";
    eval_ok(ui, both)?;
    eval_ok(ui, "document.getElementById('keys-close').click(); 1")?;
    expect_sent(ui, &[Ok(UiCommand::Keys(KeyCommand::Close))], "keys_close")?;
    check(
        chrome_js(&ui.chrome, active)? == "\"history-close\"",
        "focus after keys close",
    )?;
    eval_ok(ui, both)?;
    eval_ok(ui, "document.getElementById('history-close').click(); 1")?;
    expect_sent(ui, &[Ok(UiCommand::HistoryClose)], "history_close")?;
    check(
        chrome_js(&ui.chrome, active)? == "\"keys-close\"",
        "focus after history close",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Close))],
        "keys_close last",
    )?;
    // A single panel shown: focus goes back to its own opener.
    eval_ok(ui, "document.getElementById('keys-open').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Open))],
        "keys_open single",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Close))],
        "keys_close single",
    )?;
    check(
        chrome_js(&ui.chrome, active)? == "\"keys-open\"",
        "focus on keys opener",
    )?;
    eval_ok(ui, "document.getElementById('history-open').click(); 1")?;
    eval_ok(ui, "document.getElementById('history-close').click(); 1")?;
    check(
        chrome_js(&ui.chrome, active)? == "\"history-open\"",
        "focus on history opener",
    )?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// The "Appearance" section: opening puts focus on a theme radio, a change posts one command,
/// a render sets the checked controls and a fixed notice, closing gives focus back to the opener.
fn appearance_section(ui: &Ui) -> Result<(), String> {
    let active = "document.activeElement.id";
    ui.received.borrow_mut().clear();
    eval_ok(ui, "document.getElementById('appearance-open').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::Open))],
        "appearance_open",
    )?;
    let view = AppearanceView {
        choice: Appearance {
            theme: ThemeChoice::Fixed(Theme::Sage),
            compact: true,
            density: Density::Dense,
            ..Appearance::default()
        },
        open: true,
        notice: Some(AppearanceNotice::ChoiceNotSaved),
    };
    ui.chrome
        .render_appearance(&view)
        .map_err(|e| e.to_string())?;
    wait_until("checked theme after render", || {
        Ok(chrome_js(
            &ui.chrome,
            "document.querySelector('input[name=appearance-theme]:checked').value",
        )? == "\"sage\"")
    })?;
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('appearance-compact').checked",
        )? == "true",
        "compact checked after render",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "document.querySelector('input[name=appearance-density]:checked').value",
        )? == "\"dense\"",
        "dense checked after render",
    )?;
    // On screen: the section and the focused radio lie inside the chrome webview.
    check(
        chrome_js(
            &ui.chrome,
            "(() => { const inside = (e) => { const r = e.getBoundingClientRect(); \
             return r.width > 0 && r.left >= 0 && r.right <= innerWidth; }; \
             return inside(document.getElementById('appearance')) \
             && inside(document.activeElement); })()",
        )? == "true",
        "appearance section and focused control inside the viewport",
    )?;
    check(
        chrome_js(&ui.chrome, "document.activeElement.value")? == "\"sage\"",
        "focus on the checked theme after the first render",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('appearance-notice').textContent",
        )? == "\"The change could not be saved. It stays applied until you quit.\"",
        "fixed notice text",
    )?;
    eval_ok(
        ui,
        "vigie.renderAppearance({theme:'light',notice:'<b>x</b>'}); 1",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('appearance-notice').textContent",
        )? == "\"\"",
        "unknown notice code shows nothing",
    )?;
    eval_ok(
        ui,
        "document.querySelector('input[name=appearance-theme][value=dark]').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::SetTheme(
            ThemeChoice::Fixed(Theme::Dark),
        )))],
        "one appearance_theme",
    )?;
    appearance_switches(ui)?;
    appearance_keyboard(ui)?;
    eval_ok(ui, "document.getElementById('appearance-close').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::Close))],
        "appearance_close",
    )?;
    check(
        chrome_js(&ui.chrome, active)? == "\"appearance-open\"",
        "focus back on the opener",
    )?;
    ui.received.borrow_mut().clear();
    Ok(())
}

/// Clicks on the compact switch and a density radio each post one command.
fn appearance_switches(ui: &Ui) -> Result<(), String> {
    // The partial render above left compact unchecked, so a click turns it on.
    eval_ok(
        ui,
        "document.getElementById('appearance-compact').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::SetCompact(
            true,
        )))],
        "one appearance_compact",
    )?;
    eval_ok(
        ui,
        "document.querySelector('input[name=appearance-density][value=standard]').click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::SetDensity(
            Density::Standard,
        )))],
        "one appearance_density",
    )?;
    Ok(())
}

/// Keyboard path: Tab reaches the compact switch, Space toggles it, arrows move the density
/// choice, and the panel carries `kbd-focus` (the focus ring workaround, #997).
fn appearance_keyboard(ui: &Ui) -> Result<(), String> {
    ui.chrome.focus().map_err(|e| e.to_string())?;
    eval_ok(ui, "document.getElementById('appearance-card').focus(); 1")?;
    xtest(&["key", "tab"])?;
    wait_until("Tab did not reach compact", || {
        Ok(chrome_js(&ui.chrome, "document.activeElement.id")? == "\"appearance-compact\"")
    })?;
    check(
        chrome_js(
            &ui.chrome,
            "document.getElementById('appearance').classList.contains('kbd-focus')",
        )? == "true",
        "kbd-focus after a key press",
    )?;
    ui.received.borrow_mut().clear();
    xtest(&["key", "space"])?;
    wait_until("Space posted nothing", || {
        Ok(!ui.received.borrow().is_empty())
    })?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::SetCompact(
            false,
        )))],
        "one appearance_compact from Space",
    )?;
    eval_ok(
        ui,
        "document.querySelector('input[name=appearance-density][value=standard]').focus(); 1",
    )?;
    ui.received.borrow_mut().clear();
    xtest(&["key", "down"])?;
    wait_until("arrow posted nothing", || {
        Ok(!ui.received.borrow().is_empty())
    })?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Appearance(AppearanceCommand::SetDensity(
            Density::Dense,
        )))],
        "one appearance_density from an arrow",
    )
}

fn keys_set(provider: ProviderKind, key: &str) -> UiCommand {
    UiCommand::Keys(KeyCommand::Set(provider, ApiKeyInput::new(key.to_owned())))
}

/// The "AI keys" view: rows, masked input emptied on save, two-step remove, keychain banner,
/// key too long, no key in the rendered DOM.
fn keys_view(ui: &Ui) -> Result<(), String> {
    ui.received.borrow_mut().clear();
    // The view only accepts a render once the user opened it.
    eval_ok(ui, "document.getElementById('keys-open').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Open))],
        "keys_open first",
    )?;
    let view = keys_view_of(KeychainState::Available, KeyState::Configured, None);
    render_keys_wait(
        ui,
        &view,
        "String(document.querySelectorAll('#keys-rows li').length)",
        "\"4\"",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "JSON.stringify([...document.querySelectorAll('#keys-rows li')].map((l) => l.querySelector('.key-state').textContent))",
        )? == r#""[\"non configurée\",\"configurée\",\"non configurée\",\"local, sans clé\"]""#,
        "four row states",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#keys-rows input[type=password][autocomplete=off]').length)",
        )? == "\"3\"",
        "three masked inputs",
    )?;
    inputs_empty(ui, "inputs empty")?;
    // Save: message received, input emptied.
    type_and_save(ui, WITNESS)?;
    expect_sent(
        ui,
        &[Ok(keys_set(ProviderKind::OpenAi, WITNESS))],
        "key_set",
    )?;
    inputs_empty(ui, "input emptied")?;
    keys_size_limit(ui, &view)?;
    keys_remove(ui, &view)?;
    keys_banner_and_witness(ui)
}

/// Key size: 1 025 bytes and 513 x é blocked, 1 024 sent.
fn keys_size_limit(ui: &Ui, view: &KeysView) -> Result<(), String> {
    for long in ["a".repeat(1025), "é".repeat(513)] {
        render_keys_wait(ui, view, KEYS_NOTICE, "\"\"")?;
        type_and_save(ui, &long)?;
        check(
            chrome_js(&ui.chrome, KEYS_NOTICE)? == "\"Clé trop longue (1 024 octets maximum).\"",
            "too long notice",
        )?;
        no_message(ui, "oversized key sent")?;
        inputs_empty(ui, "long input emptied")?;
    }
    render_keys_wait(ui, view, KEYS_NOTICE, "\"\"")?;
    let edge = "a".repeat(1024);
    type_and_save(ui, &edge)?;
    expect_sent(
        ui,
        &[Ok(keys_set(ProviderKind::OpenAi, &edge))],
        "1 024 bytes sent",
    )?;
    Ok(())
}

/// Remove: one click sends nothing and resets; two clicks send one message.
fn keys_remove(ui: &Ui, view: &KeysView) -> Result<(), String> {
    render_keys_wait(ui, view, KEYS_NOTICE, "\"\"")?;
    let remove = "document.querySelector('#keys-rows button.remove')";
    eval_ok(ui, &format!("{remove}.click(); 1"))?;
    check(
        chrome_js(&ui.chrome, &format!("{remove}.textContent"))? == "\"Confirmer le retrait\"",
        "confirmation asked",
    )?;
    wait_js(
        ui,
        &format!("{remove}.textContent"),
        "\"Retirer\"",
        "remove button reset",
    )?;
    check(
        ui.received.borrow().is_empty(),
        "key_remove sent without confirmation",
    )?;
    eval_ok(ui, &format!("{remove}.click(); {remove}.click(); 1"))?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Remove(
            ProviderKind::OpenAi,
        )))],
        "single key_remove",
    )?;
    check(
        chrome_js(&ui.chrome, KEYS_NOTICE)? == "\"En cours…\"",
        "working state",
    )?;
    Ok(())
}

/// Keychain banner, and the witness never coming back through the render path.
fn keys_banner_and_witness(ui: &Ui) -> Result<(), String> {
    // Keychain unavailable: banner, everything disabled, nothing suggests another store.
    let down = keys_view_of(KeychainState::Unavailable, KeyState::NotConfigured, None);
    render_keys_wait(
        ui,
        &down,
        "document.getElementById('keys-banner').textContent.length > 0 ? 'banner' : ''",
        "\"banner\"",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String([...document.querySelectorAll('#keys-rows input, #keys-rows button')].every((c) => c.disabled))",
        )? == "\"true\"",
        "controls disabled",
    )?;
    // The witness never comes back through the render path.
    let saved = keys_view_of(
        KeychainState::Available,
        KeyState::Configured,
        Some(KeyNotice::Saved(ProviderKind::OpenAi)),
    );
    render_keys_wait(ui, &saved, KEYS_NOTICE, "\"Clé enregistrée (OpenAI).\"")?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.body.textContent.includes('sk-vigie-witness'))",
        )? == "\"false\"",
        "witness in DOM text",
    )?;
    inputs_empty(ui, "inputs empty after saved")?;
    // Open and close controls.
    eval_ok(
        ui,
        "document.querySelector('#keys-rows input').value = 'typed-not-saved'; 1",
    )?;
    eval_ok(ui, "document.getElementById('keys-close').click(); 1")?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#keys-rows input').length)",
        )? == "\"0\"",
        "rows emptied on close",
    )?;
    expect_sent(ui, &[Ok(UiCommand::Keys(KeyCommand::Close))], "keys_close")?;
    // A late answer queued before `keys_close` must not reopen the closed view.
    let late = keys_view_of(KeychainState::Available, KeyState::Configured, None);
    ui.chrome
        .render_keys(&late, page_opening(ui)?)
        .map_err(|e| e.to_string())?;
    pump(Duration::from_millis(300), || false);
    check(
        chrome_js(&ui.chrome, "String(document.getElementById('keys').hidden)")? == "\"true\"",
        "late render reopened closed view",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#keys-rows input').length)",
        )? == "\"0\"",
        "late render refilled rows",
    )?;
    eval_ok(ui, "document.getElementById('keys-open').click(); 1")?;
    expect_sent(ui, &[Ok(UiCommand::Keys(KeyCommand::Open))], "keys_open")?;
    // A reopened view shows progress until the answer arrives.
    check(
        chrome_js(&ui.chrome, KEYS_NOTICE)? == "\"En cours…\"",
        "reopen shows progress",
    )?;
    // A render handed to the page before the Close, run after the new Open, shows nothing.
    let opening = page_opening(ui)?;
    ui.chrome
        .render_keys(&late, opening.wrapping_sub(1))
        .map_err(|e| e.to_string())?;
    pump(Duration::from_millis(300), || false);
    check(
        chrome_js(&ui.chrome, KEYS_NOTICE)? == "\"En cours…\"",
        "stale render replaced the pending notice",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#keys-rows input').length)",
        )? == "\"0\"",
        "stale render drew old rows",
    )?;
    keys_retry_after_denied(ui)
}

/// After a dismissed unlock prompt, the fields stay usable and a click sends the command again;
/// with the keychain unavailable they stay disabled.
fn keys_retry_after_denied(ui: &Ui) -> Result<(), String> {
    // What `key_statuses` returns on denial: every keyed row reads "not configured".
    let denied = keys_view_of(KeychainState::AccessDenied, KeyState::NotConfigured, None);
    render_keys_wait(
        ui,
        &denied,
        "String(document.querySelectorAll('#keys-rows input').length)",
        "\"3\"",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String([...document.querySelectorAll('#keys-rows input, #keys-rows button')].some((c) => c.disabled))",
        )? == "\"false\"",
        "controls enabled after access denied",
    )?;
    check(
        chrome_js(
            &ui.chrome,
            "String(document.querySelectorAll('#keys-rows button.save, #keys-rows button.remove').length)",
        )? == "\"6\"",
        "save and remove on every keyed row after access denied",
    )?;
    type_and_save(ui, WITNESS)?;
    expect_sent(
        ui,
        &[Ok(keys_set(ProviderKind::OpenAi, WITNESS))],
        "retry key_set",
    )?;
    render_keys_wait(
        ui,
        &denied,
        "String(document.querySelectorAll('#keys-rows button.remove').length)",
        "\"3\"",
    )?;
    eval_ok(
        ui,
        "var r = document.querySelectorAll('#keys-rows button.remove')[1]; r.click(); r.click(); 1",
    )?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Remove(
            ProviderKind::OpenAi,
        )))],
        "retry key_remove",
    )?;
    // Leave the view closed and empty: later scenarios count every `li`.
    eval_ok(ui, "document.getElementById('keys-close').click(); 1")?;
    expect_sent(
        ui,
        &[Ok(UiCommand::Keys(KeyCommand::Close))],
        "keys_close last",
    )
}

fn hostile_labels(ui: &mut Ui) -> Result<(), String> {
    let hostile = [
        "<img src=x onerror=\"window.ipc.postMessage('{\\\"cmd\\\":\\\"new_tab\\\"}')\">",
        "</li><script>window.ipc.postMessage('{\"cmd\":\"new_tab\"}')</script>",
    ];
    let mut rows = Vec::new();
    for label in hostile {
        rows.push(row(&mut ui.strip, label)?);
    }
    ui.chrome
        .render(&rows, &no_address())
        .map_err(|e| e.to_string())?;
    wait_rows(ui, rows.len())?;
    check(
        dom_count(ui, "img,script:not([data-vigie])")? == "0",
        "élément injecté par un libellé",
    )?;
    for (n, r) in rows.iter().enumerate() {
        let shown = chrome_js(
            &ui.chrome,
            &format!("document.querySelectorAll('button.tab')[{n}].textContent"),
        )?;
        check(shown == format!("{:?}", r.label.as_str()), "texte affiché")?;
    }
    // A delayed script injection would show up as a message: wait longer than the 300 ms of
    // `expect_sent`.
    no_message(ui, "message reçu après rendu hostile")
}

/// Clic sur « fermer » de l'onglet 3 ; renvoie les lignes affichées.
fn close_click(ui: &mut Ui) -> Result<Vec<TabRow>, String> {
    let mut rows = Vec::new();
    for n in 0..4 {
        rows.push(row(&mut ui.strip, &format!("t{n}"))?);
    }
    let third = rows.get(3).ok_or("onglet 3")?.id;
    check(third == TabId::from_raw(5), "ids attendus")?;
    ui.chrome
        .render(&rows, &no_address())
        .map_err(|e| e.to_string())?;
    wait_rows(ui, rows.len())?;
    chrome_js(
        &ui.chrome,
        "document.querySelectorAll('li')[3].querySelector('button.close').click(); 1",
    )?;
    check(
        pump(TIMEOUT, || !ui.received.borrow().is_empty()),
        "clic fermer sans message",
    )?;
    check(
        ui.received.borrow().as_slice() == [Ok(UiCommand::Close(third))],
        "message de fermeture",
    )?;
    ui.received.borrow_mut().clear();
    Ok(rows)
}

/// Message hors format : erreur typée sans panique ; navigation refusée, rendu toujours vivant.
fn malformed_and_navigation(ui: &Ui, rows: &[TabRow]) -> Result<(), String> {
    chrome_js(&ui.chrome, "window.ipc.postMessage(\"n'importe quoi\"); 1")?;
    check(
        pump(TIMEOUT, || !ui.received.borrow().is_empty()),
        "message mal formé sans écho",
    )?;
    check(
        ui.received.borrow().as_slice() == [Err(UiMessageError::Malformed)],
        "Malformed attendu",
    )?;
    ui.received.borrow_mut().clear();
    chrome_js(&ui.chrome, "location = \"https://a.test/\"; 1")?;
    pump(Duration::from_secs(1), || false);
    // One row fewer than before: the wait cannot pass on the old DOM.
    let fewer = rows.split_last().map_or(rows, |(_, rest)| rest);
    check(fewer.len() < rows.len(), "a row to drop")?;
    ui.chrome
        .render(fewer, &no_address())
        .map_err(|e| e.to_string())?;
    wait_rows(ui, fewer.len())?;
    check(
        chrome_js(&ui.chrome, "location.href")? == "\"about:blank\"",
        "la vue a quitté about:blank",
    )?;
    no_message(ui, "message inattendu")
}

/// Une page de la même fenêtre n'atteint pas le pont de l'interface.
fn page_cannot_reach_bridge(
    env: &X11Environment,
    ui: &mut Ui,
    port: u16,
) -> Result<(WryPageEngine, TabId, Events), String> {
    let events: Events = Rc::default();
    let page_sink = Rc::clone(&events);
    let mut engine = WryPageEngine::new(
        env.clone(),
        ui.host.clone(),
        Rc::new(move |ev| page_sink.borrow_mut().push(ev)),
    );
    let t = ui.strip.open_blank().map_err(|e| e.to_string())?;
    ok(engine.create_view(t))?;
    ok(engine.set_page_area(PageArea::new(300, 0, 700, 600).map_err(|e| e.to_string())?))?;
    ok(engine.show_view(t))?;
    ok(engine.load(t, &url(port, "/ipc")?))?;
    let done = PageTitle::parse("done").map_err(|e| e.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(&events, &PageEventKind::TitleChanged(done.clone()))
        }),
        "page /ipc exécutée",
    )?;
    no_message(ui, "la page a atteint le pont de l'interface")?;
    Ok((engine, t, events))
}

/// Polls `js` in the interface view until it evaluates to `expected` (JSON).
fn wait_js(ui: &Ui, js: &str, expected: &str, what: &str) -> Result<(), String> {
    wait_until(what, || Ok(chrome_js(&ui.chrome, js)? == expected))
}

fn wait_focus(ui: &Ui, focused: bool) -> Result<(), String> {
    wait_js(
        ui,
        "document.hasFocus()",
        &focused.to_string(),
        "interface focus state not reached",
    )
}

/// `XTest` click at (`dx`, `dy`) from the window origin.
fn click_in_window(ui: &Ui, dx: i32, dy: i32) -> Result<(), String> {
    let (ox, oy) = window_origin(&ui.window)?;
    xtest(&[
        "click",
        &ox.saturating_add(dx).to_string(),
        &oy.saturating_add(dy).to_string(),
    ])
}

/// Waits until the Vigie window is (`active`) or is not active.
fn wait_active(ui: &Ui, active: bool, what: &str) -> Result<(), String> {
    wait_until(what, || {
        Ok(gtk::prelude::GtkWindowExt::is_active(ui.window.gtk_window()) == active)
    })
}

/// Typed draft in the address field after a real click, then a render through `WryChrome`.
fn deactivated_window_keeps_draft(ui: &Ui) -> Result<(), String> {
    let render = || {
        ui.chrome
            .render(&[], &no_address())
            .map_err(|e| e.to_string())
    };
    focus_field(ui)?;
    wait_focus(ui, true)?;
    xtest(&["type", "keep"])?;
    pump(Duration::from_millis(300), || false);
    // Another toplevel takes the input focus: the Vigie window is deactivated.
    let other = gtk::Window::new(gtk::WindowType::Toplevel);
    gtk::prelude::WidgetExt::show_all(&other);
    gtk::prelude::GtkWindowExt::present(&other);
    let kept = (|| {
        wait_active(ui, false, "window not deactivated")?;
        wait_focus(ui, false)?;
        render()?;
        pump(Duration::from_millis(500), || false);
        Ok::<_, String>(address_value(ui)?.contains("keep"))
    })();
    // Always close the helper window, even when a step above failed.
    gtk::prelude::GtkWindowExt::close(&other);
    let lost = kept.and_then(|k| check(k, "draft lost while the window was deactivated"));
    let reactivated = wait_active(ui, true, "window not reactivated");
    match (lost, reactivated) {
        (Err(a), Err(b)) => return Err(format!("{a}; {b}")),
        (Err(e), Ok(())) | (Ok(()), Err(e)) => return Err(e),
        (Ok(()), Ok(())) => {}
    }
    wait_js(
        ui,
        "document.activeElement.id",
        "\"address\"",
        "field lost focus after reactivation",
    )?;
    check(
        address_value(ui)?.contains("keep"),
        "draft lost after reactivation",
    )
}

/// #537: the press itself gives GTK focus to the clicked view, whichever view held it (ADR-0011).
/// `connect_event_after` runs once the web view's own press handler is done, so `is_focus()` read there is
/// the focus at the end of the press dispatch. The pump below only waits for the press to be
/// delivered, never for focus to move. `document.hasFocus()` is an asynchronous echo, not read here.
fn click_moves_gtk_focus(ui: &Ui) -> Result<(), String> {
    let views = webviews();
    let at_x = |x: i32| views.iter().find(|w| allocation(w).0 == x).cloned();
    let (Some(bar), Some(page)) = (at_x(0), at_x(300)) else {
        return Err("interface view or page view not found".to_owned());
    };
    let is = |w: &webkit2gtk::WebView| focused_is(&ui.window, w);
    // `is_focus()` of each view at the end of each button press it received.
    let presses = |w: &webkit2gtk::WebView| {
        let log = Rc::new(RefCell::new(Vec::<bool>::new()));
        let sink = Rc::clone(&log);
        let id = gtk::prelude::WidgetExt::connect_event_after(w, move |v, event| {
            if event.event_type() == gtk::gdk::EventType::ButtonPress {
                sink.borrow_mut().push(gtk::prelude::WidgetExt::is_focus(v));
            }
        });
        (log, id)
    };
    let (bar_log, bar_id) = presses(&bar);
    let (page_log, page_id) = presses(&page);
    let result = (|| {
        check(is(&bar), "the interface view does not start with the focus")?;
        for round in 1..=3_u8 {
            for (name, (x, y), clicked, other) in [
                ("page", (600, 300), &page_log, &bar_log),
                ("bar", (100, 24), &bar_log, &page_log),
            ] {
                let (before, other_before) = (clicked.borrow().len(), other.borrow().len());
                click_in_window(ui, x, y)?;
                check(
                    pump(TIMEOUT, || clicked.borrow().len() > before),
                    &format!("round {round}: the {name} view got no button press"),
                )?;
                check(
                    clicked.borrow().last() == Some(&true),
                    &format!("round {round}: the {name} view had no focus at the end of its press"),
                )?;
                check(
                    other.borrow().len() == other_before,
                    &format!(
                        "round {round}: the press of the {name} click also reached the other view"
                    ),
                )?;
            }
        }
        Ok(())
    })();
    bar.disconnect(bar_id);
    page.disconnect(page_id);
    result
}

/// ADR-0007 §6: a draft is kept only while the interface view has keyboard focus.
fn abandoned_draft(ui: &Ui) -> Result<(), String> {
    let state = |address: &str, focused: bool| {
        format!(
            r#"{{"tabs":[],"address":"{address}","focused":{focused},"truncated":false,"notice":null}}"#
        )
    };
    render_state(ui, &state("https://a.test/", true))?;
    focus_field(ui)?;
    wait_focus(ui, true)?;
    xtest(&["type", "abc"])?;
    pump(Duration::from_millis(300), || false);
    // 1. Focus still in the bar: a navigation of the page keeps the draft.
    render_state(ui, &state("https://b.test/", true))?;
    check(
        address_value(ui)?.contains("abc"),
        "draft kept while focused",
    )?;
    // 2. Click in the page view: the interface document loses focus.
    click_in_window(ui, 600, 300)?;
    wait_focus(ui, false)?;
    // Real render path: `WryChrome::render` must read `is_focus() == false` itself.
    ui.chrome
        .render(&[], &no_address())
        .map_err(|e| e.to_string())?;
    check(address_value(ui)? == "\"\"", "abandoned draft replaced")?;
    // 3. Click back in the bar: typing is a draft again.
    focus_field(ui)?;
    wait_focus(ui, true)?;
    xtest(&["type", "xyz"])?;
    pump(Duration::from_millis(300), || false);
    render_state(ui, &state("https://d.test/", true))?;
    let v = address_value(ui)?;
    check(v.contains("xyz"), &format!("new draft kept: {v}"))
}

/// Raw `WebKit` signals next to the `PageEvent`s of `WryPageEngine`, logged on stderr. Used by the
/// #282 measurement (opt-in `VIGIE_MEASURE_282=1`, asserts nothing) and by `failed_loads` (#270).
struct Meter {
    t0: Rc<std::cell::Cell<Option<Instant>>>,
    seen: std::cell::Cell<usize>,
}

impl Meter {
    /// Silent outside a scenario (`t0` is `None`): the probes stay connected to the view.
    fn say(t0: &std::cell::Cell<Option<Instant>>, what: &str) {
        if let Some(start) = t0.get() {
            writeln!(
                std::io::stderr(),
                "{:>5}ms {what}",
                start.elapsed().as_millis()
            )
            .ok();
        }
    }

    /// Starts a scenario: new time origin, empty event list.
    fn begin(&self, name: &str, events: &Events) {
        events.borrow_mut().clear();
        self.seen.set(0);
        self.t0.set(Some(Instant::now()));
        writeln!(std::io::stderr(), "------ {name}").ok();
    }

    /// Pumps GTK for `ms`, logging each new `PageEvent` as it arrives.
    fn wait(&self, events: &Events, ms: u64) {
        pump(Duration::from_millis(ms), || {
            let evs = events.borrow();
            for ev in evs.iter().skip(self.seen.get()) {
                Self::say(&self.t0, &format!("engine {:?}", ev.kind));
            }
            self.seen.set(evs.len());
            false
        });
    }

    fn mark(&self, what: &str) {
        Self::say(&self.t0, &format!("host   {what}"));
    }
}

/// Logs `uri` notifications, `load-changed`, `is-loading` and `load-failed` of the page view.
fn probe_signals(port: u16, t0: &Rc<std::cell::Cell<Option<Instant>>>) {
    let page_views = webviews()
        .into_iter()
        .filter(|w| w.uri().is_some_and(|u| u.contains(&format!(":{port}/"))));
    for wv in page_views {
        let uri_clock = Rc::clone(t0);
        wv.connect_uri_notify(move |w| {
            Meter::say(
                &uri_clock,
                &format!(
                    "raw    uri-notify uri()={:?} is_loading={}",
                    w.uri(),
                    w.is_loading()
                ),
            );
        });
        let load_clock = Rc::clone(t0);
        wv.connect_load_changed(move |w, e| {
            Meter::say(
                &load_clock,
                &format!("raw    load-changed {e:?} uri()={:?}", w.uri()),
            );
        });
        let loading_clock = Rc::clone(t0);
        wv.connect_is_loading_notify(move |w| {
            Meter::say(
                &loading_clock,
                &format!("raw    is-loading -> {}", w.is_loading()),
            );
        });
        let failed_clock = Rc::clone(t0);
        wv.connect_load_failed(move |_, e, failing, err| {
            Meter::say(
                &failed_clock,
                &format!("raw    load-failed {e:?} uri={failing} error={err:?}"),
            );
            false
        });
    }
}

fn measure_282(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
        ..
    } = fx;
    let t = *t;
    let m = Meter {
        t0: Rc::new(std::cell::Cell::new(None)),
        seen: std::cell::Cell::new(0),
    };
    probe_signals(*port, &m.t0);
    let mut load = |meter: &Meter, path: &str| -> Result<(), String> {
        meter.mark(&format!("load({path})"));
        ok(engine.load(t, &url(*port, path)?))
    };
    // Case 1: committed `/spa` loading `/slow`, then a same-origin host load that does not commit.
    for target in ["/nocontent", "/attach"] {
        m.begin(
            &format!("case 1: /spa loading /slow, host load {target}"),
            events,
        );
        load(&m, "/spa")?;
        m.wait(events, 800);
        load(&m, target)?;
        m.wait(events, 3500);
    }
    // Case 1 bis: same origin, same port: a `/hang` load replaced by a refused host load.
    for target in ["/nocontent", "/attach"] {
        m.begin(
            &format!("case 1 bis: /hang load replaced by host load {target}"),
            events,
        );
        load(&m, "/spa")?;
        m.wait(events, 800);
        load(&m, "/hang")?;
        m.wait(events, 500);
        load(&m, target)?;
        m.wait(events, 3500);
    }
    // Case 2: the page navigates without committing, `pushState` 300 ms later.
    for page in ["/p-nocontent", "/p-attach", "/stopper"] {
        m.begin(&format!("case 2: page {page}"), events);
        load(&m, "/spa")?;
        m.wait(events, 800);
        load(&m, page)?;
        m.wait(events, 4000);
    }
    // Case 3: host same-document navigation on a page that never finishes loading.
    m.begin(
        "case 3: /hang-page, host load(#frag), Back, page pushState at 1500 ms",
        events,
    );
    load(&m, "/hang-page")?;
    m.wait(events, 400);
    load(&m, "/hang-page#frag")?;
    m.wait(events, 300);
    m.mark("history(Back)");
    ok(engine.history(t, HistoryStep::Back))?;
    m.wait(events, 9000);
    m.t0.set(None);
    Ok(())
}

fn finish(label: &str, result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            writeln!(std::io::stderr(), "{label} {msg}").ok();
            ExitCode::FAILURE
        }
    }
}

/// What a replay scenario does to the sender between the first pass and the replay.
#[derive(Clone, Copy)]
enum Sender {
    Alive,
    Gone,
    Unrealized,
}

/// Story #1233: types one key into a toplevel with two entries, and replays it the way `WebKit`
/// does, once the focus has moved. Returns how many times a handler connected after `on_replay`
/// saw the press: 1 when `on_replay` redirected (and stopped) the replay, 2 when it let it go on.
/// Also returns whether the sender was freed once removed: false when the log keeps it alive.
fn replay_presses(sender: Sender) -> Result<(u32, bool), String> {
    use gtk::prelude::{BoxExt, GtkWindowExt, WidgetExt};
    let top = gtk::Window::new(gtk::WindowType::Toplevel);
    top.set_default_size(200, 100);
    top.move_(0, 0);
    let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let first = gtk::Entry::new();
    let second = gtk::Entry::new();
    row.pack_start(&first, true, true, 0);
    row.pack_start(&second, true, true, 0);
    top.add(&row);
    top.show_all();
    top.present();
    let _handler = vigie_adapter_wry::on_replay(&top);
    let seen = Rc::new(std::cell::Cell::new(0_u32));
    let counted = Rc::clone(&seen);
    let sender_slot = Rc::new(RefCell::new(Some(first.clone())));
    let weak = first.downgrade();
    let freed = Rc::new(std::cell::Cell::new(false));
    let freed_in = Rc::clone(&freed);
    let target = second.clone();
    let parent = row.clone();
    top.connect_key_press_event(move |window, event| {
        counted.set(counted.get().saturating_add(1));
        if counted.get() == 1 {
            let taken = sender_slot.borrow_mut().take();
            match (sender, taken) {
                (Sender::Gone, Some(entry)) => {
                    ContainerExt::remove(&parent, &entry);
                    drop(entry);
                    // Before the replay: it would release the log's entry itself.
                    freed_in.set(weak.upgrade().is_none());
                }
                (Sender::Unrealized, Some(entry)) => entry.unrealize(),
                _ => {}
            }
            target.grab_focus();
            window.event(event);
        }
        gtk::glib::Propagation::Proceed
    });
    let focused = first.clone();
    pump(Duration::from_millis(500), || false);
    focused.grab_focus();
    // Move the pointer into the window: without a window manager the keys follow the pointer.
    xtest(&["click", "100", "10"])?;
    focused.grab_focus();
    drop(focused);
    drop(first);
    xtest(&["type", "a"])?;
    let done = pump(TIMEOUT, || seen.get() >= 1);
    pump(Duration::from_millis(300), || false);
    top.close();
    check(done, "the key press never reached the toplevel")?;
    Ok((seen.get(), freed.get()))
}

fn run_replay_redirect() -> Result<(), String> {
    check(
        replay_presses(Sender::Alive)?.0 == 1,
        "a replay is not redirected to a live, realized sender",
    )?;
    let (presses, freed) = replay_presses(Sender::Gone)?;
    check(presses == 2, "a replay is redirected to a dead sender")?;
    check(freed, "the log keeps a removed sender alive")?;
    check(
        replay_presses(Sender::Unrealized)?.0 == 2,
        "a replay is redirected to an unrealized sender",
    )
}

/// The scenarios of the default run, in order (all but `run_engine`, which follows them);
/// `VIGIE_X11_ONLY=<name>` runs one of them.
type Scenario = fn(&X11Environment) -> Result<(), String>;

const SCENARIOS: &[(&str, Scenario)] = &[
    ("chrome", run_chrome),
    ("chrome_recovery", run_chrome_recovery),
    ("history_query_recovery", run_chrome_history_query_recovery),
    (
        "history_query_keeps_typing",
        run_chrome_history_query_keeps_typing,
    ),
    ("drop_disconnects", run_chrome_drop_disconnects),
    ("drop_order", run_drop_order),
    ("font", run_chrome_font),
    ("appearance", run_chrome_appearance),
    ("recovery_appearance", run_chrome_recovery_appearance),
    ("density", run_chrome_density),
    ("control_faces", run_chrome_control_faces),
    ("button_cues", run_chrome_button_cues),
    ("active_indicator", run_chrome_active_indicator),
    ("window_surface", run_window_surface),
    ("hostile_card", run_hostile_card),
    ("reveal", run_chrome_reveal),
    ("reveal_card", run_chrome_reveal_card),
    ("reveal_stacking", run_chrome_reveal_stacking),
    ("conceal_focus", run_chrome_conceal_focus),
    ("page_input", run_chrome_page_input),
    ("reveal_reparent_focus", run_chrome_reveal_reparent_focus),
    ("corrupt_font", run_chrome_corrupt_font),
    ("crash_loops", run_chrome_crash_loops),
    ("restart", run_chrome_restart),
    ("double_restart_reload", run_chrome_double_restart_reload),
    ("double_reload", run_chrome_double_reload),
    ("replay_redirect", |_| run_replay_redirect()),
];

fn main() -> ExitCode {
    let require = std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1");
    let has_display = std::env::var_os("DISPLAY").is_some();
    if has_display && !require {
        // Un DISPLAY hérité peut être mort : le scénario ne dépend que de VIGIE_REQUIRE_X11.
        writeln!(
            std::io::stderr(),
            "scénario sauté : DISPLAY posé sans VIGIE_REQUIRE_X11=1"
        )
        .ok();
        return ExitCode::SUCCESS;
    }
    let only = match std::env::var("VIGIE_X11_ONLY") {
        Ok(name) => Some(name),
        Err(std::env::VarError::NotPresent) => None,
        Err(e) => {
            writeln!(std::io::stderr(), "VIGIE_X11_ONLY: {e}").ok();
            return ExitCode::FAILURE;
        }
    };
    let idle = std::env::var_os("VIGIE_CHROME_IDLE").is_some();
    let wm = std::env::var_os("VIGIE_X11_WM").is_some();
    if only.is_some() && (idle || wm) {
        writeln!(
            std::io::stderr(),
            "VIGIE_X11_ONLY cannot be combined with VIGIE_CHROME_IDLE or VIGIE_X11_WM"
        )
        .ok();
        return ExitCode::FAILURE;
    }
    match (X11Environment::check(), has_display) {
        (Ok(env), true) if idle => finish("chrome idle scenario failed:", run_chrome_idle(env)),
        (Ok(env), true) if wm => finish(
            "openbox scenario failed:",
            run_chrome_wm(&env).and_then(|()| run_chrome_reveal_wm(&env)),
        ),
        // Repeat one scenario on its own (flake measurements, #1220). With DISPLAY set and
        // without VIGIE_REQUIRE_X11=1 the run is skipped above and reports success.
        (Ok(env), true) if let Some(name) = only => {
            writeln!(
                std::io::stderr(),
                "VIGIE_X11_ONLY={name}: running one scenario"
            )
            .ok();
            finish(
                "single scenario failed:",
                SCENARIOS.iter().find(|(n, _)| *n == name).map_or_else(
                    || Err(format!("unknown VIGIE_X11_ONLY: {name}")),
                    |(_, run)| run(&env),
                ),
            )
        }
        (Ok(env), true) => match SCENARIOS
            .iter()
            .try_for_each(|(name, run)| run(&env).map_err(|e| format!("{name}: {e}")))
        {
            Ok(()) => finish("scénario moteur en échec :", run_engine(env)),
            Err(e) => finish("chrome scenario failed:", Err(e)),
        },
        (Err(e), false) if !require => {
            // Pas de display : une erreur typée, pas une panique.
            if matches!(
                e,
                EnvironmentError::GtkInit { .. } | EnvironmentError::NoDisplay
            ) {
                ExitCode::SUCCESS
            } else {
                writeln!(std::io::stderr(), "erreur inattendue : {e}").ok();
                ExitCode::FAILURE
            }
        }
        (result, _) => {
            writeln!(
                std::io::stderr(),
                "scénario en échec (display={has_display}, require={require}) : {result:?}"
            )
            .ok();
            ExitCode::FAILURE
        }
    }
}
