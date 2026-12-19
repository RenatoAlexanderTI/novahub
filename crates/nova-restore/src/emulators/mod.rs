//! QR-E: Quick Resume persistente para emuladores mediante sus **save states nativos**.
//!
//! Solo se admite un emulador cuando existe un mecanismo externo verificable para guardar y
//! cargar estados. Estado actual:
//!
//! | Emulador | Guardar | Cargar | Soporte |
//! |---|---|---|---|
//! | RetroArch | Network Control Interface (`SAVE_STATE`, UDP) | `LOAD_STATE` (UDP) tras arrancar, confirmado en su registro | **Sí**, si el núcleo declara `savestate = "true"` |
//! | PCSX2 (Qt, 1.7 y 2.x) | PINE `MsgSaveState` en la ranura 99 (socket local) | `-statefile` al arrancar, confirmado por PINE (en marcha, mismo CRC y serie) | **Sí**, si PINE está activado |
//! | Dolphin, DuckStation, PPSSPP… | solo atajos de teclado | parámetros de arranque | No: guardar exigiría simular teclas |
//!
//! Los emuladores sin adaptador siguen pudiendo usar QR-1 (suspensión en memoria) como cualquier
//! otro programa.

pub mod pcsx2;
pub mod pine;
pub mod retroarch;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nova_core::library::LaunchSpec;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Configuración detectada de un emulador para un juego concreto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmuProfile {
    pub adapter: String,
    pub exe: String,
    /// Argumentos originales sin las opciones de estado que gestiona NOVA.
    pub base_args: Vec<String>,
    pub working_dir: Option<String>,
    pub content: Option<String>,
    pub config_path: Option<String>,
    pub command_port: u16,
    pub commands_enabled: bool,
    /// Núcleo indicado con `-L` (tal como venía en el acceso).
    #[serde(default)]
    pub core: Option<String>,
    /// `--appendconfig` propio del usuario, que NOVA conserva y encadena con el suyo.
    #[serde(default)]
    pub user_appendconfig: Option<String>,
}

/// Un estado guardado y verificado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedState {
    pub path: String,
    pub slot: u32,
    pub size: u64,
    pub sha256: String,
    pub saved_at: i64,
}

/// Cómo se cierra el emulador después de guardar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitRequest {
    /// La orden de salida ya se envió por el canal del emulador.
    Sent,
    /// El canal no tiene orden de salida: quien llama pide el cierre ordenado de sus ventanas
    /// (WM_CLOSE / SIGTERM) a los procesos de la sesión.
    CloseWindow,
}

pub trait EmulatorAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    /// ¿Corresponde este lanzamiento a este emulador?
    fn detect(&self, launch: &LaunchSpec) -> Option<EmuProfile>;
    /// ¿Está listo para QR-E? `Err` con instrucciones para el usuario.
    fn readiness(&self, p: &EmuProfile) -> Result<(), String>;
    /// Lanzamiento aislado: estados y registro en `state_dir`. `resume`: el estado verificado que
    /// se va a restaurar (`None` en un arranque normal).
    fn launch_spec(&self, p: &EmuProfile, state_dir: &Path, resume: Option<&SavedState>) -> LaunchSpec;
    /// Guarda el estado actual y espera a que el archivo esté completo.
    fn save_state(&self, p: &EmuProfile, state_dir: &Path, timeout: Duration) -> Result<SavedState, String>;
    /// Pide al emulador que se cierre (o indica que hay que cerrar su ventana).
    fn request_quit(&self, p: &EmuProfile) -> Result<QuitRequest, String>;
    /// Espera a que el emulador esté ejecutando el juego.
    fn wait_running(&self, p: &EmuProfile, timeout: Duration) -> Result<(), String>;
    /// Carga `saved` en el emulador ya en marcha y **confirma** que la carga se produjo.
    /// `saved` debe haberse verificado antes con [`verify_state`].
    fn load_state(&self, p: &EmuProfile, state_dir: &Path, saved: &SavedState, timeout: Duration) -> Result<(), String>;
}

pub fn adapters() -> Vec<Box<dyn EmulatorAdapter>> {
    vec![Box::new(retroarch::RetroArch), Box::new(pcsx2::Pcsx2)]
}

pub fn detect(launch: &LaunchSpec) -> Option<(Box<dyn EmulatorAdapter>, EmuProfile)> {
    adapters().into_iter().find_map(|a| a.detect(launch).map(|p| (a, p)))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub fn sha256_bytes(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// Comprueba que el estado sigue intacto antes de cargarlo.
pub fn verify_state(s: &SavedState) -> Result<(), String> {
    let p = PathBuf::from(&s.path);
    let meta = fs::metadata(&p).map_err(|_| format!("El estado guardado ya no existe ({}).", s.path))?;
    if meta.len() != s.size {
        return Err("El archivo del estado cambió de tamaño: está dañado o fue reemplazado.".into());
    }
    let h = sha256_file(&p).map_err(|e| format!("No se pudo leer el estado: {e}"))?;
    if h != s.sha256 {
        return Err("El contenido del estado no coincide con lo guardado: está dañado o fue reemplazado.".into());
    }
    Ok(())
}
