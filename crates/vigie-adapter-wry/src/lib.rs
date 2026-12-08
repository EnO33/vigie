//! Adaptateur du moteur web : wry (`WebKitGTK`) sur X11 (ADR-0005).

mod chrome;
mod engine;
mod environment;
mod policy;
mod ui_protocol;
mod view_host;

pub use chrome::{ChromeError, OnLost, WryChrome};
pub use engine::WryPageEngine;
pub use environment::{EnvironmentError, X11Environment};
pub use ui_protocol::{
    InterfaceFocus, MAX_MESSAGE_LEN, UiMessageError, decode, encode_history, encode_keys,
    encode_render,
};
pub use view_host::ViewHost;
