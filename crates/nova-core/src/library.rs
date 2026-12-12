//! Biblioteca: todos tus juegos, sin importar dónde los compraste.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Timestamp;

/// Identificador propio de NOVA para un juego (UUID v4 en texto).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameId(pub String);

impl GameId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for GameId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Plataforma de origen de un juego.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceKind {
    Steam,
    Epic,
    Xbox,
    Gog,
    BattleNet,
    Ubisoft,
    Ea,
    Riot,
    Rockstar,
    Amazon,
    Itch,
    Custom,
}

impl SourceKind {
    pub const ALL: [SourceKind; 12] = [
        SourceKind::Steam,
        SourceKind::Epic,
        SourceKind::Xbox,
        SourceKind::Gog,
        SourceKind::BattleNet,
        SourceKind::Ubisoft,
        SourceKind::Ea,
        SourceKind::Riot,
        SourceKind::Rockstar,
        SourceKind::Amazon,
        SourceKind::Itch,
        SourceKind::Custom,
    ];

    /// Clave estable para base de datos y protocolo.
    pub fn key(self) -> &'static str {
        match self {
            SourceKind::Steam => "STEAM",
            SourceKind::Epic => "EPIC",
            SourceKind::Xbox => "XBOX",
            SourceKind::Gog => "GOG",
            SourceKind::BattleNet => "BATTLE_NET",
            SourceKind::Ubisoft => "UBISOFT",
            SourceKind::Ea => "EA",
            SourceKind::Riot => "RIOT",
            SourceKind::Rockstar => "ROCKSTAR",
            SourceKind::Amazon => "AMAZON",
            SourceKind::Itch => "ITCH",
            SourceKind::Custom => "CUSTOM",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    /// Etiqueta visible en la interfaz.
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::Steam => "STEAM",
            SourceKind::Epic => "EPIC GAMES",
            SourceKind::Xbox => "XBOX",
            SourceKind::Gog => "GOG",
            SourceKind::BattleNet => "BATTLE.NET",
            SourceKind::Ubisoft => "UBISOFT",
            SourceKind::Ea => "EA",
            SourceKind::Riot => "RIOT",
            SourceKind::Rockstar => "ROCKSTAR",
            SourceKind::Amazon => "AMAZON",
            SourceKind::Itch => "ITCH.IO",
            SourceKind::Custom => "CUSTOM",
        }
    }
}

/// Estado de instalación. Nunca describe sesiones (ADR-0001, regla 5).
///
/// No confundir: `NotInstalled` = es tuyo y no está en este PC; `Unavailable` = ya no aparece en
/// la biblioteca de tu cuenta o el proveedor no lo deja usar; `Unknown` = el proveedor da datos
/// contradictorios (p. ej. Steam lo registra en una biblioteca pero falta su manifiesto). Un
/// juego que no es tuyo no entra en la biblioteca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstallState {
    Installed,
    NotInstalled,
    /// El proveedor dice que está instalado, pero la carpeta no existe.
    PathMissing,
    /// El cliente del proveedor lo está descargando o instalando (detectado, no supuesto).
    Installing,
    /// Instalado, con una actualización en curso.
    Updating,
    Unavailable,
    Unknown,
}

impl InstallState {
    pub const ALL: [InstallState; 7] =
        [Self::Installed, Self::NotInstalled, Self::PathMissing, Self::Installing, Self::Updating, Self::Unavailable, Self::Unknown];
    pub fn key(self) -> &'static str {
        match self {
            InstallState::Installed => "INSTALLED",
            InstallState::NotInstalled => "NOT_INSTALLED",
            InstallState::PathMissing => "PATH_MISSING",
            InstallState::Installing => "INSTALLING",
            InstallState::Updating => "UPDATING",
            InstallState::Unavailable => "UNAVAILABLE",
            InstallState::Unknown => "UNKNOWN",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }
    /// ¿Hay archivos del juego en este PC que se puedan ejecutar?
    pub fn playable(self) -> bool {
        matches!(self, Self::Installed | Self::Updating)
    }
    /// ¿Está en este PC (instalado o a medias)? Lo que no, va a «Mi biblioteca».
    pub fn on_this_pc(self) -> bool {
        matches!(self, Self::Installed | Self::Updating | Self::Installing | Self::PathMissing)
    }
}

/// De dónde sale que el juego es tuyo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OwnershipSource {
    /// Solo se sabe que está instalado en este PC (manifiesto local).
    LocalInstall,
    /// Confirmado por la API oficial del proveedor con tu cuenta (Steam Web API).
    AccountApi,
    /// Según la caché local del launcher oficial en este PC (Epic Games Launcher). No es una
    /// confirmación de la cuenta: es lo que el launcher tenía guardado.
    LauncherCache,
    /// Listado por la biblioteca compartida de Steam Families (API de Steam). Es un préstamo,
    /// no una compra: el juego pertenece a otro miembro de la familia.
    FamilyApi,
}

impl OwnershipSource {
    pub fn key(self) -> &'static str {
        match self {
            Self::LocalInstall => "LOCAL_INSTALL",
            Self::AccountApi => "ACCOUNT_API",
            Self::LauncherCache => "LAUNCHER_CACHE",
            Self::FamilyApi => "FAMILY_API",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::LocalInstall, Self::AccountApi, Self::LauncherCache, Self::FamilyApi].into_iter().find(|s| s.key() == key)
    }
}

/// A quién pertenece la licencia con la que el juego está disponible.
///
/// Es independiente de `OwnershipSource` (cómo lo sabemos): un juego instalado puede ser tuyo o
/// un préstamo de Steam Families, y eso solo se sabe comparando el dueño de la licencia con tu
/// cuenta. Si no se puede comprobar, `Unknown`: NOVA nunca supone que un juego es tuyo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Origin {
    /// Licencia de tu cuenta.
    Owned,
    /// Licencia de otro miembro de tu familia de Steam (Steam Families).
    FamilyShared,
    /// No se pudo determinar.
    Unknown,
}

impl Origin {
    pub fn key(self) -> &'static str {
        match self {
            Self::Owned => "OWNED",
            Self::FamilyShared => "FAMILY_SHARED",
            Self::Unknown => "UNKNOWN",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Owned, Self::FamilyShared, Self::Unknown].into_iter().find(|s| s.key() == key)
    }
}

/// Cómo se lanza un juego. Los argumentos siempre son una lista, nunca una cadena de shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LaunchSpec {
    /// Protocolo de un launcher (`steam://rungameid/…`).
    Uri { uri: String },
    /// Ejecutable directo.
    Executable {
        path: String,
        args: Vec<String>,
        working_dir: Option<String>,
    },
    /// Script BAT/CMD aceptado explícitamente por el usuario.
    Script {
        path: String,
        args: Vec<String>,
        working_dir: Option<String>,
    },
    /// Acceso directo `.lnk`, abierto por el shell de Windows.
    Shortcut { path: String },
}

impl LaunchSpec {
    pub fn kind_key(&self) -> &'static str {
        match self {
            LaunchSpec::Uri { .. } => "URI",
            LaunchSpec::Executable { .. } => "EXECUTABLE",
            LaunchSpec::Script { .. } => "SCRIPT",
            LaunchSpec::Shortcut { .. } => "SHORTCUT",
        }
    }
}

/// ¿El juego necesita que su launcher esté abierto?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LauncherRequirement {
    Required,
    NotRequired,
    Unknown,
}

impl LauncherRequirement {
    pub fn key(self) -> &'static str {
        match self {
            Self::Required => "REQUIRED",
            Self::NotRequired => "NOT_REQUIRED",
            Self::Unknown => "UNKNOWN",
        }
    }
    pub fn from_key(key: &str) -> Self {
        match key {
            "REQUIRED" => Self::Required,
            "NOT_REQUIRED" => Self::NotRequired,
            _ => Self::Unknown,
        }
    }
}

/// Tipos de arte de un juego.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ArtworkKind {
    /// Portada vertical (2:3).
    Cover,
    /// Imagen de fondo ancha.
    Hero,
    /// Logo con transparencia.
    Logo,
    /// Cabecera horizontal (Steam header).
    Header,
}

impl ArtworkKind {
    pub const ALL: [ArtworkKind; 4] = [Self::Cover, Self::Hero, Self::Logo, Self::Header];
    pub fn key(self) -> &'static str {
        match self {
            Self::Cover => "COVER",
            Self::Hero => "HERO",
            Self::Logo => "LOGO",
            Self::Header => "HEADER",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }
}

/// Procedencia de una imagen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ArtworkOrigin {
    LocalCache,
    User,
    Service,
}

impl ArtworkOrigin {
    pub fn key(self) -> &'static str {
        match self {
            Self::LocalCache => "LOCAL_CACHE",
            Self::User => "USER",
            Self::Service => "SERVICE",
        }
    }
    pub fn from_key(key: &str) -> Self {
        match key {
            "USER" => Self::User,
            "SERVICE" => Self::Service,
            _ => Self::LocalCache,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artwork {
    pub kind: ArtworkKind,
    pub path: String,
    pub origin: ArtworkOrigin,
}

/// Compatibilidad preliminar con Quick Resume, calculada a partir de hechos observables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatLevel {
    /// Aún no evaluado (el motor de Quick Resume llega en la Fase 5).
    NotEvaluated,
    /// Bloqueado por una razón detectada (p. ej. anticheat).
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatReport {
    pub level: CompatLevel,
    /// Motivos legibles por máquina, p. ej. `ANTICHEAT:EasyAntiCheat`.
    pub reasons: Vec<String>,
    pub checked_at: Timestamp,
}

/// Un juego tal como lo entrega un proveedor al escanear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedGame {
    pub source: SourceKind,
    pub source_id: String,
    pub name: String,
    pub install_path: Option<String>,
    pub install_state: InstallState,
    pub launch: LaunchSpec,
    pub needs_launcher: LauncherRequirement,
    pub last_played_at: Option<Timestamp>,
    pub size_on_disk: Option<u64>,
    pub artwork: Vec<Artwork>,
    /// De dónde sale que es tuyo.
    pub owned_via: OwnershipSource,
    /// Progreso de descarga/instalación (0–100 %) si el cliente lo informa.
    pub progress: Option<u8>,
    /// Metadatos del proveedor (biblioteca de Steam, namespace de Epic, motivo de un estado…).
    pub meta: BTreeMap<String, String>,
}

/// Un juego de la biblioteca.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub id: GameId,
    /// Nombre visible (personalizado si el usuario lo cambió).
    pub name: String,
    /// Nombre que informa el proveedor.
    pub detected_name: Option<String>,
    pub source: SourceKind,
    /// Origen elegido manualmente por el usuario, si lo cambió.
    pub source_override: Option<SourceKind>,
    pub source_id: Option<String>,
    pub install_path: Option<String>,
    pub install_state: InstallState,
    pub launch: LaunchSpec,
    pub needs_launcher: LauncherRequirement,
    pub favorite: bool,
    pub hidden: bool,
    pub last_played_at: Option<Timestamp>,
    pub added_at: Timestamp,
    pub size_on_disk: Option<u64>,
    pub artwork: Vec<Artwork>,
    pub compat: Option<CompatReport>,
    /// De dónde sale que es tuyo (`None`: juego personalizado o dato anterior a esta versión).
    pub owned_via: Option<OwnershipSource>,
    /// Progreso de instalación (0–100 %).
    pub progress: Option<u8>,
    pub meta: BTreeMap<String, String>,
    /// Última vez que un proveedor confirmó este juego.
    pub synced_at: Option<Timestamp>,
    /// Tuyo, préstamo de Steam Families o sin determinar (`None`: juego personalizado).
    pub origin: Option<Origin>,
    /// SteamID64 del dueño de la licencia cuando es un préstamo de Steam Families.
    pub origin_owner: Option<String>,
    /// Préstamo que sigue instalado pero que la biblioteca familiar ya no lista (desde cuándo).
    pub loan_ended_at: Option<Timestamp>,
}

impl Game {
    /// Origen que se muestra: el manual si existe, si no el detectado.
    pub fn display_source(&self) -> SourceKind {
        self.source_override.unwrap_or(self.source)
    }

    pub fn artwork(&self, kind: ArtworkKind) -> Option<&Artwork> {
        self.artwork.iter().find(|a| a.kind == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_state_keys_roundtrip() {
        for s in InstallState::ALL {
            assert_eq!(InstallState::from_key(s.key()), Some(s));
        }
        assert!(InstallState::Updating.playable() && !InstallState::Installing.playable());
        assert!(!InstallState::NotInstalled.on_this_pc() && !InstallState::Unavailable.on_this_pc());
    }

    #[test]
    fn origin_and_ownership_keys_roundtrip() {
        for o in [Origin::Owned, Origin::FamilyShared, Origin::Unknown] {
            assert_eq!(Origin::from_key(o.key()), Some(o));
        }
        for v in [OwnershipSource::LocalInstall, OwnershipSource::AccountApi, OwnershipSource::LauncherCache, OwnershipSource::FamilyApi] {
            assert_eq!(OwnershipSource::from_key(v.key()), Some(v));
        }
    }

    #[test]
    fn source_keys_roundtrip() {
        for s in SourceKind::ALL {
            assert_eq!(SourceKind::from_key(s.key()), Some(s));
        }
    }

    #[test]
    fn launch_spec_serializes_with_kind_tag() {
        let spec = LaunchSpec::Uri { uri: "steam://rungameid/10".into() };
        let json = serde_json::to_string(&spec).unwrap();
        assert_eq!(json, r#"{"kind":"URI","uri":"steam://rungameid/10"}"#);
        let back: LaunchSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back, spec);
    }

    #[test]
    fn display_source_prefers_override() {
        let mut g = sample();
        assert_eq!(g.display_source(), SourceKind::Custom);
        g.source_override = Some(SourceKind::Riot);
        assert_eq!(g.display_source(), SourceKind::Riot);
    }

    fn sample() -> Game {
        Game {
            id: GameId("x".into()),
            name: "Juego".into(),
            detected_name: None,
            source: SourceKind::Custom,
            source_override: None,
            source_id: None,
            install_path: None,
            install_state: InstallState::Installed,
            launch: LaunchSpec::Shortcut { path: "a.lnk".into() },
            needs_launcher: LauncherRequirement::Unknown,
            favorite: false,
            hidden: false,
            last_played_at: None,
            added_at: 0,
            size_on_disk: None,
            artwork: vec![],
            compat: None,
            owned_via: None,
            progress: None,
            meta: BTreeMap::new(),
            synced_at: None,
            origin: None,
            origin_owner: None,
            loan_ended_at: None,
        }
    }
}
