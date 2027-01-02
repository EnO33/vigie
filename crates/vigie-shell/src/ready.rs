//! Marqueur de disponibilité `VIGIE_SPIKE_READY` (contrat de `tools/spike-moteur/measure.sh`).

use std::io::{self, Write};

use vigie_app::ports::PageEventKind;
use vigie_app::ui_command::{AiCommand, UiCommand};

use crate::events::ShellEvent;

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

/// Start of every shell line on stderr; the measurement scripts match on it.
pub(crate) const LINE_PREFIX: &str = "vigie-shell : ";
const AI_COMMAND: &str = "ai command received: ";

/// The measurement token of an AI command: a fixed word per variant, plus the provider for `Select`.
/// Exhaustive on purpose: a new variant must decide its token. Never the prompt text (principle 3).
pub(crate) fn ai_command_line(command: &AiCommand) -> String {
    let token = match command {
        AiCommand::Open => "open",
        AiCommand::Close => "close",
        AiCommand::Toggle => "toggle",
        AiCommand::Select(provider) => return format!("{AI_COMMAND}select {provider:?}"),
        AiCommand::Send(_) => "send",
        AiCommand::Stop => "stop",
        AiCommand::NewConversation => "new-conversation",
    };
    format!("{AI_COMMAND}{token}")
}

/// Writes the `--ready-marker` line of an AI command or interface notification to `out` when `enabled`; nothing otherwise.
///
/// `ai panel shown` means the panel is open and its box fits the viewport in the interface view, plus
/// one animation frame (the page sends nothing if the panel closes, a newer announcement replaces this one, or 10 s pass); `interface shown` means the
/// first tab list of each document is laid out, two animation frames later (again after a recovery reload).
/// Neither proves that the pixels reached the X server: that happens asynchronously.
pub(crate) fn log_ai_event(
    enabled: bool,
    event: &ShellEvent,
    out: &mut impl Write,
) -> io::Result<()> {
    if !enabled {
        return Ok(());
    }
    let line = match event {
        ShellEvent::Ui(Ok(UiCommand::Ai(command))) => ai_command_line(command),
        ShellEvent::Ui(Ok(UiCommand::AiPanelShown)) => "ai panel shown".to_owned(),
        ShellEvent::Ui(Ok(UiCommand::InterfaceShown)) => "interface shown".to_owned(),
        ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::RevealChord
        | ShellEvent::ChromeFocus(_)
        | ShellEvent::Pointer(_)
        | ShellEvent::PageInput
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Ai(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown => return Ok(()),
    };
    writeln!(out, "{LINE_PREFIX}{line}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::ai::{MessageText, ProviderKind};

    #[test]
    fn send_line_never_holds_the_prompt() {
        let text = MessageText::parse("W1TNESS-prompt-773");
        let line = text.map(|t| ai_command_line(&AiCommand::Send(t)));
        assert_eq!(line.as_deref(), Ok("ai command received: send"));
    }

    #[test]
    fn each_command_has_its_token() {
        let table = [
            (AiCommand::Open, "open"),
            (AiCommand::Close, "close"),
            (AiCommand::Toggle, "toggle"),
            (AiCommand::Select(ProviderKind::Ollama), "select Ollama"),
            (AiCommand::Select(ProviderKind::OpenAi), "select OpenAi"),
            (AiCommand::Stop, "stop"),
            (AiCommand::NewConversation, "new-conversation"),
        ];
        for (command, token) in table {
            assert_eq!(
                ai_command_line(&command),
                format!("ai command received: {token}")
            );
        }
    }

    fn logged(enabled: bool, event: &ShellEvent) -> String {
        let mut out = Vec::new();
        assert!(log_ai_event(enabled, event, &mut out).is_ok());
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn the_panel_shown_line_follows_the_flag() {
        let event = ShellEvent::Ui(Ok(UiCommand::AiPanelShown));
        assert_eq!(logged(true, &event), "vigie-shell : ai panel shown\n");
        assert_eq!(logged(false, &event), "");
    }

    #[test]
    fn the_interface_shown_line_follows_the_flag() {
        let event = ShellEvent::Ui(Ok(UiCommand::InterfaceShown));
        assert_eq!(logged(true, &event), "vigie-shell : interface shown\n");
        assert_eq!(logged(false, &event), "");
    }

    #[test]
    fn an_ai_event_is_written_when_enabled() {
        let event = ShellEvent::Ui(Ok(UiCommand::Ai(AiCommand::Open)));
        assert_eq!(
            logged(true, &event),
            "vigie-shell : ai command received: open\n"
        );
    }

    #[test]
    fn an_ai_event_is_not_written_when_disabled() {
        let event = ShellEvent::Ui(Ok(UiCommand::Ai(AiCommand::Open)));
        assert_eq!(logged(false, &event), "");
    }

    #[test]
    fn another_event_is_never_written() {
        assert_eq!(logged(true, &ShellEvent::Shutdown), "");
    }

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
