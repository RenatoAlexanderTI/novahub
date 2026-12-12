//! Proveedor Steam.
//!
//! Detección:
//! 1. Raíz de Steam: `NOVA_STEAM_PATH` → `HKCU\Software\Valve\Steam\SteamPath` →
//!    `HKLM\SOFTWARE\WOW6432Node\Valve\Steam\InstallPath` → ruta por defecto.
//! 2. Bibliotecas: `<raíz>/steamapps/libraryfolders.vdf`.
//! 3. Juegos: `<biblioteca>/steamapps/appmanifest_<appid>.acf`.
//! 4. Arte: caché local `<raíz>/appcache/librarycache` (formato plano antiguo y por carpetas).
//!
//! 5. Estados: `StateFlags` del manifiesto (instalado, instalándose, actualizándose, con progreso
//!    `BytesDownloaded`/`BytesToDownload`). Un appid registrado en `libraryfolders.vdf` sin
//!    manifiesto se informa como «desconocido» (no se inventa que esté instalado).
//! 6. Biblioteca de la cuenta: API oficial `IPlayerService/GetOwnedGames` (la consulta la hace el
//!    motor; aquí solo se interpreta la respuesta). Cuenta local: `config/loginusers.vdf`.
//!
//! Lanzamiento: `steam://rungameid/<appid>`. Instalación: `steam://install/<appid>` (abre el
//! diálogo oficial de Steam: unidad, descarga, verificación y dependencias las gestiona Steam).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use nova_core::library::{
    Artwork, ArtworkKind, ArtworkOrigin, DetectedGame, InstallState, LaunchSpec,
    LauncherRequirement, OwnershipSource, SourceKind,
};
use serde::Serialize;
use nova_detection::registry::{self, Hive};
use nova_detection::vdf;

use crate::{GameProvider, ProviderError, ProviderPresence, ScanOutput};

/// Bits de `StateFlags` (enum `EAppState` del cliente de Steam).
const STATE_UPDATE_REQUIRED: u64 = 2;
const STATE_FULLY_INSTALLED: u64 = 4;
const STATE_UPDATE_RUNNING: u64 = 256;
const STATE_UPDATE_PAUSED: u64 = 512;
const STATE_UPDATE_STARTED: u64 = 1024;
const STATE_DOWNLOADING: u64 = 1_048_576;
const STATE_STAGING: u64 = 2_097_152;
const STATE_COMMITTING: u64 = 4_194_304;
/// Cualquier bit de descarga/instalación en curso (o en pausa).
const STATE_IN_PROGRESS: u64 =
    STATE_UPDATE_RUNNING | STATE_UPDATE_PAUSED | STATE_UPDATE_STARTED | STATE_DOWNLOADING | STATE_STAGING | STATE_COMMITTING;

/// App IDs de herramientas que no son juegos.
const TOOL_APP_IDS: &[&str] = &[
    "228980",  // Steamworks Common Redistributables
    "1070560", // Steam Linux Runtime 1.0
    "1391110", // Steam Linux Runtime 2.0
    "1628350", // Steam Linux Runtime 3.0
    "1493710", // Proton Experimental
    "2180100", // Proton Hotfix
];

pub struct SteamProvider {
    root_override: Option<PathBuf>,
}

impl SteamProvider {
    pub fn new() -> Self {
        Self { root_override: std::env::var_os("NOVA_STEAM_PATH").map(PathBuf::from) }
    }

    /// Proveedor apuntando a una raíz concreta (tests y configuración manual).
    pub fn with_root(root: PathBuf) -> Self {
        Self { root_override: Some(root) }
    }

    pub fn root(&self) -> Option<PathBuf> {
        if let Some(r) = &self.root_override {
            return r.is_dir().then(|| r.clone());
        }
        let candidates = [
            registry::read_string(Hive::CurrentUser, r"Software\Valve\Steam", "SteamPath"),
            registry::read_string(
                Hive::LocalMachine,
                r"SOFTWARE\WOW6432Node\Valve\Steam",
                "InstallPath",
            ),
        ];
        candidates
            .into_iter()
            .flatten()
            .map(PathBuf::from)
            .chain(default_roots())
            .find(|p| p.join("steamapps").is_dir())
    }
}

impl Default for SteamProvider {
    fn default() -> Self {
        Self::new()
    }
}

fn default_roots() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        v.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
        v.push(PathBuf::from(r"C:\Program Files\Steam"));
    } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        v.push(home.join(".local/share/Steam"));
        v.push(home.join(".steam/steam"));
    }
    v
}

impl GameProvider for SteamProvider {
    fn source(&self) -> SourceKind {
        SourceKind::Steam
    }

    fn presence(&self) -> ProviderPresence {
        match self.root() {
            Some(r) => ProviderPresence::Detected { location: r.display().to_string() },
            None => ProviderPresence::NotDetected,
        }
    }

    fn scan(&self) -> Result<ScanOutput, ProviderError> {
        let Some(root) = self.root() else { return Ok(ScanOutput::default()) };
        scan_root(&root)
    }
}

/// Bibliotecas declaradas en `libraryfolders.vdf` (la raíz siempre se incluye).
pub fn library_folders(root: &Path) -> Result<Vec<PathBuf>, ProviderError> {
    let mut libs = vec![root.to_path_buf()];
    let file = root.join("steamapps").join("libraryfolders.vdf");
    let Ok(src) = fs::read_to_string(&file) else { return Ok(libs) };
    let doc = vdf::parse(&src).map_err(|e| ProviderError::Format {
        file: file.display().to_string(),
        detail: e.to_string(),
    })?;
    if let Some(lf) = doc.get("libraryfolders") {
        for (key, val) in lf.entries() {
            if !key.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            // Formato actual: objeto con "path". Formato antiguo: el valor es la ruta.
            let path = val.str_at(&["path"]).or_else(|| val.as_str());
            if let Some(p) = path {
                let p = PathBuf::from(p);
                if !libs.iter().any(|l| same_path(l, &p)) {
                    libs.push(p);
                }
            }
        }
    }
    Ok(libs)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(b)
}

/// Appids que `libraryfolders.vdf` registra en cada biblioteca.
fn registered_apps(root: &Path) -> Vec<(PathBuf, Vec<String>)> {
    let file = root.join("steamapps").join("libraryfolders.vdf");
    let Some(doc) = fs::read_to_string(&file).ok().and_then(|s| vdf::parse(&s).ok()) else { return Vec::new() };
    let Some(lf) = doc.get("libraryfolders") else { return Vec::new() };
    lf.entries()
        .iter()
        .filter_map(|(_, v)| {
            let path = v.str_at(&["path"])?;
            let apps = v.get("apps").map(|a| a.entries().iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default();
            Some((PathBuf::from(path), apps))
        })
        .collect()
}

pub fn scan_root(root: &Path) -> Result<ScanOutput, ProviderError> {
    let mut out = ScanOutput::default();
    let mut seen = HashSet::new();
    let cache = root.join("appcache").join("librarycache");
    for lib in library_folders(root)? {
        let steamapps = lib.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            out.warnings.push(format!("Biblioteca no accesible: {}", lib.display()));
            continue;
        };
        let mut manifests: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))
            })
            .collect();
        manifests.sort();
        for m in manifests {
            match parse_manifest(&m, &steamapps, &cache) {
                Ok(Some(g)) if seen.insert(g.source_id.clone()) => out.games.push(g),
                Ok(_) => {}
                Err(e) => out.warnings.push(e.to_string()),
            }
        }
    }
    // Registrado en una biblioteca pero sin manifiesto: Steam no dice qué pasa (traslado,
    // desinstalación a medias…). Se informa como desconocido, sin nombre inventado.
    for (lib, apps) in registered_apps(root) {
        for appid in apps {
            if seen.contains(&appid) || TOOL_APP_IDS.contains(&appid.as_str()) {
                continue;
            }
            seen.insert(appid.clone());
            let mut meta = BTreeMap::new();
            meta.insert("library".into(), lib.display().to_string());
            // Sin manifiesto no hay nombre: la base de datos conserva el que ya conocía.
            meta.insert("name_placeholder".into(), "1".into());
            meta.insert(
                "state_detail".into(),
                format!("Steam lo registra en la biblioteca {} pero falta su manifiesto (appmanifest_{appid}.acf). Ábrelo en Steam para que lo revise.", lib.display()),
            );
            out.warnings.push(format!("appid {appid}: registrado en {} sin manifiesto", lib.display()));
            out.games.push(DetectedGame {
                source: SourceKind::Steam,
                source_id: appid.clone(),
                name: format!("App de Steam {appid}"),
                install_path: None,
                install_state: InstallState::Unknown,
                launch: LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
                needs_launcher: LauncherRequirement::Required,
                last_played_at: None,
                size_on_disk: None,
                artwork: find_artwork(&cache, &appid),
                owned_via: OwnershipSource::LocalInstall,
                progress: None,
                meta,
            });
        }
    }
    out.games.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

fn parse_manifest(file: &Path, steamapps: &Path, cache: &Path) -> Result<Option<DetectedGame>, ProviderError> {
    let src = fs::read_to_string(file).map_err(|e| ProviderError::Io(format!("{}: {e}", file.display())))?;
    let doc = vdf::parse(&src).map_err(|e| ProviderError::Format {
        file: file.display().to_string(),
        detail: e.to_string(),
    })?;
    let st = doc.get("AppState").ok_or_else(|| ProviderError::Format {
        file: file.display().to_string(),
        detail: "falta AppState".into(),
    })?;
    let (Some(appid), Some(name)) = (st.str_at(&["appid"]), st.str_at(&["name"])) else {
        return Err(ProviderError::Format {
            file: file.display().to_string(),
            detail: "faltan appid o name".into(),
        });
    };
    if TOOL_APP_IDS.contains(&appid)
        || name.starts_with("Proton ")
        || name.starts_with("Steam Linux Runtime")
    {
        return Ok(None);
    }
    let flags: u64 = st.str_at(&["StateFlags"]).and_then(|v| v.parse().ok()).unwrap_or(0);
    let installdir = st.str_at(&["installdir"]).unwrap_or_default();
    let install_path = (!installdir.is_empty()).then(|| steamapps.join("common").join(installdir));
    let num = |k: &str| st.str_at(&[k]).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let (to_dl, done_dl) = (num("BytesToDownload"), num("BytesDownloaded"));
    let in_progress = flags & STATE_IN_PROGRESS != 0;
    let mut meta = BTreeMap::new();
    meta.insert("library".into(), steamapps.parent().unwrap_or(steamapps).display().to_string());
    meta.insert("state_flags".into(), flags.to_string());
    // Cuenta cuya licencia usó Steam para instalar el juego (SteamID64). Campo no documentado del
    // manifiesto, pero estable desde hace años: con Steam Families es el miembro que lo presta.
    // Solo se lee; NOVA no toca el manifiesto.
    if let Some(owner) = st.str_at(&["LastOwner"]).filter(|v| v.len() == 17 && v.bytes().all(|b| b.is_ascii_digit())) {
        meta.insert("last_owner".into(), owner.to_string());
    }
    let install_state = if flags & STATE_FULLY_INSTALLED == 0 {
        // Hay manifiesto pero no está completo: Steam lo está descargando, lo tiene en cola o en
        // pausa. Es una instalación (no «no instalado»).
        if flags & STATE_UPDATE_PAUSED != 0 {
            meta.insert("state_detail".into(), "Descarga en pausa en Steam.".into());
        }
        InstallState::Installing
    } else if !install_path.as_ref().is_some_and(|p| p.is_dir()) {
        InstallState::PathMissing
    } else if in_progress {
        InstallState::Updating
    } else {
        if flags & STATE_UPDATE_REQUIRED != 0 {
            meta.insert("state_detail".into(), "Steam tiene una actualización pendiente.".into());
        }
        InstallState::Installed
    };
    let progress = (matches!(install_state, InstallState::Installing | InstallState::Updating) && to_dl > 0)
        .then(|| ((done_dl.min(to_dl) * 100) / to_dl) as u8);
    let last_played = st
        .str_at(&["LastPlayed"])
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0);
    let size = st.str_at(&["SizeOnDisk"]).and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0);

    Ok(Some(DetectedGame {
        source: SourceKind::Steam,
        source_id: appid.to_string(),
        name: name.to_string(),
        install_path: install_path.map(|p| p.display().to_string()),
        install_state,
        launch: LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
        needs_launcher: LauncherRequirement::Required,
        last_played_at: last_played,
        size_on_disk: size,
        artwork: find_artwork(cache, appid),
        owned_via: OwnershipSource::LocalInstall,
        progress,
        meta,
    }))
}

/// URI oficial que abre el diálogo de instalación de Steam para un appid.
pub fn install_uri(appid: &str) -> Option<String> {
    appid.chars().all(|c| c.is_ascii_digit()).then(|| format!("steam://install/{appid}"))
}

// ------------------------------------------------------------------ cuenta y biblioteca

/// Cuenta de Steam que ha iniciado sesión en este PC (`config/loginusers.vdf`). No contiene
/// credenciales: solo el SteamID público y el nombre visible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalAccount {
    pub steam_id: String,
    pub persona_name: String,
    pub most_recent: bool,
}

pub fn local_accounts(root: &Path) -> Vec<LocalAccount> {
    let file = root.join("config").join("loginusers.vdf");
    let Some(doc) = fs::read_to_string(file).ok().and_then(|s| vdf::parse(&s).ok()) else { return Vec::new() };
    let Some(users) = doc.get("users") else { return Vec::new() };
    let mut v: Vec<LocalAccount> = users
        .entries()
        .iter()
        .filter(|(id, _)| is_steam_id(id))
        .map(|(id, u)| LocalAccount {
            steam_id: id.clone(),
            persona_name: u.str_at(&["PersonaName"]).unwrap_or_default().to_string(),
            most_recent: u.str_at(&["MostRecent"]) == Some("1"),
        })
        .collect();
    v.sort_by_key(|a| !a.most_recent);
    v
}

/// SteamID64 (17 dígitos, empieza por 7656119).
pub fn is_steam_id(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656119") && s.chars().all(|c| c.is_ascii_digit())
}

/// Por qué no se pudo leer la biblioteca de la cuenta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OwnedGamesError {
    /// Respuesta vacía: Steam no comparte los juegos de ese perfil (privacidad de «Detalles de
    /// juegos»), o el SteamID no es correcto.
    Private,
    /// La clave fue rechazada (HTTP 401/403).
    Unauthorized,
    /// Formato inesperado.
    Format { detail: String },
}

/// Interpreta la respuesta de `IPlayerService/GetOwnedGames/v1` (`include_appinfo=1`).
/// `cache`: caché local de arte de Steam (para la portada sin red).
pub fn parse_owned_games(body: &str, cache: Option<&Path>) -> Result<Vec<DetectedGame>, OwnedGamesError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| OwnedGamesError::Format { detail: e.to_string() })?;
    let resp = v.get("response").ok_or_else(|| OwnedGamesError::Format { detail: "falta «response»".into() })?;
    // Perfil privado: Steam responde `{"response":{}}` (sin `game_count`).
    let Some(games) = resp.get("games").and_then(|g| g.as_array()) else {
        return match resp.get("game_count").and_then(|c| c.as_u64()) {
            Some(0) => Ok(Vec::new()),
            _ => Err(OwnedGamesError::Private),
        };
    };
    let mut out = Vec::with_capacity(games.len());
    for g in games {
        let Some(appid) = g.get("appid").and_then(|a| a.as_u64()) else { continue };
        let appid = appid.to_string();
        if TOOL_APP_IDS.contains(&appid.as_str()) {
            continue;
        }
        let name = g.get("name").and_then(|n| n.as_str()).map(str::to_owned).unwrap_or_else(|| format!("App de Steam {appid}"));
        let last = g.get("rtime_last_played").and_then(|t| t.as_i64()).filter(|t| *t > 0);
        let mut meta = BTreeMap::new();
        if let Some(m) = g.get("playtime_forever").and_then(|m| m.as_u64()) {
            meta.insert("playtime_minutes".into(), m.to_string());
        }
        out.push(DetectedGame {
            source: SourceKind::Steam,
            source_id: appid.clone(),
            name,
            install_path: None,
            install_state: InstallState::NotInstalled,
            launch: LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
            needs_launcher: LauncherRequirement::Required,
            last_played_at: last,
            size_on_disk: None,
            artwork: cache.map(|c| find_artwork(c, &appid)).unwrap_or_default(),
            owned_via: OwnershipSource::AccountApi,
            progress: None,
            meta,
        });
    }
    Ok(out)
}

// ------------------------------------------------------------------ Steam Families

/// Resultado de preguntar a Steam por la familia de una cuenta.
///
/// `IFamilyGroupsService` **no está documentado por Valve** como API pública de la Web API
/// (aparece en listados de la comunidad, p. ej. steamapi.xpaw.me). NOVA solo lo consulta con la
/// clave Web API que el usuario ya guardó; nunca usa cookies ni tokens de sesión del navegador o
/// del cliente de Steam. Si Steam no lo acepta con esa clave, se informa y se sigue con lo demás.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FamilyGroup {
    /// Grupo familiar de la cuenta.
    Member { group_id: String },
    /// Steam confirma que la cuenta no pertenece a ninguna familia.
    NotMember,
    /// Respuesta sin datos de familia: con la clave Web API Steam no los facilita.
    NoData,
}

/// Interpreta `IFamilyGroupsService/GetFamilyGroupForUser/v1`.
pub fn parse_family_group(body: &str) -> Result<FamilyGroup, OwnedGamesError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| OwnedGamesError::Format { detail: e.to_string() })?;
    let resp = v.get("response").ok_or_else(|| OwnedGamesError::Format { detail: "falta «response»".into() })?;
    if resp.get("is_not_member_of_any_group").and_then(|b| b.as_bool()) == Some(true) {
        return Ok(FamilyGroup::NotMember);
    }
    // El identificador llega como texto (u64) o como número según la versión de la respuesta.
    let gid = match resp.get("family_groupid") {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    Ok(match gid.filter(|g| g != "0" && g.chars().all(|c| c.is_ascii_digit())) {
        Some(group_id) => FamilyGroup::Member { group_id },
        None => FamilyGroup::NoData,
    })
}

/// Un juego de la biblioteca compartida de la familia: el juego y el dueño de la licencia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyApp {
    pub game: DetectedGame,
    /// SteamID64 de un miembro que lo presta (el primero que informa Steam).
    pub owner: Option<String>,
}

/// Interpreta `IFamilyGroupsService/GetSharedLibraryApps/v1`. Descarta los juegos que la familia
/// no puede compartir (`exclude_reason` ≠ 0) y los que ya son de `user` (esos llegan por
/// `GetOwnedGames`: un AppID nunca aparece dos veces).
pub fn parse_shared_library(body: &str, user: &str, cache: Option<&Path>) -> Result<Vec<FamilyApp>, OwnedGamesError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| OwnedGamesError::Format { detail: e.to_string() })?;
    let resp = v.get("response").ok_or_else(|| OwnedGamesError::Format { detail: "falta «response»".into() })?;
    let Some(apps) = resp.get("apps").and_then(|a| a.as_array()) else {
        // Sin «apps»: o la familia no comparte nada, o Steam no lo facilita con esta clave.
        return if resp.as_object().is_some_and(|o| o.is_empty()) { Err(OwnedGamesError::Private) } else { Ok(Vec::new()) };
    };
    let mut out = Vec::with_capacity(apps.len());
    for a in apps {
        let Some(appid) = a.get("appid").and_then(|x| x.as_u64()) else { continue };
        let appid = appid.to_string();
        if TOOL_APP_IDS.contains(&appid.as_str()) || a.get("exclude_reason").and_then(|x| x.as_u64()).unwrap_or(0) != 0 {
            continue;
        }
        // Solo juegos (app_type 1); si Steam no informa el tipo, se acepta.
        if a.get("app_type").and_then(|x| x.as_u64()).is_some_and(|t| t != 1) {
            continue;
        }
        let owners: Vec<String> = a
            .get("owner_steamids")
            .and_then(|o| o.as_array())
            .map(|o| o.iter().filter_map(|x| x.as_str().map(str::to_owned).or_else(|| x.as_u64().map(|n| n.to_string()))).collect())
            .unwrap_or_default();
        if owners.iter().any(|o| o == user) {
            continue;
        }
        let name = a.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map(str::to_owned);
        let mut meta = BTreeMap::new();
        if name.is_none() {
            meta.insert("name_placeholder".into(), "1".into());
        }
        if !owners.is_empty() {
            meta.insert("family_owners".into(), owners.join(","));
        }
        out.push(FamilyApp {
            owner: owners.into_iter().find(|o| is_steam_id(o)),
            game: DetectedGame {
                source: SourceKind::Steam,
                source_id: appid.clone(),
                name: name.unwrap_or_else(|| format!("App de Steam {appid}")),
                install_path: None,
                install_state: InstallState::NotInstalled,
                launch: LaunchSpec::Uri { uri: format!("steam://rungameid/{appid}") },
                needs_launcher: LauncherRequirement::Required,
                last_played_at: a.get("rt_last_played").and_then(|t| t.as_i64()).filter(|t| *t > 0),
                size_on_disk: None,
                artwork: cache.map(|c| find_artwork(c, &appid)).unwrap_or_default(),
                owned_via: OwnershipSource::FamilyApi,
                progress: None,
                meta,
            },
        });
    }
    Ok(out)
}

/// URL pública de la portada vertical de un appid en la CDN de Steam (para descargarla y
/// guardarla en local cuando la caché del cliente no la tiene).
pub fn cover_cdn_url(appid: &str) -> String {
    format!("https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps/{appid}/library_600x900.jpg")
}

/// Nombres de archivo de la caché de Steam por tipo de arte.
fn artwork_stems(kind: ArtworkKind) -> &'static [&'static str] {
    match kind {
        // `library_capsule`: nombre de la portada vertical en la caché del cliente de Steam actual
        // (p. ej., Diablo IV: `<appid>/<hash>/library_capsule.jpg`).
        ArtworkKind::Cover => &["library_600x900_2x", "library_600x900", "library_capsule_2x", "library_capsule"],
        ArtworkKind::Hero => &["library_hero_2x", "library_hero"],
        ArtworkKind::Logo => &["logo_2x", "logo"],
        ArtworkKind::Header => &["library_header_2x", "header", "library_header"],
    }
}

/// Busca arte local de un appid. Soporta el formato plano (`<appid>_library_600x900.jpg`) y el
/// formato por carpetas (`<appid>/…/library_600x900.jpg`, con o sin sufijo de idioma).
pub fn find_artwork(cache: &Path, appid: &str) -> Vec<Artwork> {
    let mut files: Vec<PathBuf> = Vec::new();
    collect_images(&cache.join(appid), 0, &mut files);
    let mut out = Vec::new();
    for kind in ArtworkKind::ALL {
        let mut found: Option<PathBuf> = None;
        'stems: for stem in artwork_stems(kind) {
            for ext in ["jpg", "png"] {
                let flat = cache.join(format!("{appid}_{stem}.{ext}"));
                if flat.is_file() {
                    found = Some(flat);
                    break 'stems;
                }
            }
            // Exacto primero, después variantes localizadas (`library_600x900_spanish.jpg`).
            let exact = files.iter().find(|p| file_stem(p) == *stem);
            // Las variantes difuminadas (`library_hero_blur…`) no son el arte: se descartan.
            let localized = files.iter().find(|p| {
                let s = file_stem(p);
                s.starts_with(&format!("{stem}_")) && !s[stem.len() + 1..].contains("2x") && !s[stem.len() + 1..].starts_with("blur")
            });
            if let Some(p) = exact.or(localized) {
                found = Some(p.clone());
                break;
            }
        }
        if let Some(p) = found {
            out.push(Artwork { kind, path: p.display().to_string(), origin: ArtworkOrigin::LocalCache });
        }
    }
    out
}

fn file_stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_lowercase()
}

fn collect_images(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 2 {
                collect_images(&p, depth + 1, out);
            }
        } else if matches!(
            p.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref(),
            Some("jpg" | "png")
        ) {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn manifest(appid: &str, name: &str, flags: u32, dir: &str, last: i64) -> String {
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"{dir}\"\n\t\"LastPlayed\"\t\t\"{last}\"\n\t\"SizeOnDisk\"\t\t\"1234\"\n}}\n"
        )
    }

    /// Construye una instalación de Steam con dos bibliotecas.
    fn fixture() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Steam");
        let lib2 = t.path().join("SteamLibrary");
        write(
            &root.join("steamapps/libraryfolders.vdf"),
            &format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                root.display().to_string().replace('\\', "\\\\"),
                lib2.display().to_string().replace('\\', "\\\\"),
            ),
        );
        write(&root.join("steamapps/appmanifest_1091500.acf"), &manifest("1091500", "Cyberpunk 2077", 4, "Cyberpunk 2077", 1_700_000_000));
        fs::create_dir_all(root.join("steamapps/common/Cyberpunk 2077")).unwrap();
        write(&root.join("steamapps/appmanifest_228980.acf"), &manifest("228980", "Steamworks Common Redistributables", 4, "Steamworks Shared", 0));
        // Instalado según Steam, pero la carpeta no existe.
        write(&lib2.join("steamapps/appmanifest_620.acf"), &manifest("620", "Portal 2", 4, "Portal 2", 0));
        // Descarga incompleta.
        write(&lib2.join("steamapps/appmanifest_570.acf"), &manifest("570", "Dota 2", 1026, "dota 2 beta", 0));
        // Manifiesto roto: aviso, no error fatal.
        write(&lib2.join("steamapps/appmanifest_999.acf"), "\"AppState\" { \"appid\" ");
        // Arte: formato plano y por carpetas con idioma.
        write(&root.join("appcache/librarycache/1091500_library_600x900.jpg"), "x");
        write(&root.join("appcache/librarycache/620/abc123/library_600x900_spanish.jpg"), "x");
        write(&root.join("appcache/librarycache/620/library_hero.jpg"), "x");
        // Cliente de Steam actual (Diablo IV): portada vertical como `library_capsule`, en carpetas
        // con hash, y un hero difuminado localizado que no debe elegirse.
        write(&root.join("appcache/librarycache/2344520/94a971a5/library_capsule.jpg"), "x");
        write(&root.join("appcache/librarycache/2344520/1d9c881d/library_hero_blur_latam.jpg"), "x");
        write(&root.join("appcache/librarycache/2344520/2de33cf9/library_header.jpg"), "x");
        write(&root.join("appcache/librarycache/2344520/7d9bfcdb/logo.png"), "x");
        t
    }

    #[test]
    fn scans_all_libraries_and_classifies_install_state() {
        let t = fixture();
        let p = SteamProvider::with_root(t.path().join("Steam"));
        assert!(matches!(p.presence(), ProviderPresence::Detected { .. }));
        let out = p.scan().unwrap();
        let names: Vec<_> = out.games.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Cyberpunk 2077", "Dota 2", "Portal 2"]);

        let cp = &out.games[0];
        assert_eq!(cp.install_state, InstallState::Installed);
        assert_eq!(cp.last_played_at, Some(1_700_000_000));
        assert_eq!(cp.launch, LaunchSpec::Uri { uri: "steam://rungameid/1091500".into() });
        assert_eq!(cp.artwork[0].kind, ArtworkKind::Cover);

        assert_eq!(out.games[1].install_state, InstallState::Installing, "1026: descarga empezada");
        assert_eq!(out.games[2].install_state, InstallState::PathMissing);
        let kinds: Vec<_> = out.games[2].artwork.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [ArtworkKind::Cover, ArtworkKind::Hero]);
        let d4 = find_artwork(&t.path().join("Steam/appcache/librarycache"), "2344520");
        let kind_file = |k: ArtworkKind| d4.iter().find(|a| a.kind == k).map(|a| a.path.replace('\\', "/"));
        assert!(kind_file(ArtworkKind::Cover).is_some_and(|p| p.ends_with("library_capsule.jpg")), "portada vertical «library_capsule»: {d4:?}");
        assert!(kind_file(ArtworkKind::Header).is_some_and(|p| p.ends_with("library_header.jpg")));
        assert!(kind_file(ArtworkKind::Hero).is_none(), "el hero difuminado no es el arte: {d4:?}");

        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
    }

    #[test]
    fn install_update_and_progress_states() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_path_buf();
        let m = |appid: &str, name: &str, flags: u64, extra: &str| {
            format!("\"AppState\" {{ \"appid\" \"{appid}\" \"name\" \"{name}\" \"StateFlags\" \"{flags}\" \"installdir\" \"{name}\" {extra} }}")
        };
        write(&root.join("steamapps/appmanifest_1.acf"), &m("1", "Bajando", 1_048_578, "\"BytesToDownload\" \"200\" \"BytesDownloaded\" \"50\""));
        write(&root.join("steamapps/appmanifest_2.acf"), &m("2", "Actualizando", 4 | 1024 | 1_048_576, "\"BytesToDownload\" \"100\" \"BytesDownloaded\" \"100\""));
        write(&root.join("steamapps/appmanifest_3.acf"), &m("3", "Pendiente", 4 | 2, "\"LastOwner\" \"76561198000000042\""));
        write(&root.join("steamapps/appmanifest_4.acf"), &m("4", "Pausado", 2 | 512, ""));
        for d in ["Actualizando", "Pendiente"] {
            fs::create_dir_all(root.join("steamapps/common").join(d)).unwrap();
        }
        let out = scan_root(&root).unwrap();
        let by = |n: &str| out.games.iter().find(|g| g.name == n).unwrap().clone();
        assert_eq!((by("Bajando").install_state, by("Bajando").progress), (InstallState::Installing, Some(25)));
        assert_eq!((by("Actualizando").install_state, by("Actualizando").progress), (InstallState::Updating, Some(100)));
        assert_eq!(by("Pendiente").install_state, InstallState::Installed);
        assert!(by("Pendiente").meta["state_detail"].contains("actualización pendiente"));
        // Dueño de la licencia (Steam Families): solo si es un SteamID64 válido.
        assert_eq!(by("Pendiente").meta.get("last_owner").map(String::as_str), Some("76561198000000042"));
        assert!(!by("Bajando").meta.contains_key("last_owner"));
        assert_eq!(by("Pausado").install_state, InstallState::Installing);
        assert!(by("Pausado").meta["state_detail"].contains("pausa"));
    }

    #[test]
    fn registered_without_manifest_is_unknown_not_installed() {
        // Como Diablo IV en tu PC: B:\SteamLibrary lo registra, pero no hay manifiesto.
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Steam");
        let lib2 = t.path().join("SteamLibrary");
        write(
            &root.join("steamapps/libraryfolders.vdf"),
            &format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" \"apps\" {{ \"322170\" \"1\" \"228980\" \"1\" }} }} \"1\" {{ \"path\" \"{}\" \"apps\" {{ \"2344520\" \"173235670961\" }} }} }}",
                root.display().to_string().replace('\\', "\\\\"),
                lib2.display().to_string().replace('\\', "\\\\"),
            ),
        );
        write(&root.join("steamapps/appmanifest_322170.acf"), &manifest("322170", "Geometry Dash", 4, "Geometry Dash", 0));
        fs::create_dir_all(root.join("steamapps/common/Geometry Dash")).unwrap();
        fs::create_dir_all(lib2.join("steamapps")).unwrap();
        let out = scan_root(&root).unwrap();
        let d4 = out.games.iter().find(|g| g.source_id == "2344520").expect("se informa");
        assert_eq!(d4.install_state, InstallState::Unknown);
        assert!(d4.meta["state_detail"].contains("falta su manifiesto"));
        assert!(!out.games.iter().any(|g| g.source_id == "228980"), "herramientas fuera");
        assert_eq!(out.games.iter().filter(|g| g.source_id == "322170").count(), 1, "sin duplicados");
    }

    #[test]
    fn owned_games_parsing_and_privacy() {
        let body = r#"{"response":{"game_count":3,"games":[
            {"appid":730,"name":"Counter-Strike 2","playtime_forever":120,"rtime_last_played":1700000000},
            {"appid":228980,"name":"Steamworks Common Redistributables"},
            {"appid":620,"name":"Portal 2","playtime_forever":0,"rtime_last_played":0}]}}"#;
        let g = parse_owned_games(body, None).unwrap();
        assert_eq!(g.iter().map(|x| x.source_id.as_str()).collect::<Vec<_>>(), ["730", "620"]);
        assert_eq!(g[0].owned_via, OwnershipSource::AccountApi);
        assert_eq!(g[0].install_state, InstallState::NotInstalled);
        assert_eq!((g[0].last_played_at, g[1].last_played_at), (Some(1_700_000_000), None));
        assert_eq!(parse_owned_games(r#"{"response":{}}"#, None).unwrap_err(), OwnedGamesError::Private);
        assert_eq!(parse_owned_games(r#"{"response":{"game_count":0}}"#, None).unwrap(), vec![]);
        assert!(matches!(parse_owned_games("<html>", None).unwrap_err(), OwnedGamesError::Format { .. }));
    }

    #[test]
    fn local_accounts_and_install_uri() {
        let t = tempfile::tempdir().unwrap();
        write(
            &t.path().join("config/loginusers.vdf"),
            "\"users\" { \"76561198000000001\" { \"AccountName\" \"login\" \"PersonaName\" \"Rena\" \"MostRecent\" \"1\" } \"76561198000000002\" { \"PersonaName\" \"Otro\" \"MostRecent\" \"0\" } \"x\" { } }",
        );
        let a = local_accounts(t.path());
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].steam_id.as_str(), a[0].persona_name.as_str(), a[0].most_recent), ("76561198000000001", "Rena", true));
        assert_eq!(install_uri("1817190").as_deref(), Some("steam://install/1817190"));
        assert_eq!(install_uri("1;calc"), None);
        assert!(is_steam_id("76561198000000001") && !is_steam_id("123"));
    }

    #[test]
    fn missing_steam_is_not_an_error() {
        let p = SteamProvider::with_root(PathBuf::from("/no/existe/steam"));
        assert_eq!(p.presence(), ProviderPresence::NotDetected);
        assert!(p.scan().unwrap().games.is_empty());
    }

    #[test]
    fn old_libraryfolders_format() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_path_buf();
        write(&root.join("steamapps/libraryfolders.vdf"), "\"LibraryFolders\" { \"TimeNextStatsReport\" \"1\" \"1\" \"E:\\\\Games\\\\Steam\" }");
        let libs = library_folders(&root).unwrap();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[1], PathBuf::from(r"E:\Games\Steam"));
    }

    #[test]
    fn family_group_and_shared_library() {
        assert_eq!(parse_family_group(r#"{"response":{"family_groupid":"123456","is_not_member_of_any_group":false}}"#).unwrap(), FamilyGroup::Member { group_id: "123456".into() });
        assert_eq!(parse_family_group(r#"{"response":{"is_not_member_of_any_group":true}}"#).unwrap(), FamilyGroup::NotMember);
        assert_eq!(parse_family_group(r#"{"response":{}}"#).unwrap(), FamilyGroup::NoData);
        assert!(parse_family_group("<html>").is_err());

        let me = "76561198441672327";
        let sis = "76561198000000042";
        let body = format!(
            r#"{{"response":{{"apps":[
                {{"appid":1245620,"name":"ELDEN RING","owner_steamids":["{sis}"],"exclude_reason":0,"app_type":1,"rt_last_played":1700000000}},
                {{"appid":620,"name":"Portal 2","owner_steamids":["{sis}","{me}"],"exclude_reason":0,"app_type":1}},
                {{"appid":730,"name":"Counter-Strike 2","owner_steamids":["{sis}"],"exclude_reason":3,"app_type":1}},
                {{"appid":228980,"name":"Steamworks Common Redistributables","owner_steamids":["{sis}"],"exclude_reason":0}},
                {{"appid":999,"name":"Banda sonora","owner_steamids":["{sis}"],"exclude_reason":0,"app_type":4}},
                {{"appid":555,"owner_steamids":[{sis}],"exclude_reason":0}}
            ]}}}}"#
        );
        let apps = parse_shared_library(&body, me, None).unwrap();
        let ids: Vec<_> = apps.iter().map(|a| a.game.source_id.as_str()).collect();
        // Fuera: el que ya es tuyo (Portal 2), el excluido por Steam, la herramienta y lo que no es un juego.
        assert_eq!(ids, ["1245620", "555"]);
        assert_eq!(apps[0].owner.as_deref(), Some(sis));
        assert_eq!(apps[0].game.owned_via, OwnershipSource::FamilyApi);
        assert_eq!(apps[0].game.last_played_at, Some(1_700_000_000));
        assert!(apps[1].game.meta.contains_key("name_placeholder"));
        assert_eq!(parse_shared_library(r#"{"response":{}}"#, me, None), Err(OwnedGamesError::Private));
        assert_eq!(parse_shared_library(r#"{"response":{"apps":[],"owner_steamid":"1"}}"#, me, None).unwrap().len(), 0);
    }
}
