//! Lanzamiento de juegos.
//!
//! - Nunca se concatena una línea de comandos para una shell: los argumentos son una lista.
//! - URI y accesos directos se abren con el shell del sistema (`ShellExecuteW` en Windows, vía
//!   el crate `opener`).
//! - Los scripts `.bat/.cmd` solo llegan aquí si el usuario los confirmó (validación en
//!   `nova-providers::custom`). La biblioteca estándar de Rust escapa los argumentos para
//!   `cmd.exe` y rechaza los que no puede escapar de forma segura.
//!
//! El seguimiento del proceso del juego lo hace `nova-engine` (sesiones de Quick Resume).

use std::path::{Path, PathBuf};
use std::process::Command;

use nova_core::library::LaunchSpec;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LaunchError {
    #[error("no se encontró el archivo: {0}")]
    NotFound(String),
    #[error("el sistema no pudo abrir el destino: {0}")]
    Shell(String),
    #[error("no se pudo iniciar el proceso: {0}")]
    Spawn(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    /// Se pidió al shell/launcher que abra el destino (no hay PID propio).
    Delegated,
    /// Se creó un proceso propio.
    Spawned { pid: u32 },
}

pub fn launch(spec: &LaunchSpec) -> Result<LaunchOutcome, LaunchError> {
    match spec {
        LaunchSpec::Uri { uri } => {
            opener::open(uri).map_err(|e| LaunchError::Shell(e.to_string()))?;
            Ok(LaunchOutcome::Delegated)
        }
        LaunchSpec::Shortcut { path } => {
            require_file(path)?;
            opener::open(path).map_err(|e| LaunchError::Shell(e.to_string()))?;
            Ok(LaunchOutcome::Delegated)
        }
        LaunchSpec::Executable { path, args, working_dir }
        | LaunchSpec::Script { path, args, working_dir } => {
            require_file(path)?;
            let cwd = working_dir
                .as_deref()
                .map(PathBuf::from)
                .or_else(|| Path::new(path).parent().map(Path::to_path_buf));
            let mut cmd = Command::new(path);
            cmd.args(args);
            if let Some(cwd) = cwd {
                cmd.current_dir(cwd);
            }
            let mut child = cmd.spawn().map_err(|e| LaunchError::Spawn(e.to_string()))?;
            let pid = child.id();
            // Recoge el proceso al terminar (en Unix evita procesos zombi que parecerían vivos).
            std::thread::Builder::new()
                .name(format!("nova-wait-{pid}"))
                .spawn(move || {
                    let _ = child.wait();
                })
                .map_err(|e| LaunchError::Spawn(e.to_string()))?;
            Ok(LaunchOutcome::Spawned { pid })
        }
    }
}

/// Abre una carpeta en el explorador de archivos.
pub fn open_folder(path: &str) -> Result<(), LaunchError> {
    if !Path::new(path).is_dir() {
        return Err(LaunchError::NotFound(path.to_string()));
    }
    opener::open(path).map_err(|e| LaunchError::Shell(e.to_string()))
}

fn require_file(path: &str) -> Result<(), LaunchError> {
    if Path::new(path).is_file() {
        Ok(())
    } else {
        Err(LaunchError::NotFound(path.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_executable_is_reported_not_spawned() {
        let spec = LaunchSpec::Executable {
            path: "/definitely/not/here.exe".into(),
            args: vec![],
            working_dir: None,
        };
        assert!(matches!(launch(&spec), Err(LaunchError::NotFound(_))));
    }

    #[cfg(unix)]
    #[test]
    fn spawns_with_argument_list() {
        let dir = std::env::temp_dir();
        let marker = dir.join(format!("nova-launch-{}", std::process::id()));
        let spec = LaunchSpec::Executable {
            path: "/usr/bin/touch".into(),
            args: vec![marker.display().to_string()],
            working_dir: None,
        };
        let out = launch(&spec).unwrap();
        assert!(matches!(out, LaunchOutcome::Spawned { .. }));
        for _ in 0..50 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(marker.exists());
        let _ = std::fs::remove_file(marker);
    }
}
