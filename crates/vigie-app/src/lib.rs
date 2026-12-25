//! Couche application de Vigie.
//!
//! - [`ports`] : traits que les adaptateurs implémentent (trousseau, LLM, moteur web…).
//! - [`ai`] : types de configuration de l'IA en BYOK (ADR-0003).
//! - [`address_bar`]: what the address bar shows (truncated address, input notice).
//! - [`browse`] : cas d'usage de navigation (onglets et moteur de pages).
//! - [`layout`] : mise en page de la fenêtre (barre à gauche, pages à droite).
//! - [`configure_provider`] : premier cas d'usage, exemple de référence pour la factory.

pub mod address_bar;
pub mod ai;
pub mod ai_panel;
pub mod appearance;
pub mod browse;
pub mod configure_provider;
pub mod design;
pub mod history_view;
pub mod keys_view;
pub mod layout;
pub mod ports;
pub mod reveal;
pub mod send_to_model;
pub mod tab_bar;
pub mod ui_command;
