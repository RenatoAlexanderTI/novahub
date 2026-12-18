//! Localiza e inicia NOVA Agent como **proceso independiente** (ADR-0003).
//!
//! Lo usan la UI (Tauri) y `nova-devbridge`: una sola implementación, mismos mensajes de error.
//!
//! - Ubicación: `NOVA_AGENT_PATH` o `nova-agent(.exe)` junto al ejecutable que lo inicia.
//!   En desarrollo ambos quedan en `target/<perfil>/`; en el instalador, Tauri copia el agente
//!   (`bundle.externalBin`) junto a `nova-hub.exe`.
//! - En Windows se crea con `DETACHED_PROCESS | CREATE_NO_WINDOW`: sin consola y sin depender de
//!   la vida del proceso que lo inició.
//! - Si el agente termina antes de abrir su canal, el error incluye su código de salida.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::Duration;

use crate::transport::{IpcClient, IpcError};

pub const AGENT_EXE: &str = if cfg!(windows) { "nova-agent.exe" } else { "nova-agent" };
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Ruta esperada del ejecutable del agente.
pub fn locate() -> Result<PathBuf, IpcError> {
    if let Some(p) = std::env::var_os("NOVA_AGENT_PATH") {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(IpcError::Unavailable(format!("NOVA_AGENT_PATH apunta a {} y ese archivo no existe.", p.display())))
        };
    }
    let exe = std::env::current_exe().map_err(|e| IpcError::Unavailable(format!("no se pudo leer la ruta propia: {e}")))?;
    let dir = exe.parent().ok_or_else(|| IpcError::Unavailable("ruta de ejecutable sin carpeta".into()))?;
    let p = dir.join(AGENT_EXE);
    if p.is_file() {
        Ok(p)
    } else {
        Err(IpcError::Unavailable(format!(
            "No existe {}. El agente no se compiló: ejecuta `npm run agent:dev` en apps/nova-ui (o `cargo build -p nova-agent`).",
            p.display()
        )))
    }
}

/// Recuerda el proceso que este cliente inició, para no lanzar agentes duplicados y para
/// informar si terminó con error.
#[derive(Default)]
pub struct AgentSupervisor {
    child: Mutex<Option<Child>>,
}

impl AgentSupervisor {
    /// Conecta con el agente; si no responde, lo inicia y espera a que abra su canal.
    ///
    /// R4: toda conexión comprueba la versión del protocolo. Si el agente residente es de otra
    /// versión y no tiene juegos activos, se le pide que se cierre y se inicia el de esta
    /// instalación; si tiene juegos activos se informa (nunca se cierran juegos para actualizar).
    pub async fn connect_or_spawn(&self) -> Result<IpcClient, IpcError> {
        if let Ok(c) = IpcClient::connect().await {
            match c.check_protocol().await {
                Ok(_) => return Ok(c),
                Err(IpcError::ProtocolMismatch { agent, client }) => {
                    if c.call(crate::Request::AgentShutdown).await.is_err() {
                        return Err(IpcError::ProtocolMismatch { agent, client });
                    }
                    drop(c);
                    // Espera a que el agente antiguo libere el canal antes de iniciar el nuevo.
                    for _ in 0..25 {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        if IpcClient::connect().await.is_err() {
                            break;
                        }
                    }
                }
                Err(e) => return Err(e),
            }
        }
        let pid = self.spawn_if_needed()?;
        let deadline = tokio::time::Instant::now() + CONNECT_TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Ok(c) = IpcClient::connect().await {
                c.check_protocol().await?;
                return Ok(c);
            }
            if let Some(code) = self.exited() {
                return Err(IpcError::Unavailable(format!(
                    "nova-agent (PID {pid}) terminó con {code} antes de abrir su canal. Revisa los registros en %LOCALAPPDATA%\\NOVA\\logs."
                )));
            }
        }
        Err(IpcError::Unavailable(format!(
            "nova-agent (PID {pid}) está en ejecución pero no abrió su canal en {} s.",
            CONNECT_TIMEOUT.as_secs()
        )))
    }

    fn spawn_if_needed(&self) -> Result<u32, IpcError> {
        let mut guard = self.child.lock().map_err(|_| IpcError::Unavailable("supervisor bloqueado".into()))?;
        if let Some(child) = guard.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                return Ok(child.id()); // ya hay uno arrancando: no se duplica
            }
        }
        let path = locate()?;
        let mut cmd = Command::new(&path);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
        }
        let child = cmd
            .spawn()
            .map_err(|e| IpcError::Unavailable(format!("no se pudo iniciar {}: {e}", path.display())))?;
        let pid = child.id();
        *guard = Some(child);
        Ok(pid)
    }

    /// Código de salida si el agente que inició este supervisor ya terminó.
    fn exited(&self) -> Option<String> {
        let mut guard = self.child.lock().ok()?;
        let child = guard.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                *guard = None;
                Some(match status.code() {
                    Some(c) => format!("código {c}"),
                    None => "una señal".into(),
                })
            }
            _ => None,
        }
    }
}
