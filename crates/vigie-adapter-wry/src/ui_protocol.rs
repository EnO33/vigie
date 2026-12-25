//! Codec of the interface ↔ core protocol (ADR-0006 §2, §3).
//!
//! Every message coming from the interface is hostile until it is decoded.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::marker::PhantomData;
use vigie_app::address_bar::{AddressBar, AddressNotice, AddressText};
use vigie_app::ai::{ApiKey, ApiKeyError, MessageText, MessageTextError, ProviderKind, Role};
use vigie_app::ai_panel::{AiNotice, AiPanelView, TurnState};
use vigie_app::appearance::{
    Accent, AppearanceCommand, AppearanceNotice, AppearanceView, BackdropStyle, Density, Theme,
    ThemeChoice,
};
use vigie_app::browse::HistoryStatus;
use vigie_app::history_view::{HistoryView, RecoveryOffer};
use vigie_app::keys_view::{KeyNotice, KeyState, KeychainState, KeysView};
use vigie_app::ports::SecretStoreError;
use vigie_app::ports::{HistoryError, OldDatabase, RecoveryError};
use vigie_app::tab_bar::TabRow;
use vigie_app::ui_command::{AiCommand, ApiKeyInput, KeyCommand, UiCommand};
use vigie_domain::{
    AddressInput, AddressInputError, HistoryEntryId, HistoryQuery, HistoryQueryError, TabId,
};

/// Maximum size, in bytes, of an interface message: an input of [`AddressInput::MAX_LEN`]
/// bytes, all escaped as `\u00XX`, fits within the bound.
pub const MAX_MESSAGE_LEN: usize = 65_536;

/// Maximum size, in bytes, of a prompt sent from the AI panel (ADR-0013 §9).
pub const PROMPT_MAX_BYTES: usize = 8_192;

/// Decoding or encoding failure; never contains the raw message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UiMessageError {
    /// Message longer than [`MAX_MESSAGE_LEN`].
    #[error("message of {len} bytes, maximum {MAX_MESSAGE_LEN}")]
    TooLong {
        /// Received length, in bytes.
        len: usize,
    },
    /// Message that is not JSON of the expected shape.
    #[error("malformed message")]
    Malformed,
    /// Unknown command.
    #[error("unknown command")]
    Unknown,
    /// Address bar input longer than [`AddressInput::MAX_LEN`].
    #[error("input too long")]
    InputTooLong,
    /// History query longer than [`HistoryQuery::MAX_LEN`].
    #[error("query too long")]
    QueryTooLong,
    /// API key longer than [`ApiKey::MAX_LEN`] once trimmed.
    #[error("key too long")]
    KeyTooLong,
    /// Prompt empty or only whitespace.
    #[error("empty prompt")]
    EmptyPrompt,
    /// Prompt longer than [`PROMPT_MAX_BYTES`].
    #[error("prompt too long")]
    PromptTooLong,
    /// Render serialisation failure.
    #[error("render encoding failed")]
    Encode,
}

/// An id on the wire (`TabId`, `HistoryEntryId`): a decimal string, because a JS number is exact
/// only up to 2^53 (#100). Every **entity id** field (a value minted in Rust that the page sends
/// back: `TabId`, `HistoryEntryId`) must use this type. Wire counters such as `WireKeys.opening`
/// are not ids: they stay JSON numbers, because the page keeps its own count and compares numbers.
/// Every new id field gets a test above 2^53. The type parameter is the id kind, so a tab id cannot
/// be converted into a history entry id or the other way round. Parsing is `str::parse::<u64>`,
/// so a JSON number is refused and non-canonical spellings (`"+3"`, `"007"`) decode to the same
/// `u64`.
#[cfg_attr(test, derive(PartialEq, Debug))]
struct WireId<T>(u64, PhantomData<fn() -> T>);

impl From<TabId> for WireId<TabId> {
    fn from(id: TabId) -> Self {
        Self(id.get(), PhantomData)
    }
}

impl From<WireId<TabId>> for TabId {
    fn from(id: WireId<TabId>) -> Self {
        Self::from_raw(id.0)
    }
}

impl From<HistoryEntryId> for WireId<HistoryEntryId> {
    fn from(id: HistoryEntryId) -> Self {
        Self(id.get(), PhantomData)
    }
}

impl From<WireId<HistoryEntryId>> for HistoryEntryId {
    fn from(id: WireId<HistoryEntryId>) -> Self {
        Self::from_raw(id.0)
    }
}

impl<T> Serialize for WireId<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de, T> Deserialize<'de> for WireId<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map(|id| Self(id, PhantomData))
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum WireCommand {
    Activate {
        tab: WireId<TabId>,
    },
    Close {
        tab: WireId<TabId>,
    },
    Reload {
        tab: WireId<TabId>,
    },
    NewTab {},
    Go {
        text: String,
    },
    HistorySearch {
        query: String,
    },
    HistoryOpen {
        entry: WireId<HistoryEntryId>,
    },
    HistoryRemove {
        entry: WireId<HistoryEntryId>,
    },
    HistoryClear {},
    HistoryClose {},
    HistoryRecover {},
    KeysOpen {},
    KeysClose {},
    KeySet {
        provider: WireProvider,
        key: String,
    },
    KeyRemove {
        provider: WireProvider,
    },
    AiOpen {},
    AiClose {},
    AiSelect {
        provider: WireProvider,
    },
    AiSend {
        text: String,
    },
    AiStop {},
    AiNew {},
    AiShown {},
    InterfaceShown {},
    Conceal {},
    // Appearance wire shape: `{"cmd":"appearance_theme","value":"dark"}`; `value` is the
    // vocabulary name (`system` included for the theme, `standard`/`dense` for the density) or a
    // boolean for the card and compact switches.
    AppearanceOpen {},
    AppearanceClose {},
    AppearanceTheme {
        value: String,
    },
    AppearanceAccent {
        value: String,
    },
    AppearanceBackdrop {
        value: String,
    },
    AppearanceCard {
        value: bool,
    },
    AppearanceCompact {
        value: bool,
    },
    AppearanceDensity {
        value: String,
    },
    #[serde(other)]
    Unknown,
}

/// Wire form of a provider: its [`ProviderKind::name`].
#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(try_from = "String", into = "&'static str")]
struct WireProvider(ProviderKind);

/// A provider name outside [`ProviderKind::ALL`].
#[derive(Debug, thiserror::Error)]
#[error("unknown provider")]
struct UnknownProvider;

impl TryFrom<String> for WireProvider {
    type Error = UnknownProvider;

    fn try_from(name: String) -> Result<Self, UnknownProvider> {
        ProviderKind::from_name(&name)
            .map(Self)
            .ok_or(UnknownProvider)
    }
}

impl From<WireProvider> for &'static str {
    fn from(provider: WireProvider) -> Self {
        provider.0.name()
    }
}

impl From<WireProvider> for ProviderKind {
    fn from(provider: WireProvider) -> Self {
        provider.0
    }
}

impl From<ProviderKind> for WireProvider {
    fn from(provider: ProviderKind) -> Self {
        Self(provider)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireNotice {
    Empty,
    ForbiddenScheme,
    Malformed,
    NoSearchEngine,
    InputTooLong,
}

impl From<AddressNotice> for WireNotice {
    fn from(notice: AddressNotice) -> Self {
        match notice {
            AddressNotice::Empty => Self::Empty,
            AddressNotice::ForbiddenScheme => Self::ForbiddenScheme,
            AddressNotice::Malformed => Self::Malformed,
            AddressNotice::NoSearchEngine => Self::NoSearchEngine,
            AddressNotice::InputTooLong => Self::InputTooLong,
        }
    }
}

#[derive(Serialize)]
struct WireRender<'a> {
    tabs: Vec<WireRow<'a>>,
    address: Option<&'a str>,
    truncated: bool,
    notice: Option<WireNotice>,
    focused: bool,
}

#[derive(Serialize)]
struct WireRow<'a> {
    id: WireId<TabId>,
    label: &'a str,
    active: bool,
    lost: bool,
}

/// Decodes an interface message.
///
/// # Errors
///
/// [`UiMessageError::TooLong`] before any parsing if `raw` exceeds [`MAX_MESSAGE_LEN`];
/// [`UiMessageError::InputTooLong`] for a `go` input beyond [`AddressInput::MAX_LEN`];
/// [`UiMessageError::KeyTooLong`] for a `key_set` key beyond [`ApiKey::MAX_LEN`] once trimmed;
/// [`UiMessageError::QueryTooLong`] for a `history_search` query beyond [`HistoryQuery::MAX_LEN`];
/// [`UiMessageError::EmptyPrompt`] for a blank `ai_send` text;
/// [`UiMessageError::PromptTooLong`] for an `ai_send` text beyond [`PROMPT_MAX_BYTES`];
/// [`UiMessageError::Unknown`] for an unknown command;
/// [`UiMessageError::Malformed`] for everything else, including an unknown provider or an
/// unknown appearance value.
pub fn decode(raw: &str) -> Result<UiCommand, UiMessageError> {
    if raw.len() > MAX_MESSAGE_LEN {
        return Err(UiMessageError::TooLong { len: raw.len() });
    }
    let wire: WireCommand = serde_json::from_str(raw).map_err(|_| UiMessageError::Malformed)?;
    match wire {
        WireCommand::Activate { tab } => Ok(UiCommand::Activate(tab.into())),
        WireCommand::Close { tab } => Ok(UiCommand::Close(tab.into())),
        WireCommand::Reload { tab } => Ok(UiCommand::Reload(tab.into())),
        WireCommand::NewTab {} => Ok(UiCommand::NewTab),
        WireCommand::Go { text } => match AddressInput::new(&text) {
            Ok(input) => Ok(UiCommand::Go(input)),
            Err(AddressInputError::TooLong { .. }) => Err(UiMessageError::InputTooLong),
        },
        WireCommand::HistorySearch { query } => match HistoryQuery::new(&query) {
            Ok(query) => Ok(UiCommand::HistorySearch(query)),
            Err(HistoryQueryError::TooLong { .. }) => Err(UiMessageError::QueryTooLong),
        },
        WireCommand::HistoryOpen { entry } => Ok(UiCommand::HistoryOpen(entry.into())),
        WireCommand::HistoryRemove { entry } => Ok(UiCommand::HistoryRemove(entry.into())),
        WireCommand::HistoryClear {} => Ok(UiCommand::HistoryClear),
        WireCommand::HistoryClose {} => Ok(UiCommand::HistoryClose),
        WireCommand::HistoryRecover {} => Ok(UiCommand::HistoryRecover),
        WireCommand::KeysOpen {} => Ok(UiCommand::Keys(KeyCommand::Open)),
        WireCommand::KeysClose {} => Ok(UiCommand::Keys(KeyCommand::Close)),
        WireCommand::KeySet { provider, key } => {
            if ApiKey::exceeds_max(&key) {
                return Err(UiMessageError::KeyTooLong);
            }
            Ok(UiCommand::Keys(KeyCommand::Set(
                provider.into(),
                ApiKeyInput::new(key),
            )))
        }
        WireCommand::KeyRemove { provider } => {
            Ok(UiCommand::Keys(KeyCommand::Remove(provider.into())))
        }
        WireCommand::AiShown {} => Ok(UiCommand::AiPanelShown),
        WireCommand::InterfaceShown {} => Ok(UiCommand::InterfaceShown),
        WireCommand::Conceal {} => Ok(UiCommand::Conceal),
        WireCommand::AiOpen {} => Ok(UiCommand::Ai(AiCommand::Open)),
        WireCommand::AiClose {} => Ok(UiCommand::Ai(AiCommand::Close)),
        WireCommand::AiSelect { provider } => Ok(UiCommand::Ai(AiCommand::Select(provider.into()))),
        WireCommand::AiSend { text } => {
            // Bound first: the check must not depend on `MessageText`'s own (larger) limit.
            if text.len() > PROMPT_MAX_BYTES {
                return Err(UiMessageError::PromptTooLong);
            }
            MessageText::parse(&text)
                .map(|text| UiCommand::Ai(AiCommand::Send(text)))
                .map_err(|e| match e {
                    MessageTextError::Empty => UiMessageError::EmptyPrompt,
                    MessageTextError::TooLong { .. } => UiMessageError::PromptTooLong,
                })
        }
        WireCommand::AiStop {} => Ok(UiCommand::Ai(AiCommand::Stop)),
        WireCommand::AiNew {} => Ok(UiCommand::Ai(AiCommand::NewConversation)),
        WireCommand::AppearanceOpen {} => Ok(appearance(AppearanceCommand::Open)),
        WireCommand::AppearanceClose {} => Ok(appearance(AppearanceCommand::Close)),
        WireCommand::AppearanceTheme { value } => ThemeChoice::parse(&value)
            .map(|v| appearance(AppearanceCommand::SetTheme(v)))
            .map_err(|_| UiMessageError::Malformed),
        WireCommand::AppearanceAccent { value } => Accent::parse(&value)
            .map(|v| appearance(AppearanceCommand::SetAccent(v)))
            .map_err(|_| UiMessageError::Malformed),
        WireCommand::AppearanceBackdrop { value } => BackdropStyle::parse(&value)
            .map(|v| appearance(AppearanceCommand::SetBackdrop(v)))
            .map_err(|_| UiMessageError::Malformed),
        WireCommand::AppearanceCard { value } => Ok(appearance(AppearanceCommand::SetCard(value))),
        WireCommand::AppearanceCompact { value } => {
            Ok(appearance(AppearanceCommand::SetCompact(value)))
        }
        WireCommand::AppearanceDensity { value } => Density::parse(&value)
            .map(|v| appearance(AppearanceCommand::SetDensity(v)))
            .map_err(|_| UiMessageError::Malformed),
        WireCommand::Unknown => Err(UiMessageError::Unknown),
    }
}

const fn appearance(command: AppearanceCommand) -> UiCommand {
    UiCommand::Appearance(command)
}

/// Whether the interface view holds the focus of its toplevel window.
#[derive(Clone, Copy, Debug)]
pub enum InterfaceFocus {
    /// The interface view is the focus widget.
    Focused,
    /// The interface view is not the focus widget.
    Unfocused,
}

/// Produces the JavaScript call `vigie.render(<json>);`; the JSON comes from `serde_json`.
/// `focus`: whether the interface view is the focus widget of its toplevel (ADR-0007 §6).
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_render(
    rows: &[TabRow],
    bar: &AddressBar,
    focus: InterfaceFocus,
) -> Result<String, UiMessageError> {
    let wire = WireRender {
        tabs: rows
            .iter()
            .map(|row| WireRow {
                id: row.id.into(),
                label: row.label.as_str(),
                active: row.active,
                lost: row.renderer_lost,
            })
            .collect(),
        address: bar.text.as_ref().map(AddressText::as_str),
        truncated: bar.text.as_ref().is_some_and(AddressText::is_truncated),
        notice: bar.notice.map(WireNotice::from),
        focused: match focus {
            InterfaceFocus::Focused => true,
            InterfaceFocus::Unfocused => false,
        },
    };
    encode_call("render", &wire)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireHistoryStatus {
    Enabled,
    Disabled,
    Unavailable,
}

/// Why the history is unavailable. Closed codes, never the French `Display` text.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireReason {
    Unavailable,
    Corrupt,
    Incompatible,
    ReadOnly,
    Busy,
    DiskFull,
    NotFound,
}

impl From<HistoryError> for WireReason {
    fn from(error: HistoryError) -> Self {
        match error {
            HistoryError::Unavailable => Self::Unavailable,
            HistoryError::Corrupt => Self::Corrupt,
            HistoryError::Incompatible => Self::Incompatible,
            HistoryError::ReadOnly => Self::ReadOnly,
            HistoryError::Busy => Self::Busy,
            HistoryError::DiskFull => Self::DiskFull,
            HistoryError::NotFound => Self::NotFound,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireRecoveryCode {
    Hidden,
    Offered,
    Recovered,
    RecoveredNew,
    SetAside,
    NamesExhausted,
    Reopen,
    ReopenNew,
}

/// Plain code, or `{"failed":<code>}` with the `Display` of the reopen error as `reason`.
/// No path, no file name: `RecoveryError` carries none.
#[derive(Serialize)]
#[serde(untagged)]
enum WireRecovery {
    Code(WireRecoveryCode),
    Failed {
        failed: WireRecoveryCode,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl From<RecoveryOffer> for WireRecovery {
    fn from(offer: RecoveryOffer) -> Self {
        let failed = |failed, reason| Self::Failed { failed, reason };
        match offer {
            RecoveryOffer::Hidden => Self::Code(WireRecoveryCode::Hidden),
            RecoveryOffer::Offered => Self::Code(WireRecoveryCode::Offered),
            RecoveryOffer::Recovered(old_database) => Self::Code(match old_database {
                OldDatabase::SetAside => WireRecoveryCode::Recovered,
                OldDatabase::Missing => WireRecoveryCode::RecoveredNew,
            }),
            RecoveryOffer::Failed(RecoveryError::SetAside) => {
                failed(WireRecoveryCode::SetAside, None)
            }
            RecoveryOffer::Failed(RecoveryError::NamesExhausted) => {
                failed(WireRecoveryCode::NamesExhausted, None)
            }
            RecoveryOffer::Failed(RecoveryError::Reopen {
                reason,
                old_database,
            }) => {
                let code = match old_database {
                    OldDatabase::SetAside => WireRecoveryCode::Reopen,
                    OldDatabase::Missing => WireRecoveryCode::ReopenNew,
                };
                failed(code, Some(reason.to_string()))
            }
        }
    }
}

#[derive(Serialize)]
struct WireHistory<'a> {
    open: bool,
    status: Option<WireHistoryStatus>,
    reason: Option<WireReason>,
    rows: Vec<WireHistoryRow<'a>>,
    /// `HistoryView::searched`: tells "no entry" from "no match".
    searched: bool,
    /// `HistoryView::query`: the field shows it again after a rebuild.
    query: &'a str,
    recovery: WireRecovery,
    /// `RecoveryOffer::button_shown`: the chrome does not rebuild the table.
    recovery_button: bool,
}

#[derive(Serialize)]
struct WireHistoryRow<'a> {
    id: WireId<HistoryEntryId>,
    url: &'a str,
    label: &'a str,
}

/// `serde_json` leaves U+2028/U+2029 and `<` raw; they only occur inside JSON strings, so replacing
/// them with their escapes keeps the JSON valid, the script free of line terminators and of any
/// raw `</script>`.
/// Borrows the input when there is nothing to escape; otherwise one pass, one copy.
fn escape_script_unsafe(json: &str) -> Cow<'_, str> {
    let Some(first) = json.find(['\u{2028}', '\u{2029}', '<']) else {
        return Cow::Borrowed(json);
    };
    let (clean, rest) = json.split_at(first);
    // Capacity hint only: headroom for a few escapes (each adds 3 to 5 bytes).
    let mut out = String::with_capacity(json.len().saturating_add(12));
    out.push_str(clean);
    for c in rest.chars() {
        match c {
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// The single path to the interface view: serialises `wire`, escapes line separators and `<`, and
/// formats `vigie.<name>(<json>);`. Every encoder, present and future (model output included), uses it.
fn encode_call(name: &str, wire: &impl Serialize) -> Result<String, UiMessageError> {
    let json = serde_json::to_string(wire).map_err(|_| UiMessageError::Encode)?;
    Ok(format!("vigie.{name}({});", escape_script_unsafe(&json)))
}

/// Produces the JavaScript call `vigie.renderHistory(<json>);`; the JSON comes from `serde_json`.
/// `None` is a closed panel.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_history(view: Option<&HistoryView>) -> Result<String, UiMessageError> {
    let wire = match view {
        None => WireHistory {
            open: false,
            status: None,
            reason: None,
            rows: Vec::new(),
            searched: false,
            query: "",
            recovery: WireRecovery::Code(WireRecoveryCode::Hidden),
            recovery_button: false,
        },
        Some(view) => {
            let (status, reason) = match view.status {
                HistoryStatus::Enabled => (WireHistoryStatus::Enabled, None),
                HistoryStatus::Disabled => (WireHistoryStatus::Disabled, None),
                HistoryStatus::Unavailable(e) => {
                    (WireHistoryStatus::Unavailable, Some(WireReason::from(e)))
                }
            };
            WireHistory {
                open: true,
                status: Some(status),
                reason,
                rows: view
                    .rows
                    .iter()
                    .map(|row| WireHistoryRow {
                        id: row.id.into(),
                        url: row.url.as_str(),
                        label: row.label.as_str(),
                    })
                    .collect(),
                searched: view.searched,
                query: view.query.as_str(),
                recovery: view.recovery.into(),
                recovery_button: view.recovery.button_shown(),
            }
        }
    };
    encode_call("renderHistory", &wire)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireKeychain {
    Available,
    Unavailable,
    AccessDenied,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireKeyState {
    Configured,
    NotConfigured,
    NoKeyNeeded,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireNoticeKind {
    Saved,
    Removed,
    Rejected,
    KeyNotRequired,
    Store,
}

/// Fixed error tokens; the key and the error text never reach the wire.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireKeyError {
    Empty,
    TooLong,
    ContainsWhitespace,
    InvalidCharacter,
    Unavailable,
    AccessDenied,
    Malformed,
    Failed,
}

impl From<ApiKeyError> for WireKeyError {
    fn from(error: ApiKeyError) -> Self {
        match error {
            ApiKeyError::Empty => Self::Empty,
            ApiKeyError::TooLong { .. } => Self::TooLong,
            ApiKeyError::ContainsWhitespace => Self::ContainsWhitespace,
            ApiKeyError::InvalidCharacter => Self::InvalidCharacter,
        }
    }
}

impl From<SecretStoreError> for WireKeyError {
    fn from(error: SecretStoreError) -> Self {
        match error {
            SecretStoreError::Unavailable => Self::Unavailable,
            SecretStoreError::AccessDenied => Self::AccessDenied,
            SecretStoreError::Malformed => Self::Malformed,
            SecretStoreError::Failed => Self::Failed,
        }
    }
}

#[derive(Serialize)]
struct WireKeyNotice {
    kind: WireNoticeKind,
    provider: Option<WireProvider>,
    error: Option<WireKeyError>,
}

impl From<KeyNotice> for WireKeyNotice {
    fn from(notice: KeyNotice) -> Self {
        let (kind, provider, error) = match notice {
            KeyNotice::Saved(p) => (WireNoticeKind::Saved, Some(p.into()), None),
            KeyNotice::Removed(p) => (WireNoticeKind::Removed, Some(p.into()), None),
            KeyNotice::Rejected(p, e) => (WireNoticeKind::Rejected, Some(p.into()), Some(e.into())),
            KeyNotice::KeyNotRequired(p) => (WireNoticeKind::KeyNotRequired, Some(p.into()), None),
            KeyNotice::Store(e) => (WireNoticeKind::Store, None, Some(e.into())),
        };
        Self {
            kind,
            provider,
            error,
        }
    }
}

#[derive(Serialize)]
struct WireKeyRow {
    provider: WireProvider,
    state: WireKeyState,
}

#[derive(Serialize)]
struct WireKeys {
    /// Sequence counter, not an id: the page keeps its own JS count and compares numbers
    /// (`state.opening !== keysOpening`), so it stays a JSON number. Passing 2^53 would take 2^53
    /// openings of the view.
    opening: u64,
    keychain: WireKeychain,
    rows: Vec<WireKeyRow>,
    notice: Option<WireKeyNotice>,
}

impl From<KeychainState> for WireKeychain {
    fn from(state: KeychainState) -> Self {
        match state {
            KeychainState::Available => Self::Available,
            KeychainState::Unavailable => Self::Unavailable,
            KeychainState::AccessDenied => Self::AccessDenied,
        }
    }
}

impl From<KeyState> for WireKeyState {
    fn from(state: KeyState) -> Self {
        match state {
            KeyState::Configured => Self::Configured,
            KeyState::NotConfigured => Self::NotConfigured,
            KeyState::NoKeyNeeded => Self::NoKeyNeeded,
        }
    }
}

/// Produces the JavaScript call `vigie.renderKeys(<json>);`. The wire structs have no field a
/// key could go in. `opening` is the opening of the view the answer belongs to, counted from 1: the
/// page drops a view that answers an earlier one.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_keys(view: &KeysView, opening: u64) -> Result<String, UiMessageError> {
    let wire = WireKeys {
        opening,
        keychain: view.keychain.into(),
        rows: view
            .rows
            .iter()
            .map(|row| WireKeyRow {
                provider: row.provider.into(),
                state: row.state.into(),
            })
            .collect(),
        notice: view.notice.map(WireKeyNotice::from),
    };
    encode_call("renderKeys", &wire)
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireRole {
    User,
    Assistant,
}

/// Fixed turn-state tokens; a failed turn carries its notice code.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum WireTurnState {
    Complete,
    Streaming,
    Stopped,
    Failed,
}

#[derive(Serialize)]
struct WireAiTurn<'a> {
    role: WireRole,
    text: &'a str,
    state: WireTurnState,
    notice: Option<WireAiNotice>,
}

#[derive(Serialize)]
struct WireAiProvider {
    provider: WireProvider,
    state: WireKeyState,
}

/// A notice: a fixed code and the provider it concerns, if any. No text from a provider.
#[derive(Serialize)]
struct WireAiNotice {
    code: &'static str,
    provider: Option<WireProvider>,
}

#[derive(Serialize)]
struct WireAi<'a> {
    open: bool,
    selected: Option<WireProvider>,
    providers: Vec<WireAiProvider>,
    turns: Vec<WireAiTurn<'a>>,
    sending: bool,
    notice: Option<WireAiNotice>,
    rebuilt: bool,
}

impl From<AiNotice> for WireAiNotice {
    fn from(notice: AiNotice) -> Self {
        let (code, provider) = match notice {
            AiNotice::ChooseProvider => ("choose_provider", None),
            AiNotice::KeyMissing(p) => ("key_missing", Some(p)),
            AiNotice::ConversationFull => ("conversation_full", None),
            AiNotice::KeychainLocked => ("keychain_locked", None),
            AiNotice::KeychainUnavailable => ("keychain_unavailable", None),
            AiNotice::KeyUnreadable(p) => ("key_unreadable", Some(p)),
            AiNotice::SettingsInvalid => ("settings_invalid", None),
            AiNotice::InvalidKey(p) => ("invalid_key", Some(p)),
            AiNotice::QuotaOrRateLimit(p) => ("quota_or_rate_limit", Some(p)),
            AiNotice::Unreachable(p) => ("unreachable", Some(p)),
            AiNotice::OllamaNotRunning => ("ollama_not_running", None),
            AiNotice::ModelUnknown(p) => ("model_unknown", Some(p)),
            AiNotice::Rejected(p) => ("rejected", Some(p)),
            AiNotice::ProviderFailure(p) => ("provider_failure", Some(p)),
            AiNotice::StreamCut(p) => ("stream_cut", Some(p)),
            AiNotice::Interrupted => ("interrupted", None),
            AiNotice::MalformedAnswer(p) => ("malformed_answer", Some(p)),
            AiNotice::AnswerTooLong => ("answer_too_long", None),
            AiNotice::Truncated => ("truncated", None),
            AiNotice::Refused(p) => ("refused", Some(p)),
        };
        Self {
            code,
            provider: provider.map(WireProvider::from),
        }
    }
}

fn wire_turn_state(state: TurnState) -> (WireTurnState, Option<WireAiNotice>) {
    match state {
        TurnState::Complete => (WireTurnState::Complete, None),
        TurnState::Streaming => (WireTurnState::Streaming, None),
        TurnState::Stopped => (WireTurnState::Stopped, None),
        TurnState::Failed(n) => (WireTurnState::Failed, Some(n.into())),
    }
}

/// Produces the JavaScript call `vigie.renderAi(<json>);`. The wire structs have no field a key
/// could go in; turn text goes through the same escaping as every render. `rebuilt`: the script
/// reaches a fresh page, which must not move the keyboard focus into the panel.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_ai(view: &AiPanelView<'_>, rebuilt: bool) -> Result<String, UiMessageError> {
    let wire = WireAi {
        open: view.open,
        selected: view.selected.map(WireProvider::from),
        providers: view
            .providers
            .iter()
            .map(|&(provider, state)| WireAiProvider {
                provider: provider.into(),
                state: state.into(),
            })
            .collect(),
        turns: view
            .turns
            .iter()
            .map(|turn| {
                let (state, notice) = wire_turn_state(turn.state);
                WireAiTurn {
                    role: match turn.role {
                        Role::User => WireRole::User,
                        Role::Assistant => WireRole::Assistant,
                    },
                    text: turn.text,
                    state,
                    notice,
                }
            })
            .collect(),
        sending: view.sending,
        notice: view.notice.map(WireAiNotice::from),
        rebuilt,
    };
    encode_call("renderAi", &wire)
}

/// Produces the JavaScript call `vigie.aiAppend(<json string>);` for a text drain.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_ai_append(text: &str) -> Result<String, UiMessageError> {
    encode_call("aiAppend", &text)
}

/// Produces `vigie.renderAppearance(<json>);`: the choice as plain names and a fixed notice code. No text from outside the closed enums travels.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub fn encode_appearance_view(view: &AppearanceView) -> Result<String, UiMessageError> {
    let wire = WireAppearanceView {
        theme: view.choice.theme.name(),
        accent: view.choice.accent.name(),
        backdrop: view.choice.backdrop.name(),
        card: view.choice.card,
        compact: view.choice.compact,
        density: view.choice.density.name(),
        notice: view.notice.map(|n| match n {
            AppearanceNotice::StoredChoiceUnreadable => "stored_choice_unreadable",
            AppearanceNotice::ChoiceNotSaved => "choice_not_saved",
            AppearanceNotice::SystemSchemeUnavailable => "system_scheme_unavailable",
        }),
    };
    encode_call("renderAppearance", &wire)
}

#[derive(Serialize)]
struct WireAppearanceView {
    theme: &'static str,
    accent: &'static str,
    backdrop: &'static str,
    card: bool,
    compact: bool,
    density: &'static str,
    notice: Option<&'static str>,
}

/// Produces `vigie.setAppearance({"theme":"<name>","accent":"<name>","density":"<name>"});`
/// through `encode_call`. The names are fixed tokens of closed enums (`[a-z-]+`): no user text.
///
/// # Errors
///
/// [`UiMessageError::Encode`] if serialisation fails.
pub(crate) fn encode_appearance(
    theme: Theme,
    accent: Accent,
    density: Density,
) -> Result<String, UiMessageError> {
    #[derive(Serialize)]
    struct Wire {
        theme: &'static str,
        accent: &'static str,
        density: &'static str,
    }
    encode_call(
        "setAppearance",
        &Wire {
            theme: theme.name(),
            accent: accent.name(),
            density: density.name(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vigie_app::address_bar::AddressNotice;
    use vigie_app::browse::Browser;
    use vigie_app::history_view::HistoryRow;
    use vigie_app::ports::{
        HistoryStep, PageArea, PageEngine, PageEngineError, PageEvent, PageEventKind,
    };
    use vigie_app::tab_bar::TabLabel;
    use vigie_domain::{
        AddressInput, HistoryEntry, HistoryUrl, PageTitle, TabStrip, VisitTime, WebUrl,
    };

    fn id(n: u64) -> TabId {
        TabId::from_raw(n)
    }

    #[test]
    fn valid_messages_decode() {
        let cases = [
            // Non-canonical spelling accepted for a tab id too (#525).
            (
                r#"{"cmd":"activate","tab":"+3"}"#,
                UiCommand::Activate(id(3)),
            ),
            (
                r#"{"cmd":"activate","tab":"3"}"#,
                UiCommand::Activate(id(3)),
            ),
            (r#"{"cmd":"close","tab":"4"}"#, UiCommand::Close(id(4))),
            (r#"{"cmd":"reload","tab":"5"}"#, UiCommand::Reload(id(5))),
            (r#"{"cmd":"new_tab"}"#, UiCommand::NewTab),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Ok(expected), "{raw}");
        }
    }

    #[test]
    fn ids_beyond_2_pow_53_survive_in_both_directions() {
        for n in [(1u64 << 53) + 1, u64::MAX] {
            for cmd in ["activate", "close", "reload"] {
                let raw = format!(r#"{{"cmd":"{cmd}","tab":"{n}"}}"#);
                let expected = match cmd {
                    "activate" => UiCommand::Activate(id(n)),
                    "close" => UiCommand::Close(id(n)),
                    _ => UiCommand::Reload(id(n)),
                };
                assert_eq!(decode(&raw), Ok(expected), "{raw}");
            }
        }
        let tab = TabRow {
            id: id((1 << 53) + 1),
            ..row("a", true, false)
        };
        let out = encode_render(&[tab], &bar(None), InterfaceFocus::Focused).unwrap();
        assert!(out.contains(r#""id":"9007199254740993""#), "{out}");
    }

    proptest::proptest! {
        #[test]
        fn any_id_round_trips_as_a_string(n in proptest::prelude::any::<u64>()) {
            let raw = format!(r#"{{"cmd":"activate","tab":"{n}"}}"#);
            proptest::prop_assert_eq!(decode(&raw), Ok(UiCommand::Activate(id(n))));
            let tab = TabRow { id: id(n), ..row("a", true, false) };
            let out = encode_render(&[tab], &bar(None), InterfaceFocus::Focused).unwrap();
            let needle = format!(r#""id":"{n}""#);
            proptest::prop_assert!(out.contains(&needle));
        }
    }

    #[test]
    fn malformed_messages_are_rejected() {
        let cases = [
            "",
            "{",
            "null",
            "[]",
            r#"{"cmd":"activate"}"#,
            r#"{"cmd":"activate","tab":-1}"#,
            r#"{"cmd":"activate","tab":3}"#,
            r#"{"cmd":"activate","tab":1e3}"#,
            r#"{"cmd":"activate","tab":"18446744073709551616"}"#,
            r#"{"cmd":"activate","tab":"-1"}"#,
            r#"{"cmd":"activate","tab":""}"#,
            r#"{"cmd":"activate","tab":"1e3"}"#,
            r#"{"cmd":"activate","tab":" 3"}"#,
            r#"{"cmd":"activate","tab":"0x3"}"#,
        ];
        for raw in cases {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn unknown_commands_are_rejected() {
        let cases = [
            (r#"{"cmd":"eval","js":"alert(1)"}"#, UiMessageError::Unknown),
            (r#"{"cmd":"NEW_TAB"}"#, UiMessageError::Unknown),
            (
                r#"{"cmd":"activate","tab":"3","x":1}"#,
                UiMessageError::Malformed,
            ),
            (r#"{"cmd":"new_tab","x":1}"#, UiMessageError::Malformed),
            (
                r#"{"cmd":"new_tab","js":"alert(1)"}"#,
                UiMessageError::Malformed,
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Err(expected), "{raw}");
        }
    }

    #[test]
    fn too_long_is_rejected_before_parsing() {
        let padded = format!(r#"{{"cmd":"new_tab"{}}}"#, " ".repeat(MAX_MESSAGE_LEN));
        assert_eq!(
            decode(&padded),
            Err(UiMessageError::TooLong { len: padded.len() })
        );
        let at_limit = format!(r#"{{"cmd":"new_tab"{}}}"#, " ".repeat(MAX_MESSAGE_LEN - 17));
        assert_eq!(at_limit.len(), MAX_MESSAGE_LEN);
        assert_eq!(decode(&at_limit), Ok(UiCommand::NewTab));
        let deep = "[".repeat(1 << 20);
        assert_eq!(decode(&deep), Err(UiMessageError::TooLong { len: 1 << 20 }));
    }

    #[test]
    fn errors_never_echo_input() {
        let secret = "SECRET-INPUT";
        let errors = [
            decode(&format!("{{{secret}")),
            decode(&format!(r#"{{"cmd":"{secret}"}}"#)),
            decode(&secret.repeat(100)),
        ];
        for err in errors {
            let shown = err.map(|_| ()).unwrap_err().to_string();
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    fn go(text: &str) -> String {
        format!(
            r#"{{"cmd":"go","text":{}}}"#,
            serde_json::to_string(text).unwrap()
        )
    }

    #[test]
    fn go_decodes() {
        let expected = UiCommand::Go(AddressInput::new("example.com").unwrap());
        assert_eq!(decode(r#"{"cmd":"go","text":"example.com"}"#), Ok(expected));
        assert!(matches!(decode(&go("")), Ok(UiCommand::Go(_))));
    }

    #[test]
    fn go_malformed() {
        for raw in [
            r#"{"cmd":"go"}"#,
            r#"{"cmd":"go","text":3}"#,
            r#"{"cmd":"go","text":null}"#,
            r#"{"cmd":"go","text":"a","x":1}"#,
        ] {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn go_length_limits() {
        assert_eq!(
            decode(&go(&"a".repeat(8193))),
            Err(UiMessageError::InputTooLong)
        );
        let escaped = go(&"\u{1}".repeat(8192));
        assert!(escaped.len() > 49_000 && escaped.len() <= MAX_MESSAGE_LEN);
        assert!(matches!(decode(&escaped), Ok(UiCommand::Go(_))));
    }

    #[test]
    fn go_errors_never_echo_input() {
        let long = format!("SECRET{}", "a".repeat(8200));
        for raw in [
            go(&long),
            r#"{"cmd":"go","text":SECRET}"#.to_owned(),
            r#"{"cmd":"go","text":"a","SECRET":1}"#.to_owned(),
        ] {
            let shown = decode(&raw).map(|_| ()).unwrap_err().to_string();
            assert!(!shown.contains("SECRET"), "{shown}");
        }
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedRender {
        tabs: Vec<OwnedRow>,
        address: Option<String>,
        truncated: bool,
        notice: Option<String>,
        focused: bool,
    }

    fn render_back(rows: &[TabRow], bar: &AddressBar) -> OwnedRender {
        let out = encode_render(rows, bar, InterfaceFocus::Focused).unwrap();
        let json = out
            .strip_prefix("vigie.render(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        serde_json::from_str(json).unwrap()
    }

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
        fn set_page_area(&mut self, _: PageArea) -> Result<(), PageEngineError> {
            Ok(())
        }
    }

    /// Barre réelle d'un onglet dont l'URL est `url` (`AddressText` n'a pas de constructeur public).
    fn bar_at(url: &str) -> AddressBar {
        let (mut browser, mut engine) = (Browser::new(), Fake);
        let tab = browser.open_blank(&mut engine).unwrap();
        let kind = PageEventKind::UrlChanged(WebUrl::parse(url).unwrap());
        browser
            .on_page_event(&mut engine, PageEvent { tab, kind })
            .unwrap();
        browser.address_bar()
    }

    fn bar(notice: Option<AddressNotice>) -> AddressBar {
        AddressBar { text: None, notice }
    }

    #[test]
    fn address_bar_round_trips() {
        let mut with = bar_at("https://a.test/?q=%22%3C/script%3E");
        with.notice = Some(AddressNotice::Malformed);
        let full = render_back(&[], &with);
        assert_eq!(
            full.address.as_deref(),
            Some("https://a.test/?q=%22%3C/script%3E")
        );
        assert!(!full.truncated);
        assert_eq!(full.notice.as_deref(), Some("malformed"));
        let none = render_back(&[], &bar(None));
        assert_eq!(
            (none.address, none.truncated, none.notice),
            (None, false, None)
        );
    }

    #[test]
    fn truncated_flag_is_rendered() {
        let long = format!("https://a.test/{}", "a".repeat(AddressInput::MAX_LEN));
        let bar = bar_at(&long);
        assert!(bar.text.as_ref().is_some_and(AddressText::is_truncated));
        let back = render_back(&[], &bar);
        assert!(back.truncated);
        assert!(back.address.is_some_and(|a| a.ends_with('…')));
    }

    #[test]
    fn notice_codes_are_closed() {
        let cases = [
            (AddressNotice::Empty, "empty"),
            (AddressNotice::ForbiddenScheme, "forbidden_scheme"),
            (AddressNotice::Malformed, "malformed"),
            (AddressNotice::NoSearchEngine, "no_search_engine"),
            (AddressNotice::InputTooLong, "input_too_long"),
        ];
        for (notice, code) in cases {
            let back = render_back(&[], &bar(Some(notice)));
            assert_eq!(back.notice.as_deref(), Some(code));
        }
    }

    fn row(label: &str, active: bool, lost: bool) -> TabRow {
        let mut strip = TabStrip::new();
        let tab_id = strip
            .open(WebUrl::parse("https://example.com/").unwrap())
            .unwrap();
        strip
            .set_title(tab_id, PageTitle::parse(label).unwrap())
            .unwrap();
        TabRow {
            id: tab_id,
            label: TabLabel::from(strip.tabs().first().unwrap()),
            active,
            renderer_lost: lost,
        }
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedRow {
        id: WireId<TabId>,
        label: String,
        active: bool,
        lost: bool,
    }

    #[test]
    fn empty_list_renders_empty_array() {
        assert_eq!(
            encode_render(&[], &bar(None), InterfaceFocus::Focused).as_deref(),
            Ok(
                r#"vigie.render({"tabs":[],"address":null,"truncated":false,"notice":null,"focused":true});"#
            )
        );
    }

    #[test]
    fn render_carries_the_focused_flag() {
        for (focus, wire) in [
            (InterfaceFocus::Focused, true),
            (InterfaceFocus::Unfocused, false),
        ] {
            let out = encode_render(&[], &bar(None), focus).unwrap();
            assert!(out.contains(&format!(r#""focused":{wire}"#)), "{out}");
        }
    }

    #[test]
    fn render_maps_fields() {
        let tab = row("Hello", true, false);
        let out = encode_render(
            std::slice::from_ref(&tab),
            &bar(None),
            InterfaceFocus::Focused,
        )
        .unwrap();
        let expected = format!(
            r#"vigie.render({{"tabs":[{{"id":"{}","label":"Hello","active":true,"lost":false}}],"address":null,"truncated":false,"notice":null,"focused":true}});"#,
            tab.id.get()
        );
        assert_eq!(out, expected);
    }

    #[test]
    fn hostile_label_round_trips() {
        let label = "</script><img src=x onerror=alert(1)>\"\\";
        let hostile = row(label, false, true);
        let tab_id = hostile.id.get();
        let back = render_back(&[hostile], &bar(None)).tabs;
        assert_eq!(
            back,
            [OwnedRow {
                id: WireId::from(TabId::from_raw(tab_id)),
                label: label.to_owned(),
                active: false,
                lost: true
            }]
        );
    }

    // `PageTitle` normalise U+2028/U+2029 en espace : un `TabLabel` n'en contient jamais.
    // On consigne donc le comportement brut de serde_json, pour #87 question 4.
    #[test]
    fn serde_json_does_not_escape_line_separators() {
        let json = serde_json::to_string("a\u{2028}b\u{2029}c").unwrap();
        assert_eq!(json, "\"a\u{2028}b\u{2029}c\"");
    }

    fn q(text: &str) -> String {
        format!(
            r#"{{"cmd":"history_search","query":{}}}"#,
            serde_json::to_string(text).unwrap()
        )
    }

    #[test]
    fn history_commands_decode() {
        let entry = |n| HistoryEntryId::from_raw(n);
        let cases = [
            (
                r#"{"cmd":"history_search","query":"rust"}"#,
                UiCommand::HistorySearch(HistoryQuery::new("rust").unwrap()),
            ),
            (
                r#"{"cmd":"history_search","query":""}"#,
                UiCommand::HistorySearch(HistoryQuery::new("").unwrap()),
            ),
            (
                r#"{"cmd":"history_open","entry":"3"}"#,
                UiCommand::HistoryOpen(entry(3)),
            ),
            (
                r#"{"cmd":"history_remove","entry":"4"}"#,
                UiCommand::HistoryRemove(entry(4)),
            ),
            (
                r#"{"cmd":"history_open","entry":"18446744073709551615"}"#,
                UiCommand::HistoryOpen(entry(u64::MAX)),
            ),
            (
                r#"{"cmd":"history_remove","entry":"9007199254740993"}"#,
                UiCommand::HistoryRemove(entry((1 << 53) + 1)),
            ),
            (
                r#"{"cmd":"history_remove","entry":"18446744073709551615"}"#,
                UiCommand::HistoryRemove(entry(u64::MAX)),
            ),
            // Non-canonical spellings stay accepted (#525): same u64, same entry.
            (
                r#"{"cmd":"history_open","entry":"+3"}"#,
                UiCommand::HistoryOpen(entry(3)),
            ),
            (
                r#"{"cmd":"history_remove","entry":"007"}"#,
                UiCommand::HistoryRemove(entry(7)),
            ),
            (r#"{"cmd":"history_clear"}"#, UiCommand::HistoryClear),
            (r#"{"cmd":"history_close"}"#, UiCommand::HistoryClose),
            (r#"{"cmd":"history_recover"}"#, UiCommand::HistoryRecover),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Ok(expected), "{raw}");
        }
    }

    #[test]
    fn history_malformed() {
        for raw in [
            r#"{"cmd":"history_open"}"#,
            r#"{"cmd":"history_open","entry":-1}"#,
            r#"{"cmd":"history_remove","entry":9007199254740993}"#,
            r#"{"cmd":"history_open","entry":3}"#,
            r#"{"cmd":"history_open","entry":1e3}"#,
            r#"{"cmd":"history_open","entry":1.5}"#,
            r#"{"cmd":"history_open","entry":"3","x":1}"#,
            r#"{"cmd":"history_remove","entry":null}"#,
            r#"{"cmd":"history_remove"}"#,
            r#"{"cmd":"history_search"}"#,
            r#"{"cmd":"history_search","query":null}"#,
            r#"{"cmd":"history_search","query":3}"#,
            r#"{"cmd":"history_search","query":"a","x":1}"#,
            r#"{"cmd":"history_clear","confirm":true}"#,
            r#"{"cmd":"history_close","x":1}"#,
            r#"{"cmd":"history_recover","confirm":true}"#,
        ] {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn query_length_limit() {
        assert!(matches!(
            decode(&q(&"a".repeat(HistoryQuery::MAX_LEN))),
            Ok(UiCommand::HistorySearch(_))
        ));
        assert_eq!(
            decode(&q(&"a".repeat(HistoryQuery::MAX_LEN + 1))),
            Err(UiMessageError::QueryTooLong)
        );
    }

    #[test]
    fn query_errors_never_echo_input() {
        let err = decode(&q(&format!("SECRET{}", "a".repeat(600)))).unwrap_err();
        assert!(!err.to_string().contains("SECRET"));
        assert!(!format!("{err:?}").contains("SECRET"));
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedHistory {
        open: bool,
        status: Option<String>,
        reason: Option<String>,
        rows: Vec<OwnedHistoryRow>,
        searched: bool,
        query: String,
    }

    #[derive(Deserialize, PartialEq, Debug)]
    struct OwnedHistoryRow {
        id: WireId<HistoryEntryId>,
        url: String,
        label: String,
    }

    fn history_back(view: Option<&HistoryView>) -> (String, OwnedHistory) {
        let out = encode_history(view).unwrap();
        let json = out
            .strip_prefix("vigie.renderHistory(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap()
            .to_owned();
        let value = serde_json::from_str(&json).unwrap();
        (json, value)
    }

    fn entry(n: u64, url: &str, title: Option<&str>) -> HistoryEntry {
        HistoryEntry {
            id: HistoryEntryId::from_raw(n),
            url: HistoryUrl::from_web_url(&WebUrl::parse(url).unwrap()).unwrap(),
            title: title.map(|t| PageTitle::parse(t).unwrap()),
            last_visit: VisitTime::from_millis(1),
        }
    }

    fn view(status: HistoryStatus, entries: &[HistoryEntry]) -> HistoryView {
        HistoryView {
            status,
            rows: entries.iter().map(HistoryRow::from).collect(),
            searched: false,
            query: HistoryQuery::new("").unwrap(),
            recovery: RecoveryOffer::Hidden,
        }
    }

    #[test]
    fn recovery_encodes_fixed_strings() {
        use RecoveryOffer::*;
        use vigie_app::ports::RecoveryError as R;
        let cases = [
            (Hidden, r#""hidden""#, false),
            (Offered, r#""offered""#, true),
            (Recovered(OldDatabase::SetAside), r#""recovered""#, false),
            (Recovered(OldDatabase::Missing), r#""recovered_new""#, false),
            (Failed(R::SetAside), r#"{"failed":"set_aside"}"#, true),
            (
                Failed(R::NamesExhausted),
                r#"{"failed":"names_exhausted"}"#,
                true,
            ),
            (
                Failed(R::Reopen {
                    reason: HistoryError::DiskFull,
                    old_database: OldDatabase::SetAside,
                }),
                r#"{"failed":"reopen","reason":"disque plein : historique non enregistré"}"#,
                false,
            ),
            (
                Failed(R::Reopen {
                    reason: HistoryError::DiskFull,
                    old_database: OldDatabase::Missing,
                }),
                r#"{"failed":"reopen_new","reason":"disque plein : historique non enregistré"}"#,
                true,
            ),
        ];
        for (recovery, expected, button) in cases {
            let mut v = view(HistoryStatus::Unavailable(HistoryError::Corrupt), &[]);
            v.recovery = recovery;
            let out = encode_history(Some(&v)).unwrap();
            assert!(
                out.ends_with(&format!(
                    r#","recovery":{expected},"recovery_button":{button}}});"#
                )),
                "{out}"
            );
            assert!(!out.contains('/'), "{out}");
        }
    }

    #[test]
    fn query_is_encoded() {
        let mut v = view(HistoryStatus::Enabled, &[]);
        v.query = HistoryQuery::new("rust").unwrap();
        assert_eq!(history_back(Some(&v)).1.query, "rust");
    }

    #[test]
    fn hostile_query_round_trips() {
        let hostile = "\"\\<</script>";
        let mut v = view(HistoryStatus::Enabled, &[]);
        v.query = HistoryQuery::new(hostile).unwrap();
        let (json, back) = history_back(Some(&v));
        assert_eq!(back.query, hostile);
        assert!(!json.contains("</script>"), "{json}");
    }

    #[test]
    fn closed_panel_encodes_empty() {
        assert_eq!(
            encode_history(None).as_deref(),
            Ok(
                r#"vigie.renderHistory({"open":false,"status":null,"reason":null,"rows":[],"searched":false,"query":"","recovery":"hidden","recovery_button":false});"#
            )
        );
    }

    #[test]
    fn status_and_reason_codes_are_closed() {
        use HistoryError::*;
        let cases = [
            (HistoryStatus::Enabled, "enabled", None),
            (HistoryStatus::Disabled, "disabled", None),
            (
                HistoryStatus::Unavailable(Unavailable),
                "unavailable",
                Some("unavailable"),
            ),
            (
                HistoryStatus::Unavailable(Corrupt),
                "unavailable",
                Some("corrupt"),
            ),
            (
                HistoryStatus::Unavailable(Incompatible),
                "unavailable",
                Some("incompatible"),
            ),
            (
                HistoryStatus::Unavailable(ReadOnly),
                "unavailable",
                Some("read_only"),
            ),
            (
                HistoryStatus::Unavailable(Busy),
                "unavailable",
                Some("busy"),
            ),
            (
                HistoryStatus::Unavailable(DiskFull),
                "unavailable",
                Some("disk_full"),
            ),
            (
                HistoryStatus::Unavailable(NotFound),
                "unavailable",
                Some("not_found"),
            ),
        ];
        for (status, code, reason) in cases {
            let (_, v) = history_back(Some(&view(status, &[])));
            assert!(v.open);
            assert_eq!(v.status.as_deref(), Some(code));
            assert_eq!(v.reason.as_deref(), reason);
        }
    }

    #[test]
    fn history_row_id_u64_max_is_a_string() {
        let v = view(
            HistoryStatus::Enabled,
            &[entry(u64::MAX, "https://a.test/", None)],
        );
        let out = encode_history(Some(&v)).unwrap();
        assert!(out.contains(r#""id":"18446744073709551615""#), "{out}");
    }

    #[test]
    fn searched_flag_reaches_the_wire() {
        let mut v = view(HistoryStatus::Enabled, &[]);
        assert!(!history_back(Some(&v)).1.searched);
        v.searched = true;
        assert!(history_back(Some(&v)).1.searched);
        assert!(!history_back(None).1.searched);
    }

    #[test]
    fn history_rows_map_fields() {
        let v = view(
            HistoryStatus::Enabled,
            &[
                entry(7, "https://a.test/x", Some("Hello")),
                entry(8, "https://b.test/", None),
            ],
        );
        let (_, back) = history_back(Some(&v));
        let row = |id, url: &str, label: &str| OwnedHistoryRow {
            id,
            url: url.to_owned(),
            label: label.to_owned(),
        };
        assert_eq!(
            back.rows,
            [
                row(
                    WireId::from(HistoryEntryId::from_raw(7)),
                    "https://a.test/x",
                    "Hello"
                ),
                row(
                    WireId::from(HistoryEntryId::from_raw(8)),
                    "https://b.test/",
                    "b.test"
                )
            ]
        );
    }

    #[test]
    fn hostile_history_label_round_trips() {
        let label = "</script><img src=x onerror=alert(1)>\"\\";
        let v = view(
            HistoryStatus::Enabled,
            &[entry(1, "https://a.test/", Some(label))],
        );
        let (json, back) = history_back(Some(&v));
        assert_eq!(back.rows.first().map(|r| r.label.as_str()), Some(label));
        assert!(json.contains(r#"\"\\"#));
    }

    #[test]
    fn line_separators_are_escaped() {
        let raw = serde_json::to_string("a\u{2028}b\u{2029}").unwrap();
        let escaped = escape_script_unsafe(&raw);
        assert_eq!(escaped, r#""a\u2028b\u2029""#);
        assert!(matches!(escaped, Cow::Owned(_)));
        assert_eq!(
            serde_json::from_str::<String>(&escaped).unwrap(),
            "a\u{2028}b\u{2029}"
        );
    }

    #[test]
    fn json_without_separators_is_not_copied() {
        let json = r#"{"a":"b\u2028"}"#;
        assert!(matches!(escape_script_unsafe(json), Cow::Borrowed(j) if j == json));
    }

    // A plain serialisable struct isolates `encode_call` itself; the two tests below feed raw
    // separators through `TabLabel::from_raw` and `HistoryLabel::from_raw` end to end.
    #[test]
    fn encode_call_escapes_line_separators() {
        #[derive(Serialize)]
        struct Raw<'a> {
            label: &'a str,
        }
        let raw = Raw {
            label: "a\u{2028}b\u{2029}c",
        };
        let out = encode_call("x", &raw).unwrap();
        assert_eq!(out, r#"vigie.x({"label":"a\u2028b\u2029c"});"#);
    }

    #[test]
    fn appearance_view_script_is_fixed_shape() {
        use vigie_app::appearance::Appearance;
        let view = AppearanceView {
            choice: Appearance {
                theme: ThemeChoice::Fixed(Theme::HighContrast),
                accent: Accent::Orange,
                backdrop: BackdropStyle::Gradient,
                card: false,
                compact: true,
                density: Density::Dense,
            },
            open: true,
            notice: Some(AppearanceNotice::ChoiceNotSaved),
        };
        assert_eq!(
            encode_appearance_view(&view).unwrap(),
            r#"vigie.renderAppearance({"theme":"high-contrast","accent":"orange","backdrop":"gradient","card":false,"compact":true,"density":"dense","notice":"choice_not_saved"});"#
        );
        let none = AppearanceView {
            notice: None,
            ..view
        };
        assert!(
            encode_appearance_view(&none)
                .unwrap()
                .ends_with(r#""notice":null});"#)
        );
    }

    #[test]
    fn appearance_view_names_round_trip_through_decode() {
        use vigie_app::appearance::Appearance;
        let round = |choice: Appearance, key: &str, name: &str, command: AppearanceCommand| {
            let view = AppearanceView {
                choice,
                open: false,
                notice: None,
            };
            let js = encode_appearance_view(&view).unwrap();
            assert!(js.contains(&format!(r#""{key}":"{name}""#)));
            let raw = format!(r#"{{"cmd":"appearance_{key}","value":"{name}"}}"#);
            assert_eq!(decode(&raw), Ok(UiCommand::Appearance(command)));
        };
        for v in ThemeChoice::ALL {
            let choice = Appearance {
                theme: *v,
                ..Appearance::default()
            };
            round(choice, "theme", v.name(), AppearanceCommand::SetTheme(*v));
        }
        for v in Accent::ALL {
            let choice = Appearance {
                accent: *v,
                ..Appearance::default()
            };
            round(choice, "accent", v.name(), AppearanceCommand::SetAccent(*v));
        }
        for v in BackdropStyle::ALL {
            let choice = Appearance {
                backdrop: *v,
                ..Appearance::default()
            };
            round(
                choice,
                "backdrop",
                v.name(),
                AppearanceCommand::SetBackdrop(*v),
            );
        }
        for on in [false, true] {
            let choice = Appearance {
                compact: on,
                ..Appearance::default()
            };
            let view = AppearanceView {
                choice,
                open: false,
                notice: None,
            };
            let js = encode_appearance_view(&view).unwrap();
            assert!(js.contains(&format!(r#""compact":{on}"#)));
            let raw = format!(r#"{{"cmd":"appearance_compact","value":{on}}}"#);
            assert_eq!(
                decode(&raw),
                Ok(UiCommand::Appearance(AppearanceCommand::SetCompact(on)))
            );
        }
        for v in Density::ALL {
            let choice = Appearance {
                density: *v,
                ..Appearance::default()
            };
            round(
                choice,
                "density",
                v.name(),
                AppearanceCommand::SetDensity(*v),
            );
        }
    }

    #[test]
    fn appearance_script_is_a_fixed_shape() {
        assert_eq!(
            encode_appearance(Theme::Dark, Accent::Teal, Density::Dense).unwrap(),
            r#"vigie.setAppearance({"theme":"dark","accent":"teal","density":"dense"});"#
        );
    }

    #[test]
    fn every_appearance_script_names_only_plain_tokens() {
        for (theme, accent, density) in Theme::ALL.iter().flat_map(|t| {
            Accent::ALL
                .iter()
                .flat_map(move |a| Density::ALL.iter().map(move |d| (t, a, d)))
        }) {
            {
                let script = encode_appearance(*theme, *accent, *density).unwrap();
                let names = format!("{} {} {}", theme.name(), accent.name(), density.name());
                assert!(
                    names
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c == '-' || c == ' ')
                );
                assert_eq!(script.matches('"').count(), 12, "{script}");
                assert_eq!(
                    script,
                    format!(
                        r#"vigie.setAppearance({{"theme":"{}","accent":"{}","density":"{}"}});"#,
                        theme.name(),
                        accent.name(),
                        density.name()
                    )
                );
            }
        }
    }

    const RAW: &str = "a\u{2028}b\u{2029}c";

    fn assert_escaped(script: &str) {
        assert!(!script.contains(['\u{2028}', '\u{2029}']), "raw separator");
        assert!(script.contains(r"a\u2028b\u2029c"), "{script}");
    }

    #[test]
    fn encode_render_goes_through_encode_call() {
        let rows = [TabRow {
            id: TabId::from_raw(1),
            label: TabLabel::from_raw(RAW),
            active: true,
            renderer_lost: false,
        }];
        let bar = AddressBar {
            text: Some(AddressText::from_raw(RAW)),
            notice: None,
        };
        let out = encode_render(&rows, &bar, InterfaceFocus::Focused).unwrap();
        assert_eq!(out.matches(r"a\u2028b\u2029c").count(), 2, "{out}");
        assert_escaped(&out);
    }

    #[test]
    fn encode_history_goes_through_encode_call() {
        use vigie_app::history_view::HistoryLabel;
        let row = HistoryRow {
            id: HistoryEntryId::from_raw(1),
            url: AddressText::from_raw(RAW),
            label: HistoryLabel::from_raw(RAW),
        };
        let view = HistoryView {
            status: HistoryStatus::Enabled,
            rows: vec![row],
            searched: false,
            query: HistoryQuery::new("").unwrap(),
            recovery: RecoveryOffer::Hidden,
        };
        let out = encode_history(Some(&view)).unwrap();
        assert_eq!(out.matches(r"a\u2028b\u2029c").count(), 2, "{out}");
        assert_escaped(&out);
    }

    #[test]
    fn full_panel_fits_and_is_recorded() {
        let url = format!("https://a.test/{}", "a".repeat(1_000));
        let title = "é".repeat(PageTitle::MAX_CHARS);
        let entries: Vec<_> = (0..200).map(|n| entry(n, &url, Some(&title))).collect();
        let out = encode_history(Some(&view(HistoryStatus::Enabled, &entries))).unwrap();
        // Recorded size: 200 rows of ~1 KiB address and a title of the maximum length.
        assert_eq!(out.len(), 414_439);
        assert!(out.len() < 1 << 20, "{}", out.len());
    }

    use proptest::prelude::Strategy as _;

    /// The one list of command tags with their real fields (name, valid JSON value).
    const KNOWN: &[(&str, &[(&str, &str)])] = &[
        ("activate", &[("tab", r#""7""#)]),
        ("close", &[("tab", r#""7""#)]),
        ("reload", &[("tab", r#""7""#)]),
        ("new_tab", &[]),
        ("go", &[("text", r#""rust""#)]),
        ("history_search", &[("query", r#""rust""#)]),
        ("history_open", &[("entry", r#""7""#)]),
        ("history_remove", &[("entry", r#""7""#)]),
        ("history_clear", &[]),
        ("history_close", &[]),
        ("history_recover", &[]),
        ("keys_open", &[]),
        ("keys_close", &[]),
        (
            "key_set",
            &[("provider", r#""openai""#), ("key", r#""sk""#)],
        ),
        ("key_remove", &[("provider", r#""openai""#)]),
        ("ai_open", &[]),
        ("ai_close", &[]),
        ("ai_select", &[("provider", r#""openai""#)]),
        ("ai_send", &[("text", r#""hi""#)]),
        ("ai_stop", &[]),
        ("ai_new", &[]),
        ("ai_shown", &[]),
        ("interface_shown", &[]),
        ("conceal", &[]),
        ("appearance_open", &[]),
        ("appearance_close", &[]),
        ("appearance_theme", &[("value", r#""dark""#)]),
        ("appearance_accent", &[("value", r#""teal""#)]),
        ("appearance_backdrop", &[("value", r#""tint""#)]),
        ("appearance_card", &[("value", "true")]),
        ("appearance_compact", &[("value", "true")]),
        ("appearance_density", &[("value", r#""dense""#)]),
    ];

    /// Exhaustive on purpose: a new `WireCommand` variant does not compile until it is listed
    /// here. `known_table_covers_every_variant` counts the variants in the enum's source, so it
    /// then fails until `KNOWN` has its entry; no other manual step.
    fn tag_of(command: &WireCommand) -> Option<&'static str> {
        Some(match command {
            WireCommand::Activate { .. } => "activate",
            WireCommand::Close { .. } => "close",
            WireCommand::Reload { .. } => "reload",
            WireCommand::NewTab {} => "new_tab",
            WireCommand::Go { .. } => "go",
            WireCommand::HistorySearch { .. } => "history_search",
            WireCommand::HistoryOpen { .. } => "history_open",
            WireCommand::HistoryRemove { .. } => "history_remove",
            WireCommand::HistoryClear {} => "history_clear",
            WireCommand::HistoryClose {} => "history_close",
            WireCommand::HistoryRecover {} => "history_recover",
            WireCommand::KeysOpen {} => "keys_open",
            WireCommand::KeysClose {} => "keys_close",
            WireCommand::KeySet { .. } => "key_set",
            WireCommand::KeyRemove { .. } => "key_remove",
            WireCommand::AiOpen {} => "ai_open",
            WireCommand::AiClose {} => "ai_close",
            WireCommand::AiSelect { .. } => "ai_select",
            WireCommand::AiSend { .. } => "ai_send",
            WireCommand::AiStop {} => "ai_stop",
            WireCommand::AiNew {} => "ai_new",
            WireCommand::AiShown {} => "ai_shown",
            WireCommand::InterfaceShown {} => "interface_shown",
            WireCommand::Conceal {} => "conceal",
            WireCommand::AppearanceOpen {} => "appearance_open",
            WireCommand::AppearanceClose {} => "appearance_close",
            WireCommand::AppearanceTheme { .. } => "appearance_theme",
            WireCommand::AppearanceAccent { .. } => "appearance_accent",
            WireCommand::AppearanceBackdrop { .. } => "appearance_backdrop",
            WireCommand::AppearanceCard { .. } => "appearance_card",
            WireCommand::AppearanceCompact { .. } => "appearance_compact",
            WireCommand::AppearanceDensity { .. } => "appearance_density",
            WireCommand::Unknown => return None,
        })
    }

    fn message(tag: &str, fields: &[(&str, &str)]) -> String {
        let fields: Vec<String> = fields
            .iter()
            .map(|(name, value)| format!(r#","{name}":{value}"#))
            .collect();
        format!(r#"{{"cmd":"{tag}"{}}}"#, fields.concat())
    }

    #[test]
    fn known_table_covers_every_variant() {
        let mut tags = Vec::new();
        for (tag, fields) in KNOWN {
            let raw = message(tag, fields);
            let wire: WireCommand = serde_json::from_str(&raw).unwrap();
            assert_eq!(tag_of(&wire), Some(*tag));
            assert!(decode(&raw).is_ok(), "{raw}");
            tags.push(*tag);
        }
        tags.sort_unstable();
        tags.dedup();
        // `Unknown` is the `#[serde(other)]` catch-all, not a command.
        let commands = enum_variants("WireCommand")
            .into_iter()
            .filter(|name| *name != "Unknown");
        assert_eq!(
            tags.len(),
            commands.count(),
            "KNOWN lacks a WireCommand variant"
        );
    }

    /// Variant names of the enum `name`, read from this file's own source: the variants are
    /// the lines at exactly four spaces of indent inside `enum name { ... }`.
    fn enum_variants(name: &str) -> Vec<&'static str> {
        let source = include_str!("ui_protocol.rs");
        let head = format!("\nenum {name} {{\n");
        let body = source.split(head.as_str()).nth(1).unwrap_or_default();
        let body = body.split("\n}\n").next().unwrap_or_default();
        body.lines()
            .filter_map(|line| line.strip_prefix("    "))
            .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
            .filter_map(|line| line.split([' ', ',', '{', '(']).next())
            .collect()
    }

    #[test]
    fn enum_variants_reads_the_source() {
        assert!(enum_variants("WireCommand").contains(&"KeyRemove"));
    }

    /// Wire names of every provider.
    fn providers() -> Vec<String> {
        ProviderKind::ALL.map(|k| k.name().to_owned()).to_vec()
    }

    /// Most fields any `KNOWN` entry has: the fuzzer generates one value per field.
    fn max_fields() -> usize {
        KNOWN.iter().map(|(_, f)| f.len()).max().unwrap_or_default()
    }

    /// Every field name used by `KNOWN`, plus one that no command has.
    fn field_names() -> Vec<&'static str> {
        let mut names: Vec<&str> = KNOWN
            .iter()
            .flat_map(|(_, fields)| fields.iter().map(|(name, _)| *name))
            .collect();
        names.push("x");
        names.sort_unstable();
        names.dedup();
        names
    }

    fn json_value() -> impl proptest::strategy::Strategy<Value = String> {
        proptest::prop_oneof![
            proptest::prelude::any::<i64>().prop_map(|n| n.to_string()),
            proptest::prelude::any::<String>()
                .prop_map(|s| serde_json::to_string(&s).unwrap_or_default()),
            // Long strings reach the query (512) and key (1024) limits.
            (0..4096usize).prop_map(|n| format!("\"{}\"", "k".repeat(n))),
            // Over `AddressInput::MAX_LEN` (8192) yet within `MAX_MESSAGE_LEN`.
            (AddressInput::MAX_LEN + 1..MAX_MESSAGE_LEN - 64)
                .prop_map(|n| format!("\"{}\"", "k".repeat(n))),
            proptest::sample::select(
                providers()
                    .into_iter()
                    .chain(["x".to_owned()])
                    .collect::<Vec<_>>()
            )
            .prop_map(|p| format!("\"{p}\"")),
            proptest::strategy::Just("null".to_owned()),
        ]
    }

    proptest::proptest! {
        #[test]
        fn decode_never_panics(raw in proptest::collection::vec(proptest::prelude::any::<char>(), 0..2048)) {
            let raw: String = raw.into_iter().collect();
            drop(decode(&raw));
        }

        /// Real tags with real field names and arbitrary values, known tags with a wrong field,
        /// and arbitrary tags and fields: no panic.
        #[test]
        fn decode_never_panics_on_json_shaped_input(
            index in 0..KNOWN.len(),
            values in proptest::collection::vec(json_value(), max_fields()),
            wrong in proptest::sample::select(field_names()),
            arbitrary_tag in proptest::prelude::any::<String>(),
            mode in 0..10u8,
        ) {
            let (tag, fields) = KNOWN.get(index).copied().unwrap_or_default();
            let first = values.first().map_or("", String::as_str);
            let raw = match mode {
                // Real field set, arbitrary values (4 in 10).
                0..=3 => {
                    let fuzzed: Vec<(&str, &str)> = fields
                        .iter()
                        .zip(values.iter())
                        .map(|((name, _), value)| (*name, value.as_str()))
                        .collect();
                    message(tag, &fuzzed)
                }
                // Real field set, valid values (2 in 10).
                4 | 5 => message(tag, fields),
                // Known tag, one possibly wrong field.
                6..=8 => message(tag, &[(wrong, first)]),
                // Arbitrary tag.
                _ => {
                    let quoted = serde_json::to_string(&arbitrary_tag).unwrap_or_default();
                    format!(r#"{{"cmd":{quoted},"{wrong}":{first}}}"#)
                }
            };
            drop(decode(&raw));
        }
    }
}

#[cfg(test)]
mod keys_tests {
    use super::*;
    use vigie_app::keys_view::KeyRow;

    const WITNESS: &str = "sk-WITNESS-0123";

    fn set(provider: &str, key: &str) -> String {
        format!(r#"{{"cmd":"key_set","provider":"{provider}","key":"{key}"}}"#)
    }

    #[test]
    fn valid_key_messages_decode() {
        let cases = [
            (r#"{"cmd":"keys_open"}"#, KeyCommand::Open),
            (r#"{"cmd":"keys_close"}"#, KeyCommand::Close),
            (
                r#"{"cmd":"key_set","provider":"openai","key":"sk"}"#,
                KeyCommand::Set(ProviderKind::OpenAi, ApiKeyInput::new("sk".into())),
            ),
            (
                r#"{"cmd":"key_remove","provider":"anthropic"}"#,
                KeyCommand::Remove(ProviderKind::Anthropic),
            ),
            (
                r#"{"cmd":"key_remove","provider":"mistral"}"#,
                KeyCommand::Remove(ProviderKind::Mistral),
            ),
            (
                r#"{"cmd":"key_remove","provider":"ollama"}"#,
                KeyCommand::Remove(ProviderKind::Ollama),
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Ok(UiCommand::Keys(expected)), "{raw}");
        }
    }

    #[test]
    fn bad_key_messages_are_rejected() {
        let cases = [
            (
                r#"{"cmd":"key_set","provider":"openai","key":"sk","extra":1}"#,
                UiMessageError::Malformed,
            ),
            (
                r#"{"cmd":"key_set","provider":"OPENAI","key":"sk"}"#,
                UiMessageError::Malformed,
            ),
            (
                r#"{"cmd":"key_set","provider":"openai"}"#,
                UiMessageError::Malformed,
            ),
            (
                r#"{"cmd":"key_set","provider":"openai","key":5}"#,
                UiMessageError::Malformed,
            ),
            (r#"{"cmd":"keys_open","x":1}"#, UiMessageError::Malformed),
        ];
        for (raw, expected) in cases {
            assert_eq!(decode(raw), Err(expected), "{raw}");
        }
    }

    #[test]
    fn key_length_is_checked_after_trimming() {
        let long = "a".repeat(ApiKey::MAX_LEN + 1);
        let ok = "a".repeat(ApiKey::MAX_LEN);
        let pad = " ".repeat(5_000);
        assert_eq!(
            decode(&set("openai", &long)),
            Err(UiMessageError::KeyTooLong)
        );
        assert_eq!(
            decode(&set("openai", &format!("{pad}{long}{pad}"))),
            Err(UiMessageError::KeyTooLong)
        );
        assert!(decode(&set("openai", &format!("{pad}{ok}{pad}"))).is_ok());
    }

    #[test]
    fn key_remove_and_close_reject_malformed_input() {
        for raw in [
            r#"{"cmd":"key_remove","provider":"nope"}"#,
            r#"{"cmd":"key_remove"}"#,
            r#"{"cmd":"key_remove","provider":"openai","x":1}"#,
            r#"{"cmd":"keys_close","x":1}"#,
        ] {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn appearance_commands_decode() {
        use vigie_app::appearance::Theme;
        let cases = [
            (r#"{"cmd":"appearance_open"}"#, AppearanceCommand::Open),
            (r#"{"cmd":"appearance_close"}"#, AppearanceCommand::Close),
            (
                r#"{"cmd":"appearance_theme","value":"dark"}"#,
                AppearanceCommand::SetTheme(ThemeChoice::Fixed(Theme::Dark)),
            ),
            (
                r#"{"cmd":"appearance_theme","value":"system"}"#,
                AppearanceCommand::SetTheme(ThemeChoice::System),
            ),
            (
                r#"{"cmd":"appearance_accent","value":"teal"}"#,
                AppearanceCommand::SetAccent(Accent::Teal),
            ),
            (
                r#"{"cmd":"appearance_backdrop","value":"gradient"}"#,
                AppearanceCommand::SetBackdrop(BackdropStyle::Gradient),
            ),
            (
                r#"{"cmd":"appearance_card","value":false}"#,
                AppearanceCommand::SetCard(false),
            ),
            (
                r#"{"cmd":"appearance_compact","value":true}"#,
                AppearanceCommand::SetCompact(true),
            ),
            (
                r#"{"cmd":"appearance_density","value":"dense"}"#,
                AppearanceCommand::SetDensity(Density::Dense),
            ),
        ];
        for (raw, cmd) in cases {
            assert_eq!(decode(raw), Ok(UiCommand::Appearance(cmd)), "{raw}");
        }
    }

    #[test]
    fn malformed_appearance_messages_fail_without_panic() {
        for raw in [
            r#"{"cmd":"appearance_theme"}"#,
            r#"{"cmd":"appearance_theme","value":"Dark"}"#,
            r#"{"cmd":"appearance_theme","value":""}"#,
            r#"{"cmd":"appearance_theme","value":null}"#,
            r#"{"cmd":"appearance_theme","value":3}"#,
            r#"{"cmd":"appearance_accent","value":"red"}"#,
            r#"{"cmd":"appearance_backdrop","value":"system"}"#,
            r#"{"cmd":"appearance_card","value":"true"}"#,
            r#"{"cmd":"appearance_card"}"#,
            r#"{"cmd":"appearance_compact","value":"true"}"#,
            r#"{"cmd":"appearance_compact"}"#,
            r#"{"cmd":"appearance_density","value":"Dense"}"#,
            r#"{"cmd":"appearance_density","value":1}"#,
            r#"{"cmd":"appearance_density"}"#,
            r#"{"cmd":"appearance_open","x":1}"#,
        ] {
            assert_eq!(decode(raw), Err(UiMessageError::Malformed), "{raw}");
        }
    }

    #[test]
    fn decode_errors_never_echo_the_key() {
        let long = format!("{WITNESS}{}", "a".repeat(ApiKey::MAX_LEN));
        let raws = [
            set("openai", &long),
            set("nope", WITNESS),
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{WITNESS}","x":1}}"#),
            format!(r#"{{"cmd":"key_set","provider":"openai","key":"{WITNESS}""#),
        ];
        for raw in raws {
            let err = decode(&raw).unwrap_err();
            assert!(!format!("{err}").contains(WITNESS));
            assert!(!format!("{err:?}").contains(WITNESS));
        }
    }

    #[test]
    fn opening_is_a_json_number() {
        let js = encode_keys(&view(KeychainState::Available, None), 2).unwrap();
        assert!(js.contains("\"opening\":2"), "{js}");
        assert!(!js.contains("\"opening\":\"2\""), "{js}");
    }

    #[test]
    fn opening_u64_max_is_a_json_number() {
        let js = encode_keys(&view(KeychainState::Available, None), u64::MAX).unwrap();
        assert!(js.contains("\"opening\":18446744073709551615"), "{js}");
    }

    fn view(keychain: KeychainState, notice: Option<KeyNotice>) -> KeysView {
        KeysView {
            keychain,
            rows: vec![
                KeyRow {
                    provider: ProviderKind::OpenAi,
                    state: KeyState::Configured,
                },
                KeyRow {
                    provider: ProviderKind::Mistral,
                    state: KeyState::NotConfigured,
                },
                KeyRow {
                    provider: ProviderKind::Ollama,
                    state: KeyState::NoKeyNeeded,
                },
            ],
            notice,
        }
    }

    #[derive(Deserialize)]
    struct Row {
        provider: String,
        state: String,
    }

    #[derive(Deserialize)]
    struct Notice {
        kind: String,
        provider: Option<String>,
        error: Option<String>,
    }

    #[derive(Deserialize)]
    struct Keys {
        keychain: String,
        rows: Vec<Row>,
        notice: Option<Notice>,
    }

    fn parse(js: &str) -> Keys {
        let json = js
            .strip_prefix("vigie.renderKeys(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn wire_mappings_use_fixed_tokens() {
        let keychain = WireKeychain::from(KeychainState::AccessDenied);
        let state = WireKeyState::from(KeyState::NoKeyNeeded);
        assert_eq!(
            serde_json::to_string(&keychain).unwrap(),
            r#""access_denied""#
        );
        assert_eq!(serde_json::to_string(&state).unwrap(), r#""no_key_needed""#);
    }

    #[test]
    fn no_shape_of_the_view_carries_a_key() {
        let p = ProviderKind::OpenAi;
        let rejected = |e| Some(KeyNotice::Rejected(p, e));
        let store = |e| Some(KeyNotice::Store(e));
        let notices = [
            None,
            Some(KeyNotice::Saved(p)),
            Some(KeyNotice::Removed(p)),
            Some(KeyNotice::KeyNotRequired(p)),
            rejected(ApiKeyError::Empty),
            rejected(ApiKeyError::TooLong { max: 1 }),
            rejected(ApiKeyError::ContainsWhitespace),
            rejected(ApiKeyError::InvalidCharacter),
            store(SecretStoreError::Unavailable),
            store(SecretStoreError::AccessDenied),
            store(SecretStoreError::Malformed),
            store(SecretStoreError::Failed),
        ];
        for keychain in [
            KeychainState::Available,
            KeychainState::Unavailable,
            KeychainState::AccessDenied,
        ] {
            for notice in &notices {
                let js = encode_keys(&view(keychain, *notice), 0).unwrap();
                assert!(!js.contains(WITNESS), "{js}");
                assert!(!js.contains("sk-"), "{js}");
            }
        }
    }

    #[test]
    fn keychain_states_and_rows_encode() {
        let cases = [
            (KeychainState::Available, "available"),
            (KeychainState::Unavailable, "unavailable"),
            (KeychainState::AccessDenied, "access_denied"),
        ];
        for (state, token) in cases {
            let v = parse(&encode_keys(&view(state, None), 0).unwrap());
            assert_eq!(v.keychain, token);
            assert!(v.notice.is_none());
            let rows: Vec<_> = v
                .rows
                .iter()
                .map(|r| (r.provider.as_str(), r.state.as_str()))
                .collect();
            assert_eq!(
                rows,
                [
                    ("openai", "configured"),
                    ("mistral", "not_configured"),
                    ("ollama", "no_key_needed")
                ]
            );
        }
    }

    #[test]
    fn notices_encode_to_fixed_tokens() {
        let p = ProviderKind::Anthropic;
        let mut cases = vec![
            (KeyNotice::Saved(p), "saved", Some("anthropic"), None),
            (KeyNotice::Removed(p), "removed", Some("anthropic"), None),
            (
                KeyNotice::KeyNotRequired(p),
                "key_not_required",
                Some("anthropic"),
                None,
            ),
        ];
        for (e, t) in [
            (ApiKeyError::Empty, "empty"),
            (ApiKeyError::TooLong { max: 1 }, "too_long"),
            (ApiKeyError::ContainsWhitespace, "contains_whitespace"),
            (ApiKeyError::InvalidCharacter, "invalid_character"),
        ] {
            cases.push((
                KeyNotice::Rejected(p, e),
                "rejected",
                Some("anthropic"),
                Some(t),
            ));
        }
        for (e, t) in [
            (SecretStoreError::Unavailable, "unavailable"),
            (SecretStoreError::AccessDenied, "access_denied"),
            (SecretStoreError::Malformed, "malformed"),
            (SecretStoreError::Failed, "failed"),
        ] {
            cases.push((KeyNotice::Store(e), "store", None, Some(t)));
        }
        for (state, token) in [
            (KeychainState::Available, "available"),
            (KeychainState::Unavailable, "unavailable"),
            (KeychainState::AccessDenied, "access_denied"),
        ] {
            for (notice, kind, provider, error) in &cases {
                let v = parse(&encode_keys(&view(state, Some(*notice)), 0).unwrap());
                assert_eq!(v.keychain, token);
                let n = v.notice.unwrap();
                assert_eq!(n.kind, *kind);
                assert_eq!(n.provider.as_deref(), *provider);
                assert_eq!(n.error.as_deref(), *error);
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn key_set_prefix_never_panics(tail in "\\PC{0,200}") {
            drop(decode(&format!(r#"{{"cmd":"key_set",{tail}"#)));
        }
    }

    fn ai_send(text: &str) -> Result<UiCommand, UiMessageError> {
        decode(&format!(
            r#"{{"cmd":"ai_send","text":{}}}"#,
            serde_json::to_string(text).map_err(|_| UiMessageError::Encode)?
        ))
    }

    #[test]
    fn ai_shown_decodes_and_rejects_fields() {
        assert_eq!(decode(r#"{"cmd":"ai_shown"}"#), Ok(UiCommand::AiPanelShown));
        assert!(decode(r#"{"cmd":"ai_shown","text":"x"}"#).is_err());
    }

    #[test]
    fn interface_shown_decodes_and_rejects_fields() {
        assert_eq!(
            decode(r#"{"cmd":"interface_shown"}"#),
            Ok(UiCommand::InterfaceShown)
        );
        assert_eq!(
            decode(r#"{"cmd":"interface_shown","text":"x"}"#),
            Err(UiMessageError::Malformed)
        );
    }

    #[test]
    fn conceal_decodes_and_rejects_fields_and_case() {
        assert_eq!(decode(r#"{"cmd":"conceal"}"#), Ok(UiCommand::Conceal));
        assert_eq!(
            decode(r#"{"cmd":"conceal","x":1}"#),
            Err(UiMessageError::Malformed)
        );
        assert_eq!(decode(r#"{"cmd":"Conceal"}"#), Err(UiMessageError::Unknown));
    }

    #[test]
    fn ai_commands_decode() {
        let ai = |c| Ok(UiCommand::Ai(c));
        assert_eq!(decode(r#"{"cmd":"ai_open"}"#), ai(AiCommand::Open));
        assert_eq!(decode(r#"{"cmd":"ai_close"}"#), ai(AiCommand::Close));
        assert_eq!(decode(r#"{"cmd":"ai_stop"}"#), ai(AiCommand::Stop));
        assert_eq!(
            decode(r#"{"cmd":"ai_new"}"#),
            ai(AiCommand::NewConversation)
        );
        assert_eq!(
            decode(r#"{"cmd":"ai_select","provider":"openai"}"#),
            ai(AiCommand::Select(ProviderKind::OpenAi))
        );
        assert_eq!(
            ai_send("  hello "),
            ai(AiCommand::Send(MessageText::parse("hello").unwrap()))
        );
    }

    #[test]
    fn ai_select_unknown_provider_is_malformed() {
        // Same as `key_remove`: the provider is rejected by serde, so `Malformed`.
        assert_eq!(
            decode(r#"{"cmd":"ai_select","provider":"nope"}"#),
            Err(UiMessageError::Malformed)
        );
        assert_eq!(
            decode(r#"{"cmd":"ai_select"}"#),
            Err(UiMessageError::Malformed)
        );
    }

    #[test]
    fn ai_send_bounds() {
        assert_eq!(ai_send(""), Err(UiMessageError::EmptyPrompt));
        assert_eq!(ai_send(" \n\t"), Err(UiMessageError::EmptyPrompt));
        assert!(ai_send(&"a".repeat(PROMPT_MAX_BYTES)).is_ok());
        assert_eq!(
            ai_send(&"a".repeat(PROMPT_MAX_BYTES + 1)),
            Err(UiMessageError::PromptTooLong)
        );
        // 2-byte char straddling the boundary: 8 191 + 2 = 8 193 bytes.
        let straddle = format!("{}é", "a".repeat(PROMPT_MAX_BYTES - 1));
        assert_eq!(ai_send(&straddle), Err(UiMessageError::PromptTooLong));
        let fits = format!("{}é", "a".repeat(PROMPT_MAX_BYTES - 2));
        assert!(ai_send(&fits).is_ok());
    }

    #[test]
    fn ai_errors_never_echo_input() {
        let secret = "sk-secret-prompt";
        for raw in [
            ai_send(&format!("{secret}{}", "a".repeat(PROMPT_MAX_BYTES))),
            decode(&format!(r#"{{"cmd":"ai_select","provider":"{secret}"}}"#)),
        ] {
            let error = raw.unwrap_err();
            assert!(!format!("{error} {error:?}").contains(secret));
        }
    }

    const HOSTILE: &str = "</script><!-- \u{2028}\u{2029} \" \\ \0 javascript:alert(1) &lt;b&gt;";

    /// The argument of the single call `vigie.<name>(<json>);`, decoded.
    fn call_arg<T: serde::de::DeserializeOwned>(script: &str, name: &str) -> T {
        let inner = script
            .strip_prefix(&format!("vigie.{name}("))
            .and_then(|s| s.strip_suffix(");"))
            .unwrap();
        assert!(!inner.contains("</") && !inner.contains("<!--"));
        assert!(!inner.contains(['\u{2028}', '\u{2029}']));
        serde_json::from_str(inner).unwrap()
    }

    #[test]
    fn ai_append_round_trips_hostile_text() {
        let script = encode_ai_append(HOSTILE).unwrap();
        assert_eq!(call_arg::<String>(&script, "aiAppend"), HOSTILE);
    }

    proptest::proptest! {
        #[test]
        fn any_text_round_trips_through_append(text in proptest::prelude::any::<String>()) {
            let script = encode_ai_append(&text).unwrap();
            proptest::prop_assert_eq!(call_arg::<String>(&script, "aiAppend"), text);
        }

        #[test]
        fn any_prompt_round_trips_through_send(text in proptest::prelude::any::<String>()) {
            proptest::prop_assume!(text.len() <= PROMPT_MAX_BYTES && !text.trim().is_empty());
            let expected = MessageText::parse(&text).unwrap();
            proptest::prop_assert_eq!(ai_send(&text), Ok(UiCommand::Ai(AiCommand::Send(expected))));
        }
    }

    fn ai_view(turns: Vec<vigie_app::ai_panel::TurnView<'_>>) -> AiPanelView<'_> {
        AiPanelView {
            open: true,
            selected: Some(ProviderKind::OpenAi),
            providers: ProviderKind::ALL.map(|p| (p, KeyState::Configured)),
            turns,
            sending: true,
            notice: Some(AiNotice::KeyMissing(ProviderKind::Ollama)),
        }
    }

    #[test]
    fn render_ai_maps_fields_and_keeps_hostile_text_verbatim() {
        use vigie_app::ai_panel::TurnView;
        let view = ai_view(vec![
            TurnView {
                role: Role::User,
                text: HOSTILE,
                state: TurnState::Complete,
            },
            TurnView {
                role: Role::Assistant,
                text: "<script>x</script>",
                state: TurnState::Failed(AiNotice::Truncated),
            },
        ]);
        let v: OwnedAi = call_arg(&encode_ai(&view, false).unwrap(), "renderAi");
        assert!(v.open && v.sending);
        assert_eq!(v.selected.as_deref(), Some("openai"));
        assert_eq!(v.providers.len(), 4);
        assert_eq!(v.providers[0].state, "configured");
        let notice = v.notice.unwrap();
        assert_eq!(
            (notice.code.as_str(), notice.provider.as_deref()),
            ("key_missing", Some("ollama"))
        );
        assert_eq!(v.turns[0].role, "user");
        assert_eq!(v.turns[0].text, HOSTILE);
        assert_eq!(v.turns[0].state, "complete");
        assert_eq!(v.turns[1].role, "assistant");
        assert_eq!(v.turns[1].text, "<script>x</script>");
        assert_eq!(v.turns[1].state, "failed");
        assert_eq!(v.turns[1].notice.as_ref().unwrap().code, "truncated");
    }

    #[derive(serde::Deserialize)]
    struct OwnedAiNotice {
        code: String,
        provider: Option<String>,
    }

    #[derive(serde::Deserialize)]
    struct OwnedAiTurn {
        role: String,
        text: String,
        state: String,
        notice: Option<OwnedAiNotice>,
    }

    #[derive(serde::Deserialize)]
    struct OwnedAiProvider {
        state: String,
    }

    #[derive(serde::Deserialize)]
    struct OwnedAi {
        open: bool,
        selected: Option<String>,
        providers: Vec<OwnedAiProvider>,
        turns: Vec<OwnedAiTurn>,
        sending: bool,
        notice: Option<OwnedAiNotice>,
    }

    #[test]
    fn render_ai_never_carries_a_key() {
        let view = ai_view(Vec::new());
        assert!(!encode_ai(&view, false).unwrap().contains("sk-"));
    }
}
