//! Measurement helper for story #210 (not shipped in the binary).
//!
//! `store_raw <provider> <hex>`: stores the decoded bytes as the keychain entry of `<provider>`
//! (service `vigie`), bypassing `ApiKey` validation. `secret-tool` refuses non-UTF-8 input, so this
//! is the only way to plant an entry that is not valid UTF-8.

use std::process::ExitCode;
#[cfg(target_os = "linux")]
use std::sync::Arc;

#[cfg(target_os = "linux")]
use keyring_core::{CredentialStore, Entry};

#[cfg(target_os = "linux")]
fn decode(hex: &str) -> Option<Vec<u8>> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    // The Secret Service store only exists on Linux.
    ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (Some(provider), Some(hex)) = (args.get(1), args.get(2)) else {
        return ExitCode::from(2);
    };
    let Some(bytes) = decode(hex) else {
        return ExitCode::from(2);
    };
    let Ok(store) = zbus_secret_service_keyring_store::Store::new() else {
        return ExitCode::FAILURE;
    };
    let store: Arc<CredentialStore> = store;
    let stored =
        Entry::new_in_store(&store, "vigie", provider).and_then(|entry| entry.set_secret(&bytes));
    if stored.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
