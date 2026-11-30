//! Scénarios X11 sur le thread principal (GTK l'exige), sans harnais (ADR-0005 §7).

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tao::dpi::PhysicalSize;
use tao::event_loop::EventLoop;
use tao::window::{Window, WindowBuilder};
use vigie_adapter_wry::{EnvironmentError, WryPageEngine, X11Environment};
use vigie_app::ports::{HistoryStep, PageEngine, PageEngineError, PageEvent, PageEventKind};
use vigie_domain::{PageTitle, TabId, TabStrip, WebUrl};

type Events = Rc<RefCell<Vec<PageEvent>>>;

const TIMEOUT: Duration = Duration::from_secs(10);

fn page(path: &str) -> &'static str {
    match path {
        "/file" => concat!(
            "<title>f</title><script>",
            "location = \"ftp://127.0.0.1:1/\";",
            "setTimeout(() => { document.title = location.href }, 500)",
            "</script>"
        ),
        "/hostile" => r#"<script>document.title = "a\u0001b\u202e  c"</script>"#,
        _ => "<title>Vigie test</title><p>ok</p>",
    }
}

/// Serveur local, une réponse par connexion, jamais d'accès externe.
fn serve() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0_u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned();
            let path = req.split_whitespace().nth(1).unwrap_or("/");
            let body = page(path);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).ok();
        }
    });
    Ok(port)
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

fn count(events: &Events, kind: &PageEventKind) -> usize {
    events.borrow().iter().filter(|e| &e.kind == kind).count()
}

fn check(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_owned()) }
}

fn url(port: u16, path: &str) -> Result<WebUrl, String> {
    WebUrl::parse(&format!("http://127.0.0.1:{port}{path}")).map_err(|e| e.to_string())
}

struct Fx {
    engine: WryPageEngine<Window>,
    events: Events,
    port: u16,
    t: TabId,
}

fn ok(r: Result<(), PageEngineError>) -> Result<(), String> {
    r.map_err(|err| err.to_string())
}

fn run_engine(env: X11Environment) -> Result<(), String> {
    let port = serve()?;
    let event_loop = EventLoop::new();
    let window: Window = WindowBuilder::new()
        .build(&event_loop)
        .map_err(|err| err.to_string())?;
    let events: Events = Rc::default();
    let sink = Rc::clone(&events);
    let engine = WryPageEngine::new(env, window, Rc::new(move |ev| sink.borrow_mut().push(ev)));
    let t = TabStrip::new()
        .open(url(port, "/")?)
        .map_err(|err| err.to_string())?;
    let mut fx = Fx {
        engine,
        events,
        port,
        t,
    };
    initial_and_load(&mut fx)?;
    history_and_reload(&mut fx)?;
    adversarial(&mut fx)?;
    closed_view(&mut fx)
}

fn initial_and_load(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
    } = fx;
    let t = *t;
    check(
        engine.resize(PhysicalSize::new(0, 0)).is_err(),
        "resize nul accepté",
    )?;
    // F4 : pas de chargement initial.
    ok(engine.create_view(t))?;
    ok(engine.resize(PhysicalSize::new(800, 600)))?;
    pump(Duration::from_secs(1), || false);
    check(events.borrow().is_empty(), "événement sans load")?;
    check(
        engine.create_view(t) == Err(PageEngineError::ViewAlreadyExists(t)),
        "double create_view",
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
        "ordre LoadStarted < LoadFinished au reload",
    )
}

/// `file:` refusé, titre hostile nettoyé.
fn adversarial(fx: &mut Fx) -> Result<(), String> {
    let Fx {
        engine,
        events,
        port,
        t,
    } = fx;
    let t = *t;
    events.borrow_mut().clear();
    ok(engine.load(t, &url(*port, "/file")?))?;
    check(
        pump(TIMEOUT, || has(events, &PageEventKind::LoadFinished)),
        "page /file",
    )?;
    // La navigation vers une cible refusée ne démarre aucun second chargement ;
    // la vue reste sur la page (son `location.href`, recopié dans le titre).
    let here = PageTitle::parse(url(*port, "/file")?.as_str()).map_err(|err| err.to_string())?;
    check(
        pump(TIMEOUT, || {
            has(events, &PageEventKind::TitleChanged(here.clone()))
        }),
        "la vue a quitté la page /file",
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
    )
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
    check(engine.close_view(t) == gone, "close après close")
}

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
    match (X11Environment::check(), has_display) {
        (Ok(env), true) => match run_engine(env) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                writeln!(std::io::stderr(), "scénario moteur en échec : {msg}").ok();
                ExitCode::FAILURE
            }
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
