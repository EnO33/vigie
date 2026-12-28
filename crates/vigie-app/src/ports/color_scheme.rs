//! Colour-scheme port: follows the OS light/dark preference (ADR-0016 §6).

use std::ops::ControlFlow;

use crate::appearance::ColorScheme;

/// Why the OS colour scheme could not be read. Fixed sentences: no source, no bus text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ColorSchemeError {
    /// The session bus or the portal cannot be reached, or another error occurred.
    #[error("system colour scheme service unavailable")]
    Unavailable,
    /// The service has no colour-scheme setting.
    #[error("system colour scheme setting not found")]
    SettingNotFound,
    /// The service does not support the colour-scheme setting.
    #[error("system colour scheme not supported")]
    Unsupported,
    /// The service did not answer in time.
    #[error("system colour scheme read timed out")]
    Timeout,
    /// The service gave a value outside the known schemes.
    #[error("system colour scheme value unknown")]
    UnknownValue,
    /// The service disconnected without replying (e.g. a portal crash).
    #[error("system colour scheme service disconnected")]
    Disconnected,
}

/// Receives every result; returning `Break` stops following.
pub type SchemeSink =
    Box<dyn FnMut(Result<ColorScheme, ColorSchemeError>) -> ControlFlow<()> + Send>;

/// A source of the OS colour scheme.
pub trait ColorSchemeSource {
    /// Starts following. Returns the first result if it is known within the startup bound,
    /// `None` otherwise. Every result, the first included, is also given to `sink`, except a
    /// spawn failure, which is only returned; following stops when `sink` returns `Break`.
    fn follow(self: Box<Self>, sink: SchemeSink) -> Option<Result<ColorScheme, ColorSchemeError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [ColorSchemeError; 6] = [
        ColorSchemeError::Unavailable,
        ColorSchemeError::SettingNotFound,
        ColorSchemeError::Unsupported,
        ColorSchemeError::Timeout,
        ColorSchemeError::UnknownValue,
        ColorSchemeError::Disconnected,
    ];

    #[test]
    fn messages_are_fixed_sentences() {
        for e in ALL {
            let m = e.to_string();
            assert_ne!(m, "");
            assert!(!m.contains("org.freedesktop"));
        }
    }
}
