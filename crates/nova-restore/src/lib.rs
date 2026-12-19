//! Quick Resume — piezas de bajo nivel (sin estado de sesión: eso vive en `nova-engine`).
//!
//! - [`platform`]: operaciones de proceso del sistema operativo detrás de una interfaz.
//!   Windows: FFI directa (NtSuspendProcess, Toolhelp32, NtQuerySystemInformation…).
//!   Linux: procfs + SIGSTOP/SIGCONT (desarrollo y pruebas automáticas con procesos reales).
//! - [`process`]: `ProcessController` transaccional (ADR-0004): todo o nada, con rollback.
//! - [`tree`]: identificación del árbol de procesos de un juego.
//! - [`preflight`]: reglas que deciden si una suspensión es segura.
//! - [`admission`]: controlador de admisión de memoria (¿cabe otra sesión suspendida?).
//! - [`compat`]: anticheat por carpeta, procesos, títulos conocidos y servicios, con certeza.
//! - [`emulators`]: QR-E, adaptadores de save states (RetroArch).
//! - [`environment`]: huella del entorno de un estado guardado (juego, núcleo, emulador, ajustes).
//! - [`window`]: elección de la ventana principal y comprobación del primer plano al reanudar.
//! - [`diag`]: diagnóstico de hilos, solo lectura.
//! - [`kernel_wait`]: excepción controlada para hilos con la suspensión pendiente en el núcleo.

pub mod admission;
pub mod checkpoint;
pub mod compat;
pub mod diag;
pub mod emulators;
pub mod environment;
pub mod kernel_wait;
pub mod platform;
pub mod preflight;
pub mod process;
pub mod tree;
pub mod window;

#[cfg(any(windows, nova_check_windows))]
pub mod win;

#[cfg(all(unix, not(nova_check_windows)))]
pub mod unix;

/// Plataforma nativa del sistema actual.
pub fn native_platform() -> std::sync::Arc<dyn platform::ProcessPlatform> {
    #[cfg(any(windows, nova_check_windows))]
    {
        std::sync::Arc::new(win::WindowsPlatform)
    }
    #[cfg(all(unix, not(nova_check_windows)))]
    {
        std::sync::Arc::new(unix::ProcfsPlatform)
    }
}
