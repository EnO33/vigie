//! Sans display, le binaire sort en 3 avec un message, sans panique (ADR-0005 §6).

use std::process::Command;

#[test]
fn exits_3_without_display() {
    let out = Command::new(env!("CARGO_BIN_EXE_vigie-shell"))
        .arg("https://example.org")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("lancement du binaire");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(!stderr.is_empty());
    assert!(!stderr.contains("panicked at"), "{stderr}");
}
