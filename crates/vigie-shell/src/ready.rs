//! Marqueur de disponibilité `VIGIE_SPIKE_READY` (contrat de `tools/spike-moteur/measure.sh`).

use std::io::{self, Write};

use vigie_app::ports::PageEventKind;

/// Décide quand émettre le marqueur : au plus une fois.
#[derive(Debug)]
pub(crate) struct ReadyMarker {
    pending: bool,
}

impl ReadyMarker {
    pub(crate) fn new(enabled: bool) -> Self {
        Self { pending: enabled }
    }

    /// Sans URL rien ne se charge : la vue créée est l'état prêt.
    pub(crate) fn on_start(&mut self, has_url: bool) -> bool {
        self.fire_if(!has_url)
    }

    /// Avec une URL, le premier `LoadFinished` est l'état prêt.
    pub(crate) fn on_event(&mut self, kind: &PageEventKind) -> bool {
        self.fire_if(*kind == PageEventKind::LoadFinished)
    }

    fn fire_if(&mut self, condition: bool) -> bool {
        let fire = self.pending && condition;
        if fire {
            self.pending = false;
        }
        fire
    }
}

/// Écrit le marqueur seul sur une ligne et vide le tampon.
pub(crate) fn emit(out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "VIGIE_SPIKE_READY")?;
    out.flush()
}

/// Émet sur stdout ; un échec d'écriture n'a nulle part où être signalé.
pub(crate) fn emit_stdout() {
    emit(&mut io::stdout()).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_url_fires_at_start_only() {
        let mut marker = ReadyMarker::new(true);
        assert!(marker.on_start(false));
        assert!(!marker.on_start(false));
        assert!(!marker.on_event(&PageEventKind::LoadFinished));
    }

    #[test]
    fn with_url_waits_for_first_load_finished() {
        let mut marker = ReadyMarker::new(true);
        assert!(!marker.on_start(true));
        assert!(!marker.on_event(&PageEventKind::LoadStarted));
        assert!(marker.on_event(&PageEventKind::LoadFinished));
        assert!(!marker.on_event(&PageEventKind::LoadFinished));
    }

    #[test]
    fn disabled_never_fires() {
        let mut marker = ReadyMarker::new(false);
        assert!(!marker.on_start(false));
        assert!(!marker.on_start(true));
        assert!(!marker.on_event(&PageEventKind::LoadFinished));
    }

    #[test]
    fn emit_writes_one_line() {
        let mut out = Vec::new();
        assert!(emit(&mut out).is_ok());
        assert_eq!(out, b"VIGIE_SPIKE_READY\n");
    }
}
