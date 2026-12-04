//! Événements de la boucle et projection affichée : logique pure, testable sans display.

use vigie_adapter_wry::UiMessageError;
use vigie_app::address_bar::AddressBar;
use vigie_app::browse::{BrowseError, Browser, HistoryStatus};
use vigie_app::history_view::HistoryView;
use vigie_app::keys_view::KeysView;
use vigie_app::ports::{HistoryError, PageEngine, PageEvent};
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::{KeyCommand, UiCommand};

/// Ce qui réveille la boucle : le moteur de pages ou l'interface.
#[derive(Debug)]
pub(crate) enum ShellEvent {
    /// Notification d'une vue de page.
    Page(PageEvent),
    /// Message de la barre, déjà décodé (ou rejeté).
    Ui(Result<UiCommand, UiMessageError>),
    /// Answer of the keychain worker.
    Keys(KeysView),
    /// A termination signal arrived: leave the loop.
    Shutdown,
}

/// What the UI thread does with an "AI keys" event.
#[derive(Debug)]
pub(crate) enum KeysAction {
    /// Hand the command to the keychain worker.
    Send(KeyCommand),
    /// Hide the view.
    Hide,
    /// Show the worker's answer.
    Show(KeysView),
}

/// Splits the "AI keys" events off; anything else comes back for [`apply`]. `Close` never
/// reaches the worker: the UI thread hides the view itself.
pub(crate) fn keys_action(event: ShellEvent) -> Result<KeysAction, ShellEvent> {
    match event {
        ShellEvent::Ui(Ok(UiCommand::Keys(KeyCommand::Close))) => Ok(KeysAction::Hide),
        ShellEvent::Ui(Ok(UiCommand::Keys(command))) => Ok(KeysAction::Send(command)),
        ShellEvent::Keys(view) => Ok(KeysAction::Show(view)),
        other @ (ShellEvent::Page(_) | ShellEvent::Ui(_) | ShellEvent::Shutdown) => Err(other),
    }
}

/// What the loop does after [`keys_action`], given whether the view is open.
#[derive(Debug)]
pub(crate) enum KeysStep {
    /// Queue the command on the worker.
    Send(KeyCommand),
    /// Draw the view, or hide it for `None`.
    Render(Option<KeysView>),
    /// Nothing to do.
    Ignore,
}

/// Tracks whether the view is open, so a late worker answer cannot reopen a closed view.
/// Without a worker (`has_worker` false) a command is never queued: the view answers
/// "keychain unavailable" at once.
pub(crate) fn keys_step(open: &mut bool, action: KeysAction, has_worker: bool) -> KeysStep {
    match action {
        KeysAction::Send(_) if !has_worker => {
            *open = true;
            KeysStep::Render(Some(crate::keys::unavailable_view()))
        }
        KeysAction::Send(command) => {
            *open = true;
            KeysStep::Send(command)
        }
        KeysAction::Hide => {
            *open = false;
            KeysStep::Render(None)
        }
        KeysAction::Show(_) if !*open => KeysStep::Ignore,
        KeysAction::Show(view) => KeysStep::Render(Some(view)),
    }
}

/// Échec du traitement d'un événement ; la boucle le journalise et continue.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EventError {
    /// Message de l'interface rejeté (sans son contenu).
    #[error(transparent)]
    Message(#[from] UiMessageError),
    /// Échec du cas d'usage.
    #[error(transparent)]
    Browse(#[from] BrowseError),
}

/// Applique l'événement au navigateur.
///
/// # Errors
///
/// [`EventError`] : message invalide ou échec du cas d'usage.
pub(crate) fn apply(
    browser: &mut Browser,
    engine: &mut dyn PageEngine,
    event: ShellEvent,
) -> Result<(), EventError> {
    match event {
        ShellEvent::Page(event) => browser.on_page_event(engine, event)?,
        // Saisie refusée : une notice dans la barre, pas une erreur (ADR-0007 §4).
        ShellEvent::Ui(Err(UiMessageError::InputTooLong)) => browser.input_too_long(),
        ShellEvent::Ui(command) => browser.handle(engine, command?)?,
        // `Keys` is routed by `keys_action` before `apply`, `Shutdown` is handled by the loop
        // itself; nothing for the browser.
        ShellEvent::Keys(_) | ShellEvent::Shutdown => {}
    }
    Ok(())
}

/// Derniers onglets, dernière barre d'URL et dernier titre effectivement affichés.
#[derive(Debug, Default)]
pub(crate) struct Shown {
    rows: Option<Vec<TabRow>>,
    bar: Option<AddressBar>,
    title: Option<String>,
    history: Option<HistoryView>,
    status: HistoryStatus,
}

impl Shown {
    /// N'appelle `render` / `set_title` que si la valeur diffère de la dernière affichée ;
    /// un rendu en échec n'est pas mémorisé, donc retenté au prochain événement.
    ///
    /// # Errors
    ///
    /// Celle de `render`.
    pub(crate) fn refresh<E>(
        &mut self,
        browser: &Browser,
        render: impl FnOnce(&[TabRow], &AddressBar) -> Result<(), E>,
        set_title: impl FnOnce(&str),
    ) -> Result<(), E> {
        let title = browser.window_title();
        if self.title.as_ref() != Some(&title) {
            set_title(&title);
            self.title = Some(title);
        }
        let (rows, bar) = (browser.tab_bar(), browser.address_bar());
        if self.rows.as_ref() != Some(&rows) || self.bar.as_ref() != Some(&bar) {
            render(&rows, &bar)?;
            self.rows = Some(rows);
            self.bar = Some(bar);
        }
        Ok(())
    }

    /// Calls `render` only if the history panel changed (a failed render is retried), and
    /// `on_unavailable` once per transition of the status to `Unavailable`.
    ///
    /// # Errors
    ///
    /// That of `render`.
    pub(crate) fn refresh_history<E>(
        &mut self,
        browser: &Browser,
        render: impl FnOnce(Option<&HistoryView>) -> Result<(), E>,
        on_unavailable: impl FnOnce(HistoryError),
    ) -> Result<(), E> {
        let status = browser.history_status();
        if let HistoryStatus::Unavailable(error) = status
            && self.status != status
        {
            on_unavailable(error);
        }
        self.status = status;
        let view = browser.history_view();
        if self.history != view {
            render(view.as_ref())?;
            self.history = view;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use vigie_adapter_wry::decode;
    use vigie_app::ports::{HistoryStep, PageEngineError};
    use vigie_domain::{TabId, WebUrl};

    use super::*;

    struct Fake;

    impl PageEngine for Fake {
        fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn load(&mut self, _: TabId, _: &WebUrl) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
            Ok(())
        }
        fn set_page_area(&mut self, _: vigie_app::ports::PageArea) -> Result<(), PageEngineError> {
            Ok(())
        }
    }

    #[test]
    fn ui_commands_open_activate_and_close_tabs() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let first = browser.open_blank(&mut engine).unwrap();
        apply(
            &mut browser,
            &mut engine,
            ShellEvent::Ui(Ok(UiCommand::NewTab)),
        )
        .unwrap();
        assert_eq!(browser.tab_bar().len(), 2);
        apply(
            &mut browser,
            &mut engine,
            ShellEvent::Ui(Ok(UiCommand::Activate(first))),
        )
        .unwrap();
        assert!(browser.tab_bar().first().is_some_and(|r| r.active));
        for row in browser.tab_bar() {
            apply(
                &mut browser,
                &mut engine,
                ShellEvent::Ui(Ok(UiCommand::Close(row.id))),
            )
            .unwrap();
        }
        assert_eq!(browser.tab_bar().len(), 0);
        assert_eq!(browser.window_title(), "Vigie");
    }

    /// Chemin de l'IPC : texte brut de la vue → `decode` de l'adaptateur → `apply`.
    #[test]
    fn raw_ipc_messages_open_then_activate_the_first_tab() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let first = browser.open_blank(&mut engine).unwrap();
        for raw in [
            r#"{"cmd":"new_tab"}"#.to_owned(),
            format!(r#"{{"cmd":"activate","tab":{}}}"#, first.get()),
        ] {
            apply(&mut browser, &mut engine, ShellEvent::Ui(decode(&raw))).unwrap();
        }
        let rows = browser.tab_bar();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().filter(|r| r.active).count(), 1);
        assert!(rows.first().is_some_and(|r| r.active && r.id == first));
    }

    #[test]
    fn invalid_message_is_an_error_and_changes_nothing() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let err = UiMessageError::Malformed;
        let shown = apply(&mut browser, &mut engine, ShellEvent::Ui(Err(err)));
        assert!(matches!(shown, Err(EventError::Message(_))));
        assert_eq!(browser.tab_bar().len(), 0);
    }

    #[test]
    fn refresh_renders_and_titles_only_on_change() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let (renders, titles) = (Cell::new(0), Cell::new(0));
        let mut refresh = |current: &Browser| {
            shown
                .refresh(
                    current,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| titles.set(titles.get() + 1),
                )
                .unwrap();
        };
        refresh(&browser);
        refresh(&browser);
        assert_eq!((renders.get(), titles.get()), (1, 1));
        browser.open_blank(&mut engine).unwrap();
        refresh(&browser);
        assert_eq!(renders.get(), 2);
    }

    #[test]
    fn failed_render_is_retried() {
        let (browser, mut shown) = (Browser::new(), Shown::default());
        assert!(shown.refresh(&browser, |_, _| Err(()), |_| {}).is_err());
        let ok = Cell::new(false);
        shown
            .refresh(
                &browser,
                |_, _| {
                    ok.set(true);
                    Ok::<(), ()>(())
                },
                |_| {},
            )
            .unwrap();
        assert!(ok.get());
    }

    #[test]
    fn url_change_without_label_change_renders_again() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let tab = browser.open_blank(&mut engine).unwrap();
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser| {
            shown
                .refresh(
                    b,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| {},
                )
                .unwrap();
        };
        refresh(&browser);
        refresh(&browser);
        assert_eq!(renders.get(), 1);
        let go = |b: &mut Browser, e: &mut Fake, path: &str| {
            let url = WebUrl::parse(&format!("https://example.org/{path}")).unwrap();
            let kind = vigie_app::ports::PageEventKind::UrlChanged(url);
            apply(b, e, ShellEvent::Page(PageEvent { tab, kind })).unwrap();
        };
        // Libellé (hôte) stabilisé d'abord : seul le chemin change ensuite.
        go(&mut browser, &mut engine, "a");
        refresh(&browser);
        assert_eq!(renders.get(), 2);
        go(&mut browser, &mut engine, "b");
        refresh(&browser);
        assert_eq!(renders.get(), 3);
    }

    #[test]
    fn input_too_long_sets_a_notice_without_error_or_engine_call() {
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser| {
            shown
                .refresh(
                    b,
                    |_, _| {
                        renders.set(renders.get() + 1);
                        Ok::<(), ()>(())
                    },
                    |_| {},
                )
                .unwrap();
        };
        refresh(&browser);
        let event = ShellEvent::Ui(Err(UiMessageError::InputTooLong));
        apply(&mut browser, &mut engine, event).unwrap();
        assert_eq!(browser.tab_bar().len(), 0);
        assert!(browser.address_bar().notice.is_some());
        refresh(&browser);
        assert_eq!(renders.get(), 2);
    }

    #[test]
    fn go_loads_through_the_engine() {
        use vigie_domain::AddressInput;
        #[derive(Default)]
        struct Loads(Vec<String>);
        impl PageEngine for Loads {
            fn create_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn load(&mut self, _: TabId, url: &WebUrl) -> Result<(), PageEngineError> {
                self.0.push(url.as_str().to_owned());
                Ok(())
            }
            fn history(&mut self, _: TabId, _: HistoryStep) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn reload(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn close_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn show_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn hide_view(&mut self, _: TabId) -> Result<(), PageEngineError> {
                Ok(())
            }
            fn set_page_area(
                &mut self,
                _: vigie_app::ports::PageArea,
            ) -> Result<(), PageEngineError> {
                Ok(())
            }
        }
        let (mut browser, mut engine) = (Browser::new(), Loads::default());
        let input = AddressInput::new("example.org/x").unwrap();
        let event = ShellEvent::Ui(Ok(UiCommand::Go(input)));
        apply(&mut browser, &mut engine, event).unwrap();
        assert_eq!(engine.0, ["https://example.org/x"]);
    }

    #[test]
    fn keys_events_are_routed_and_close_stays_on_the_ui_thread() {
        use vigie_app::ai::ProviderKind;
        let routed = |c| keys_action(ShellEvent::Ui(Ok(UiCommand::Keys(c))));
        assert!(matches!(routed(KeyCommand::Close), Ok(KeysAction::Hide)));
        assert!(matches!(
            routed(KeyCommand::Open),
            Ok(KeysAction::Send(KeyCommand::Open))
        ));
        assert!(matches!(
            routed(KeyCommand::Remove(ProviderKind::OpenAi)),
            Ok(KeysAction::Send(KeyCommand::Remove(_)))
        ));
        assert!(keys_action(ShellEvent::Ui(Ok(UiCommand::NewTab))).is_err());
        assert!(keys_action(ShellEvent::Ui(Err(UiMessageError::Malformed))).is_err());
    }

    #[test]
    fn a_late_answer_does_not_reopen_a_closed_view() {
        use vigie_app::keys_view::{KeychainState, KeysView};
        let view = || KeysView {
            keychain: KeychainState::Available,
            rows: Vec::new(),
            notice: None,
        };
        let mut open = false;
        assert!(matches!(
            keys_step(&mut open, KeysAction::Show(view()), true),
            KeysStep::Ignore
        ));
        assert!(matches!(
            keys_step(&mut open, KeysAction::Send(KeyCommand::Open), true),
            KeysStep::Send(_)
        ));
        assert!(matches!(
            keys_step(&mut open, KeysAction::Show(view()), true),
            KeysStep::Render(Some(_))
        ));
        assert!(matches!(
            keys_step(&mut open, KeysAction::Hide, true),
            KeysStep::Render(None)
        ));
        assert!(!open);
        assert!(matches!(
            keys_step(&mut open, KeysAction::Show(view()), true),
            KeysStep::Ignore
        ));
    }

    #[test]
    fn without_a_worker_every_key_command_shows_the_unavailable_view_and_queues_nothing() {
        use vigie_app::ai::ProviderKind;
        use vigie_app::keys_view::KeychainState;
        use vigie_app::ui_command::ApiKeyInput;
        let commands = [
            KeyCommand::Open,
            KeyCommand::Set(ProviderKind::OpenAi, ApiKeyInput::new("sk-w".into())),
            KeyCommand::Remove(ProviderKind::OpenAi),
        ];
        for command in commands {
            let mut open = false;
            match keys_step(&mut open, KeysAction::Send(command), false) {
                KeysStep::Render(Some(view)) => {
                    assert_eq!(view.keychain, KeychainState::Unavailable);
                }
                other @ (KeysStep::Send(_) | KeysStep::Render(None) | KeysStep::Ignore) => {
                    panic!("{other:?}")
                }
            }
            assert!(open);
        }
    }

    #[test]
    fn rejected_key_messages_and_events_never_show_the_key() {
        let witness = "sk-vigie-witness";
        let long = format!("sk-{}", "x".repeat(5000));
        let raws = [
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{witness}"}}"#),
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{long}"}}"#),
            format!(r#"{{"cmd":"key_set","provider":"{witness}","key":"{witness}"}}"#),
            format!(r#"{{"cmd":"key_set","key":"{witness}""#),
        ];
        for raw in raws {
            // What the loop reports: `report(&error)` writes the `Display` text.
            let event = ShellEvent::Ui(decode(&raw));
            let debug = format!("{event:?}");
            let shown = match keys_action(event) {
                Ok(_) => debug.clone(),
                Err(event) => match apply(&mut Browser::new(), &mut Fake, event) {
                    Err(error) => format!("{error} {error:?} {debug}"),
                    Ok(()) => debug.clone(),
                },
            };
            assert!(
                !shown.contains(witness) && !shown.contains("xxxx"),
                "{shown}"
            );
        }
    }

    #[test]
    fn query_too_long_is_a_non_fatal_error_without_content() {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let event = ShellEvent::Ui(Err(UiMessageError::QueryTooLong));
        let error = apply(&mut browser, &mut engine, event).unwrap_err();
        assert!(matches!(
            error,
            EventError::Message(UiMessageError::QueryTooLong)
        ));
        assert_eq!(error.to_string(), "query too long");
    }

    #[test]
    fn unavailable_history_is_reported_once_per_transition() {
        let mut shown = Shown::default();
        let browser = Browser::new().with_history_unavailable(HistoryError::Corrupt);
        let reports = Cell::new(0);
        for _ in 0..3 {
            shown
                .refresh_history(
                    &browser,
                    |_| Ok::<(), ()>(()),
                    |e| {
                        assert_eq!(e, HistoryError::Corrupt);
                        reports.set(reports.get() + 1);
                    },
                )
                .unwrap();
        }
        assert_eq!(reports.get(), 1);
    }

    #[test]
    fn history_panel_renders_only_on_change_and_failure_is_retried() {
        use vigie_domain::HistoryQuery;
        let (mut browser, mut engine, mut shown) = (Browser::new(), Fake, Shown::default());
        let renders = Cell::new(0);
        let mut refresh = |b: &Browser, fail: bool| {
            shown.refresh_history(
                b,
                |_| {
                    renders.set(renders.get() + 1);
                    if fail { Err(()) } else { Ok(()) }
                },
                |_| {},
            )
        };
        refresh(&browser, false).unwrap();
        assert_eq!(renders.get(), 0);
        let search = UiCommand::HistorySearch(HistoryQuery::new("").unwrap());
        browser.handle(&mut engine, search).unwrap();
        assert!(refresh(&browser, true).is_err());
        refresh(&browser, false).unwrap();
        refresh(&browser, false).unwrap();
        assert_eq!(renders.get(), 2);
    }
}
