//! ¿Es segura una suspensión QR-1? Reglas puras (sin E/S) para poder probarlas una a una.

use serde::Serialize;

pub use crate::admission::MIN_COMMIT_HEADROOM;
use crate::admission::{self, AdmissionInput, Candidate, Capacity, SuspendedLoad};
use crate::platform::Access;

/// Motivo de bloqueo, con código estable y mensaje para el usuario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Block {
    pub code: &'static str,
    pub message: String,
    /// Sesión suspendida que se podría cerrar para hacer sitio (solo `RESOURCES`/`MEMORY_PRESSURE`).
    pub candidate: Option<Box<Candidate>>,
}

impl Block {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), candidate: None }
    }
}

#[derive(Debug, Clone)]
pub struct PreflightInput {
    pub game_name: String,
    /// Anticheat detectado en la carpeta o en el árbol de procesos.
    pub anticheat: Vec<String>,
    pub tree_size: usize,
    /// Nombres de los procesos del árbol (defensa en profundidad contra procesos del sistema).
    pub tree_names: Vec<String>,
    /// Acceso a cada proceso del árbol.
    pub access: Vec<(u32, Access)>,
    pub native_suspended: usize,
    /// Límite manual de sesiones en memoria; `None` = automático (según recursos medidos).
    pub max_native_suspended: Option<usize>,
    /// Memoria comprometida que se deja libre para el juego que se va a abrir a continuación.
    pub launch_reserve: u64,
    /// De dónde sale esa reserva (medición previa del juego o reserva de política).
    pub reserve_basis: String,
    pub commit_used: Option<u64>,
    pub commit_limit: Option<u64>,
    pub ram_available: Option<u64>,
    pub ram_total: Option<u64>,
    /// Crecimiento posible del límite de commit (archivo de paginación gestionado; estimación).
    pub commit_growth: Option<u64>,
    /// Tendencia reciente del commit del sistema (bytes/minuto).
    pub trend_per_min: Option<i64>,
    /// Sesiones ya suspendidas (para proponer cuál cerrar).
    pub suspended: Vec<SuspendedLoad>,
    /// El usuario marcó el juego como "no suspender".
    pub user_blocked: bool,
    /// Perfil de recursos (margen exigido).
    pub profile: crate::admission::ResourceProfile,
}

impl PreflightInput {
    pub fn admission_input(&self) -> AdmissionInput {
        AdmissionInput {
            ram_total: self.ram_total,
            ram_available: self.ram_available,
            commit_used: self.commit_used,
            commit_limit: self.commit_limit,
            commit_growth: self.commit_growth,
            launch_reserve: self.launch_reserve,
            reserve_basis: self.reserve_basis.clone(),
            trend_per_min: self.trend_per_min,
            suspended: self.suspended.clone(),
            profile: self.profile,
        }
    }
}

pub const MAX_TREE: usize = 64;
/// Techo de seguridad del modo automático: más sesiones congeladas complican el diagnóstico y
/// el sistema rara vez tiene margen real para ellas.
pub const AUTO_CEILING: usize = 8;
/// Reserva de política para abrir un juego del que aún no hay mediciones. No es una estimación del
/// juego: es el margen que NOVA exige por prudencia; con mediciones previas se usa lo medido.
pub const DEFAULT_LAUNCH_RESERVE: u64 = 3 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Pressure {
    Normal,
    High,
    Critical,
    Unknown,
}

/// Presión de memoria a partir de mediciones reales. La memoria comprometida solo cuenta si se
/// conoce (y, por tanto, si el sistema la impone; ver `SystemMetrics::enforced_commit`).
pub fn pressure(commit_used: Option<u64>, commit_limit: Option<u64>, ram_avail: Option<u64>, ram_total: Option<u64>) -> Pressure {
    let (Some(ra), Some(rt)) = (ram_avail, ram_total) else {
        return Pressure::Unknown;
    };
    if rt == 0 {
        return Pressure::Unknown;
    }
    let commit = commit_used.zip(commit_limit).filter(|(_, cl)| *cl > 0);
    let headroom_low = commit.is_some_and(|(cu, cl)| cl.saturating_sub(cu) < MIN_COMMIT_HEADROOM);
    let commit_high = commit.is_some_and(|(cu, cl)| cu * 100 / cl > 85);
    if headroom_low || ra * 100 / rt < 5 {
        Pressure::Critical
    } else if commit_high || ra * 100 / rt < 15 {
        Pressure::High
    } else {
        Pressure::Normal
    }
}

/// Evalúa las reglas en orden; la primera que falla bloquea.
pub fn evaluate(i: &PreflightInput) -> Result<(), Block> {
    if i.user_blocked {
        return Err(Block::new("USER_BLOCKED", format!("Marcaste {} como «no suspender».", i.game_name)));
    }
    if !i.anticheat.is_empty() {
        return Err(Block::new(
            "ANTICHEAT",
            format!("{} usa {}. NOVA no suspende juegos con anticheat.", i.game_name, i.anticheat.join(", ")),
        ));
    }
    if i.tree_size == 0 {
        return Err(Block::new("NO_PROCESS", format!("No se encontró el proceso de {}.", i.game_name)));
    }
    if let Some(n) = i.tree_names.iter().find(|n| crate::tree::is_critical(n)) {
        return Err(Block::new(
            "SYSTEM_PROCESS",
            format!("El árbol de {} incluye un proceso del sistema ({n}); NOVA no lo suspende.", i.game_name),
        ));
    }
    if i.tree_size > MAX_TREE {
        return Err(Block::new("TREE_TOO_LARGE", format!("{} tiene demasiados procesos para suspenderlo con seguridad.", i.game_name)));
    }
    for (pid, a) in &i.access {
        match a {
            Access::Ok => {}
            Access::Elevated => {
                return Err(Block::new(
                    "ELEVATED",
                    format!("{} se ejecuta como administrador y NOVA no. No se puede suspender sin elevar permisos.", i.game_name),
                ))
            }
            Access::Protected(d) => {
                return Err(Block::new(
                    "PROTECTED",
                    format!(
                        "{} incluye un proceso protegido por Windows (PID {pid}: {d}). NOVA no suspende procesos protegidos.",
                        i.game_name
                    ),
                ))
            }
            Access::Denied(d) => {
                return Err(Block::new(
                    "ACCESS_DENIED",
                    format!("Windows no permite suspender un proceso de {} (PID {pid}): {d}", i.game_name),
                ))
            }
            Access::Gone => return Err(Block::new("GONE", format!("{} se cerró.", i.game_name))),
        }
    }
    let cap = i.max_native_suspended.unwrap_or(AUTO_CEILING);
    if i.native_suspended >= cap {
        let why = if i.max_native_suspended.is_some() { "el límite que elegiste" } else { "el máximo de seguridad del modo automático" };
        return Err(Block::new(
            "LIMIT",
            format!(
                "Ya hay {} juego{} suspendido{} ({why}: {cap}). Cierra o reanuda alguno primero.",
                i.native_suspended,
                if i.native_suspended == 1 { "" } else { "s" },
                if i.native_suspended == 1 { "" } else { "s" },
            ),
        ));
    }
    // Memoria: la decide el controlador de admisión (con mediciones; ver `admission`).
    let a = admission::assess(&i.admission_input());
    if a.capacity == Capacity::Insufficient {
        let ram_critical = i.ram_available.zip(i.ram_total).is_some_and(|(ra, rt)| rt > 0 && ra * 100 / rt < 5);
        let mut msg = if ram_critical {
            "Queda menos del 5 % de RAM disponible. Suspender ahora podría bloquear el sistema.".to_string()
        } else {
            format!("No hay margen para mantener {} suspendido y abrir otro juego: {}", i.game_name, a.reasons.join(" "))
        };
        if let Some(c) = &a.candidate {
            msg.push_str(&format!(
                " Puedes cerrar {}{} para liberar memoria; NOVA no lo cerrará sin tu permiso.",
                c.game_name,
                c.commit.map(|b| format!(" ({} comprometidos)", admission::gb(b))).unwrap_or_default()
            ));
        }
        return Err(Block {
            code: if ram_critical { "MEMORY_PRESSURE" } else { "RESOURCES" },
            message: msg,
            candidate: a.candidate.map(Box::new),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn ok() -> PreflightInput {
        PreflightInput {
            game_name: "Sifu".into(),
            anticheat: vec![],
            tree_size: 2,
            access: vec![(10, Access::Ok), (11, Access::Ok)],
            native_suspended: 0,
            max_native_suspended: None,
            launch_reserve: DEFAULT_LAUNCH_RESERVE,
            reserve_basis: "reserva de política".into(),
            commit_used: Some(12 * GB),
            commit_limit: Some(24 * GB),
            ram_available: Some(6 * GB),
            ram_total: Some(16 * GB),
            commit_growth: None,
            trend_per_min: None,
            suspended: vec![],
            tree_names: vec!["sifu.exe".into(), "crashpad.exe".into()],
            user_blocked: false,
            profile: Default::default(),
        }
    }

    #[test]
    fn rules_in_order() {
        assert!(evaluate(&ok()).is_ok());
        let mut i = ok();
        i.anticheat = vec!["EasyAntiCheat".into()];
        assert_eq!(evaluate(&i).unwrap_err().code, "ANTICHEAT");
        // Automático: varias sesiones mientras haya margen medido.
        let mut i = ok();
        i.native_suspended = 3;
        assert!(evaluate(&i).is_ok());
        i.native_suspended = AUTO_CEILING;
        assert_eq!(evaluate(&i).unwrap_err().code, "LIMIT");
        // Límite manual.
        let mut i = ok();
        i.native_suspended = 1;
        i.max_native_suspended = Some(1);
        assert_eq!(evaluate(&i).unwrap_err().code, "LIMIT");
        // El margen depende del juego siguiente (medido).
        let mut i = ok();
        i.commit_used = Some(18 * GB); // quedan 6 GB
        assert!(evaluate(&i).is_ok());
        i.launch_reserve = 5 * GB;
        assert_eq!(evaluate(&i).unwrap_err().code, "RESOURCES");
        let mut i = ok();
        i.access[1].1 = Access::Elevated;
        assert_eq!(evaluate(&i).unwrap_err().code, "ELEVATED");
        let mut i = ok();
        i.commit_used = Some(23 * GB);
        assert_eq!(evaluate(&i).unwrap_err().code, "RESOURCES");
        let mut i = ok();
        i.ram_available = Some(GB / 2);
        assert_eq!(evaluate(&i).unwrap_err().code, "MEMORY_PRESSURE");
        let mut i = ok();
        i.tree_size = 0;
        assert_eq!(evaluate(&i).unwrap_err().code, "NO_PROCESS");
        let mut i = ok();
        i.access[0].1 = Access::Protected("PPL".into());
        assert_eq!(evaluate(&i).unwrap_err().code, "PROTECTED");
        let mut i = ok();
        i.tree_names.push("lsass.exe".into());
        assert_eq!(evaluate(&i).unwrap_err().code, "SYSTEM_PROCESS");
    }

    #[test]
    fn insufficient_memory_proposes_a_session_to_close() {
        let mut i = ok();
        i.commit_used = Some(23 * GB);
        i.suspended = vec![SuspendedLoad { session_id: "s1".into(), game_name: "Hades".into(), commit: Some(4 * GB), captured_at: 1 }];
        let b = evaluate(&i).unwrap_err();
        assert_eq!(b.code, "RESOURCES");
        assert_eq!(b.candidate.unwrap().session_id, "s1");
        assert!(b.message.contains("sin tu permiso"));
    }

    #[test]
    fn pressure_levels() {
        assert_eq!(pressure(Some(8 * GB), Some(24 * GB), Some(8 * GB), Some(16 * GB)), Pressure::Normal);
        assert_eq!(pressure(Some(21 * GB), Some(24 * GB), Some(8 * GB), Some(16 * GB)), Pressure::High);
        assert_eq!(pressure(Some(23 * GB), Some(24 * GB), Some(8 * GB), Some(16 * GB)), Pressure::Critical);
        assert_eq!(pressure(Some(1), Some(1), None, Some(1)), Pressure::Unknown);
        // Sin límite de memoria comprometida impuesto, decide la RAM.
        assert_eq!(pressure(None, None, Some(8 * GB), Some(16 * GB)), Pressure::Normal);
    }
}
