use std::fs;
use std::path::Path;

use nova_providers::steam::SteamProvider;

use super::*;

fn write(p: &Path, s: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn steam_fixture(root: &Path) {
    write(
        &root.join("steamapps/appmanifest_10.acf"),
        b"\"AppState\" { \"appid\" \"10\" \"name\" \"Counter-Strike\" \"StateFlags\" \"4\" \"installdir\" \"Half-Life\" \"LastPlayed\" \"1700000000\" }",
    );
    fs::create_dir_all(root.join("steamapps/common/Half-Life/EasyAntiCheat")).unwrap();
    write(
        &root.join("steamapps/appmanifest_400.acf"),
        b"\"AppState\" { \"appid\" \"400\" \"name\" \"Portal\" \"StateFlags\" \"4\" \"installdir\" \"Portal\" }",
    );
    fs::create_dir_all(root.join("steamapps/common/Portal")).unwrap();
    write(&root.join("appcache/librarycache/400/library_600x900.jpg"), &[0xFF, 0xD8, 0xFF, 0xE0]);
}

fn engine(data: &Path, steam: &Path) -> Arc<Engine> {
    let dirs = DataDirs::at(data.to_path_buf()).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    Engine::new(dirs, db, vec![Arc::new(SteamProvider::with_root(steam.to_path_buf()))])
}

async fn list(e: &Arc<Engine>) -> Vec<Value> {
    let v = e.handle(Request::LibraryList { include_hidden: false }).await.unwrap();
    v.as_array().unwrap().clone()
}

#[tokio::test]
async fn scan_persists_and_detects_anticheat() {
    let t = tempfile::tempdir().unwrap();
    let steam = t.path().join("Steam");
    steam_fixture(&steam);
    let e = engine(&t.path().join("data"), &steam);
    let mut rx = e.subscribe();

    let st = e.scan().await;
    assert_eq!(st[0].games_found, 2);
    assert!(st[0].error.is_none());
    assert!(matches!(rx.recv().await.unwrap(), Event::ScanStarted));

    let games = list(&e).await;
    assert_eq!(games.len(), 2);
    let cs = games.iter().find(|g| g["name"] == "Counter-Strike").unwrap();
    assert_eq!(cs["display_source_label"], "STEAM");
    assert_eq!(cs["compat"]["level"], "BLOCKED");
    assert_eq!(cs["compat"]["reasons"][0], "ANTICHEAT:EasyAntiCheat");
    assert_eq!(cs["session"], Value::Null);
    let portal = games.iter().find(|g| g["name"] == "Portal").unwrap();
    assert_eq!(portal["compat"]["level"], "NOT_EVALUATED");
    let pid = portal["id"].as_str().unwrap().to_string();
    let art = e.handle(Request::ArtworkPath { id: pid.clone(), kind: ArtworkKind::Cover }).await.unwrap();
    assert!(art.as_str().unwrap().ends_with("library_600x900.jpg"));

    // Re-escanear no duplica; desinstalar se refleja.
    fs::remove_file(steam.join("steamapps/appmanifest_10.acf")).unwrap();
    e.scan().await;
    let games = list(&e).await;
    assert_eq!(games.len(), 2);
    let cs = games.iter().find(|g| g["name"] == "Counter-Strike").unwrap();
    assert_eq!(cs["install_state"], "NOT_INSTALLED");

    // Persistencia: un motor nuevo sobre la misma carpeta ve lo mismo.
    e.handle(Request::GameUpdate {
        id: pid.clone(),
        patch: GamePatchDto { favorite: Some(true), ..Default::default() },
    })
    .await
    .unwrap();
    drop(e);
    let e2 = engine(&t.path().join("data"), &steam);
    let g = e2.handle(Request::GameGet { id: pid }).await.unwrap();
    assert_eq!(g["favorite"], true);
}

#[tokio::test]
async fn custom_games_add_edit_remove() {
    let t = tempfile::tempdir().unwrap();
    let e = engine(&t.path().join("data"), &t.path().join("no-steam"));
    let st = e.scan().await;
    assert_eq!(st[0].presence, ProviderPresence::NotDetected);

    let exe = t.path().join("Games/Celeste/Celeste.exe");
    write(&exe, b"MZ\x90\x00");
    let cover = t.path().join("cover.png");
    write(&cover, &[0x89, b'P', b'N', b'G', 0, 0, 0, 0]);

    // Ruta inválida → error legible, nada guardado.
    let bad = e
        .handle(Request::CustomAdd {
            input: CustomGameInput { name: "X".into(), target: "/nope.exe".into(), ..Default::default() },
        })
        .await
        .unwrap_err();
    assert_eq!(bad.code, "INVALID_INPUT");
    assert!(list(&e).await.is_empty());

    let g = e
        .handle(Request::CustomAdd {
            input: CustomGameInput {
                name: "Celeste".into(),
                target: exe.display().to_string(),
                args: "-windowed".into(),
                cover_path: Some(cover.display().to_string()),
                ..Default::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(g["display_source_label"], "CUSTOM");
    assert_eq!(g["launch"]["kind"], "EXECUTABLE");
    assert_eq!(g["launch"]["args"][0], "-windowed");
    let id = g["id"].as_str().unwrap().to_string();
    let art = e.handle(Request::ArtworkPath { id: id.clone(), kind: ArtworkKind::Cover }).await.unwrap();
    assert!(art.as_str().unwrap().contains("artwork"));

    let g = e
        .handle(Request::CustomUpdate {
            id: id.clone(),
            input: CustomGameInput {
                name: "Celeste (Speedrun)".into(),
                target: exe.display().to_string(),
                source_override: Some(SourceKind::Itch),
                ..Default::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(g["name"], "Celeste (Speedrun)");
    assert_eq!(g["display_source_label"], "ITCH.IO");
    assert_eq!(g["launch"]["args"].as_array().unwrap().len(), 0);

    let r = e.handle(Request::GameRemove { id: id.clone() }).await.unwrap();
    assert_eq!(r["removed"], true);
    assert!(list(&e).await.is_empty());
    assert!(!t.path().join("data/artwork").join(&id).exists());
}

#[tokio::test]
async fn launch_refuses_uninstalled_and_metrics_are_measured() {
    let t = tempfile::tempdir().unwrap();
    let steam = t.path().join("Steam");
    write(
        &steam.join("steamapps/appmanifest_570.acf"),
        b"\"AppState\" { \"appid\" \"570\" \"name\" \"Dota 2\" \"StateFlags\" \"2\" \"installdir\" \"dota\" }",
    );
    let e = engine(&t.path().join("data"), &steam);
    e.scan().await;
    let id = list(&e).await[0]["id"].as_str().unwrap().to_string();
    let err = e.handle(Request::GameLaunch { id }).await.unwrap_err();
    assert_eq!(err.code, "NOT_INSTALLED");

    let m = e.handle(Request::MetricsSnapshot).await.unwrap();
    assert!(m["system"]["ram_total_bytes"].as_u64().unwrap() > 0);
    // Por defecto: automático (según recursos medidos) y suspensión profunda.
    assert_eq!(m["quick_resume"]["max_native_suspended"], Value::Null);
    assert_eq!(m["quick_resume"]["deep"], true);
    assert_eq!(m["quick_resume"]["engine_available"], true);
    assert!(m["quick_resume"]["pressure"].is_string());
    assert_eq!(e.handle(Request::SessionsList).await.unwrap(), json!([]));
}
