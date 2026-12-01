//! Measurement helper for story #169 (not shipped in the binary).
//!
//! `measure_history gen <db> <n>`: creates `<db>` with `n` titled entries (ADR-0008 §5 schema).
//! `measure_history record <db> <n>`: times `n` `record_visit` calls, prints min/p95/max in microseconds.

use std::io::{Write, stdout};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use vigie_adapter_sqlite::SqliteHistory;
use vigie_app::ports::History;
use vigie_domain::{HistoryUrl, PageTitle, VisitTime, WebUrl};

fn url(i: u64) -> Option<HistoryUrl> {
    HistoryUrl::from_web_url(&WebUrl::parse(&format!("https://filler{i}.test/page")).ok()?).ok()
}

fn generate(db: &Path, n: u64) -> Option<()> {
    let mut history = SqliteHistory::open(db).ok()?;
    for i in 0..n {
        let u = url(i)?;
        history.record_visit(&u, VisitTime::from_millis(i)).ok()?;
        history
            .set_title(&u, &PageTitle::parse(&format!("filler {i}")).ok()?)
            .ok()?;
    }
    Some(())
}

fn record(db: &Path, n: u64) -> Option<String> {
    let mut history = SqliteHistory::open(db).ok()?;
    let mut micros = Vec::new();
    for i in 0..n {
        // Distinct hosts from `gen`, so every call inserts a new row (the costlier path).
        let u =
            HistoryUrl::from_web_url(&WebUrl::parse(&format!("https://visit{i}.test/page")).ok()?)
                .ok()?;
        let start = Instant::now();
        history.record_visit(&u, VisitTime::from_millis(i)).ok()?;
        micros.push(start.elapsed().as_micros());
    }
    micros.sort_unstable();
    let last = micros.len().checked_sub(1)?;
    // Nearest-rank p95: ceil(0.95 * len) - 1.
    let p95 = micros.len().checked_mul(95)?.div_ceil(100).checked_sub(1)?;
    Some(format!(
        "record_visits={n} record_min_us={} record_p95_us={} record_max_us={}",
        micros.first()?,
        micros.get(p95)?,
        micros.get(last)?,
    ))
}

fn run(args: &[String]) -> Option<String> {
    match args {
        [cmd, db, n] if cmd == "gen" => {
            generate(Path::new(db), n.parse().ok()?)?;
            Some(format!("generated={n}"))
        }
        [cmd, db, n] if cmd == "record" => record(Path::new(db), n.parse().ok()?),
        _ => None,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Some(line) if writeln!(stdout(), "{line}").is_ok() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
