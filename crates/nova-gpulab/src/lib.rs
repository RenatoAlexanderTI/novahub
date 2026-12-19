//! NOVA QR-X GPU Pressure Lab: ¿mueve Windows (WDDM) la VRAM de un proceso suspendido cuando otro
//! la pide?
//!
//! Este crate es la parte **sin código gráfico**: modos y límites, decisiones de seguridad,
//! controlador de presión, orden del experimento, verificador e informes. Lo usan:
//!
//! - `nova-gpu-lab` (en `apps/nova-qr-lab`), el proceso aparte que crea los recursos de GPU con
//!   Direct3D 12 y los mide con DXGI. Es el único que reserva VRAM.
//! - `nova-engine`, que solo conoce estos tipos: inicia ese proceso, lee su progreso y lo cancela.
//!
//! Reglas que el código hace cumplir:
//!
//! - La presión usa **solo recursos propios**. No toca los de otros procesos: ni inyección, ni
//!   hooks, ni llamadas sin documentar.
//! - Windows decide qué mueve. No hay ninguna API que expulse la VRAM de otro proceso; aquí se
//!   provoca la situación normal (otro programa pide memoria) y se **mide** qué ocurre.
//! - Que baje la VRAM dedicada no basta para concluir nada (ver [`verify`]).

pub mod experiment;
pub mod model;
pub mod pressure;
pub mod protocol;
pub mod report;
pub mod safety;
pub mod telemetry;
pub mod verify;

#[cfg(test)]
mod sim;
#[cfg(test)]
mod tests;

pub const MB: u64 = 1024 * 1024;
pub const GB: u64 = 1024 * MB;

/// Cantidad legible («1,5 GB», «320 MB»).
pub fn human(bytes: u64) -> String {
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64).replace('.', ",")
    } else {
        format!("{} MB", bytes / MB)
    }
}
