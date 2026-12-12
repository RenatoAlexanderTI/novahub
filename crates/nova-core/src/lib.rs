//! Dominio de NOVA HUB.
//!
//! Dos dominios separados (ADR-0001):
//! - [`library`]: todos los juegos, sin importar dónde se compraron.
//! - [`sessions`]: las sesiones que se pueden recuperar (Quick Resume).
//!
//! `sessions` puede referenciar `library::GameId`; `library` nunca conoce `sessions`.

pub mod library;
pub mod hotkey;
pub mod padcombo;
pub mod sessions;

/// Marca de tiempo Unix en segundos.
pub type Timestamp = i64;
