//! Interfaz de plataforma para Quick Resume. Todo lo que toca procesos o ventanas pasa por aquí.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Un proceso visto en una instantánea del sistema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    /// Nombre del ejecutable (`game.exe`).
    pub name: String,
    /// Ruta completa del ejecutable, si el sistema la entrega.
    pub image: Option<String>,
    /// Marca de creación opaca: junto al PID identifica al proceso aunque Windows reutilice PIDs.
    pub start: u64,
}

impl ProcInfo {
    pub fn id(&self) -> ProcId {
        ProcId { pid: self.pid, start: self.start }
    }
}

/// Identidad estable de un proceso (PID + momento de creación).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcId {
    pub pid: u32,
    pub start: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCounts {
    pub total: u32,
    pub suspended: u32,
}

/// Memoria de un proceso, medida.
///
/// - `working_set`: páginas físicas residentes del proceso (privadas + compartidas).
/// - `private_ws`: solo las privadas residentes (lo que realmente se devuelve a Windows al
///   recortar; las compartidas siguen en RAM si otro proceso las usa). `None` si el sistema no lo
///   expone.
/// - `private`: memoria comprometida privada (commit). Respaldada por RAM o por el archivo de
///   paginación; **no** baja al suspender ni al recortar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemCounters {
    /// RAM residente (working set).
    pub working_set: u64,
    /// Memoria comprometida privada.
    pub private: u64,
    /// Working set privado, si se puede medir.
    #[serde(default)]
    pub private_ws: Option<u64>,
}

/// Error de una operación sobre un proceso identificado por [`ProcId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// El proceso ya no existe **o el PID pertenece ahora a otro proceso** (no se tocó nada).
    Gone,
    Failed(String),
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gone => f.write_str("el proceso ya no existe (o su PID es de otro proceso)"),
            Self::Failed(d) => f.write_str(d),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    Ok,
    /// El proceso está elevado (administrador) y NOVA no.
    Elevated,
    /// El sistema niega el acceso (de otro usuario o del sistema).
    Denied(String),
    /// Proceso protegido (PPL / protected process): nunca se suspende.
    Protected(String),
    Gone,
}

/// Ventana de nivel superior (HWND en Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowRef(pub isize);

pub trait ProcessPlatform: Send + Sync {
    /// Nombre para registros (`windows`, `linux-procfs`).
    fn name(&self) -> &'static str;
    fn snapshot(&self) -> Vec<ProcInfo>;
    /// ¿Sigue vivo exactamente este proceso (mismo PID y misma creación)?
    fn alive(&self, id: &ProcId) -> bool;
    fn check_access(&self, pid: u32) -> Access;
    /// Suspende **exactamente** ese proceso: la identidad (PID + creación) se comprueba sobre el
    /// mismo handle que se usa para suspender, así un PID reutilizado nunca se toca.
    fn suspend(&self, id: &ProcId) -> Result<(), OpError>;
    /// Reanuda con la misma comprobación de identidad.
    fn resume(&self, id: &ProcId) -> Result<(), OpError>;
    /// Hilos totales y suspendidos por proceso (lectura, sin modificar nada).
    fn threads(&self, pids: &[u32]) -> HashMap<u32, ThreadCounts>;
    fn memory(&self, pid: u32) -> Option<MemCounters>;
    /// ¿La plataforma puede recortar el working set?
    fn can_trim(&self) -> bool;
    /// Pide a Windows recortar el working set (`EmptyWorkingSet`). Es una **petición**: las páginas
    /// pasan a las listas standby/modified y Windows decide cuándo escribirlas al archivo de
    /// paginación. `false` si no se pudo pedir (o el PID ya es de otro proceso).
    fn trim(&self, id: &ProcId) -> bool;
    /// Ventanas visibles de nivel superior de esos procesos.
    fn windows_of(&self, pids: &[u32]) -> Vec<WindowRef>;
    fn minimize(&self, w: WindowRef);
    /// Pide minimizar sin esperar a que el juego lo procese (`ShowWindowAsync`): nunca bloquea,
    /// aunque la ventana no responda.
    fn minimize_async(&self, w: WindowRef) {
        self.minimize(w);
    }
    /// Restaura y trae al frente. `true` si la ventana quedó en primer plano.
    fn restore_focus(&self, w: WindowRef) -> bool;
    /// ¿Responde la ventana? `None` si no se puede comprobar.
    fn responsive(&self, w: WindowRef) -> Option<bool>;
    /// Diagnóstico de hilos (solo lectura). Solo se consulta cuando una verificación de
    /// suspensión falla, para registrar la evidencia; nunca decide nada. `None`: no disponible.
    fn thread_details(&self, _pids: &[u32]) -> Option<Vec<crate::diag::ThreadDetail>> {
        None
    }
    /// Contador de suspensión de un hilo, o el error del sistema (solo diagnóstico).
    fn thread_suspend_count(&self, _tid: u32) -> Result<u32, String> {
        Err("no disponible en esta plataforma".into())
    }
    /// Pide un cierre ordenado (WM_CLOSE / SIGTERM).
    fn request_close(&self, pids: &[u32]);
    /// Proceso dueño de la ventana en primer plano.
    fn foreground_pid(&self) -> Option<u32>;
    /// Momento de arranque del sistema (Unix, segundos).
    fn boot_time(&self) -> i64;

    // ---- Opcionales (con implementación por defecto "no disponible").

    /// Tiempo de CPU acumulado (usuario + núcleo) en ms, si el proceso sigue siendo ese.
    fn cpu_time_ms(&self, _id: &ProcId) -> Option<u64> {
        None
    }
    /// Quita el «siempre encima» de una ventana antes de congelarla: un juego congelado no puede
    /// soltarlo y quedaría por encima de NOVA (idea tomada de Scarlett, `QuickResume.Suspend`).
    fn drop_topmost(&self, _w: WindowRef) {}
    /// Huella de los dispositivos de entrada conectados (cambia al conectar/desconectar un mando).
    fn device_fingerprint(&self) -> Option<u64> {
        None
    }
    /// Repite a las ventanas de esos procesos el aviso «cambiaron los dispositivos»
    /// (`WM_DEVICECHANGE`/`DBT_DEVNODES_CHANGED`), que no pudieron atender mientras estaban
    /// congelados. Devuelve cuántas ventanas lo recibieron.
    fn notify_devices_changed(&self, _pids: &[u32]) -> usize {
        0
    }
    /// Termina **exactamente** ese proceso. Solo para el cierre forzado que el usuario confirma.
    fn terminate(&self, _id: &ProcId) -> Result<(), OpError> {
        Err(OpError::Failed("no disponible en esta plataforma".into()))
    }
    /// Ventana en primer plano.
    fn foreground_window(&self) -> Option<WindowRef> {
        None
    }
    /// Ventanas de nivel superior **sin dueño** de esos procesos, también ocultas o minimizadas
    /// (una ventana congelada mucho tiempo queda oculta tras el «fantasma» de Windows).
    fn candidate_windows(&self, _pids: &[u32]) -> Vec<WindowInfo> {
        Vec::new()
    }
    /// Estado actual de una ventana; `None` si ya no existe.
    fn window_info(&self, _w: WindowRef) -> Option<WindowInfo> {
        None
    }
    /// Restaura (si está minimizada) o muestra la ventana **sin esperar** al juego
    /// (`ShowWindowAsync`): un juego que aún no responde no puede bloquear al agente.
    fn show_window_async(&self, _w: WindowRef) -> bool {
        false
    }
    /// Una sola petición de primer plano (`SetForegroundWindow`) y su resultado real.
    fn request_foreground(&self, _w: WindowRef) -> FocusAttempt {
        FocusAttempt::default()
    }
    /// Estilos y estado maximizado de una ventana (solo lectura). `None` si no existe.
    fn window_style(&self, _w: WindowRef) -> Option<WindowStyle> {
        None
    }
    /// Oculta la ventana **sin esperar** al juego (`ShowWindowAsync(SW_HIDE)`): deja de aparecer
    /// en Alt+Tab y en la barra de tareas. No cambia estilos, dueño ni posición.
    fn hide_window_async(&self, _w: WindowRef) -> bool {
        false
    }
    /// Vuelve a mostrar una ventana oculta sin activarla y sin esperar al juego: minimizada
    /// (`SW_SHOWMINNOACTIVE`) o en su último tamaño y posición (`SW_SHOWNOACTIVATE`).
    fn show_window_noactivate(&self, _w: WindowRef, _minimized: bool) -> bool {
        false
    }
}

/// Ventana de nivel superior de un juego, con lo necesario para elegir la principal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    /// Proceso dueño (`GetWindowThreadProcessId`).
    pub pid: u32,
    pub visible: bool,
    /// Minimizada.
    pub iconic: bool,
    /// Oculta por DWM (p. ej. en otro escritorio virtual o una app suspendida de la Store).
    pub cloaked: bool,
    /// Ventana de herramientas (no aparece en la barra de tareas): nunca es la principal.
    pub tool: bool,
    pub has_title: bool,
    /// Área en píxeles (posición normal si está minimizada).
    pub area: u64,
}

/// Estilos de una ventana y si está maximizada (lecturas, sin efectos).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowStyle {
    pub maximized: bool,
    pub style: i64,
    pub ex_style: i64,
}

/// Resultado de una petición de primer plano.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct FocusAttempt {
    /// Valor devuelto por `SetForegroundWindow`.
    pub accepted: bool,
    /// `GetLastError` tras la llamada (0 si no se pudo leer o no hubo error).
    pub error: u32,
    /// Ventana en primer plano justo después.
    pub foreground: Option<isize>,
    /// Proceso dueño de esa ventana.
    pub foreground_pid: Option<u32>,
}
