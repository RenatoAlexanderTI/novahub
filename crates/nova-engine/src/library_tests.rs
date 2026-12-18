//! Biblioteca universal: Steam (API con cliente HTTP simulado) y Epic (archivos reales en disco).

use std::fs;
use std::path::Path;
use std::sync::Mutex as StdMutex;

use nova_providers::epic::EpicProvider;
use nova_providers::steam::SteamProvider;

use super::library::{HttpClient, HttpFuture, HttpResult};
use super::secrets::{MemoryStore, SecretStore};
use super::*;

const KEY: &str = "0123456789ABCDEF0123456789ABCDEF";
const SID: &str = "76561198000000001";

fn write(p: &Path, s: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

/// Cliente HTTP simulado: responde lo que se le diga y guarda las URL pedidas.
#[derive(Default)]
struct FakeHttp {
    replies: StdMutex<Vec<HttpResult>>,
    /// Respuestas de `IFamilyGroupsService` (sin respuesta preparada: HTTP 403, como Steam cuando
    /// no acepta la clave Web API).
    family: StdMutex<Vec<HttpResult>>,
    urls: StdMutex<Vec<String>>,
}

impl FakeHttp {
    fn push(&self, r: Result<(u16, &str), &str>) {
        self.replies.lock().unwrap().push(r.map(|(c, b)| (c, b.as_bytes().to_vec())).map_err(str::to_string));
    }
    fn push_family(&self, r: Result<(u16, &str), &str>) {
        self.family.lock().unwrap().push(r.map(|(c, b)| (c, b.as_bytes().to_vec())).map_err(str::to_string));
    }
}

impl HttpClient for FakeHttp {
    fn get(&self, url: String, _max: usize) -> HttpFuture {
        let is_api = url.contains("GetOwnedGames");
        let is_family = url.contains("IFamilyGroupsService");
        self.urls.lock().unwrap().push(url);
        let r = if is_family {
            let mut q = self.family.lock().unwrap();
            if q.is_empty() {
                Ok((403, Vec::new()))
            } else {
                q.remove(0)
            }
        } else if is_api {
            let mut q = self.replies.lock().unwrap();
            if q.is_empty() {
                Err("sin respuesta".into())
            } else {
                q.remove(0)
            }
        } else {
            // Arte: una imagen JPEG mínima.
            Ok((200, vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3]))
        };
        Box::pin(async move { r })
    }
}

struct Fx {
    _t: tempfile::TempDir,
    steam: std::path::PathBuf,
    epic: std::path::PathBuf,
    e: Arc<Engine>,
    http: Arc<FakeHttp>,
    secrets: Arc<MemoryStore>,
}

fn fx() -> Fx {
    let t = tempfile::tempdir().unwrap();
    let steam = t.path().join("Steam");
    write(&steam.join("steamapps/appmanifest_400.acf"), b"\"AppState\" { \"appid\" \"400\" \"name\" \"Portal\" \"StateFlags\" \"4\" \"installdir\" \"Portal\" \"LastPlayed\" \"1600000000\" }");
    fs::create_dir_all(steam.join("steamapps/common/Portal")).unwrap();
    write(
        &steam.join("config/loginusers.vdf"),
        format!("\"users\" {{ \"{SID}\" {{ \"PersonaName\" \"Rena\" \"MostRecent\" \"1\" }} }}").as_bytes(),
    );
    let epic = t.path().join("EpicData");
    fs::create_dir_all(epic.join("Manifests")).unwrap();
    let dirs = DataDirs::at(t.path().join("data")).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    let e = Engine::new(dirs, db, vec![Arc::new(SteamProvider::with_root(steam.clone())), Arc::new(EpicProvider::with_data(epic.clone()))]);
    let http = Arc::new(FakeHttp::default());
    let secrets = Arc::new(MemoryStore::default());
    e.set_http_client(http.clone());
    e.set_secret_store(secrets.clone());
    Fx { _t: t, steam, epic, e, http, secrets }
}

const OWNED: &str = r#"{"response":{"game_count":3,"games":[
    {"appid":400,"name":"Portal","playtime_forever":30,"rtime_last_played":1700000000},
    {"appid":620,"name":"Portal 2","playtime_forever":0},
    {"appid":730,"name":"Counter-Strike 2","playtime_forever":5,"rtime_last_played":1650000000}]}}"#;

async fn games(e: &Arc<Engine>) -> Vec<Value> {
    e.handle(Request::LibraryList { include_hidden: true }).await.unwrap().as_array().unwrap().clone()
}

fn by<'a>(g: &'a [Value], name: &str) -> &'a Value {
    g.iter().find(|x| x["name"] == name).unwrap_or_else(|| panic!("falta {name}"))
}

#[tokio::test]
async fn steam_account_library_without_duplicates_and_secret_kept_out() {
    let f = fx();
    f.e.scan().await;
    // Validaciones.
    let err = f.e.handle(Request::SteamConnect { steam_id: "123".into(), api_key: Some(KEY.into()) }).await.unwrap_err();
    assert_eq!(err.code, "INVALID_INPUT");
    let err = f.e.handle(Request::SteamConnect { steam_id: SID.into(), api_key: Some("no-es-una-clave".into()) }).await.unwrap_err();
    assert_eq!(err.code, "INVALID_INPUT");

    f.http.push(Ok((200, OWNED)));
    let st = f.e.handle(Request::SteamConnect { steam_id: SID.into(), api_key: Some(KEY.to_lowercase()) }).await.unwrap();
    assert_eq!(st["state"], "SYNCED");
    assert_eq!(st["count"], 3);
    assert_eq!(st["key_hint"], "••••CDEF");
    // La clave nunca sale: ni en la respuesta, ni en el estado, ni en la base de datos.
    let accounts = f.e.handle(Request::LibraryAccounts).await.unwrap().to_string();
    assert!(!accounts.contains(KEY) && !st.to_string().contains(KEY));
    let settings = f.e.with_db(|db| db.settings().list_prefix("")).unwrap();
    assert!(settings.iter().all(|(_, v)| !v.contains(KEY)), "clave fuera de SQLite");
    assert_eq!(f.secrets.get(library::STEAM_KEY_SECRET).unwrap().as_deref(), Some(KEY));
    assert!(f.e.handle(Request::LibraryAccounts).await.unwrap()["steam_local_accounts"][0]["persona_name"] == "Rena");

    let g = games(&f.e).await;
    assert_eq!(g.len(), 3, "Portal instalado no se duplica: {g:?}");
    let portal = by(&g, "Portal");
    assert_eq!((portal["install_state"].as_str(), portal["owned_via"].as_str()), (Some("INSTALLED"), Some("ACCOUNT_API")));
    assert_eq!(portal["last_played_at"], 1_700_000_000, "la última partida más reciente gana");
    let p2 = by(&g, "Portal 2");
    assert_eq!((p2["install_state"].as_str(), p2["owned_via"].as_str()), (Some("NOT_INSTALLED"), Some("ACCOUNT_API")));

    // Un escaneo de lo instalado no toca los juegos de la cuenta.
    f.e.scan().await;
    let g = games(&f.e).await;
    assert_eq!(by(&g, "Portal 2")["install_state"], "NOT_INSTALLED");
    assert_eq!(by(&g, "Portal")["owned_via"], "ACCOUNT_API", "la prueba de propiedad no baja");

    // No se puede jugar a un juego no instalado.
    let id = p2["id"].as_str().unwrap().to_string();
    assert_eq!(f.e.handle(Request::GameLaunch { id: id.clone() }).await.unwrap_err().code, "NOT_INSTALLED");
    // Ni «instalar» uno instalado.
    let pid = by(&g, "Portal")["id"].as_str().unwrap().to_string();
    assert_eq!(f.e.handle(Request::GameInstall { id: pid }).await.unwrap_err().code, "ALREADY_INSTALLED");

    // Portadas de los no instalados: CDN oficial, guardadas en local.
    f.e.download_missing_art().await;
    let art = f.e.handle(Request::ArtworkPath { id, kind: ArtworkKind::Cover }).await.unwrap();
    assert!(art.as_str().unwrap().ends_with("620-cover.jpg"), "{art}");
    assert!(f.http.urls.lock().unwrap().iter().any(|u| u.contains("steamstatic.com") && u.contains("/620/")));
}

#[tokio::test]
async fn steam_errors_keep_the_saved_library() {
    let f = fx();
    f.e.scan().await;
    f.http.push(Ok((200, OWNED)));
    f.e.handle(Request::SteamConnect { steam_id: SID.into(), api_key: Some(KEY.into()) }).await.unwrap();
    assert_eq!(games(&f.e).await.len(), 3);

    // Caché de 6 h: sin forzar no se vuelve a pedir.
    let before = f.http.urls.lock().unwrap().len();
    assert_eq!(f.e.sync_steam_account(false).await.state, library::AccountState::Synced);
    assert_eq!(f.http.urls.lock().unwrap().len(), before);

    // Red caída (3 intentos): error temporal, la biblioteca se conserva con su recuento.
    let st = f.e.sync_steam_account(true).await;
    assert_eq!(st.state, library::AccountState::Error);
    assert_eq!(st.count, Some(3));
    assert_eq!(games(&f.e).await.len(), 3);

    // Perfil privado.
    f.http.push(Ok((200, r#"{"response":{}}"#)));
    let st = f.e.sync_steam_account(true).await;
    assert_eq!(st.state, library::AccountState::Private);
    assert!(st.detail.contains("Detalles de juegos"));
    assert_eq!(by(&games(&f.e).await, "Portal 2")["install_state"], "NOT_INSTALLED");

    // Clave rechazada.
    f.http.push(Ok((403, "Forbidden")));
    assert_eq!(f.e.sync_steam_account(true).await.state, library::AccountState::AuthError);

    // Sincronización correcta en la que ya no está Counter-Strike 2: «no disponible», no borrado.
    f.http.push(Ok((200, r#"{"response":{"game_count":2,"games":[{"appid":400,"name":"Portal"},{"appid":620,"name":"Portal 2"}]}}"#)));
    assert_eq!(f.e.sync_steam_account(true).await.state, library::AccountState::Synced);
    assert_eq!(by(&games(&f.e).await, "Counter-Strike 2")["install_state"], "UNAVAILABLE");

    // Desconectar: clave fuera del almacén; los no instalados de la cuenta desaparecen; el
    // instalado se queda.
    f.e.handle(Request::SteamDisconnect).await.unwrap();
    assert_eq!(f.secrets.get(library::STEAM_KEY_SECRET).unwrap(), None);
    let g = games(&f.e).await;
    assert_eq!(g.iter().map(|x| x["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Portal"]);
    assert_eq!(by(&g, "Portal")["owned_via"], "LOCAL_INSTALL");
    let acc = f.e.handle(Request::LibraryAccounts).await.unwrap();
    assert_eq!(acc["accounts"][0]["state"], "NOT_CONFIGURED");
}

fn epic_item(dir: &Path, file: &str, name: &str, app: &str, location: &Path, incomplete: bool) {
    let j = serde_json::json!({
        "DisplayName": name, "AppName": app, "CatalogNamespace": "ns", "CatalogItemId": format!("cat{app}"),
        "InstallLocation": location.display().to_string(), "bIsIncompleteInstall": incomplete,
        "AppCategories": ["games", "applications"], "MainGameAppName": "", "InstallSize": 100
    });
    write(&dir.join("Manifests").join(file), j.to_string().as_bytes());
}

fn epic_catalog(dir: &Path, apps: &[(&str, &str)]) {
    let list: Vec<Value> = apps
        .iter()
        .map(|(title, app)| {
            serde_json::json!({
                "id": format!("cat{app}"), "namespace": "ns", "title": title,
                "categories": [{"path": "games"}, {"path": "applications"}],
                "releaseInfo": [{"appId": app, "platform": ["Windows"]}],
                "keyImages": [{"type": "DieselGameBoxTall", "url": format!("https://cdn1.epicgames.com/{app}.jpg")}],
                "mainGameItem": {"namespace": "", "id": ""}
            })
        })
        .collect();
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let data = serde_json::to_vec(&list).unwrap();
    let mut s = String::new();
    for ch in data.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= ch.len() { T[((n >> (18 - 6 * i)) & 63) as usize] as char } else { '=' });
        }
    }
    write(&dir.join("Catalog/catcache.bin"), s.as_bytes());
}

#[tokio::test]
async fn epic_installed_and_launcher_library_with_disconnect() {
    let f = fx();
    let fortnite = f.epic.join("Games/Fortnite");
    fs::create_dir_all(&fortnite).unwrap();
    epic_item(&f.epic, "a.item", "Fortnite", "Fortnite", &fortnite, false);
    epic_catalog(&f.epic, &[("Fortnite", "Fortnite"), ("Grand Theft Auto V", "gta5"), ("Control", "Calluna")]);
    f.e.scan().await;
    let g = games(&f.e).await;
    let epic: Vec<&Value> = g.iter().filter(|x| x["source"] == "EPIC").collect();
    assert_eq!(epic.len(), 3, "Fortnite instalado + 2 de la biblioteca, sin duplicar: {epic:?}");
    assert_eq!(by(&g, "Fortnite")["install_state"], "INSTALLED");
    assert_eq!(by(&g, "Control")["install_state"], "NOT_INSTALLED");
    assert_eq!(by(&g, "Control")["owned_via"], "LAUNCHER_CACHE");
    let acc = f.e.handle(Request::LibraryAccounts).await.unwrap();
    assert_eq!(acc["accounts"][1]["state"], "SYNCED");
    assert_eq!(acc["accounts"][1]["verified"], false, "caché del launcher, no confirmación de la cuenta");

    // El launcher instala Control: aparece su manifiesto incompleto → «Instalando» (detectado).
    let control_dir = f.epic.join("Games/Control");
    epic_item(&f.epic, "b.item", "Control", "Calluna", &control_dir, true);
    f.e.scan().await;
    assert_eq!(by(&games(&f.e).await, "Control")["install_state"], "INSTALLING");
    fs::create_dir_all(&control_dir).unwrap();
    epic_item(&f.epic, "b.item", "Control", "Calluna", &control_dir, false);
    f.e.scan().await;
    let g = games(&f.e).await;
    assert_eq!(by(&g, "Control")["install_state"], "INSTALLED");
    assert_eq!(g.iter().filter(|x| x["name"] == "Control").count(), 1);

    // Desinstalado en el launcher: vuelve a «no instalado» (sigue en la biblioteca).
    fs::remove_file(f.epic.join("Manifests/b.item")).unwrap();
    f.e.scan().await;
    assert_eq!(by(&games(&f.e).await, "Control")["install_state"], "NOT_INSTALLED");

    // Desconectar la biblioteca de Epic: quedan solo los instalados.
    f.e.handle(Request::EpicLibraryEnabled { enabled: false }).await.unwrap();
    let g = games(&f.e).await;
    let names: Vec<_> = g.iter().filter(|x| x["source"] == "EPIC").map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Fortnite"]);
    f.e.scan().await;
    assert_eq!(games(&f.e).await.iter().filter(|x| x["source"] == "EPIC").count(), 1, "desconectada, no vuelve al escanear");
    f.e.handle(Request::EpicLibraryEnabled { enabled: true }).await.unwrap();
    f.e.scan().await;
    assert_eq!(games(&f.e).await.iter().filter(|x| x["source"] == "EPIC").count(), 3);

    // Si la caché desaparece (sesión cerrada en el launcher), no se borra lo guardado.
    fs::remove_file(f.epic.join("Catalog/catcache.bin")).unwrap();
    f.e.scan().await;
    assert_eq!(games(&f.e).await.iter().filter(|x| x["source"] == "EPIC").count(), 3);
    let acc = f.e.handle(Request::LibraryAccounts).await.unwrap();
    assert_eq!(acc["accounts"][1]["state"], "DISCONNECTED");
}

#[tokio::test]
async fn steam_install_progress_is_detected_by_the_watcher() {
    let f = fx();
    f.http.push(Ok((200, OWNED)));
    f.e.handle(Request::SteamConnect { steam_id: SID.into(), api_key: Some(KEY.into()) }).await.unwrap();
    assert!(!f.e.library_watch_tick().await, "primera pasada: solo toma la huella");
    // Steam empieza a descargar Portal 2.
    write(
        &f.steam.join("steamapps/appmanifest_620.acf"),
        b"\"AppState\" { \"appid\" \"620\" \"name\" \"Portal 2\" \"StateFlags\" \"1026\" \"installdir\" \"Portal 2\" \"BytesToDownload\" \"1000\" \"BytesDownloaded\" \"250\" }",
    );
    assert!(f.e.library_watch_tick().await, "cambio detectado");
    let g = games(&f.e).await;
    let p2 = by(&g, "Portal 2");
    assert_eq!((p2["install_state"].as_str(), p2["progress"].as_u64()), (Some("INSTALLING"), Some(25)));
    assert_eq!(g.iter().filter(|x| x["name"] == "Portal 2").count(), 1);
    // Termina.
    fs::create_dir_all(f.steam.join("steamapps/common/Portal 2")).unwrap();
    write(
        &f.steam.join("steamapps/appmanifest_620.acf"),
        b"\"AppState\" { \"appid\" \"620\" \"name\" \"Portal 2\" \"StateFlags\" \"4\" \"installdir\" \"Portal 2\" \"SizeOnDisk\" \"999\" }",
    );
    assert!(f.e.library_watch_tick().await);
    let p2 = by(&games(&f.e).await, "Portal 2").clone();
    assert_eq!(
        (p2["install_state"].as_str(), p2["progress"].as_u64(), p2["owned_via"].as_str()),
        (Some("INSTALLED"), None, Some("ACCOUNT_API"))
    );
    // Desinstalado en Steam: vuelve a «no instalado», sigue siendo de la cuenta.
    fs::remove_file(f.steam.join("steamapps/appmanifest_620.acf")).unwrap();
    assert!(f.e.library_watch_tick().await);
    assert_eq!(by(&games(&f.e).await, "Portal 2")["install_state"], "NOT_INSTALLED");
    assert!(!f.e.library_watch_tick().await, "sin cambios no se escanea");
}

#[tokio::test]
async fn install_requires_the_client() {
    let t = tempfile::tempdir().unwrap();
    let dirs = DataDirs::at(t.path().join("data")).unwrap();
    let db = Database::open(&dirs.db_path()).unwrap();
    // Steam no está instalado en este «PC».
    let e = Engine::new(dirs, db, vec![Arc::new(SteamProvider::with_root(t.path().join("no-steam")))]);
    let id = e
        .with_db(|db| {
            db.library().upsert_owned(
                &nova_core::library::DetectedGame {
                    source: SourceKind::Steam,
                    source_id: "620".into(),
                    name: "Portal 2".into(),
                    install_path: None,
                    install_state: InstallState::NotInstalled,
                    launch: nova_core::library::LaunchSpec::Uri { uri: "steam://rungameid/620".into() },
                    needs_launcher: nova_core::library::LauncherRequirement::Required,
                    last_played_at: None,
                    size_on_disk: None,
                    artwork: vec![],
                    owned_via: nova_core::library::OwnershipSource::AccountApi,
                    progress: None,
                    meta: Default::default(),
                },
                1,
            )
        })
        .unwrap()
        .0;
    let err = e.handle(Request::GameInstall { id: id.0 }).await.unwrap_err();
    assert_eq!(err.code, "CLIENT_MISSING");
    assert!(err.message.contains("Steam no está instalado"));
}

const SIS: &str = "76561198000000042";

#[tokio::test]
async fn steam_families_installed_and_not_installed_loans() {
    let f = fx();
    // Instalado con la licencia de otra cuenta (manifiesto: LastOwner) y uno propio.
    write(
        &f.steam.join("steamapps/appmanifest_1245620.acf"),
        format!("\"AppState\" {{ \"appid\" \"1245620\" \"name\" \"ELDEN RING\" \"StateFlags\" \"4\" \"installdir\" \"ER\" \"LastOwner\" \"{SIS}\" }}").as_bytes(),
    );
    fs::create_dir_all(f.steam.join("steamapps/common/ER")).unwrap();
    write(
        &f.steam.join("steamapps/appmanifest_400.acf"),
        format!("\"AppState\" {{ \"appid\" \"400\" \"name\" \"Portal\" \"StateFlags\" \"4\" \"installdir\" \"Portal\" \"LastOwner\" \"{SID}\" }}").as_bytes(),
    );
    // Sin cuenta conectada: la cuenta del cliente de Steam (loginusers.vdf, MostRecent) basta para
    // distinguir lo tuyo de lo prestado.
    f.e.scan().await;
    let g = games(&f.e).await;
    assert_eq!(
        (by(&g, "ELDEN RING")["origin"].as_str(), by(&g, "ELDEN RING")["origin_owner"].as_str()),
        (Some("FAMILY_SHARED"), Some(SIS))
    );
    assert_eq!(by(&g, "Portal")["origin"], "OWNED");

    // Con la cuenta conectada: Steam no facilita la familia con la clave → se informa, nada se pierde.
    f.http.push(Ok((200, OWNED)));
    let st = f.e.handle(Request::SteamConnect { steam_id: SID.into(), api_key: Some(KEY.into()) }).await.unwrap();
    assert_eq!(st["family"]["state"], "UNSUPPORTED", "{st}");
    let g = games(&f.e).await;
    assert_eq!(g.len(), 4, "Portal, Portal 2, CS2 y el préstamo instalado: {g:?}");
    assert_eq!(by(&g, "ELDEN RING")["origin"], "FAMILY_SHARED");
    assert_eq!(by(&g, "Portal 2")["origin"], "OWNED");
    // Nunca se pidió nada con cookies ni tokens: solo la clave Web API del usuario.
    assert!(f
        .http
        .urls
        .lock()
        .unwrap()
        .iter()
        .filter(|u| u.contains("IFamilyGroupsService"))
        .all(|u| u.contains("key=") && !u.contains("access_token")));

    // Steam sí la facilita: préstamos no instalados, sin duplicar el instalado ni los tuyos.
    f.http.push(Ok((200, OWNED)));
    f.http.push_family(Ok((200, r#"{"response":{"family_groupid":"9001"}}"#)));
    let lib = format!(
        r#"{{"response":{{"apps":[
            {{"appid":1245620,"name":"ELDEN RING","owner_steamids":["{SIS}"],"exclude_reason":0,"app_type":1}},
            {{"appid":1086940,"name":"Baldur's Gate 3","owner_steamids":["{SIS}"],"exclude_reason":0,"app_type":1}},
            {{"appid":620,"name":"Portal 2","owner_steamids":["{SIS}","{SID}"],"exclude_reason":0,"app_type":1}}]}}}}"#
    );
    f.http.push_family(Ok((200, &lib)));
    let st = f.e.sync_steam_account(true).await;
    assert_eq!(st.family.as_ref().map(|x| (x.state, x.count)), Some((library::FamilyState::Synced, Some(2))));
    let g = games(&f.e).await;
    assert_eq!(g.len(), 5, "un AppID, una sola entrada: {g:?}");
    let bg3 = by(&g, "Baldur's Gate 3");
    assert_eq!(
        (bg3["origin"].as_str(), bg3["install_state"].as_str(), bg3["owned_via"].as_str()),
        (Some("FAMILY_SHARED"), Some("NOT_INSTALLED"), Some("FAMILY_API"))
    );
    assert_eq!(by(&g, "ELDEN RING")["install_state"], "INSTALLED", "el préstamo instalado sigue en Instalados");
    assert_eq!(by(&g, "Portal 2")["origin"], "OWNED", "lo tuyo nunca pasa a préstamo");
    // Se puede pedir su instalación (Steam decide si el préstamo está disponible).
    let bg3_id = bg3["id"].as_str().unwrap().to_string();
    assert!(f.e.handle(Request::GameInstall { id: bg3_id.clone() }).await.is_ok());

    // El préstamo termina: el no instalado pasa a «no disponible» (con su historial) y el
    // instalado queda marcado.
    f.http.push(Ok((200, OWNED)));
    f.http.push_family(Ok((200, r#"{"response":{"family_groupid":"9001"}}"#)));
    f.http.push_family(Ok((200, r#"{"response":{"apps":[],"owner_steamid":"9001"}}"#)));
    f.e.sync_steam_account(true).await;
    let g = games(&f.e).await;
    assert_eq!(g.len(), 5);
    let bg3 = by(&g, "Baldur's Gate 3");
    assert_eq!((bg3["install_state"].as_str(), bg3["origin"].as_str()), (Some("UNAVAILABLE"), Some("FAMILY_SHARED")));
    assert!(by(&g, "ELDEN RING")["loan_ended_at"].is_i64());

    // Error de red: se conserva todo.
    f.http.push(Ok((200, OWNED)));
    f.http.push_family(Err("sin conexión"));
    let st = f.e.sync_steam_account(true).await;
    assert_eq!(st.family.as_ref().map(|x| (x.state, x.count)), Some((library::FamilyState::Error, Some(0))));
    assert_eq!(games(&f.e).await.len(), 5);
}
