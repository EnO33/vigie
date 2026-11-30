//! Scénarios X11 sur le thread principal (GTK l'exige), sans harnais (ADR-0005 §7).

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gtk::prelude::{Cast, ContainerExt};
use tao::event_loop::EventLoop;
use tao::window::{Window, WindowBuilder};
use vigie_adapter_wry::{EnvironmentError, WryPageEngine, X11Environment};
use vigie_app::ports::{
    HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind,
};
use vigie_domain::{PageTitle, TabId, TabStrip, WebUrl};
use webkit2gtk::glib::{LogLevels, ObjectExt, log_set_always_fatal};
use webkit2gtk::{SettingsExt, WebViewExt};

type Events = Rc<RefCell<Vec<PageEvent>>>;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Le serveur local a reçu le `POST /pinged` d'un `<a ping>`.
static PINGED: AtomicBool = AtomicBool::new(false);

fn page(path: &str) -> &'static str {
    match path {
        "/file" => concat!(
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
            if req.starts_with("POST /pinged") {
                PINGED.store(true, Ordering::SeqCst);
            }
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
    settings_before_load(&mut fx)?;
    initial_and_load(&mut fx)?;
    history_and_reload(&mut fx)?;
    adversarial(&mut fx)?;
    hardening(&mut fx)?;
    self_closed_view(&mut fx)?;
    visibility_and_area(&mut fx)?;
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
    // F4 : pas de chargement initial.
    ok(engine.create_view(t))?;
    ok(engine.set_page_area(PageArea::new(0, 0, 800, 600).map_err(|e| e.to_string())?))?;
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

/// Pids enfants du processus de test, via `/proc/self/task/*/children`.
fn child_pids() -> Vec<String> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    tasks
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|c| c.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .collect()
}

/// `comm` est tronqué à 15 caractères par le noyau (`WebKitWebProces`).
fn kill_web_process() -> Result<(), String> {
    let pids = child_pids();
    let pid = pids
        .iter()
        .find(|p| {
            std::fs::read_to_string(format!("/proc/{p}/comm"))
                .is_ok_and(|c| c.trim() == "WebKitWebProces")
        })
        .ok_or_else(|| format!("WebKitWebProcess introuvable parmi {pids:?}"))?;
    let status = std::process::Command::new("kill")
        .args(["-9", pid])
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
    // Hyperlink auditing : `set_enable_hyperlink_auditing(false)` est sans effet (WebKitGTK 2.54.3),
    // le `ping` part. Valeur observée fixée ici ; la valeur attendue relève de l'architecte (#49, critère 3).
    ok(engine.load(t, &url(*port, "/ping")?))?;
    check(
        pump(TIMEOUT, || PINGED.load(Ordering::SeqCst)),
        "ping non reçu : le comportement observé a changé, réviser #49 critère 3",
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

/// Les réglages sont posés dès `create_view`, avant tout `load`.
fn settings_before_load(fx: &mut Fx) -> Result<(), String> {
    let t = TabStrip::new()
        .open(url(fx.port, "/")?)
        .map_err(|e| e.to_string())?;
    ok(fx.engine.create_view(t))?;
    let wv = webviews().into_iter().next().ok_or("vue introuvable")?;
    check(wv.settings().is_some(), "pas de réglages")?;
    // WebKitGTK 2.54.3 : DNS prefetching et hyperlink auditing sont dépréciés, leurs getters ne
    // prouvent rien. Effet réel non vérifié, critère 3 de #49 à amender.
    ok(fx.engine.close_view(t))
}

/// Une page qui se ferme (`window.close()`, wry détruit la vue) puis `close_view` : ni CRITICAL
/// `GLib` (rendu fatal ici), ni `RendererLost` pour l'onglet fermé.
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
    log_set_always_fatal(LogLevels::LEVEL_ERROR | LogLevels::LEVEL_CRITICAL);
    ok(fx.engine.close_view(t2))?;
    // Un rendu signalé perdu pendant la destruction de la vue ne doit plus remonter : la
    // déconnexion précède `destroy`.
    let known = webviews();
    ok(fx.engine.create_view(t2))?;
    let created = webviews()
        .into_iter()
        .find(|w| !known.contains(w))
        .ok_or("vue t2 introuvable")?;
    gtk::prelude::WidgetExt::connect_destroy(&created, |w| {
        w.emit_by_name::<()>(
            "web-process-terminated",
            &[&webkit2gtk::WebProcessTerminationReason::Crashed],
        );
    });
    ok(fx.engine.close_view(t2))?;
    pump(Duration::from_secs(1), || false);
    check(
        fx.events
            .borrow()
            .iter()
            .all(|e| !(e.tab == t2 && e.kind == PageEventKind::RendererLost)),
        "RendererLost pour un onglet fermé",
    )
}

/// `show_view`, `hide_view` et `set_page_area` agissent sur la vraie `WebKitWebView`.
fn visibility_and_area(fx: &mut Fx) -> Result<(), String> {
    let mut strip = TabStrip::new();
    strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let t3 = strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let engine = &mut fx.engine;
    let unknown = Err(PageEngineError::UnknownView(t3));
    check(engine.show_view(t3) == unknown, "show_view inconnue")?;
    check(engine.hide_view(t3) == unknown, "hide_view inconnue")?;
    let known = webviews();
    ok(engine.create_view(t3))?;
    let wv = webviews()
        .into_iter()
        .find(|w| !known.contains(w))
        .ok_or("vue t3 introuvable")?;
    check(
        !gtk::prelude::WidgetExt::is_visible(&wv),
        "vue visible avant show_view",
    )?;
    // Le conteneur X doit être démappé, pas seulement le widget (sinon rectangle noir).
    let viewable = |w: &webkit2gtk::WebView| {
        gtk::prelude::WidgetExt::toplevel(w)
            .and_then(|t| gtk::prelude::WidgetExt::window(&t))
            .is_some_and(|g| g.is_visible())
    };
    check(
        pump(TIMEOUT, || !viewable(&wv)),
        "fenêtre X11 mappée avant show_view",
    )?;
    ok(engine.hide_view(t3))?;
    check(
        !gtk::prelude::WidgetExt::is_visible(&wv),
        "hide_view sans effet",
    )?;
    ok(engine.show_view(t3))?;
    check(
        pump(TIMEOUT, || viewable(&wv)),
        "fenêtre X11 non mappée après show_view",
    )?;
    check(
        gtk::prelude::WidgetExt::is_visible(&wv),
        "show_view sans effet",
    )?;
    let area = PageArea::new(300, 0, 500, 400).map_err(|e| e.to_string())?;
    ok(engine.set_page_area(area))?;
    check(
        pump(TIMEOUT, || {
            let a = gtk::prelude::WidgetExt::allocation(&wv);
            (a.width(), a.height()) == (500, 400)
        }),
        &format!(
            "zone des pages non appliquée : {:?}",
            gtk::prelude::WidgetExt::allocation(&wv)
        ),
    )?;
    // Géométrie de la fenêtre X11 enfant que wry déplace (celle que lit `WebView::bounds()`).
    let wide = PageArea::new(300, 0, 724, 768).map_err(|e| e.to_string())?;
    ok(engine.set_page_area(wide))?;
    let geometry = |w: &webkit2gtk::WebView| {
        gtk::prelude::WidgetExt::toplevel(w)
            .and_then(|t| gtk::prelude::WidgetExt::window(&t))
            .map(|g| g.geometry())
    };
    check(
        pump(TIMEOUT, || geometry(&wv) == Some((300, 0, 724, 768))),
        &format!("géométrie X11 inattendue : {:?}", geometry(&wv)),
    )?;
    ok(engine.close_view(t3))?;
    show_one_of_two(fx)
}

/// `show_view(a)`, `hide_view(a)`, `show_view(b)` : seule `b` reste visible.
fn show_one_of_two(fx: &mut Fx) -> Result<(), String> {
    // Les deux premiers identifiants sont ceux de `fx.t` et de la vue précédente.
    let mut strip = TabStrip::new();
    for _ in 0..2 {
        strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    }
    let a = strip.open(url(fx.port, "/")?).map_err(|e| e.to_string())?;
    let b = strip.open(url(fx.port, "/b")?).map_err(|e| e.to_string())?;
    let engine = &mut fx.engine;
    let known = webviews();
    ok(engine.create_view(a))?;
    let wa = webviews()
        .into_iter()
        .find(|w| !known.contains(w))
        .ok_or("vue a introuvable")?;
    let before_b = webviews();
    ok(engine.create_view(b))?;
    let wb = webviews()
        .into_iter()
        .find(|w| !before_b.contains(w))
        .ok_or("vue b introuvable")?;
    ok(engine.show_view(a))?;
    ok(engine.hide_view(a))?;
    ok(engine.show_view(b))?;
    let visible = |w: &webkit2gtk::WebView| gtk::prelude::WidgetExt::is_visible(w);
    check(visible(&wb) && !visible(&wa), "seule b doit être visible")?;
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
