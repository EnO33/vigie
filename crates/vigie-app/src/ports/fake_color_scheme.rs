//! Fake [`ColorSchemeSource`]: scripted results.

use std::ops::ControlFlow;

use super::color_scheme::{ColorSchemeError, ColorSchemeSource, SchemeSink};
use crate::appearance::ColorScheme;

type SchemeResult = Result<ColorScheme, ColorSchemeError>;

pub(crate) struct FakeColorSchemeSource {
    first: Option<SchemeResult>,
    scripted: Vec<SchemeResult>,
}

impl FakeColorSchemeSource {
    pub(crate) const fn new(first: Option<SchemeResult>, scripted: Vec<SchemeResult>) -> Self {
        Self { first, scripted }
    }
}

impl ColorSchemeSource for FakeColorSchemeSource {
    fn follow(self: Box<Self>, mut sink: SchemeSink) -> Option<SchemeResult> {
        for r in self.scripted {
            if sink(r) == ControlFlow::Break(()) {
                break;
            }
        }
        self.first
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const SCRIPT: [SchemeResult; 3] = [
        Ok(ColorScheme::Dark),
        Err(ColorSchemeError::Timeout),
        Ok(ColorScheme::Light),
    ];

    fn run(
        first: Option<SchemeResult>,
        stop_at: usize,
    ) -> (Option<SchemeResult>, Vec<SchemeResult>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let sink: SchemeSink = Box::new(move |r| {
            let mut v = log.lock().unwrap();
            v.push(r);
            if v.len() >= stop_at {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        let out = Box::new(FakeColorSchemeSource::new(first, SCRIPT.to_vec())).follow(sink);
        let got = seen.lock().unwrap().clone();
        (out, got)
    }

    #[test]
    fn sink_receives_all_results_in_order() {
        let (first, got) = run(Some(SCRIPT[0]), usize::MAX);
        assert_eq!(first, Some(SCRIPT[0]));
        assert_eq!(got, SCRIPT.to_vec());
    }

    #[test]
    fn break_stops_following() {
        let (_, got) = run(Some(SCRIPT[0]), 1);
        assert_eq!(got, vec![SCRIPT[0]]);
    }

    #[test]
    fn unknown_first_returns_none_but_sink_still_fed() {
        let (first, got) = run(None, usize::MAX);
        assert_eq!(first, None);
        assert_eq!(got.len(), 3);
    }
}
