//! Opening and closing the AI panel as the loop decides it: the panel flag, the first-open
//! provider preselection and the layout state to apply. Drawn by the caller, so it runs
//! without a window.

use vigie_app::ai_panel::AiPanel;
use vigie_app::layout::PanelState;
use vigie_app::ports::Settings;
use vigie_app::ui_command::{AiCommand, UiCommand};

use crate::events::ShellEvent;

/// What the caller does after an open or a close.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Dock {
    /// The layout state to apply.
    pub state: PanelState,
    /// Which view takes the focus.
    pub focus: Focus,
}

/// Which view takes the focus after an open or a close; one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    /// Neither moves.
    Keep,
    /// The page view takes it back.
    Page,
    /// The interface view takes it (the panel opened from the keyboard chord, so its message
    /// field can be typed in).
    Interface,
}

/// Opens or closes the panel; anything else comes back. `default_read` is false until the
/// first open has read the default provider (file only, once per session).
pub(crate) fn dock_step(
    panel: &mut AiPanel,
    default_read: &mut bool,
    settings: &impl Settings,
    event: ShellEvent,
) -> Result<Dock, ShellEvent> {
    match event {
        ShellEvent::Ui(Ok(UiCommand::Ai(command @ (AiCommand::Open | AiCommand::Toggle)))) => {
            if command == AiCommand::Toggle && panel.is_open() {
                return Ok(close(panel));
            }
            if !std::mem::replace(default_read, true) {
                match settings.ai_default_provider() {
                    Ok(Some(provider)) => panel.select(Some(provider)),
                    Ok(None) => {}
                    Err(error) => {
                        crate::report(&error);
                        panel.settings_invalid();
                    }
                }
            }
            panel.set_open(true);
            Ok(Dock {
                state: PanelState::Open,
                focus: if command == AiCommand::Toggle {
                    Focus::Interface
                } else {
                    Focus::Keep
                },
            })
        }
        ShellEvent::Ui(Ok(UiCommand::Ai(AiCommand::Close))) => Ok(Dock {
            // The Close button already put the focus back on the AI open button.
            focus: Focus::Keep,
            ..close(panel)
        }),
        other @ (ShellEvent::Page(_)
        | ShellEvent::Ui(_)
        | ShellEvent::Ai(_)
        | ShellEvent::Keys(..)
        | ShellEvent::PanelKeys(_)
        | ShellEvent::RevealChord
        | ShellEvent::ChromeFocus(_)
        | ShellEvent::KeysStopped
        | ShellEvent::ChromeLost
        | ShellEvent::ChromeReloadDue(_)
        | ShellEvent::Scheme(_)
        | ShellEvent::Shutdown) => Err(other),
    }
}

/// Closes the panel and sends the focus back to the page view (the Close button overrides this
/// and keeps it in the interface).
pub(crate) fn close(panel: &mut AiPanel) -> Dock {
    panel.set_open(false);
    Dock {
        state: PanelState::Closed,
        focus: Focus::Page,
    }
}

/// The layout state a resize applies: the panel's own.
pub(crate) fn wanted(panel: &AiPanel) -> PanelState {
    if panel.is_open() {
        PanelState::Open
    } else {
        PanelState::Closed
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use vigie_app::ai::ProviderKind;
    use vigie_app::ai_panel::AiNotice;
    use vigie_app::ports::SettingsError;

    use super::*;

    fn cmd(c: AiCommand) -> ShellEvent {
        ShellEvent::Ui(Ok(UiCommand::Ai(c)))
    }

    struct Counting(Cell<u32>, Result<Option<ProviderKind>, SettingsError>);

    impl Settings for Counting {
        fn ai_default_provider(&self) -> Result<Option<ProviderKind>, SettingsError> {
            self.0.set(self.0.get().saturating_add(1));
            self.1
        }
        fn search_engine(&self) -> Result<Option<vigie_domain::SearchEngine>, SettingsError> {
            Ok(None)
        }
        fn history_enabled(&self) -> Result<bool, SettingsError> {
            Ok(true)
        }
        fn ai_model(
            &self,
            _: ProviderKind,
        ) -> Result<Option<vigie_app::ai::ModelName>, SettingsError> {
            Ok(None)
        }
        fn ollama_endpoint(&self) -> Result<Option<vigie_domain::OllamaEndpoint>, SettingsError> {
            Ok(None)
        }
    }

    #[test]
    fn the_panel_shown_notification_passes_the_dock_step_untouched() {
        let (mut p, mut read) = (AiPanel::new(None), false);
        let s = Counting(Cell::new(0), Ok(None));
        let event = ShellEvent::Ui(Ok(UiCommand::AiPanelShown));
        assert!(matches!(
            dock_step(&mut p, &mut read, &s, event),
            Err(ShellEvent::Ui(Ok(UiCommand::AiPanelShown)))
        ));
        assert!(!p.is_open());
        assert!(!read);
        assert_eq!(s.0.get(), 0);
    }

    #[test]
    fn open_shows_the_panel_and_close_hides_it_and_keeps_the_focus_in_the_interface() {
        let (mut p, mut read) = (AiPanel::new(None), false);
        let s = Counting(Cell::new(0), Ok(None));
        let opened = dock_step(&mut p, &mut read, &s, cmd(AiCommand::Open)).unwrap();
        assert_eq!(
            opened,
            Dock {
                state: PanelState::Open,
                focus: Focus::Keep
            }
        );
        assert!(p.is_open());
        assert_eq!(wanted(&p), PanelState::Open);
        let closed = dock_step(&mut p, &mut read, &s, cmd(AiCommand::Close)).unwrap();
        assert_eq!(
            closed,
            Dock {
                state: PanelState::Closed,
                focus: Focus::Keep
            }
        );
        assert_eq!(wanted(&p), PanelState::Closed);
    }

    #[test]
    fn toggle_opens_with_the_interface_focused_then_closes_with_the_page_focused() {
        let (mut p, mut read) = (AiPanel::new(None), false);
        let s = Counting(Cell::new(0), Ok(None));
        let opened = dock_step(&mut p, &mut read, &s, cmd(AiCommand::Toggle)).unwrap();
        assert_eq!(
            opened,
            Dock {
                state: PanelState::Open,
                focus: Focus::Interface
            }
        );
        assert!(p.is_open());
        let closed = dock_step(&mut p, &mut read, &s, cmd(AiCommand::Toggle)).unwrap();
        assert_eq!(
            closed,
            Dock {
                state: PanelState::Closed,
                focus: Focus::Page
            }
        );
        assert!(!p.is_open());
    }

    #[test]
    fn the_default_provider_is_read_once_and_preselected() {
        let s = Counting(Cell::new(0), Ok(Some(ProviderKind::Ollama)));
        let (mut p, mut read) = (AiPanel::new(None), false);
        for c in [AiCommand::Open, AiCommand::Close, AiCommand::Open] {
            dock_step(&mut p, &mut read, &s, cmd(c)).unwrap();
        }
        assert_eq!(s.0.get(), 1);
        assert_eq!(p.selected(), Some(ProviderKind::Ollama));
    }

    #[test]
    fn no_default_preselects_nothing() {
        let s = Counting(Cell::new(0), Ok(None));
        let (mut p, mut read) = (AiPanel::new(None), false);
        dock_step(&mut p, &mut read, &s, cmd(AiCommand::Open)).unwrap();
        assert_eq!(p.selected(), None);
        assert_eq!(p.view().notice, Some(AiNotice::ChooseProvider));
    }

    #[test]
    fn an_invalid_file_preselects_nothing_and_says_so_once() {
        let s = Counting(Cell::new(0), Err(SettingsError::Malformed));
        let (mut p, mut read) = (AiPanel::new(None), false);
        dock_step(&mut p, &mut read, &s, cmd(AiCommand::Open)).unwrap();
        assert_eq!(p.selected(), None);
        assert_eq!(p.view().notice, Some(AiNotice::SettingsInvalid));
        dock_step(&mut p, &mut read, &s, cmd(AiCommand::Open)).unwrap();
        assert_eq!(s.0.get(), 1);
    }

    #[test]
    fn a_forced_close_is_a_close() {
        let mut p = AiPanel::new(None);
        p.set_open(true);
        assert_eq!(
            close(&mut p),
            Dock {
                state: PanelState::Closed,
                focus: Focus::Page
            }
        );
        assert!(!p.is_open());
    }

    #[test]
    fn only_an_open_has_the_open_state() {
        let state = |c, mut p: AiPanel| {
            dock_step(
                &mut p,
                &mut false,
                &Counting(Cell::new(0), Ok(None)),
                cmd(c),
            )
            .map(|d| d.state)
            .ok()
        };
        assert_eq!(
            state(AiCommand::Open, AiPanel::new(None)),
            Some(PanelState::Open)
        );
        assert_eq!(
            state(AiCommand::Toggle, AiPanel::new(None)),
            Some(PanelState::Open)
        );
        let mut open = AiPanel::new(None);
        open.set_open(true);
        assert_eq!(state(AiCommand::Toggle, open), Some(PanelState::Closed));
        assert_eq!(
            state(AiCommand::Close, AiPanel::new(None)),
            Some(PanelState::Closed)
        );
    }

    #[test]
    fn other_events_come_back() {
        let (mut p, mut read) = (AiPanel::new(None), false);
        let s = Counting(Cell::new(0), Ok(None));
        assert!(dock_step(&mut p, &mut read, &s, cmd(AiCommand::Stop)).is_err());
        assert!(dock_step(&mut p, &mut read, &s, ShellEvent::Shutdown).is_err());
        assert!(!read);
    }
}
