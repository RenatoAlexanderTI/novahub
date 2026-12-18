//! Proveedor Epic Games.
//!
//! Fuentes (todas locales, solo lectura, sin credenciales):
//! 1. Carpeta de datos del launcher: `NOVA_EPIC_DATA` →
//!    `HKLM\SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher\AppDataPath` →
//!    `%ProgramData%\Epic\EpicGamesLauncher\Data`.
//! 2. Instalados: `Manifests\*.item` (JSON: `DisplayName`, `AppName`, `CatalogNamespace`,
//!    `CatalogItemId`, `InstallLocation`, `LaunchExecutable`, `bIsIncompleteInstall`…). Cada
//!    juego puede estar en cualquier unidad: la ruta sale del manifiesto.
//! 3. Biblioteca de la cuenta: `Catalog\catcache.bin` (JSON en base64), la caché que guarda el
//!    Epic Games Launcher con los elementos de la biblioteca de la cuenta con la que inició sesión.
//!    Epic no ofrece una API pública oficial para listar la biblioteca de un usuario, así que estos
//!    juegos se marcan como `LauncherCache` («según el launcher de este PC»), no como propiedad
//!    confirmada por la cuenta.
//!
//! Lanzamiento e instalación por el protocolo oficial del launcher:
//! `com.epicgames.launcher://apps/<namespace>%3A<catalogItemId>%3A<appName>?action=launch`.
//! Con el juego sin instalar, el launcher abre su propio flujo (NOVA no descarga nada).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use nova_core::library::{DetectedGame, InstallState, LaunchSpec, LauncherRequirement, OwnershipSource, SourceKind};
use nova_detection::registry::{self, Hive};

use crate::{GameProvider, LibraryOutput, ProviderError, ProviderPresence, ScanOutput};

pub struct EpicProvider {
    data_override: Option<PathBuf>,
}

impl EpicProvider {
    pub fn new() -> Self {
        Self { data_override: std::env::var_os("NOVA_EPIC_DATA").map(PathBuf::from) }
    }

    /// Proveedor apuntando a una carpeta `Data` concreta (tests).
    pub fn with_data(dir: PathBuf) -> Self {
        Self { data_override: Some(dir) }
    }

    /// Carpeta `Data` del Epic Games Launcher.
    pub fn data_dir(&self) -> Option<PathBuf> {
        if let Some(d) = &self.data_override {
            return d.is_dir().then(|| d.clone());
        }
        let from_registry = registry::read_string(Hive::LocalMachine, r"SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher", "AppDataPath")
            .map(PathBuf::from);
        let program_data = std::env::var_os("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data");
        from_registry.into_iter().chain(cfg!(windows).then_some(program_data)).find(|p| p.is_dir())
    }

    /// ¿Está registrado el protocolo del launcher (necesario para jugar e instalar)?
    pub fn launcher_protocol_registered() -> bool {
        [Hive::CurrentUser, Hive::LocalMachine]
            .into_iter()
            .any(|h| registry::read_string(h, r"SOFTWARE\Classes\com.epicgames.launcher", "URL Protocol").is_some())
    }
}

impl Default for EpicProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GameProvider for EpicProvider {
    fn source(&self) -> SourceKind {
        SourceKind::Epic
    }

    fn presence(&self) -> ProviderPresence {
        match self.data_dir() {
            Some(d) => ProviderPresence::Detected { location: d.display().to_string() },
            None => ProviderPresence::NotDetected,
        }
    }

    fn scan(&self) -> Result<ScanOutput, ProviderError> {
        let Some(data) = self.data_dir() else { return Ok(ScanOutput::default()) };
        Ok(scan_data(&data))
    }
}

/// URI del launcher para un juego (jugar o, si no está instalado, abrir su instalación).
pub fn app_uri(namespace: &str, catalog_item: &str, app_name: &str, action: &str) -> Option<String> {
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    (ok(namespace) && ok(catalog_item) && ok(app_name) && matches!(action, "launch" | "install"))
        .then(|| format!("com.epicgames.launcher://apps/{namespace}%3A{catalog_item}%3A{app_name}?action={action}&silent=true"))
}

/// Escanea la carpeta `Data` del launcher.
pub fn scan_data(data: &Path) -> ScanOutput {
    let mut out = ScanOutput::default();
    let catalog = read_catalog(&data.join("Catalog").join("catcache.bin"));
    let catalog_items: Vec<CatalogGame> = match &catalog {
        Ok(items) => items.clone(),
        Err(e) => {
            if !matches!(e, CatalogError::Missing) {
                out.warnings.push(format!("Caché del catálogo de Epic: {e}"));
            }
            Vec::new()
        }
    };

    // Instalados.
    let mut installed: HashSet<String> = HashSet::new();
    let manifests = data.join("Manifests");
    if let Ok(rd) = fs::read_dir(&manifests) {
        let mut files: Vec<PathBuf> =
            rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("item"))).collect();
        files.sort();
        for f in files {
            match parse_item(&f, &catalog_items) {
                Ok(Some(g)) if installed.insert(g.source_id.clone()) => out.games.push(g),
                Ok(_) => {}
                Err(e) => out.warnings.push(e),
            }
        }
    }

    // Biblioteca (caché del launcher).
    if catalog.is_ok() {
        let mut games = Vec::new();
        let mut seen = HashSet::new();
        for c in catalog_items {
            if installed.contains(&c.app_name) || !seen.insert(c.app_name.clone()) {
                continue;
            }
            games.push(c.to_detected(InstallState::NotInstalled, OwnershipSource::LauncherCache));
        }
        games.sort_by_key(|g| g.name.to_lowercase());
        out.library = Some(LibraryOutput { games, origin: "Caché del Epic Games Launcher de este PC".into() });
    }
    out.games.sort_by_key(|a| a.name.to_lowercase());
    out
}

fn parse_item(file: &Path, catalog: &[CatalogGame]) -> Result<Option<DetectedGame>, String> {
    let raw = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_start_matches('\u{feff}');
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{}: JSON no válido ({e})", file.display()))?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let (name, app, ns, cat) = (s("DisplayName"), s("AppName"), s("CatalogNamespace"), s("CatalogItemId"));
    if app.is_empty() || name.is_empty() {
        return Err(format!("{}: faltan AppName o DisplayName", file.display()));
    }
    // Contenido adicional (DLC) instalado dentro de otro juego: no es un juego aparte.
    let main = s("MainGameAppName");
    if !main.is_empty() && !main.eq_ignore_ascii_case(&app) {
        return Ok(None);
    }
    let cats: Vec<String> = v
        .get("AppCategories")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_lowercase)).collect())
        .unwrap_or_default();
    if !cats.is_empty() && !cats.iter().any(|c| c == "games") {
        return Ok(None); // herramientas (Unreal Engine, Twinmotion…)
    }
    let location = s("InstallLocation");
    let incomplete = v.get("bIsIncompleteInstall").and_then(|b| b.as_bool()).unwrap_or(false);
    let state = if incomplete {
        InstallState::Installing
    } else if location.is_empty() || !Path::new(&location).is_dir() {
        InstallState::PathMissing
    } else {
        InstallState::Installed
    };
    let mut meta = BTreeMap::new();
    meta.insert("namespace".into(), ns.clone());
    meta.insert("catalog_item_id".into(), cat.clone());
    meta.insert("app_name".into(), app.clone());
    let exe = s("LaunchExecutable");
    if !exe.is_empty() {
        meta.insert("launch_executable".into(), exe);
    }
    if incomplete {
        meta.insert("state_detail".into(), "El Epic Games Launcher no ha terminado de instalarlo.".into());
    }
    let from_catalog = catalog.iter().find(|c| c.app_name == app);
    if let Some(c) = from_catalog {
        c.add_images(&mut meta);
    }
    let launch = app_uri(&ns, &cat, &app, "launch").ok_or_else(|| format!("{}: identificadores no válidos", file.display()))?;
    Ok(Some(DetectedGame {
        source: SourceKind::Epic,
        source_id: app,
        name: clean_title(&name),
        install_path: (!location.is_empty()).then_some(location),
        install_state: state,
        launch: LaunchSpec::Uri { uri: launch },
        needs_launcher: LauncherRequirement::Required,
        last_played_at: None,
        size_on_disk: v.get("InstallSize").and_then(|x| x.as_u64()).filter(|x| *x > 0),
        artwork: Vec::new(),
        owned_via: OwnershipSource::LocalInstall,
        progress: None,
        meta,
    }))
}

/// Un juego de la caché del catálogo.
#[derive(Debug, Clone)]
pub struct CatalogGame {
    pub title: String,
    pub namespace: String,
    pub catalog_item_id: String,
    pub app_name: String,
    pub images: Vec<(String, String)>,
    pub developer: Option<String>,
    pub third_party: Option<String>,
}

impl CatalogGame {
    fn add_images(&self, meta: &mut BTreeMap<String, String>) {
        for (ty, url) in &self.images {
            let key = match ty.as_str() {
                "DieselGameBoxTall" => "cover_url",
                "DieselGameBox" => "hero_url",
                "DieselGameBoxLogo" => "logo_url",
                _ => continue,
            };
            meta.entry(key.into()).or_insert_with(|| url.clone());
        }
    }

    fn to_detected(&self, state: InstallState, via: OwnershipSource) -> DetectedGame {
        let mut meta = BTreeMap::new();
        meta.insert("namespace".into(), self.namespace.clone());
        meta.insert("catalog_item_id".into(), self.catalog_item_id.clone());
        meta.insert("app_name".into(), self.app_name.clone());
        if let Some(d) = &self.developer {
            meta.insert("developer".into(), d.clone());
        }
        if let Some(t) = &self.third_party {
            meta.insert("third_party_launcher".into(), t.clone());
        }
        self.add_images(&mut meta);
        DetectedGame {
            source: SourceKind::Epic,
            source_id: self.app_name.clone(),
            name: clean_title(&self.title),
            install_path: None,
            install_state: state,
            launch: LaunchSpec::Uri { uri: app_uri(&self.namespace, &self.catalog_item_id, &self.app_name, "launch").unwrap_or_default() },
            needs_launcher: LauncherRequirement::Required,
            last_played_at: None,
            size_on_disk: None,
            artwork: Vec::new(),
            owned_via: via,
            progress: None,
            meta,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    Missing,
    Format(String),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("no existe (el launcher nunca inició sesión en este PC)"),
            Self::Format(e) => write!(f, "formato no reconocido ({e})"),
        }
    }
}

/// Lee `catcache.bin` y devuelve los **juegos para Windows** (sin motores, herramientas ni
/// elementos de prueba), sin duplicados por `appName`.
pub fn read_catalog(file: &Path) -> Result<Vec<CatalogGame>, CatalogError> {
    let raw = fs::read(file).map_err(|_| CatalogError::Missing)?;
    let decoded = base64_decode(&raw).ok_or_else(|| CatalogError::Format("base64".into()))?;
    let v: serde_json::Value = serde_json::from_slice(&decoded).map_err(|e| CatalogError::Format(e.to_string()))?;
    let items = v.as_array().ok_or_else(|| CatalogError::Format("se esperaba una lista".into()))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for it in items {
        let cats: HashSet<String> = it
            .get("categories")
            .and_then(|c| c.as_array())
            .map(|a| a.iter().filter_map(|c| c.get("path").and_then(|p| p.as_str()).map(str::to_owned)).collect())
            .unwrap_or_default();
        if !(cats.contains("games") && cats.contains("applications"))
            || cats.contains("testing")
            || cats.contains("hidden")
            || cats.contains("addons")
        {
            continue;
        }
        // Contenido adicional de otro juego (si la caché lo indica: `mainGameItem` con un id; la
        // caché real trae `{"namespace":"","id":""}` en los juegos base).
        if it.get("mainGameItem").and_then(|m| m.get("id")).and_then(|i| i.as_str()).is_some_and(|i| !i.is_empty()) {
            continue;
        }
        let Some(app_name) = it
            .get("releaseInfo")
            .and_then(|r| r.as_array())
            .and_then(|rs| {
                rs.iter()
                    .find(|r| r.get("platform").and_then(|p| p.as_array()).is_some_and(|p| p.iter().any(|x| x.as_str() == Some("Windows"))))
            })
            .and_then(|r| r.get("appId"))
            .and_then(|a| a.as_str())
        else {
            continue; // sin versión para Windows (p. ej. móvil)
        };
        if !seen.insert(app_name.to_string()) {
            continue;
        }
        let s = |k: &str| it.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let images = it
            .get("keyImages")
            .and_then(|k| k.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|i| Some((i.get("type")?.as_str()?.to_string(), i.get("url")?.as_str()?.to_string())))
                    .filter(|(_, u)| u.starts_with("https://"))
                    .collect()
            })
            .unwrap_or_default();
        let attr = |k: &str| {
            it.get("customAttributes").and_then(|c| c.get(k)).and_then(|x| x.get("value")).and_then(|x| x.as_str()).map(str::to_owned)
        };
        out.push(CatalogGame {
            title: s("title"),
            namespace: s("namespace"),
            catalog_item_id: s("id"),
            app_name: app_name.to_string(),
            images,
            developer: Some(s("developer")).filter(|d| !d.is_empty()),
            third_party: attr("ThirdPartyManagedApp"),
        });
    }
    Ok(out)
}

/// El launcher guarda algunos títulos con «®»/«™» convertidos en «?» (`Rocket League?`,
/// `LEGO? Batman?`). Se quitan esos «?» sueltos tras una palabra; el resto no se toca.
pub fn clean_title(t: &str) -> String {
    let chars: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == '?' {
            let prev_word = i > 0 && chars[i - 1].is_alphanumeric();
            let next_gap = chars.get(i + 1).is_none_or(|n| n.is_whitespace() || matches!(n, ':' | ','));
            if prev_word && next_gap {
                continue;
            }
        }
        out.push(*c);
    }
    out.trim().to_string()
}

/// Decodificador base64 estándar (con o sin relleno; ignora espacios y saltos de línea).
pub fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        })
    };
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in input {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(data: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for ch in data.chunks(3) {
            let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= ch.len() {
                    s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    #[test]
    fn base64_roundtrip() {
        for s in ["", "a", "ab", "abc", "Rocket League®", "{\"x\":[1,2,3]}"] {
            assert_eq!(base64_decode(b64(s.as_bytes()).as_bytes()).unwrap(), s.as_bytes());
        }
        assert!(base64_decode(b"@@@").is_none());
    }

    #[test]
    fn titles_and_uris() {
        assert_eq!(clean_title("Rocket League?"), "Rocket League");
        assert_eq!(clean_title("LEGO? Batman? 2 DC Super Heroes"), "LEGO Batman 2 DC Super Heroes");
        assert_eq!(clean_title("Knockout City? Cross-Play Beta"), "Knockout City Cross-Play Beta");
        assert_eq!(clean_title("Who? Me?Yes"), "Who Me?Yes");
        assert_eq!(
            app_uri("fn", "4fe75bbc5a674f4f9b356b5c90567da5", "Fortnite", "launch").unwrap(),
            "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true"
        );
        assert_eq!(app_uri("fn", "x", "a&b=c", "launch"), None, "sin inyección en el URI");
        assert_eq!(app_uri("fn", "x", "Fortnite", "delete"), None);
    }

    /// Datos reales de tu PC (2026-12-05): 2 manifiestos instalados y la caché del catálogo
    /// (recortada a unos elementos, con su estructura original).
    fn fixture() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("Data");
        fs::create_dir_all(data.join("Manifests")).unwrap();
        fs::create_dir_all(data.join("Catalog")).unwrap();
        let fortnite_dir = t.path().join("Epic Games/Fortnite");
        fs::create_dir_all(&fortnite_dir).unwrap();
        let item = |name: &str, app: &str, ns: &str, cat: &str, loc: &Path, incomplete: bool, cats: &str, main: &str| {
            format!(
                "\u{feff}{{\"FormatVersion\":0,\"bIsIncompleteInstall\":{incomplete},\"LaunchExecutable\":\"Bin/Game.exe\",\"InstallLocation\":{loc},\"DisplayName\":\"{name}\",\"AppName\":\"{app}\",\"CatalogNamespace\":\"{ns}\",\"CatalogItemId\":\"{cat}\",\"AppCategories\":[{cats}],\"MainGameAppName\":\"{main}\",\"InstallSize\":33317993741}}",
                loc = serde_json::to_string(&loc.display().to_string()).unwrap()
            )
        };
        fs::write(
            data.join("Manifests/A.item"),
            item("Fortnite", "Fortnite", "fn", "4fe75bbc5a674f4f9b356b5c90567da5", &fortnite_dir, false, "\"games\",\"applications\"", ""),
        )
        .unwrap();
        fs::write(
            data.join("Manifests/B.item"),
            item(
                "Rocket League®",
                "Sugar",
                "9773aa1aa54f4f7b80e44bef04986cea",
                "530145df28a24424923f5828cc9031a1",
                &t.path().join("no/existe"),
                false,
                "\"public\",\"games\",\"applications\"",
                "",
            ),
        )
        .unwrap();
        fs::write(
            data.join("Manifests/C.item"),
            item("Mapa DLC", "SugarDLC", "9773aa1aa54f4f7b80e44bef04986cea", "dlc1", &fortnite_dir, false, "\"games\"", "Sugar"),
        )
        .unwrap();
        fs::write(data.join("Manifests/D.item"), item("Unreal Engine", "UE_5.4", "ue", "ueid", &fortnite_dir, false, "\"engines\"", ""))
            .unwrap();
        fs::write(
            data.join("Manifests/E.item"),
            item(
                "Sifu",
                "d36336f190094951873ed6138ac208d8",
                "b7b42e2078524ab386a8b2a9856ef557",
                "sifu1",
                &t.path().join("Sifu"),
                true,
                "\"games\",\"applications\"",
                "",
            ),
        )
        .unwrap();
        fs::write(data.join("Manifests/F.item"), "{ roto").unwrap();
        let cat = |id: &str, ns: &str, title: &str, cats: &[&str], app: &str, platforms: &[&str]| {
            serde_json::json!({
                "id": id, "namespace": ns, "title": title, "developer": "Dev",
                "categories": cats.iter().map(|c| serde_json::json!({"path": c})).collect::<Vec<_>>(),
                "releaseInfo": [{"appId": app, "platform": platforms}],
                "keyImages": [
                    {"type": "DieselGameBoxTall", "url": format!("https://cdn1.epicgames.com/{id}/tall.jpg")},
                    {"type": "DieselGameBox", "url": format!("https://cdn1.epicgames.com/{id}/wide.jpg")}
                ],
                "customAttributes": {}, "mainGameItem": {"namespace": "", "id": ""}
            })
        };
        let list = serde_json::json!([
            cat("4fe75bbc5a674f4f9b356b5c90567da5", "fn", "Fortnite", &["games", "applications"], "Fortnite", &["Windows"]),
            cat(
                "530145df28a24424923f5828cc9031a1",
                "9773aa1aa54f4f7b80e44bef04986cea",
                "Rocket League?",
                &["public", "games", "applications"],
                "Sugar",
                &["Windows"]
            ),
            cat(
                "0584",
                "0584d2013f0149a791e7b9bad0eec102",
                "Grand Theft Auto V",
                &["public", "games", "applications"],
                "9d2d0eb64d5c44529cece33fe2a46482",
                &["Windows"]
            ),
            cat("civ6", "civ", "Sid Meier's Civilization VI", &["public", "games", "applications"], "Kinglet", &["Windows", "Mac"]),
            cat("civ6b", "civ", "Sid Meier's Civilization VI", &["public", "games", "applications"], "Kinglet", &["Windows"]),
            cat("side", "ss", "Rocket League Sideswipe", &["games", "applications"], "SideswipeMobile", &["Android", "iOS"]),
            cat("twin", "poodle", "Twinmotion 2026.3 Preview", &["software", "applications"], "Twin", &["Windows"]),
            cat("beta", "mb", "Mortal Shell Tech Beta", &["games", "applications", "testing"], "MSBeta", &["Windows"]),
            cat("ue5", "ue", "Unreal Engine", &["engines", "engines/ue5"], "UE_5", &["Windows"]),
        ]);
        // DLC (la caché indica su juego base en `mainGameItem`).
        let mut dlc = cat("dlc", "civ", "Civ VI DLC", &["games", "applications"], "CivDLC", &["Windows"]);
        dlc["mainGameItem"] = serde_json::json!({"namespace": "civ", "id": "civ6"});
        let mut list = list;
        list.as_array_mut().unwrap().push(dlc);
        fs::write(data.join("Catalog/catcache.bin"), b64(list.to_string().as_bytes())).unwrap();
        t
    }

    #[test]
    fn installed_games_from_manifests() {
        let t = fixture();
        let p = EpicProvider::with_data(t.path().join("Data"));
        assert!(matches!(p.presence(), ProviderPresence::Detected { .. }));
        let out = p.scan().unwrap();
        let ids: Vec<_> = out.games.iter().map(|g| (g.name.as_str(), g.install_state)).collect();
        assert_eq!(
            ids,
            [("Fortnite", InstallState::Installed), ("Rocket League®", InstallState::PathMissing), ("Sifu", InstallState::Installing)],
            "sin DLC ni motores"
        );
        let f = &out.games[0];
        assert_eq!(f.source_id, "Fortnite");
        assert_eq!(
            f.launch,
            LaunchSpec::Uri {
                uri: "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true".into()
            }
        );
        assert_eq!(f.meta["cover_url"], "https://cdn1.epicgames.com/4fe75bbc5a674f4f9b356b5c90567da5/tall.jpg");
        assert_eq!(f.owned_via, OwnershipSource::LocalInstall);
        assert_eq!(out.warnings.len(), 1, "manifiesto roto: aviso, no error: {:?}", out.warnings);
    }

    #[test]
    fn library_from_launcher_cache_without_duplicates() {
        let t = fixture();
        let out = EpicProvider::with_data(t.path().join("Data")).scan().unwrap();
        let lib = out.library.expect("caché disponible");
        let names: Vec<_> = lib.games.iter().map(|g| g.name.as_str()).collect();
        // Fortnite y Rocket League ya están instalados: no se repiten. Sin móvil, sin motores,
        // sin software, sin betas de prueba, Civilization una sola vez.
        assert_eq!(names, ["Grand Theft Auto V", "Sid Meier's Civilization VI"]);
        assert!(lib.games.iter().all(|g| g.owned_via == OwnershipSource::LauncherCache && g.install_state == InstallState::NotInstalled));
        assert_eq!(lib.games[1].meta["app_name"], "Kinglet");
    }

    #[test]
    fn missing_launcher_or_cache() {
        let p = EpicProvider::with_data(PathBuf::from("/no/existe"));
        assert_eq!(p.presence(), ProviderPresence::NotDetected);
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("Manifests")).unwrap();
        let out = scan_data(t.path());
        assert!(out.library.is_none(), "sin caché no hay biblioteca (no se inventa ni se vacía lo guardado)");
        assert!(out.warnings.is_empty());
        fs::create_dir_all(t.path().join("Catalog")).unwrap();
        fs::write(t.path().join("Catalog/catcache.bin"), "no es base64 !!").unwrap();
        let out = scan_data(t.path());
        assert!(out.library.is_none() && out.warnings.len() == 1);
    }
}
