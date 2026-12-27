//! Protocole fermé des demandes de l'interface au navigateur.

use crate::ai::{MessageText, ProviderKind};
use crate::appearance::AppearanceCommand;
use vigie_domain::{AddressInput, HistoryEntryId, HistoryQuery, TabId};

/// Ce que la barre d'onglets peut demander ; liste fermée, sans sérialisation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// Rendre l'onglet actif.
    Activate(TabId),
    /// Fermer l'onglet.
    Close(TabId),
    /// Recharger l'onglet.
    Reload(TabId),
    /// Ouvrir un onglet vide.
    NewTab,
    /// Valider la barre d'URL.
    Go(AddressInput),
    /// Open the history panel on the matches of the query.
    HistorySearch(HistoryQuery),
    /// Close the history panel and drop its result.
    HistoryClose,
    /// Load a displayed entry in the active tab and close the panel.
    HistoryOpen(HistoryEntryId),
    /// Delete a displayed entry, then refresh the list.
    HistoryRemove(HistoryEntryId),
    /// Delete the whole history; the interface has already confirmed.
    HistoryClear,
    /// Set the damaged history file aside and start an empty one; the interface has already
    /// confirmed (ADR-0008 §11).
    HistoryRecover,
    /// An "AI keys" command; the shell runs it on the keychain worker, not on the browser.
    Keys(KeyCommand),
    /// An AI panel command.
    Ai(AiCommand),
    /// An appearance settings command.
    Appearance(AppearanceCommand),
    /// Notification: the interface view has laid out the open AI panel (once its box fits the viewport, plus one animation frame; the pixels reach X asynchronously). Not a user command.
    AiPanelShown,
    /// Notification: the interface view has laid out the first tab list of each document (once per document, so again after a recovery reload; two animation frames later; the pixels reach X asynchronously). Not a user command.
    InterfaceShown,
    /// Notification: an `Escape` no control of the interface consumed; the chrome asks to be hidden.
    Conceal,
}

/// What the AI panel can ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiCommand {
    /// Show the panel.
    Open,
    /// Hide the panel.
    Close,
    /// Open the panel if it is closed, close it if it is open (the keyboard chord).
    Toggle,
    /// Choose the provider.
    Select(ProviderKind),
    /// Send a prompt.
    Send(MessageText),
    /// Stop the running answer.
    Stop,
    /// Start a new conversation.
    NewConversation,
}

/// Raw API key text typed in the view. Never shown: `Debug` is masked.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKeyInput(String);

impl ApiKeyInput {
    /// Wraps the raw text (the decoder bounds its length beforehand).
    #[must_use]
    pub fn new(raw: String) -> Self {
        Self(raw)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ApiKeyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKeyInput(***)")
    }
}

/// What the "AI keys" view can ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCommand {
    /// Show the view with the current statuses.
    Open,
    /// Hide the view.
    Close,
    /// Store the provider's key.
    Set(ProviderKind, ApiKeyInput),
    /// Delete the provider's key.
    Remove(ProviderKind),
}
