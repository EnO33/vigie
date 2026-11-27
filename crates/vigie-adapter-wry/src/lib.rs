//! Adaptateur du moteur web : wry (`WebKitGTK`) sur X11 (ADR-0005).

mod environment;
// shortcut: compilé en test seulement tant que la colle wry (stories suivantes) ne l'appelle pas,
// sinon `dead_code` échoue sous `-D warnings` et `#[allow]` est interdit ; retirer le `cfg` alors.
#[cfg(test)]
mod policy;

pub use environment::{EnvironmentError, X11Environment};
