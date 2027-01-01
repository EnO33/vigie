//! Adaptateur du moteur web : wry (`WebKitGTK`) sur X11 (ADR-0005).

mod chrome;
mod engine;
mod environment;
mod hover;
mod policy;
mod replay;
mod shortcut;
mod tokens_css;
mod ui_protocol;
mod view_host;

pub use chrome::{ChromeError, OnLost, WindowKeySinks, WryChrome};
pub use engine::WryPageEngine;
pub use environment::{EnvironmentError, X11Environment};
pub use hover::{HoverError, POLL_INTERVAL, PointerWatch, watch_pointer};
pub use replay::on_replay;
pub use shortcut::{Chord, on_chord, on_panel_toggle};
pub use ui_protocol::{
    InterfaceFocus, MAX_MESSAGE_LEN, PROMPT_MAX_BYTES, UiMessageError, decode, encode_ai,
    encode_ai_append, encode_appearance_view, encode_history, encode_keys, encode_render,
};
pub use view_host::ViewHost;
