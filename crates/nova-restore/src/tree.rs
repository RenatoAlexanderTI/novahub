//! Identificación del árbol de procesos de un juego.
//!
//! Un proceso pertenece al juego si:
//! - su ejecutable está dentro de la carpeta de instalación, o
//! - desciende del proceso raíz que lanzó NOVA, o
//! - desciende de un proceso que ya pertenece al juego.
//!
//! Nunca se incluyen launchers, servicios de plataforma ni procesos del sistema.

use std::collections::{HashMap, HashSet};

use crate::platform::{ProcId, ProcInfo};

/// Procesos que no forman parte de un juego aunque cuelguen de él o estén en su carpeta.
const EXCLUDED: &[&str] = &[
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "galaxyclient.exe",
    "battle.net.exe",
    "agent.exe",
    "upc.exe",
    "uplaywebcore.exe",
    "eadesktop.exe",
    "ealauncher.exe",
    "riotclientservices.exe",
    "launcher.exe",
    "socialclubhelper.exe",
    "explorer.exe",
    "conhost.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "svchost.exe",
    "dwm.exe",
    "csrss.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "nova-agent.exe",
    "nova-hub.exe",
    "nova-devbridge.exe",
    "werfault.exe",
    // Linux (desarrollo)
    "nova-agent",
    "nova-hub",
    "nova-devbridge",
    "bash",
    "sh",
    "systemd",
    "init",
];

/// Procesos esenciales de Windows que NOVA no suspende nunca, aunque algo los asocie al juego
/// (defensa en profundidad: `game_tree` ya los excluye).
const CRITICAL: &[&str] = &[
    "system",
    "registry",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "dwm.exe",
    "explorer.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "ctfmon.exe",
    "audiodg.exe",
    "spoolsv.exe",
    "taskhostw.exe",
    "runtimebroker.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "textinputhost.exe",
    "msmpeng.exe",
    "securityhealthservice.exe",
    "wudfhost.exe",
    "dllhost.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    "gameinputsvc.exe",
    "xboxgamebarwidgets.exe",
];

/// ¿Es un proceso esencial del sistema?
pub fn is_critical(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    CRITICAL.contains(&n.as_str())
}

fn excluded(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    EXCLUDED.contains(&n.as_str()) || CRITICAL.contains(&n.as_str())
}

fn norm(p: &str) -> String {
    let mut s = p.replace('\\', "/").to_lowercase();
    while s.ends_with('/') {
        s.pop();
    }
    s
}

/// ¿Está `image` dentro de `dir`?
pub fn is_under(image: &str, dir: &str) -> bool {
    let (i, d) = (norm(image), norm(dir));
    !d.is_empty() && i.len() > d.len() && i.starts_with(&d) && i.as_bytes()[d.len()] == b'/'
}

/// Carpetas compartidas por muchos programas: buscar el juego por carpeta ahí capturaría procesos
/// ajenos, así que solo se usa el proceso raíz.
const SHARED_DIRS: &[&str] = &[
    "windows",
    "windows/system32",
    "windows/syswow64",
    "program files",
    "program files (x86)",
    "programdata",
    "users",
    "steamapps/common",
    "usr",
    "usr/bin",
    "usr/local/bin",
    "usr/lib",
    "bin",
    "sbin",
    "opt",
    "home",
    "tmp",
    "games",
];

/// ¿Identifica `dir` a un solo programa? (`D:/Juegos/Hades` sí; `C:/Windows/System32` o `/usr/bin` no).
pub fn folder_is_specific(dir: &str) -> bool {
    let n = norm(dir);
    // Quita la unidad (`c:`) o la barra inicial.
    let rest = match n.split_once(':') {
        Some((drive, r)) if drive.len() == 1 => r,
        _ => n.as_str(),
    };
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        return false;
    }
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 && !rest.contains("steamapps") {
        // Una sola carpeta bajo la raíz (`D:/Hades`) es válida salvo que sea compartida.
        return !SHARED_DIRS.contains(&rest);
    }
    let joined = parts.join("/");
    if SHARED_DIRS.iter().any(|s| joined == *s || joined.ends_with(&format!("/{s}")) && s.contains('/')) {
        return false;
    }
    // `C:/Users/ana` o `/home/ana` (carpeta personal) tampoco es específica.
    !(parts.len() == 2 && matches!(parts[0], "users" | "home"))
}

/// Árbol del juego, ordenado de hojas a raíz (orden seguro para suspender).
pub fn game_tree(snapshot: &[ProcInfo], install_dir: Option<&str>, roots: &[u32]) -> Vec<ProcInfo> {
    let mut members: HashSet<u32> = HashSet::new();
    for p in snapshot {
        if excluded(&p.name) {
            continue;
        }
        let in_dir = match (install_dir, &p.image) {
            (Some(d), Some(img)) => is_under(img, d),
            _ => false,
        };
        if in_dir || roots.contains(&p.pid) {
            members.insert(p.pid);
        }
    }
    // Descendientes (cierre transitivo).
    let mut children: HashMap<u32, Vec<&ProcInfo>> = HashMap::new();
    for p in snapshot {
        children.entry(p.ppid).or_default().push(p);
    }
    let mut stack: Vec<u32> = members.iter().copied().collect();
    while let Some(pid) = stack.pop() {
        for c in children.get(&pid).map(Vec::as_slice).unwrap_or(&[]) {
            if c.pid != pid && !excluded(&c.name) && members.insert(c.pid) {
                stack.push(c.pid);
            }
        }
    }
    let by_pid: HashMap<u32, &ProcInfo> = snapshot.iter().map(|p| (p.pid, p)).collect();
    // Profundidad dentro del árbol: hijos primero.
    let depth = |pid: u32| {
        let mut d = 0;
        let mut cur = pid;
        while let Some(p) = by_pid.get(&cur) {
            if !members.contains(&p.ppid) || p.ppid == cur || d > 64 {
                break;
            }
            cur = p.ppid;
            d += 1;
        }
        d
    };
    let mut out: Vec<ProcInfo> = members.iter().filter_map(|pid| by_pid.get(pid).map(|p| (*p).clone())).collect();
    out.sort_by_key(|p| (std::cmp::Reverse(depth(p.pid)), p.pid));
    out
}

/// Ids del árbol en el mismo orden.
pub fn ids(tree: &[ProcInfo]) -> Vec<ProcId> {
    tree.iter().map(ProcInfo::id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str, image: &str) -> ProcInfo {
        ProcInfo { pid, ppid, name: name.into(), image: Some(image.into()), start: pid as u64 * 10 }
    }

    #[test]
    fn finds_game_by_folder_and_descendants_excluding_launchers() {
        let snap = vec![
            p(1, 0, "explorer.exe", r"C:\Windows\explorer.exe"),
            p(10, 1, "steam.exe", r"C:\Program Files (x86)\Steam\steam.exe"),
            p(20, 10, "Game.exe", r"D:\SteamLibrary\steamapps\common\Game\Game.exe"),
            p(21, 20, "CrashHandler.exe", r"C:\Temp\CrashHandler.exe"),
            p(22, 21, "worker.exe", r"C:\Temp\worker.exe"),
            p(30, 10, "Other.exe", r"D:\SteamLibrary\steamapps\common\GameTwo\Other.exe"),
            p(40, 20, "conhost.exe", r"C:\Windows\conhost.exe"),
        ];
        let tree = game_tree(&snap, Some(r"D:\SteamLibrary\steamapps\common\Game"), &[]);
        let pids: Vec<u32> = tree.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![22, 21, 20], "hojas primero; sin steam, sin GameTwo, sin conhost");
    }

    #[test]
    fn prefix_must_be_a_folder_boundary() {
        assert!(is_under(r"C:\Games\Hades\Hades.exe", r"C:\Games\Hades\"));
        assert!(!is_under(r"C:\Games\Hades II\Hades2.exe", r"C:\Games\Hades"));
        assert!(!is_under(r"C:\Games\Hades", r"C:\Games\Hades"));
    }

    #[test]
    fn shared_folders_are_not_game_folders() {
        for d in [
            r"C:\Windows\System32",
            "C:/",
            "/usr/bin",
            "/bin",
            r"C:\Program Files",
            r"C:\Users\ana",
            "/home/ana",
            r"D:\SteamLibrary\steamapps\common",
        ] {
            assert!(!folder_is_specific(d), "{d}");
        }
        for d in
            [r"D:\SteamLibrary\steamapps\common\Hades", r"C:\Program Files\Hades", r"D:\Hades", "/opt/game", r"C:\Users\ana\Games\Celeste"]
        {
            assert!(folder_is_specific(d), "{d}");
        }
    }

    #[test]
    fn root_pid_without_folder() {
        let snap = vec![p(5, 1, "emu.exe", "/opt/emu"), p(6, 5, "emu-child", "/opt/emu-child")];
        let tree = game_tree(&snap, None, &[5]);
        assert_eq!(tree.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![6, 5]);
    }
}
