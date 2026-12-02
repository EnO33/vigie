//! Adaptateur du moteur web : wry (`WebKitGTK`) sur X11 (ADR-0005).

mod chrome;
mod engine;
mod environment;
mod policy;
mod ui_protocol;

pub use chrome::{ChromeError, WryChrome};
pub use engine::WryPageEngine;
pub use environment::{EnvironmentError, X11Environment};
pub use ui_protocol::{
    MAX_MESSAGE_LEN, UiMessageError, decode, encode_history, encode_keys, encode_render,
};
