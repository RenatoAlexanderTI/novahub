//! Detección de anticheat, con **certeza** por señal.
//!
//! Fuentes (de más a menos fiable):
//! 1. **Alta** — firmas en la carpeta de instalación (carpetas/archivos de EAC, BattlEye…), procesos
//!    de anticheat dentro del árbol del juego o arrancados con él, ruta de un editor cuyo
//!    anticheat de núcleo está siempre activo (Riot Vanguard).
//! 2. **Media** — títulos conocidos por su ruta o ejecutable (Call of Duty → Ricochet,
//!    Overwatch…), cuando no hay firma en disco.
//! 3. **Baja** — servicios de anticheat instalados en el sistema (no se pueden atribuir a un
//!    juego concreto) y multijugador competitivo sin anticheat de núcleo conocido. Solo avisan.
//!
//! Alta y media **bloquean** Quick Resume por defecto; baja informa.
//!
//! Solo se inspeccionan **nombres** (de archivos, carpetas, procesos y claves de servicio). No se
//! abren ni modifican ejecutables, no se cargan drivers y no se interactúa con el anticheat.

use std::path::Path;

use nova_core::library::{CompatLevel, CompatReport};
use nova_core::Timestamp;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Certainty {
    Low,
    Medium,
    High,
}

impl Certainty {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => "certeza alta",
            Self::Medium => "certeza media",
            Self::Low => "certeza baja",
        }
    }
    /// ¿Bloquea Quick Resume por defecto?
    pub fn blocks(self) -> bool {
        self >= Self::Medium
    }
}

/// Una señal de anticheat con su evidencia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcSignal {
    pub vendor: String,
    pub certainty: Certainty,
    /// `FOLDER`, `PROCESS_IN_TREE`, `PROCESS_WITH_GAME`, `VENDOR_PATH`, `KNOWN_TITLE`, `SYSTEM_SERVICE`, `COMPETITIVE`.
    pub source: &'static str,
    /// Qué se encontró, en palabras («carpeta EasyAntiCheat», «proceso vgc.exe»).
    pub evidence: String,
}

impl AcSignal {
    fn new(vendor: &str, certainty: Certainty, source: &'static str, evidence: String) -> Self {
        Self { vendor: vendor.to_string(), certainty, source, evidence }
    }
}

/// Fabricantes que bloquean, sin duplicados y ordenados.
pub fn blocking_vendors(signals: &[AcSignal]) -> Vec<String> {
    let mut v: Vec<String> = signals.iter().filter(|s| s.certainty.blocks()).map(|s| s.vendor.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// Resumen legible: «EasyAntiCheat (certeza alta: carpeta EasyAntiCheat)».
pub fn describe(signals: &[AcSignal]) -> String {
    let mut seen = Vec::new();
    let mut parts = Vec::new();
    let mut sorted: Vec<&AcSignal> = signals.iter().collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(s.certainty));
    for s in sorted {
        if seen.contains(&s.vendor) {
            continue;
        }
        seen.push(s.vendor.clone());
        parts.push(format!("{} ({}: {})", s.vendor, s.certainty.label(), s.evidence));
    }
    parts.join(", ")
}

/// Títulos conocidos con anticheat que puede no dejar firma en su carpeta (o que se reconocen
/// mejor por la ruta). Segmento de ruta o ejecutable en minúsculas → fabricante.
const KNOWN_TITLES: &[(&str, &str)] = &[
    ("call of duty", "Ricochet"),
    ("call of duty hq", "Ricochet"),
    ("cod.exe", "Ricochet"),
    ("modernwarfare.exe", "Ricochet"),
    ("blackops6.exe", "Ricochet"),
    ("overwatch", "Blizzard (Overwatch)"),
    ("overwatch.exe", "Blizzard (Overwatch)"),
    ("valorant", "Riot Vanguard"),
    ("league of legends", "Riot Vanguard"),
    ("faceit", "FACEIT"),
];

/// Multijugador competitivo sin anticheat de núcleo conocido: suspender no es «hacer trampa»,
/// pero la partida en línea no sobrevive. Solo avisa.
const COMPETITIVE: &[(&str, &str)] = &[
    ("cs2.exe", "Counter-Strike 2 (VAC, multijugador)"),
    ("dota2.exe", "Dota 2 (VAC, multijugador)"),
    ("deadlock.exe", "Deadlock (multijugador)"),
];

/// Servicios de anticheat que pueden estar instalados en el sistema (clave de servicio).
pub const AC_SERVICES: &[(&str, &str)] = &[
    ("EasyAntiCheat", "EasyAntiCheat"),
    ("EasyAntiCheat_EOS", "EasyAntiCheat"),
    ("BEService", "BattlEye"),
    ("BEDaisy", "BattlEye"),
    ("vgc", "Riot Vanguard"),
    ("vgk", "Riot Vanguard"),
    ("FACEIT", "FACEIT"),
    ("FACEITService", "FACEIT"),
    ("atvi-randgrid_sr", "Ricochet"),
    ("ACE-BASE", "ACE"),
    ("EAAntiCheatService", "EA Javelin"),
];

/// Firmas por nombre de archivo o carpeta (en minúsculas).
const SIGNATURES: &[(&str, &str)] = &[
    ("easyanticheat", "EasyAntiCheat"),
    ("easyanticheat_eos", "EasyAntiCheat"),
    ("easyanticheat_setup.exe", "EasyAntiCheat"),
    ("easyanticheat_eos_setup.exe", "EasyAntiCheat"),
    ("battleye", "BattlEye"),
    ("beservice.exe", "BattlEye"),
    ("beservice_x64.exe", "BattlEye"),
    ("vgc.exe", "Riot Vanguard"),
    ("xigncode", "XIGNCODE3"),
    ("nprotect", "nProtect GameGuard"),
    ("gameguard", "nProtect GameGuard"),
    ("faceit", "FACEIT"),
    ("mhyprot2.sys", "mhyprot"),
    ("ace-base.sys", "ACE"),
    ("anticheatexpert", "ACE"),
    ("eaanticheat", "EA Javelin"),
    ("eaanticheat.installer.exe", "EA Javelin"),
    ("randgrid.sys", "Ricochet"),
    ("faceitclient", "FACEIT"),
];

/// Procesos de anticheat (en minúsculas). Si alguno pertenece al árbol del juego o es hijo de él,
/// el juego queda bloqueado para Quick Resume.
const AC_PROCESSES: &[(&str, &str)] = &[
    ("easyanticheat.exe", "EasyAntiCheat"),
    ("easyanticheat_eos.exe", "EasyAntiCheat"),
    ("eac_launcher.exe", "EasyAntiCheat"),
    ("beservice.exe", "BattlEye"),
    ("beservice_x64.exe", "BattlEye"),
    ("bedaisy.exe", "BattlEye"),
    ("vgc.exe", "Riot Vanguard"),
    ("vgtray.exe", "Riot Vanguard"),
    ("faceit.exe", "FACEIT"),
    ("faceitservice.exe", "FACEIT"),
    ("gameguard.des", "nProtect GameGuard"),
    ("gamemon.des", "nProtect GameGuard"),
    ("xigncode.exe", "XIGNCODE3"),
    ("ace-tray.exe", "ACE"),
    ("sguard64.exe", "ACE"),
    ("mhyprot2.exe", "mhyprot"),
    ("eaanticheat.gameservice.exe", "EA Javelin"),
    ("randgrid.exe", "Ricochet"),
];

/// Editores cuyos juegos usan un anticheat de núcleo que está siempre en marcha (no se puede
/// asociar al juego por la hora de inicio). Se identifica por la ruta de instalación.
const VENDOR_PATHS: &[(&str, &str)] = &[("riot games", "Riot Vanguard")];

/// Anticheat asociado a un juego en ejecución:
/// - procesos de anticheat dentro del árbol del juego o hijos de él, o
/// - procesos de anticheat que **arrancaron después** que el juego (EAC/BattlEye los inician
///   como servicio al abrir el juego).
///
/// Un anticheat que ya estaba en marcha antes (Vanguard desde el arranque, el servicio de EAC de
/// otro juego) no bloquea a un juego sin relación: para esos casos cuentan las firmas de la
/// carpeta y [`VENDOR_PATHS`].
pub fn anticheat_for_game(snapshot: &[crate::platform::ProcInfo], tree: &[crate::platform::ProcInfo]) -> Vec<String> {
    blocking_vendors(&process_signals(snapshot, tree))
}

/// Señales de procesos: anticheat en el árbol del juego (o hijo de él) o arrancado después que
/// el juego, y títulos conocidos por el ejecutable de su árbol.
pub fn process_signals(snapshot: &[crate::platform::ProcInfo], tree: &[crate::platform::ProcInfo]) -> Vec<AcSignal> {
    let pids: Vec<u32> = tree.iter().map(|p| p.pid).collect();
    let Some(game_start) = tree.iter().map(|p| p.start).min() else { return Vec::new() };
    let mut out = Vec::new();
    for p in snapshot {
        let in_tree = pids.contains(&p.pid) || pids.contains(&p.ppid);
        if !in_tree && p.start < game_start {
            continue;
        }
        for vendor in anticheat_in_processes([p.name.as_str()]) {
            let (source, ev) = if in_tree {
                ("PROCESS_IN_TREE", format!("proceso {} del juego", p.name))
            } else {
                ("PROCESS_WITH_GAME", format!("proceso {} arrancado con el juego", p.name))
            };
            out.push(AcSignal::new(&vendor, Certainty::High, source, ev));
        }
    }
    for p in tree {
        let n = p.name.to_ascii_lowercase();
        if let Some((_, v)) = KNOWN_TITLES.iter().find(|(k, _)| *k == n) {
            out.push(AcSignal::new(v, Certainty::Medium, "KNOWN_TITLE", format!("ejecutable {}", p.name)));
        }
        if let Some((_, v)) = COMPETITIVE.iter().find(|(k, _)| *k == n) {
            out.push(AcSignal::new(v, Certainty::Low, "COMPETITIVE", "la partida en línea no sobrevive a una suspensión".into()));
        }
    }
    out
}

/// Anticheat de núcleo deducido de la ruta de instalación (p. ej. `…\Riot Games\…`).
pub fn anticheat_by_vendor_path(install_dir: &Path) -> Vec<String> {
    let p = install_dir.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    VENDOR_PATHS
        .iter()
        .filter(|(seg, _)| p.split('/').any(|c| c == *seg))
        .map(|(_, ac)| (*ac).to_string())
        .collect()
}

/// Anticheat entre los nombres de proceso dados.
pub fn anticheat_in_processes<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = names
        .into_iter()
        .filter_map(|n| {
            let n = n.to_ascii_lowercase();
            AC_PROCESSES
                .iter()
                .find(|(p, _)| *p == n)
                .map(|(_, ac)| *ac)
                // Arranques protegidos propios de cada juego: `Juego_EAC_EOS.exe`, `Juego_BE.exe`.
                .or_else(|| (n.contains("easyanticheat") || n.contains("_eac")).then_some("EasyAntiCheat"))
                .or_else(|| (n.contains("battleye") || n.ends_with("_be.exe")).then_some("BattlEye"))
                .map(str::to_string)
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Busca firmas de anticheat. Devuelve los fabricantes que bloquean, sin duplicados y ordenados.
pub fn detect_anticheat(install_dir: &Path) -> Vec<String> {
    blocking_vendors(&folder_signals(install_dir))
}

/// Señales de la carpeta de instalación: firmas (alta), ruta de editor (alta), títulos (media).
pub fn folder_signals(install_dir: &Path) -> Vec<AcSignal> {
    let mut out: Vec<AcSignal> = anticheat_by_vendor_path(install_dir)
        .into_iter()
        .map(|v| AcSignal::new(&v, Certainty::High, "VENDOR_PATH", format!("instalado bajo la carpeta del editor ({})", install_dir.display())))
        .collect();
    let mut found = Vec::new();
    scan(install_dir, 0, &mut found);
    for (vendor, name) in found {
        out.push(AcSignal::new(&vendor, Certainty::High, "FOLDER", format!("«{name}» en la carpeta del juego")));
    }
    let path = install_dir.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    for (seg, v) in KNOWN_TITLES {
        if path.split('/').any(|c| c == *seg) && !out.iter().any(|s| s.vendor == *v) {
            out.push(AcSignal::new(v, Certainty::Medium, "KNOWN_TITLE", format!("título conocido por su ruta («{seg}»)")));
        }
    }
    out
}

/// Servicios de anticheat instalados en el sistema (certeza baja: no se pueden atribuir a un
/// juego concreto). `installed` recibe las claves de servicio que existen.
pub fn service_signals<'a>(installed: impl IntoIterator<Item = &'a str>) -> Vec<AcSignal> {
    let mut out: Vec<AcSignal> = Vec::new();
    for svc in installed {
        if let Some((_, v)) = AC_SERVICES.iter().find(|(k, _)| k.eq_ignore_ascii_case(svc)) {
            if !out.iter().any(|s| s.vendor == *v) {
                out.push(AcSignal::new(v, Certainty::Low, "SYSTEM_SERVICE", format!("servicio «{svc}» instalado en el sistema")));
            }
        }
    }
    out
}

/// Claves de servicio de anticheat presentes en este equipo (solo lectura del registro).
pub fn installed_ac_services() -> Vec<String> {
    platform_services::installed(AC_SERVICES.iter().map(|(k, _)| *k))
}

#[cfg(any(windows, nova_check_windows))]
mod platform_services {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, sam: u32, out: *mut isize) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const KEY_READ: u32 = 0x20019;

    pub fn installed<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
        names
            .filter(|n| {
                let path = format!("SYSTEM\\CurrentControlSet\\Services\\{n}");
                let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
                let mut key: isize = 0;
                // SAFETY: cadena terminada en NUL; la clave se cierra si se abrió.
                unsafe {
                    if RegOpenKeyExW(HKEY_LOCAL_MACHINE, w.as_ptr(), 0, KEY_READ, &mut key) == 0 {
                        RegCloseKey(key);
                        true
                    } else {
                        false
                    }
                }
            })
            .map(str::to_string)
            .collect()
    }
}

#[cfg(all(unix, not(nova_check_windows)))]
mod platform_services {
    pub fn installed<'a>(_names: impl Iterator<Item = &'a str>) -> Vec<String> {
        Vec::new()
    }
}

fn scan(dir: &Path, depth: usize, found: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten().take(4000) {
        let raw = entry.file_name().to_string_lossy().to_string();
        let name = raw.to_ascii_lowercase();
        if let Some((_, ac)) = SIGNATURES.iter().find(|(sig, _)| name == *sig) {
            found.push(((*ac).to_string(), raw.clone()));
        }
        if depth < 1 {
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() && !ft.is_symlink() {
                    scan(&entry.path(), depth + 1, found);
                }
            }
        }
    }
}

/// Informe preliminar: `Blocked` si hay anticheat; si no, `NotEvaluated` (el motor de Quick
/// Resume todavía no existe y no se afirma compatibilidad sin pruebas).
pub fn preliminary_report(install_dir: Option<&Path>, now: Timestamp) -> CompatReport {
    let signals = install_dir.map(folder_signals).unwrap_or_default();
    let anticheat = blocking_vendors(&signals);
    if anticheat.is_empty() {
        CompatReport { level: CompatLevel::NotEvaluated, reasons: vec![], checked_at: now }
    } else {
        let mut reasons: Vec<String> = anticheat.into_iter().map(|a| format!("ANTICHEAT:{a}")).collect();
        // Evidencia legible (la UI la muestra tal cual).
        reasons.push(format!("EVIDENCE:{}", describe(&signals)));
        CompatReport { level: CompatLevel::Blocked, reasons, checked_at: now }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_eac_in_subfolder_and_ignores_clean_games() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("EasyAntiCheat")).unwrap();
        std::fs::write(dir.path().join("game.exe"), b"MZ").unwrap();
        let r = preliminary_report(Some(dir.path()), 1);
        assert_eq!(r.level, CompatLevel::Blocked);
        assert_eq!(r.reasons[0], "ANTICHEAT:EasyAntiCheat");
        assert!(r.reasons[1].starts_with("EVIDENCE:EasyAntiCheat (certeza alta"), "{:?}", r.reasons);

        let clean = tempfile::tempdir().unwrap();
        std::fs::write(clean.path().join("game.exe"), b"MZ").unwrap();
        assert_eq!(preliminary_report(Some(clean.path()), 1).level, CompatLevel::NotEvaluated);
    }

    #[test]
    fn running_anticheat_is_tied_to_the_game_by_start_time() {
        use crate::platform::ProcInfo;
        let p = |pid, ppid, name: &str, start| ProcInfo { pid, ppid, name: name.into(), image: None, start };
        let tree = vec![p(100, 1, "game.exe", 500)];
        // Vanguard desde el arranque y EAC de otro juego anterior: no cuentan.
        let snap = vec![p(4, 0, "vgc.exe", 10), p(50, 4, "EasyAntiCheat.exe", 300), tree[0].clone()];
        assert!(anticheat_for_game(&snap, &tree).is_empty());
        // EAC arrancado al abrir este juego: bloquea.
        let mut snap2 = snap.clone();
        snap2.push(p(120, 4, "EasyAntiCheat_EOS.exe", 510));
        assert_eq!(anticheat_for_game(&snap2, &tree), vec!["EasyAntiCheat".to_string()]);
        assert_eq!(
            anticheat_by_vendor_path(Path::new(r"C:\Riot Games\VALORANT\live")),
            vec!["Riot Vanguard".to_string()]
        );
        assert!(anticheat_by_vendor_path(Path::new(r"D:\Games\Hades")).is_empty());
        // Arranque protegido dentro del árbol del juego.
        let t2 = vec![p(200, 1, "FortniteClient-Win64-Shipping_EAC_EOS.exe", 400), p(201, 200, "FortniteClient-Win64-Shipping.exe", 401)];
        assert_eq!(anticheat_for_game(&t2, &t2), vec!["EasyAntiCheat".to_string()]);
        assert!(anticheat_in_processes(["Beach.exe", "Hades.exe"]).is_empty());
    }

    #[test]
    fn certainty_levels() {
        use crate::platform::ProcInfo;
        // Título conocido por la ruta, sin firmas: media → bloquea.
        let t = tempfile::tempdir().unwrap();
        let cod = t.path().join("Call of Duty");
        std::fs::create_dir_all(&cod).unwrap();
        let s = folder_signals(&cod);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].vendor.as_str(), s[0].certainty), ("Ricochet", Certainty::Medium));
        assert_eq!(detect_anticheat(&cod), vec!["Ricochet".to_string()]);
        // Servicio instalado en el sistema: baja → solo aviso.
        let svc = service_signals(["vgk", "Spooler", "EasyAntiCheat_EOS"]);
        assert_eq!(svc.len(), 2);
        assert!(svc.iter().all(|x| x.certainty == Certainty::Low && !x.certainty.blocks()));
        assert!(blocking_vendors(&svc).is_empty());
        // Multijugador competitivo: aviso, no bloqueo.
        let p = |pid, name: &str| ProcInfo { pid, ppid: 1, name: name.into(), image: None, start: 5 };
        let tree = vec![p(10, "cs2.exe")];
        let sig = process_signals(&tree, &tree);
        assert_eq!(sig.len(), 1);
        assert_eq!(sig[0].certainty, Certainty::Low);
        assert!(anticheat_for_game(&tree, &tree).is_empty());
        // Proceso de anticheat en el árbol: alta.
        let tree = vec![p(10, "game.exe"), ProcInfo { pid: 11, ppid: 10, name: "BEService.exe".into(), image: None, start: 6 }];
        let sig = process_signals(&tree, &tree);
        assert_eq!((sig[0].certainty, sig[0].source), (Certainty::High, "PROCESS_IN_TREE"));
        assert!(describe(&sig).starts_with("BattlEye (certeza alta: proceso BEService.exe del juego)"));
    }

    #[test]
    fn finds_battleye_service_one_level_down() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin").join("BEService_x64.exe"), b"").unwrap();
        assert_eq!(detect_anticheat(dir.path()), vec!["BattlEye".to_string()]);
    }
}
