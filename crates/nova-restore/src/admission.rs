//! `MemoryAdmissionController`: ¿cabe otra sesión suspendida sin perjudicar al próximo juego?
//!
//! Reglas puras (sin E/S) para poder probarlas una a una. Decide con **mediciones**:
//!
//! - **Memoria comprometida** (commit): un juego suspendido la conserva entera. Es el límite real:
//!   si el sistema llega al límite, las reservas de memoria fallan y los juegos se cierran.
//! - **RAM disponible**: con menos del 5 % el sistema se vuelve inestable aunque haya commit.
//! - **Crecimiento posible del archivo de paginación**: si Windows lo gestiona, puede ampliarlo;
//!   ese margen es una **estimación** y nunca convierte un «insuficiente» en «suficiente», solo en
//!   «ajustado».
//! - **Tendencia reciente** del commit del sistema: si sube deprisa se pide más margen.
//!
//! El consumo de los juegos suspendidos y el de NOVA ya están dentro del commit usado del sistema:
//! no se vuelven a sumar (sería contarlos dos veces). Se usan para elegir qué sesión proponer
//! cerrar.
//!
//! A diferencia de Scarlett (reserva fija de 10 GB y cierre automático del más antiguo), NOVA
//! calcula la reserva con el pico medido del juego siguiente y **nunca cierra nada por su cuenta**:
//! propone una candidata y el usuario decide.

use serde::Serialize;

/// Margen mínimo de memoria comprometida para que el siguiente juego pueda arrancar.
pub const MIN_COMMIT_HEADROOM: u64 = 1536 * 1024 * 1024;
/// Margen extra máximo que añade una tendencia de subida.
pub const MAX_TREND_MARGIN: u64 = 2 * 1024 * 1024 * 1024;
/// Minutos de tendencia que se reservan.
pub const TREND_MINUTES: i64 = 2;

/// Perfil de recursos elegido por el usuario: cuánto margen se exige antes de suspender otro juego.
/// No cambia las reglas de seguridad (anticheat, procesos del sistema, RAM < 5 %): solo el margen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResourceProfile {
    /// Margen de seguridad de 1,5 GB y la reserva medida del siguiente juego.
    #[default]
    Balanced,
    /// Prioriza el juego activo: 3 GB de seguridad y un 25 % más de reserva.
    Performance,
    /// Más juegos suspendidos: 1 GB de seguridad (nunca menos) y la reserva medida.
    Capacity,
}

impl ResourceProfile {
    pub fn from_key(k: &str) -> Option<Self> {
        match k {
            "BALANCED" => Some(Self::Balanced),
            "PERFORMANCE" => Some(Self::Performance),
            "CAPACITY" => Some(Self::Capacity),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Balanced => "BALANCED",
            Self::Performance => "PERFORMANCE",
            Self::Capacity => "CAPACITY",
        }
    }
    /// Margen de memoria comprometida que siempre se deja libre.
    pub fn safety_margin(self) -> u64 {
        match self {
            Self::Balanced => MIN_COMMIT_HEADROOM,
            Self::Performance => 3 * 1024 * 1024 * 1024,
            Self::Capacity => 1024 * 1024 * 1024,
        }
    }
    /// Reserva para el siguiente juego, ajustada al perfil.
    pub fn launch_reserve(self, measured: u64) -> u64 {
        match self {
            Self::Performance => measured.saturating_add(measured / 4),
            _ => measured,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Capacity {
    /// Hay margen de sobra con lo medido.
    Sufficient,
    /// Cabe, pero justo, o solo si Windows amplía el archivo de paginación.
    Tight,
    /// No cabe: suspender otro juego pondría en riesgo al siguiente.
    Insufficient,
    /// No hay mediciones suficientes para decidir (p. ej. el sistema no impone límite de commit).
    Unknown,
}

/// Una sesión suspendida que retiene memoria comprometida (medida).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuspendedLoad {
    pub session_id: String,
    pub game_name: String,
    pub commit: Option<u64>,
    /// Momento de la suspensión (Unix, s).
    pub captured_at: i64,
}

/// Sesión que NOVA propone cerrar para hacer sitio. Nunca se cierra sin confirmación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub session_id: String,
    pub game_name: String,
    /// Memoria comprometida medida que libera al cerrarse (`None`: no medida).
    pub commit: Option<u64>,
    /// ¿Bastaría con cerrarla para volver a tener margen?
    pub would_fix: bool,
    /// Política aplicada, en palabras.
    pub policy: String,
}

#[derive(Debug, Clone, Default)]
pub struct AdmissionInput {
    pub ram_total: Option<u64>,
    pub ram_available: Option<u64>,
    /// Commit usado y límite **actual**; `None` si no se miden o el sistema no los impone.
    pub commit_used: Option<u64>,
    pub commit_limit: Option<u64>,
    /// Cuánto más podría crecer el límite si Windows amplía el archivo de paginación (estimación).
    pub commit_growth: Option<u64>,
    /// Memoria comprometida que se reserva para el juego que se abrirá después.
    pub launch_reserve: u64,
    pub reserve_basis: String,
    /// Variación reciente del commit del sistema (bytes por minuto; negativo = bajando).
    pub trend_per_min: Option<i64>,
    pub suspended: Vec<SuspendedLoad>,
    pub profile: ResourceProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Admission {
    pub capacity: Capacity,
    /// Commit libre ahora (límite − usado).
    pub headroom: Option<u64>,
    /// Commit libre contando el crecimiento posible del archivo de paginación (estimación).
    pub potential_headroom: Option<u64>,
    /// Lo que se exige: margen de seguridad + reserva del siguiente juego + margen por tendencia.
    pub need: u64,
    pub trend_margin: u64,
    /// Explicaciones, en orden de importancia.
    pub reasons: Vec<String>,
    pub candidate: Option<Candidate>,
}

pub fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1_073_741_824.0)
}

/// Sesión a proponer: la suspendida hace más tiempo cuya memoria comprometida medida cubra el
/// déficit; si ninguna lo cubre sola, la más antigua. (Política explícita y predecible: se
/// sacrifica la que menos probablemente se vaya a reanudar ya.)
pub fn pick_candidate(suspended: &[SuspendedLoad], deficit: u64) -> Option<Candidate> {
    let mut by_age: Vec<&SuspendedLoad> = suspended.iter().collect();
    by_age.sort_by_key(|s| s.captured_at);
    let fixer = by_age.iter().find(|s| s.commit.is_some_and(|c| c >= deficit));
    let pick = fixer.or(by_age.first())?;
    Some(Candidate {
        session_id: pick.session_id.clone(),
        game_name: pick.game_name.clone(),
        commit: pick.commit,
        would_fix: pick.commit.is_some_and(|c| c >= deficit),
        policy: if fixer.is_some() {
            "la suspendida hace más tiempo que libera suficiente memoria comprometida".into()
        } else {
            "la suspendida hace más tiempo (ninguna libera sola lo necesario)".into()
        },
    })
}

pub fn assess(i: &AdmissionInput) -> Admission {
    let trend_margin = match i.trend_per_min {
        Some(t) if t > 0 => (t as u64).saturating_mul(TREND_MINUTES as u64).min(MAX_TREND_MARGIN),
        _ => 0,
    };
    let safety = i.profile.safety_margin();
    let reserve = i.profile.launch_reserve(i.launch_reserve);
    let need = safety + reserve + trend_margin;
    let ram_pct = i.ram_available.zip(i.ram_total).filter(|(_, t)| *t > 0).map(|(a, t)| a * 100 / t);
    let headroom = i.commit_used.zip(i.commit_limit).filter(|(_, l)| *l > 0).map(|(u, l)| l.saturating_sub(u));
    let potential = headroom.map(|h| h + i.commit_growth.unwrap_or(0));
    let mut reasons = Vec::new();

    let mut out = Admission {
        capacity: Capacity::Unknown,
        headroom,
        potential_headroom: potential,
        need,
        trend_margin,
        reasons: Vec::new(),
        candidate: None,
    };

    if ram_pct.is_some_and(|p| p < 5) {
        reasons.push("Queda menos del 5 % de RAM disponible.".into());
        out.capacity = Capacity::Insufficient;
        out.candidate = pick_candidate(&i.suspended, 0);
        out.reasons = reasons;
        return out;
    }
    let Some(h) = headroom else {
        reasons.push(match ram_pct {
            Some(_) => {
                "La memoria comprometida no se puede medir o el sistema no impone su límite: la decisión se basa solo en la RAM.".into()
            }
            None => "No se pudo medir la memoria del sistema.".into(),
        });
        out.reasons = reasons;
        return out;
    };
    if trend_margin > 0 {
        reasons.push(format!("La memoria comprometida está subiendo: se reservan {} más.", gb(trend_margin)));
    }
    let detail = format!(
        "quedan {} de memoria comprometida y hacen falta {} ({} para el siguiente juego, {}; {} de seguridad)",
        gb(h),
        gb(need),
        gb(reserve),
        i.reserve_basis,
        gb(safety)
    );
    let pot = potential.unwrap_or(h);
    out.capacity = if h >= need + need / 2 && ram_pct.is_none_or(|p| p >= 15) {
        reasons.insert(0, format!("Margen suficiente: {detail}."));
        Capacity::Sufficient
    } else if h >= need {
        reasons.insert(0, format!("Margen ajustado: {detail}."));
        Capacity::Tight
    } else if pot >= need {
        reasons.insert(
            0,
            format!(
                "Margen ajustado: {detail}. Solo alcanzaría si Windows amplía el archivo de paginación (hasta {} más, estimado).",
                gb(pot - h)
            ),
        );
        Capacity::Tight
    } else {
        reasons.insert(0, format!("Sin margen: {detail}."));
        Capacity::Insufficient
    };
    if out.capacity != Capacity::Sufficient {
        out.candidate = pick_candidate(&i.suspended, need.saturating_sub(h));
    }
    out.reasons = reasons;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn base() -> AdmissionInput {
        AdmissionInput {
            ram_total: Some(16 * GB),
            ram_available: Some(6 * GB),
            commit_used: Some(12 * GB),
            commit_limit: Some(24 * GB),
            commit_growth: None,
            launch_reserve: 3 * GB,
            reserve_basis: "reserva de política".into(),
            trend_per_min: None,
            suspended: vec![
                SuspendedLoad { session_id: "a".into(), game_name: "Viejo".into(), commit: Some(GB), captured_at: 10 },
                SuspendedLoad { session_id: "b".into(), game_name: "Grande".into(), commit: Some(5 * GB), captured_at: 20 },
                SuspendedLoad { session_id: "c".into(), game_name: "Nuevo".into(), commit: Some(8 * GB), captured_at: 30 },
            ],
            profile: ResourceProfile::Balanced,
        }
    }

    #[test]
    fn resource_profile_changes_the_required_margin_only() {
        // 6 GB libres: equilibrado exige 4,5 GB (ajustado), rendimiento 6,75 GB (no cabe) y
        // capacidad 4 GB (suficiente).
        let at = |profile| assess(&AdmissionInput { commit_used: Some(18 * GB), profile, ..base() });
        assert_eq!(at(ResourceProfile::Balanced).capacity, Capacity::Tight);
        let perf = at(ResourceProfile::Performance);
        assert_eq!(perf.capacity, Capacity::Insufficient);
        assert_eq!(perf.need, 3 * GB + 3 * GB + 3 * GB / 4);
        assert!(perf.candidate.is_some(), "propone qué cerrar, nunca cierra");
        assert_eq!(at(ResourceProfile::Capacity).capacity, Capacity::Sufficient);
        // La regla de RAM crítica no depende del perfil.
        let low_ram = assess(&AdmissionInput { ram_available: Some(GB / 2), profile: ResourceProfile::Capacity, ..base() });
        assert_eq!(low_ram.capacity, Capacity::Insufficient);
        for p in [ResourceProfile::Balanced, ResourceProfile::Performance, ResourceProfile::Capacity] {
            assert_eq!(ResourceProfile::from_key(p.key()), Some(p));
        }
    }

    #[test]
    fn levels() {
        // 12 GB libres, hacen falta 4,5 GB → de sobra.
        assert_eq!(assess(&base()).capacity, Capacity::Sufficient);
        // 5 GB libres ≥ 4,5 → ajustado.
        let mut i = base();
        i.commit_used = Some(19 * GB);
        assert_eq!(assess(&i).capacity, Capacity::Tight);
        // 2 GB libres → insuficiente…
        i.commit_used = Some(22 * GB);
        let a = assess(&i);
        assert_eq!(a.capacity, Capacity::Insufficient);
        // …y la candidata es la más antigua que cubre el déficit (2,5 GB): «Grande».
        let c = a.candidate.unwrap();
        assert_eq!((c.session_id.as_str(), c.would_fix), ("b", true));
        // …salvo que Windows pueda ampliar el archivo de paginación: ajustado, nunca suficiente.
        i.commit_growth = Some(4 * GB);
        assert_eq!(assess(&i).capacity, Capacity::Tight);
    }

    #[test]
    fn ram_critical_and_unknown() {
        let mut i = base();
        i.ram_available = Some(GB / 2);
        assert_eq!(assess(&i).capacity, Capacity::Insufficient);
        let mut i = base();
        i.commit_used = None;
        i.commit_limit = None;
        assert_eq!(assess(&i).capacity, Capacity::Unknown, "sin commit medido no se afirma nada");
    }

    #[test]
    fn rising_trend_requires_more_margin() {
        let mut i = base();
        i.commit_used = Some(18 * GB); // 6 GB libres: ajustado sin tendencia
        assert_eq!(assess(&i).capacity, Capacity::Tight);
        i.trend_per_min = Some(GB as i64); // +2 GB de margen → 6,5 GB necesarios
        let a = assess(&i);
        assert_eq!(a.trend_margin, 2 * GB);
        assert_eq!(a.capacity, Capacity::Insufficient);
        // Una tendencia de bajada no relaja el margen.
        i.trend_per_min = Some(-(GB as i64));
        assert_eq!(assess(&i).trend_margin, 0);
    }

    #[test]
    fn candidate_without_measurements_is_the_oldest() {
        let s = vec![
            SuspendedLoad { session_id: "x".into(), game_name: "X".into(), commit: None, captured_at: 5 },
            SuspendedLoad { session_id: "y".into(), game_name: "Y".into(), commit: None, captured_at: 1 },
        ];
        let c = pick_candidate(&s, GB).unwrap();
        assert_eq!(c.session_id, "y");
        assert!(!c.would_fix);
        assert!(pick_candidate(&[], GB).is_none());
    }
}
