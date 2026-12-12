//! Validación con datos reales copiados del PC (no son fixtures: se pasan por variables de
//! entorno y la prueba se salta si no están). Ejemplo:
//! `NOVA_REAL_EPIC_DATA=/ruta/Epic/EpicGamesLauncher/Data cargo test -p nova-providers --test real_data -- --nocapture`

use nova_core::library::{InstallState, OwnershipSource};
use nova_providers::epic::EpicProvider;
use nova_providers::steam::scan_root;
use nova_providers::GameProvider;

#[test]
fn real_epic_data() {
    let Some(dir) = std::env::var_os("NOVA_REAL_EPIC_DATA") else { return };
    let out = EpicProvider::with_data(dir.into()).scan().unwrap();
    println!("Epic instalados: {:?}", out.games.iter().map(|g| (&g.name, g.install_state, &g.source_id)).collect::<Vec<_>>());
    let lib = out.library.expect("caché del launcher");
    println!("Epic biblioteca (no instalados): {}", lib.games.len());
    for g in &lib.games {
        println!("  {} [{}]", g.name, g.source_id);
    }
    println!("avisos: {:?}", out.warnings);
    assert!(lib.games.iter().all(|g| g.owned_via == OwnershipSource::LauncherCache));
    let installed: Vec<_> = out.games.iter().map(|g| g.source_id.clone()).collect();
    assert!(lib.games.iter().all(|g| !installed.contains(&g.source_id)), "sin duplicados");
}

#[test]
fn real_steam_data() {
    let Some(dir) = std::env::var_os("NOVA_REAL_STEAM_ROOT") else { return };
    let out = scan_root(std::path::Path::new(&dir)).unwrap();
    for g in &out.games {
        println!("Steam: {} [{}] {:?} {:?} {:?}", g.name, g.source_id, g.install_state, g.progress, g.meta.get("state_detail"));
    }
    println!("avisos: {:?}", out.warnings);
    assert!(out.games.iter().any(|g| g.install_state == InstallState::Installed));
}
