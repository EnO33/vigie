//! Vérification de l'environnement avant que tao ou wry puissent paniquer (ADR-0005 §6).

use gdkx11::X11Display;
use gtk::glib::prelude::ObjectExt;

/// Jeton : GTK est initialisé et le display par défaut est X11.
///
/// `Clone` : le moteur et la vue d'interface en détiennent chacun une copie ; le champ privé
/// empêche toujours de le forger.
#[derive(Debug, Clone)]
pub struct X11Environment {
    _private: (),
}

/// Raison pour laquelle l'environnement ne convient pas.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvironmentError {
    /// `gtk::init()` a échoué (typiquement : pas de display).
    #[error("initialisation de GTK impossible : {reason}")]
    GtkInit {
        /// Message de GTK.
        reason: String,
    },
    /// GTK est initialisé mais aucun display par défaut n'existe.
    #[error("aucun display disponible")]
    NoDisplay,
    /// Le display par défaut n'est pas X11.
    #[error("le display n'est pas X11 : {display_type}")]
    NotX11 {
        /// Nom du type `GObject` du display.
        display_type: String,
    },
}

impl X11Environment {
    /// Initialise GTK sur le thread courant (qui doit être le thread principal) et vérifie X11.
    ///
    /// # Errors
    ///
    /// [`EnvironmentError`] si GTK ne s'initialise pas, sans display, ou si le display n'est pas X11.
    pub fn check() -> Result<Self, EnvironmentError> {
        // Avant `gtk::init` : sinon une session Wayland + XWayland choisit Wayland.
        gtk::gdk::set_allowed_backends("x11");
        gtk::init().map_err(|e| EnvironmentError::GtkInit {
            reason: e.to_string(),
        })?;
        let display = gtk::gdk::Display::default().ok_or(EnvironmentError::NoDisplay)?;
        if display.is::<X11Display>() {
            Ok(Self { _private: () })
        } else {
            Err(EnvironmentError::NotX11 {
                display_type: display.type_().name().to_owned(),
            })
        }
    }
}
