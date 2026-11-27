//! Scénarios X11 sur le thread principal (GTK l'exige), sans harnais (ADR-0005 §7).

use std::process::ExitCode;
use vigie_adapter_wry::{EnvironmentError, X11Environment};

fn main() -> ExitCode {
    let require = std::env::var("VIGIE_REQUIRE_X11").is_ok_and(|v| v == "1");
    let has_display = std::env::var_os("DISPLAY").is_some();
    match (X11Environment::check(), has_display) {
        (Ok(_), true) => ExitCode::SUCCESS,
        (Err(e), false) if !require => {
            // Pas de display : une erreur typée, pas une panique.
            if matches!(
                e,
                EnvironmentError::GtkInit { .. } | EnvironmentError::NoDisplay
            ) {
                ExitCode::SUCCESS
            } else {
                eprintln!("erreur inattendue : {e}");
                ExitCode::FAILURE
            }
        }
        (result, _) => {
            eprintln!("scénario en échec (display={has_display}, require={require}) : {result:?}");
            ExitCode::FAILURE
        }
    }
}
