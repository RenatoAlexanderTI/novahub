//! Biblioteca universal: juegos de las cuentas (instalados o no), sincronización, instalación
//! delegada al cliente oficial y arte de los juegos no instalados.
//!
//! - **Steam**: API oficial `IPlayerService/GetOwnedGames` con el SteamID y una clave Web API del
//!   usuario. La clave vive en el almacén seguro del sistema ([`crate::secrets`]); nunca se
//!   devuelve a la interfaz ni aparece en el registro (los errores de red se registran sin URL).
//!   La API respeta la privacidad del perfil: si «Detalles de juegos» no es público, responde
//!   vacío y NOVA lo informa como `PRIVATE`.
//! - **Epic**: caché local del Epic Games Launcher (la lee el proveedor en cada escaneo). Epic no
//!   publica una API oficial para listar la biblioteca de un usuario.
//! - **Steam Families**: un juego instalado es un préstamo si su manifiesto (`LastOwner`, campo no
//!   documentado pero el que usa el cliente) indica otra cuenta. Los préstamos no instalados solo
//!   los da `IFamilyGroupsService` (tampoco documentado como API pública): NOVA lo intenta con la
//!   misma clave Web API y, si Steam no lo acepta, lo informa. Nunca usa cookies ni tokens de
//!   sesión.
//! - Una sincronización que falla **nunca** borra lo guardado: solo una sincronización correcta
//!   marca como «no disponible» lo que ya no aparece.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nova_core::library::{ArtworkKind, GameId, InstallState, OwnershipSource, SourceKind};
use nova_core::Timestamp;
use nova_ipc::{ApiError, Event};
use nova_providers::steam::{self, FamilyGroup, OwnedGamesError};
use nova_providers::{LibraryOutput, ProviderPresence};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::secrets::{self, SecretStore};
use crate::{now, to_json, ApiResult, Engine};

pub(crate) const STEAM_KEY_SECRET: &str = "steam-web-api-key";
const STEAM_ID_SETTING: &str = "library.steam.steam_id";
const EPIC_ENABLED_SETTING: &str = "library.epic.launcher_cache";
/// La biblioteca de la cuenta de Steam se vuelve a pedir como mucho cada 6 h (salvo «Actualizar»).
const STEAM_TTL_SECS: i64 = 6 * 3600;
/// Si Steam no facilita la familia con la clave Web API, no se vuelve a preguntar en un día
/// (salvo «Actualizar biblioteca»).
const FAMILY_RETRY_SECS: i64 = 24 * 3600;
/// Una petición de instalación se considera pendiente 30 min (después se olvida sin más).
const PENDING_INSTALL_SECS: i64 = 30 * 60;
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
const MAX_API_BYTES: usize = 32 * 1024 * 1024;
const ART_HOSTS: &[&str] = &["steamstatic.com", "steampowered.com", "epicgames.com", "unrealengine.com"];

fn status_key(source: SourceKind) -> String {
    format!("library.status.{}", source.key())
}

/// Estado de la biblioteca de una cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountState {
    /// Aún no conectada (faltan datos para consultarla).
    NotConfigured,
    Syncing,
    Synced,
    /// Desconectada por el usuario o sin sesión en el launcher.
    Disconnected,
    /// La clave o la sesión fueron rechazadas.
    AuthError,
    /// El proveedor no comparte la biblioteca (privacidad del perfil).
    Private,
    /// Solo una parte de los datos está disponible.
    Partial,
    /// Error temporal (red, formato…): se conserva lo guardado y se reintenta.
    Error,
    /// El cliente del proveedor no está instalado en este PC.
    ClientMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountStatus {
    pub source: SourceKind,
    pub state: AccountState,
    /// Explicación para el usuario.
    pub detail: String,
    /// Juegos de la cuenta en la última sincronización correcta.
    pub count: Option<usize>,
    pub synced_at: Option<Timestamp>,
    /// De dónde sale la biblioteca.
    pub origin: String,
    /// Cuenta (SteamID / nombre visible), si se conoce.
    pub account: Option<String>,
    /// Pista de la clave guardada (`••••ABCD`), nunca la clave.
    pub key_hint: Option<String>,
    /// ¿La biblioteca confirma propiedad con la cuenta (API) o es una caché local?
    pub verified: bool,
    /// Steam Families (solo Steam).
    #[serde(default)]
    pub family: Option<FamilyStatus>,
}

/// Estado de la biblioteca compartida de Steam Families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FamilyState {
    /// Préstamos leídos de Steam.
    Synced,
    /// Steam confirma que la cuenta no está en ninguna familia.
    NotMember,
    /// Steam no facilita la biblioteca familiar con la clave Web API (sin credenciales de sesión).
    Unsupported,
    /// Error temporal; se conserva lo guardado.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyStatus {
    pub state: FamilyState,
    pub detail: String,
    /// Préstamos no propios en la última lectura correcta.
    pub count: Option<usize>,
    pub checked_at: Timestamp,
}

impl AccountStatus {
    fn new(source: SourceKind, state: AccountState, detail: impl Into<String>) -> Self {
        let (origin, verified) = match source {
            SourceKind::Steam => ("API oficial de Steam (GetOwnedGames)", true),
            SourceKind::Epic => ("Caché del Epic Games Launcher de este PC", false),
            _ => ("", false),
        };
        Self {
            source,
            state,
            detail: detail.into(),
            count: None,
            synced_at: None,
            origin: origin.into(),
            account: None,
            key_hint: None,
            verified,
            family: None,
        }
    }
}

/// Respuesta HTTP: (código, cuerpo) o un error sin URL.
pub type HttpResult = Result<(u16, Vec<u8>), String>;
/// Petición en curso.
pub type HttpFuture = Pin<Box<dyn Future<Output = HttpResult> + Send>>;

/// Cliente HTTP mínimo (inyectable en pruebas).
pub trait HttpClient: Send + Sync {
    /// GET → (código HTTP, cuerpo). El error nunca incluye la URL (puede llevar la clave).
    fn get(&self, url: String, max_bytes: usize) -> HttpFuture;
}

struct ReqwestClient(reqwest::Client);

impl HttpClient for ReqwestClient {
    fn get(&self, url: String, max_bytes: usize) -> HttpFuture {
        let c = self.0.clone();
        Box::pin(async move {
            let resp = c.get(&url).send().await.map_err(|e| e.without_url().to_string())?;
            let code = resp.status().as_u16();
            if resp.content_length().is_some_and(|l| l as usize > max_bytes) {
                return Err("respuesta demasiado grande".into());
            }
            let body = resp.bytes().await.map_err(|e| e.without_url().to_string())?;
            if body.len() > max_bytes {
                return Err("respuesta demasiado grande".into());
            }
            Ok((code, body.to_vec()))
        })
    }
}

/// Estado en memoria del módulo.
pub(crate) struct LibraryCtx {
    secrets: Mutex<Arc<dyn SecretStore>>,
    http: Mutex<Option<Arc<dyn HttpClient>>>,
    /// Instalaciones pedidas desde NOVA que el cliente aún no ha empezado (juego → instante).
    pending: Mutex<HashMap<GameId, Timestamp>>,
    /// Huella de los archivos locales de los proveedores (para detectar cambios).
    fingerprint: Mutex<Option<u64>>,
    sync_lock: tokio::sync::Mutex<()>,
    art_lock: tokio::sync::Mutex<()>,
}

impl Default for LibraryCtx {
    fn default() -> Self {
        Self {
            secrets: Mutex::new(secrets::native()),
            http: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            fingerprint: Mutex::new(None),
            sync_lock: tokio::sync::Mutex::new(()),
            art_lock: tokio::sync::Mutex::new(()),
        }
    }
}

fn http_default() -> Option<Arc<dyn HttpClient>> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .user_agent(concat!("NOVA-HUB/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()
        .map(|c| Arc::new(ReqwestClient(c)) as Arc<dyn HttpClient>)
}

impl Engine {
    // ------------------------------------------------------------ dependencias (pruebas)

    /// Sustituye el almacén de secretos (pruebas).
    pub fn set_secret_store(&self, s: Arc<dyn SecretStore>) {
        if let Ok(mut g) = self.library.secrets.lock() {
            *g = s;
        }
    }

    /// Sustituye el cliente HTTP (pruebas).
    pub fn set_http_client(&self, c: Arc<dyn HttpClient>) {
        if let Ok(mut g) = self.library.http.lock() {
            *g = Some(c);
        }
    }

    fn secrets(&self) -> Arc<dyn SecretStore> {
        self.library.secrets.lock().map(|g| Arc::clone(&g)).unwrap_or_else(|_| secrets::native())
    }

    fn http(&self) -> Option<Arc<dyn HttpClient>> {
        let mut g = self.library.http.lock().ok()?;
        if g.is_none() {
            *g = http_default();
        }
        g.clone()
    }

    fn setting(&self, key: &str) -> Option<String> {
        self.with_db(|db| db.settings().get(key)).ok().flatten()
    }

    fn set_setting(&self, key: &str, value: &str) -> Result<(), ApiError> {
        self.with_db(|db| db.settings().set(key, value))
    }

    fn provider_root(&self, source: SourceKind) -> Option<PathBuf> {
        self.providers.iter().find(|p| p.source() == source).and_then(|p| match p.presence() {
            ProviderPresence::Detected { location } => Some(PathBuf::from(location)),
            ProviderPresence::NotDetected => None,
        })
    }

    pub(crate) fn epic_library_enabled(&self) -> bool {
        self.setting(EPIC_ENABLED_SETTING).as_deref() != Some("0")
    }

    // ------------------------------------------------------------ estado

    fn save_status(&self, st: &AccountStatus) {
        if let Ok(j) = serde_json::to_string(st) {
            let _ = self.set_setting(&status_key(st.source), &j);
        }
        self.emit(Event::LibraryAccountsChanged { accounts: self.accounts_json() });
    }

    fn load_status(&self, source: SourceKind) -> Option<AccountStatus> {
        self.setting(&status_key(source)).and_then(|j| serde_json::from_str(&j).ok())
    }

    /// Estado de cada cuenta, con lo que se sabe ahora (cliente presente, clave guardada…).
    pub(crate) fn account_status(&self, source: SourceKind) -> AccountStatus {
        let mut st = self.load_status(source).unwrap_or_else(|| AccountStatus::new(source, AccountState::NotConfigured, ""));
        match source {
            SourceKind::Steam => {
                let id = self.setting(STEAM_ID_SETTING);
                let key = self.secrets().get(STEAM_KEY_SECRET).ok().flatten();
                st.key_hint = key.as_deref().map(secrets::hint);
                st.account = id.clone();
                if self.provider_root(SourceKind::Steam).is_none() && st.state != AccountState::Synced {
                    st.state = AccountState::ClientMissing;
                    st.detail = "Steam no está instalado en este PC.".into();
                } else if (id.is_none() || key.is_none()) && st.state != AccountState::Syncing {
                    st.state = AccountState::NotConfigured;
                    st.detail = "Conecta tu cuenta para ver también los juegos que no tienes instalados.".into();
                }
            }
            SourceKind::Epic => {
                if !self.epic_library_enabled() {
                    st.state = AccountState::Disconnected;
                    st.detail = "Desconectada: solo se muestran los juegos de Epic instalados.".into();
                } else if self.provider_root(SourceKind::Epic).is_none() {
                    st.state = AccountState::ClientMissing;
                    st.detail = "El Epic Games Launcher no está instalado en este PC.".into();
                }
            }
            _ => {}
        }
        st
    }

    fn accounts_json(&self) -> Value {
        json!([self.account_status(SourceKind::Steam), self.account_status(SourceKind::Epic)])
    }

    pub(crate) fn library_accounts(&self) -> ApiResult {
        let steam_root = self.provider_root(SourceKind::Steam);
        let local = steam_root.as_deref().map(steam::local_accounts).unwrap_or_default();
        Ok(json!({
            "accounts": self.accounts_json(),
            "steam_local_accounts": local,
            "epic_protocol": nova_providers::epic::EpicProvider::launcher_protocol_registered(),
        }))
    }

    // ------------------------------------------------------------ Epic (caché del launcher)

    /// Aplica la biblioteca que un proveedor leyó de una fuente local (Epic). Se llama dentro del
    /// escaneo, con la biblioteca ya leída.
    pub(crate) fn apply_local_library(&self, source: SourceKind, lib: Option<&LibraryOutput>, detected: bool) {
        if source != SourceKind::Epic {
            return;
        }
        if !self.epic_library_enabled() {
            return;
        }
        let Some(lib) = lib else {
            if detected {
                let mut st = AccountStatus::new(source, AccountState::Disconnected, "El Epic Games Launcher de este PC no tiene guardada tu biblioteca: abre el launcher e inicia sesión, y luego actualiza.");
                if let Some(prev) = self.load_status(source) {
                    st.count = prev.count;
                    st.synced_at = prev.synced_at;
                }
                self.save_status(&st);
            }
            return;
        };
        let ts = now();
        let ids: Vec<String> = lib.games.iter().map(|g| g.source_id.clone()).collect();
        let res = self.with_db(|db| {
            db.transaction(|db| {
                let l = db.library();
                for g in &lib.games {
                    l.upsert_owned(g, ts)?;
                }
                l.mark_unowned(source, OwnershipSource::LauncherCache, &ids, ts)?;
                Ok(())
            })
        });
        let mut st = match res {
            Ok(()) => AccountStatus::new(
                source,
                AccountState::Synced,
                format!("{} juegos según el Epic Games Launcher de este PC (no confirmado con la cuenta de Epic).", lib.games.len()),
            ),
            Err(e) => AccountStatus::new(source, AccountState::Error, format!("No se pudo guardar la biblioteca: {}", e.message)),
        };
        st.count = Some(lib.games.len());
        st.synced_at = Some(ts);
        st.origin = lib.origin.clone();
        self.save_status(&st);
    }

    pub(crate) async fn set_epic_enabled(&self, enabled: bool) -> ApiResult {
        self.set_setting(EPIC_ENABLED_SETTING, if enabled { "1" } else { "0" })?;
        if !enabled {
            let n = self.with_db(|db| db.library().forget_account_library(SourceKind::Epic, OwnershipSource::LauncherCache))?;
            tracing::info!(removed = n, "biblioteca de Epic desconectada");
            let _ = self.with_db(|db| db.settings().delete(&status_key(SourceKind::Epic)));
        }
        self.emit(Event::LibraryChanged);
        self.emit(Event::LibraryAccountsChanged { accounts: self.accounts_json() });
        Ok(json!({ "enabled": enabled, "accounts": self.accounts_json() }))
    }

    // ------------------------------------------------------------ Steam (API oficial)

    pub(crate) async fn steam_connect(self: &Arc<Self>, steam_id: String, api_key: Option<String>) -> ApiResult {
        let steam_id = steam_id.trim().to_string();
        if !steam::is_steam_id(&steam_id) {
            return Err(ApiError::new("INVALID_INPUT", "El SteamID debe ser el número de 17 cifras que empieza por 7656119 (SteamID64)."));
        }
        if let Some(key) = api_key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
            if key.len() != 32 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(ApiError::new("INVALID_INPUT", "La clave Web API de Steam tiene 32 caracteres hexadecimales (0-9, A-F)."));
            }
            self.secrets().set(STEAM_KEY_SECRET, &key.to_ascii_uppercase()).map_err(|e| ApiError::new("SECRET_STORE", e))?;
        } else if self.secrets().get(STEAM_KEY_SECRET).ok().flatten().is_none() {
            return Err(ApiError::new("INVALID_INPUT", "Falta la clave Web API de Steam."));
        }
        self.set_setting(STEAM_ID_SETTING, &steam_id)?;
        tracing::info!(steam_id = %steam_id, "biblioteca de Steam conectada (clave en el almacén seguro)");
        let st = self.sync_steam_account(true).await;
        to_json(st)
    }

    pub(crate) async fn steam_disconnect(&self) -> ApiResult {
        let _g = self.library.sync_lock.lock().await;
        self.secrets().delete(STEAM_KEY_SECRET).map_err(|e| ApiError::new("SECRET_STORE", e))?;
        let _ = self.with_db(|db| db.settings().delete(STEAM_ID_SETTING));
        let _ = self.with_db(|db| db.settings().delete(&status_key(SourceKind::Steam)));
        let n = self.with_db(|db| {
            let l = db.library();
            Ok(l.forget_account_library(SourceKind::Steam, OwnershipSource::AccountApi)?
                + l.forget_account_library(SourceKind::Steam, OwnershipSource::FamilyApi)?)
        })?;
        self.classify_origins();
        tracing::info!(removed = n, "biblioteca de Steam desconectada: clave borrada del almacén seguro");
        self.emit(Event::LibraryChanged);
        self.emit(Event::LibraryAccountsChanged { accounts: self.accounts_json() });
        Ok(json!({ "accounts": self.accounts_json() }))
    }

    /// Sincroniza la biblioteca de la cuenta de Steam. Sin `force`, respeta la caché de 6 h.
    pub(crate) async fn sync_steam_account(&self, force: bool) -> AccountStatus {
        let _g = self.library.sync_lock.lock().await;
        let source = SourceKind::Steam;
        let Some(steam_id) = self.setting(STEAM_ID_SETTING) else { return self.account_status(source) };
        let key = match self.secrets().get(STEAM_KEY_SECRET) {
            Ok(Some(k)) => k,
            Ok(None) => return self.account_status(source),
            Err(e) => {
                let st = AccountStatus::new(source, AccountState::Error, format!("No se pudo leer la clave del almacén seguro: {e}"));
                self.save_status(&st);
                return st;
            }
        };
        let prev = self.load_status(source);
        if !force {
            if let Some(p) = &prev {
                if p.state == AccountState::Synced && p.synced_at.is_some_and(|t| now() - t < STEAM_TTL_SECS) {
                    return self.account_status(source);
                }
            }
        }
        let mut syncing = AccountStatus::new(source, AccountState::Syncing, "Sincronizando la biblioteca de Steam…");
        syncing.count = prev.as_ref().and_then(|p| p.count);
        syncing.synced_at = prev.as_ref().and_then(|p| p.synced_at);
        syncing.family = prev.as_ref().and_then(|p| p.family.clone());
        self.save_status(&syncing);

        let Some(http) = self.http() else {
            let st = self.keep_previous(source, AccountState::Error, "No se pudo iniciar el cliente HTTP.".into(), prev.as_ref());
            self.save_status(&st);
            return st;
        };
        let url = format!(
            "https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key={key}&steamid={steam_id}&include_appinfo=1&include_played_free_games=1&skip_unvetted_apps=0&format=json"
        );
        // Reintentos solo ante errores de red o del servidor (no ante clave rechazada).
        let mut result: HttpResult = Err(String::new());
        for attempt in 0..3u32 {
            result = http.get(url.clone(), MAX_API_BYTES).await;
            match &result {
                Ok((code, _)) if *code < 500 && *code != 429 => break,
                _ if attempt < 2 => tokio::time::sleep(Duration::from_millis(800 * (attempt as u64 + 1))).await,
                _ => {}
            }
        }
        let cache = self.provider_root(source).map(|r| r.join("appcache").join("librarycache"));
        let st = match result {
            Err(e) => self.keep_previous(source, AccountState::Error, format!("No se pudo contactar con Steam ({e}). Se mantiene la biblioteca guardada y se reintentará."), prev.as_ref()),
            Ok((401 | 403, _)) => self.keep_previous(source, AccountState::AuthError, "Steam rechazó la clave Web API. Revísala o genera una nueva en steamcommunity.com/dev/apikey.".into(), prev.as_ref()),
            Ok((429, _)) => self.keep_previous(source, AccountState::Error, "Steam limitó las consultas (demasiadas peticiones). Se reintentará más tarde.".into(), prev.as_ref()),
            Ok((code, _)) if code >= 400 => self.keep_previous(source, AccountState::Error, format!("Steam respondió con un error (HTTP {code}). Se mantiene la biblioteca guardada."), prev.as_ref()),
            Ok((_, body)) => match steam::parse_owned_games(&String::from_utf8_lossy(&body), cache.as_deref()) {
                Err(OwnedGamesError::Private) => self.keep_previous(
                    source,
                    AccountState::Private,
                    "Steam no comparte los juegos de esta cuenta: en tu perfil de Steam, Privacidad → «Detalles de juegos» debe ser «Público». También puede que el SteamID no sea el tuyo. Los juegos instalados se siguen mostrando.".into(),
                    prev.as_ref(),
                ),
                Err(OwnedGamesError::Unauthorized) => self.keep_previous(source, AccountState::AuthError, "Steam rechazó la clave Web API.".into(), prev.as_ref()),
                Err(OwnedGamesError::Format { detail }) => self.keep_previous(source, AccountState::Error, format!("Respuesta de Steam no reconocida ({detail})."), prev.as_ref()),
                Ok(games) => {
                    let ts = now();
                    let ids: Vec<String> = games.iter().map(|g| g.source_id.clone()).collect();
                    let res = self.with_db(|db| {
                        db.transaction(|db| {
                            let l = db.library();
                            for g in &games {
                                l.upsert_owned(g, ts)?;
                            }
                            l.mark_unowned(source, OwnershipSource::AccountApi, &ids, ts)?;
                            Ok(())
                        })
                    });
                    match res {
                        Ok(()) => {
                            let mut st = AccountStatus::new(source, AccountState::Synced, format!("{} juegos en tu cuenta de Steam.", games.len()));
                            st.count = Some(games.len());
                            st.synced_at = Some(ts);
                            st
                        }
                        Err(e) => self.keep_previous(source, AccountState::Error, format!("No se pudo guardar la biblioteca: {}", e.message), prev.as_ref()),
                    }
                }
            },
        };
        let mut st = st;
        // Steam Families: independiente de la privacidad del perfil; no tiene sentido si la clave
        // fue rechazada.
        if st.state != AccountState::AuthError {
            st.family = Some(
                self.sync_steam_family(
                    http.as_ref(),
                    &key,
                    &steam_id,
                    cache.as_deref(),
                    force,
                    prev.as_ref().and_then(|p| p.family.as_ref()),
                )
                .await,
            );
        }
        self.classify_origins();
        tracing::info!(state = ?st.state, count = ?st.count, family = ?st.family.as_ref().map(|f| f.state), "sincronización de la biblioteca de Steam");
        self.save_status(&st);
        self.emit(Event::LibraryChanged);
        let mut out = st;
        out.account = Some(steam_id);
        out.key_hint = Some(secrets::hint(&key));
        out
    }

    /// SteamID de la cuenta del usuario: la conectada en NOVA o, si no hay, la última que inició
    /// sesión en el cliente de Steam de este PC (`loginusers.vdf`, solo el identificador).
    pub(crate) fn user_steam_id(&self) -> Option<String> {
        self.setting(STEAM_ID_SETTING).filter(|s| steam::is_steam_id(s)).or_else(|| {
            let root = self.provider_root(SourceKind::Steam)?;
            steam::local_accounts(&root).into_iter().find(|a| a.most_recent).map(|a| a.steam_id).filter(|s| steam::is_steam_id(s))
        })
    }

    /// Recalcula el origen de la licencia (tuyo / Steam Families / sin determinar).
    pub(crate) fn classify_origins(&self) {
        let user = self.user_steam_id();
        let res = self.with_db(|db| {
            let l = db.library();
            Ok(l.classify_origins(SourceKind::Steam, user.as_deref())? + l.classify_origins(SourceKind::Epic, None)?)
        });
        match res {
            Ok(n) if n > 0 => tracing::info!(changed = n, user_known = user.is_some(), "origen de las licencias actualizado"),
            Err(e) => tracing::warn!(error = %e.message, "no se pudo clasificar el origen de las licencias"),
            _ => {}
        }
    }

    /// Préstamos de Steam Families no instalados (`IFamilyGroupsService`, no documentado).
    async fn sync_steam_family(
        &self,
        http: &dyn HttpClient,
        key: &str,
        steam_id: &str,
        cache: Option<&Path>,
        force: bool,
        prev: Option<&FamilyStatus>,
    ) -> FamilyStatus {
        let ts = now();
        if let Some(p) = prev {
            if !force && matches!(p.state, FamilyState::Unsupported | FamilyState::NotMember) && ts - p.checked_at < FAMILY_RETRY_SECS {
                return p.clone();
            }
        }
        let keep = |state: FamilyState, detail: String| FamilyStatus { state, detail, count: prev.and_then(|p| p.count), checked_at: ts };
        let unsupported = || {
            keep(
                FamilyState::Unsupported,
                "Steam no facilita la biblioteca familiar con la clave Web API (solo con la sesión del navegador, que NOVA no usa). Los préstamos instalados sí se reconocen.".into(),
            )
        };
        let group_url = format!("https://api.steampowered.com/IFamilyGroupsService/GetFamilyGroupForUser/v1/?key={key}&steamid={steam_id}");
        let group = match http.get(group_url, MAX_API_BYTES).await {
            Err(e) => return keep(FamilyState::Error, format!("No se pudo consultar la familia de Steam ({e}).")),
            Ok((401 | 403 | 404, _)) => return unsupported(),
            Ok((code, _)) if code >= 400 => {
                return keep(FamilyState::Error, format!("Steam respondió con un error a la consulta de familia (HTTP {code})."))
            }
            Ok((_, body)) => match steam::parse_family_group(&String::from_utf8_lossy(&body)) {
                Ok(g) => g,
                Err(_) => return unsupported(),
            },
        };
        let group_id = match group {
            FamilyGroup::NotMember => {
                let n = self.with_db(|db| db.library().end_family_loans(&[], ts)).unwrap_or(0);
                if n > 0 {
                    tracing::info!(n, "préstamos de Steam Families ya no disponibles");
                }
                return FamilyStatus {
                    state: FamilyState::NotMember,
                    detail: "Tu cuenta no está en ninguna familia de Steam.".into(),
                    count: Some(0),
                    checked_at: ts,
                };
            }
            FamilyGroup::NoData => return unsupported(),
            FamilyGroup::Member { group_id } => group_id,
        };
        let apps_url = format!(
            "https://api.steampowered.com/IFamilyGroupsService/GetSharedLibraryApps/v1/?key={key}&family_groupid={group_id}&steamid={steam_id}&include_own=false&include_excluded=false&include_free=false&include_non_games=false&language=spanish"
        );
        let apps = match http.get(apps_url, MAX_API_BYTES).await {
            Err(e) => return keep(FamilyState::Error, format!("No se pudo leer la biblioteca familiar ({e}).")),
            Ok((401 | 403 | 404, _)) => return unsupported(),
            Ok((code, _)) if code >= 400 => {
                return keep(FamilyState::Error, format!("Steam respondió con un error a la biblioteca familiar (HTTP {code})."))
            }
            Ok((_, body)) => match steam::parse_shared_library(&String::from_utf8_lossy(&body), steam_id, cache) {
                Ok(a) => a,
                Err(OwnedGamesError::Private) => return unsupported(),
                Err(e) => return keep(FamilyState::Error, format!("Respuesta de la biblioteca familiar no reconocida ({e:?}).")),
            },
        };
        let ids: Vec<String> = apps.iter().map(|a| a.game.source_id.clone()).collect();
        let res = self.with_db(|db| {
            db.transaction(|db| {
                let l = db.library();
                for a in &apps {
                    l.upsert_family(&a.game, a.owner.as_deref(), ts)?;
                }
                l.end_family_loans(&ids, ts)?;
                Ok(())
            })
        });
        match res {
            Ok(()) => FamilyStatus {
                state: FamilyState::Synced,
                detail: format!("{} juegos prestados por tu familia de Steam.", apps.len()),
                count: Some(apps.len()),
                checked_at: ts,
            },
            Err(e) => keep(FamilyState::Error, format!("No se pudo guardar la biblioteca familiar: {}", e.message)),
        }
    }

    /// Estado de error que conserva el recuento y la fecha de la última sincronización correcta.
    fn keep_previous(&self, source: SourceKind, state: AccountState, detail: String, prev: Option<&AccountStatus>) -> AccountStatus {
        let mut st = AccountStatus::new(source, state, detail);
        if let Some(p) = prev {
            st.count = p.count;
            st.synced_at = p.synced_at;
            st.family = p.family.clone();
        }
        st
    }

    /// Escaneo de lo instalado + biblioteca de las cuentas + arte, en segundo plano.
    pub async fn full_sync(self: &Arc<Self>, force: bool) {
        self.scan().await;
        self.sync_steam_account(force).await;
        self.download_missing_art().await;
    }

    // ------------------------------------------------------------ instalación

    /// Abre el flujo oficial de instalación. No descarga nada: el cliente del proveedor elige
    /// unidad, descarga y verifica. El juego pasa a «Instalando» solo cuando NOVA ve que el cliente
    /// empezó (manifiesto nuevo), no al abrir el cliente.
    pub(crate) async fn install_game(self: &Arc<Self>, id: GameId) -> ApiResult {
        let g = self.with_db(|db| db.library().get(&id))?;
        if g.install_state.on_this_pc() {
            return Err(ApiError::new(
                "ALREADY_INSTALLED",
                match g.install_state {
                    InstallState::Installing => "Ya se está instalando.",
                    InstallState::Updating => "Se está actualizando.",
                    _ => "Ya está instalado.",
                },
            ));
        }
        let sid = g.source_id.clone().unwrap_or_default();
        let (uri, client) = match g.source {
            SourceKind::Steam => {
                if self.provider_root(SourceKind::Steam).is_none() {
                    return Err(ApiError::new(
                        "CLIENT_MISSING",
                        "Steam no está instalado en este PC. Instálalo desde store.steampowered.com para poder instalar este juego.",
                    ));
                }
                let uri = steam::install_uri(&sid).ok_or_else(|| ApiError::new("INVALID_INPUT", "Identificador de Steam no válido."))?;
                (uri, "Steam")
            }
            SourceKind::Epic => {
                if cfg!(windows) && !nova_providers::epic::EpicProvider::launcher_protocol_registered() {
                    return Err(ApiError::new("CLIENT_MISSING", "El Epic Games Launcher no está instalado en este PC. Instálalo desde epicgames.com para poder instalar este juego."));
                }
                let m = |k: &str| g.meta.get(k).cloned().unwrap_or_default();
                // Juego no instalado: el launcher abre su propio flujo para ese juego (Epic no
                // documenta una acción de instalación directa).
                let uri = nova_providers::epic::app_uri(&m("namespace"), &m("catalog_item_id"), &m("app_name"), "launch")
                    .map(|u| u.replace("&silent=true", ""))
                    .ok_or_else(|| {
                        ApiError::new("INVALID_INPUT", "Faltan los identificadores de Epic de este juego. Actualiza la biblioteca.")
                    })?;
                (uri, "Epic Games Launcher")
            }
            _ => return Err(ApiError::new("UNSUPPORTED", "Este proveedor no permite instalar desde NOVA.")),
        };
        let spec = nova_core::library::LaunchSpec::Uri { uri };
        tokio::task::spawn_blocking(move || nova_launcher::launch(&spec))
            .await
            .map_err(|e| ApiError::new("INTERNAL", e.to_string()))?
            .map_err(|e| ApiError::new("OPEN_FAILED", format!("No se pudo abrir {client}: {e}")))?;
        if let Ok(mut p) = self.library.pending.lock() {
            p.insert(id.clone(), now());
        }
        // Que el vigilante mire pronto.
        if let Ok(mut f) = self.library.fingerprint.lock() {
            *f = None;
        }
        tracing::info!(game = %g.name, source = g.source.key(), "instalación pedida al cliente oficial");
        self.emit(Event::LibraryChanged);
        Ok(json!({
            "opened": client,
            "message": format!("{client} se abrió con el instalador de {}. Elige la unidad y confirma allí; NOVA mostrará el progreso cuando {client} empiece a descargar.", g.name),
        }))
    }

    /// Instante en que se pidió instalar el juego desde NOVA (si sigue pendiente).
    pub(crate) fn pending_install(&self, id: &GameId) -> Option<Timestamp> {
        let p = self.library.pending.lock().ok()?;
        p.get(id).copied().filter(|t| now() - t < PENDING_INSTALL_SECS)
    }

    /// Quita de pendientes lo que el cliente ya empezó (o caducó).
    pub(crate) fn settle_pending(&self) {
        let Ok(rows) = self.with_db(|db| db.library().list(true)) else { return };
        if let Ok(mut p) = self.library.pending.lock() {
            p.retain(|id, t| {
                now() - *t < PENDING_INSTALL_SECS && rows.iter().find(|g| &g.id == id).is_some_and(|g| !g.install_state.on_this_pc())
            });
        }
    }

    // ------------------------------------------------------------ cambios locales

    /// Huella de los archivos locales de los proveedores (nombres, tamaños y fechas de los
    /// manifiestos). Barato: solo lista carpetas.
    fn local_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(root) = self.provider_root(SourceKind::Steam) {
            for lib in steam::library_folders(&root).unwrap_or_default() {
                dirs.push(lib.join("steamapps"));
            }
            root.join("steamapps").join("libraryfolders.vdf").hash(&mut h);
            file_stamp(&root.join("steamapps").join("libraryfolders.vdf")).hash(&mut h);
        }
        if let Some(data) = self.provider_root(SourceKind::Epic) {
            dirs.push(data.join("Manifests"));
            file_stamp(&data.join("Catalog").join("catcache.bin")).hash(&mut h);
        }
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            let mut v: Vec<(String, Option<(u64, u128)>)> = rd
                .flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.ends_with(".acf") || n.ends_with(".item")
                })
                .map(|e| (e.file_name().to_string_lossy().into_owned(), file_stamp(&e.path())))
                .collect();
            v.sort();
            v.hash(&mut h);
        }
        h.finish()
    }

    /// Vigilancia: si cambian los manifiestos (instalación, actualización, desinstalación), vuelve
    /// a escanear. Devuelve si escaneó.
    pub async fn library_watch_tick(self: &Arc<Self>) -> bool {
        let me = Arc::clone(self);
        let fp = tokio::task::spawn_blocking(move || me.local_fingerprint()).await.unwrap_or(0);
        let changed = {
            let Ok(mut g) = self.library.fingerprint.lock() else { return false };
            let prev = g.replace(fp);
            match prev {
                Some(old) => old != fp,
                // Primera pasada (o tras pedir una instalación): escanea si hay algo pendiente.
                None => self.library.pending.lock().is_ok_and(|p| !p.is_empty()),
            }
        };
        if changed && !self.is_scanning() {
            tracing::info!("cambios en las bibliotecas locales: se vuelve a escanear");
            self.scan().await;
            self.settle_pending();
            return true;
        }
        false
    }

    /// Bucle de vigilancia de la biblioteca (cada 5 s; con instalaciones en curso también refresca
    /// el progreso).
    pub fn start_library_watch(self: &Arc<Self>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticks: u64 = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                ticks += 1;
                let scanned = me.library_watch_tick().await;
                // Progreso de descargas: el manifiesto de Steam cambia su tamaño/fecha al avanzar,
                // pero por si acaso, un escaneo cada 30 s mientras haya algo instalándose.
                if !scanned && ticks.is_multiple_of(6) && me.has_installs_in_progress() && !me.is_scanning() {
                    me.scan().await;
                    me.settle_pending();
                }
                // Biblioteca de la cuenta: respeta su caché (6 h).
                if ticks.is_multiple_of(720) {
                    me.sync_steam_account(false).await;
                    me.download_missing_art().await;
                }
            }
        });
    }

    fn has_installs_in_progress(&self) -> bool {
        self.with_db(|db| db.library().list(true))
            .map(|v| v.iter().any(|g| matches!(g.install_state, InstallState::Installing | InstallState::Updating)))
            .unwrap_or(false)
    }

    // ------------------------------------------------------------ arte de los no instalados

    /// Descarga la portada de los juegos que no la tienen (CDN oficial de Steam, imágenes del
    /// catálogo de Epic) y la guarda en la carpeta de NOVA. Nunca pisa el arte local ni el del
    /// usuario. Solo hosts de los proveedores; tamaño máximo 8 MB.
    pub(crate) async fn download_missing_art(&self) {
        let Ok(_g) = self.library.art_lock.try_lock() else { return };
        let Some(http) = self.http() else { return };
        let dir = self.dirs.root.join("artwork").join("remote");
        let mut todo: Vec<(GameId, SourceKind, String, String)> = Vec::new();
        for source in [SourceKind::Steam, SourceKind::Epic] {
            let Ok(rows) = self.with_db(|db| db.library().missing_cover(source)) else { continue };
            for (id, sid) in rows {
                let url = match source {
                    SourceKind::Steam if sid.chars().all(|c| c.is_ascii_digit()) => Some(steam::cover_cdn_url(&sid)),
                    SourceKind::Epic => self.with_db(|db| db.library().get(&id)).ok().and_then(|g| g.meta.get("cover_url").cloned()),
                    _ => None,
                };
                if let Some(u) = url.filter(|u| allowed_art_url(u)) {
                    todo.push((id, source, sid, u));
                }
            }
        }
        if todo.is_empty() {
            return;
        }
        let total = todo.len();
        let mut saved = 0usize;
        for chunk in todo.chunks(4) {
            let futs = chunk.iter().map(|(_, _, _, url)| http.get(url.clone(), MAX_ART_BYTES));
            let results = futures::future::join_all(futs).await;
            for ((id, source, sid, _), r) in chunk.iter().zip(results) {
                let Ok((200, bytes)) = r else { continue };
                let Some(ext) = image_ext(&bytes) else { continue };
                let safe: String = sid.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
                let path = dir.join(source.key().to_lowercase()).join(format!("{safe}-cover.{ext}"));
                if let Some(parent) = path.parent() {
                    if std::fs::create_dir_all(parent).is_err() {
                        continue;
                    }
                }
                if std::fs::write(&path, &bytes).is_ok() {
                    let p = path.display().to_string();
                    if self.with_db(|db| db.library().set_service_artwork(id, ArtworkKind::Cover, &p)).is_ok() {
                        saved += 1;
                    }
                }
            }
        }
        tracing::info!(saved, total, "portadas de juegos no instalados descargadas");
        if saved > 0 {
            self.emit(Event::LibraryChanged);
        }
    }
}

fn file_stamp(p: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some((m.len(), t))
}

/// Solo HTTPS y solo hosts de los proveedores.
pub(crate) fn allowed_art_url(u: &str) -> bool {
    let Some(rest) = u.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    !host.contains('@') && !host.contains(':') && ART_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// Extensión según la firma del archivo (JPEG, PNG, WebP). Cualquier otra cosa se descarta.
pub(crate) fn image_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_urls_and_signatures() {
        assert!(allowed_art_url("https://cdn1.epicgames.com/item/x.jpg"));
        assert!(allowed_art_url("https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps/620/library_600x900.jpg"));
        assert!(!allowed_art_url("http://cdn1.epicgames.com/x.jpg"), "solo https");
        assert!(!allowed_art_url("https://evil.com/epicgames.com/x.jpg"));
        assert!(!allowed_art_url("https://epicgames.com.evil.com/x.jpg"));
        assert!(!allowed_art_url("https://user@cdn1.epicgames.com/x.jpg"));
        assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(image_ext(b"\x89PNG\r\n"), Some("png"));
        assert_eq!(image_ext(b"<html>"), None);
    }
}
