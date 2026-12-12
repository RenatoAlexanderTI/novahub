//! Proveedores de juegos (ver `docs/PROVEEDORES.md`).
//!
//! Cada proveedor es independiente: si su launcher no está instalado o su formato falla, devuelve
//! un estado `NotDetected`/`Error` y el resto sigue funcionando.

pub mod custom;
pub mod epic;
pub mod steam;

use nova_core::library::{DetectedGame, SourceKind};
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("{0}")]
    Io(String),
    #[error("formato no reconocido en {file}: {detail}")]
    Format { file: String, detail: String },
}

/// ¿Está el launcher presente en el equipo?
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderPresence {
    Detected { location: String },
    NotDetected,
}

/// Contrato común de todos los proveedores con detección automática.
pub trait GameProvider: Send + Sync {
    fn source(&self) -> SourceKind;
    fn presence(&self) -> ProviderPresence;
    /// Escanea los juegos instalados. Solo lectura.
    fn scan(&self) -> Result<ScanOutput, ProviderError>;
}

/// Resultado de un escaneo: juegos y avisos no fatales (p. ej. un manifiesto ilegible).
#[derive(Debug, Default)]
pub struct ScanOutput {
    /// Juegos en este PC (instalados, instalándose o con la carpeta perdida).
    pub games: Vec<DetectedGame>,
    pub warnings: Vec<String>,
    /// Biblioteca de la cuenta obtenida de una fuente **local** del proveedor (p. ej. la caché del
    /// Epic Games Launcher). `None`: esa fuente no está disponible (no se toca lo guardado).
    pub library: Option<LibraryOutput>,
}

/// Biblioteca de la cuenta leída de una fuente local.
#[derive(Debug, Default)]
pub struct LibraryOutput {
    pub games: Vec<DetectedGame>,
    /// De dónde sale (para la interfaz).
    pub origin: String,
}
