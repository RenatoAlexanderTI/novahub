use nova_core::library::{ArtworkKind, SourceKind};
use nova_providers::custom::CustomGameInput;
use serde::{Deserialize, Serialize};

/// Se incrementa con cada cambio incompatible del protocolo.
pub const PROTOCOL_VERSION: u32 = 2;
// Historial: 1 = NOVA 0.2. 2 = NOVA 2.0 (energía/recuperación, inicio con Windows, volumen,
// `qr_set_never`; los clientes comprueban la versión al conectar con `IpcClient::check_protocol`).

/// Nombre del socket local (en Windows: `\\.\pipe\nova-agent-v1`).
pub const SOCKET_NAME: &str = "nova-agent-v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    AgentInfo,
    /// Cierre ordenado del agente (lo usan los scripts de desarrollo antes de recompilarlo).
    /// El agente lo rechaza si hay sesiones de Quick Resume vivas.
    AgentShutdown,
    LibraryList {
        include_hidden: bool,
    },
    /// Inicia un escaneo en segundo plano. El final se notifica con `Event::ScanFinished`.
    LibraryScan,
    GameGet {
        id: String,
    },
    GameLaunch {
        id: String,
    },
    GameOpenFolder {
        id: String,
    },
    GameUpdate {
        id: String,
        patch: GamePatchDto,
    },
    GameSetCover {
        id: String,
        path: String,
    },
    /// Juegos personalizados: se eliminan. Juegos detectados: se ocultan (volverían al escanear).
    GameRemove {
        id: String,
    },
    CustomInspect {
        target: String,
    },
    CustomAdd {
        input: CustomGameInput,
    },
    CustomUpdate {
        id: String,
        input: CustomGameInput,
    },
    ProvidersStatus,
    MetricsSnapshot,
    SessionsList,
    ArtworkPath {
        id: String,
        kind: ArtworkKind,
    },
    // ---- Quick Resume (Fase 3)
    /// Sesiones + memoria + límites: todo lo que necesitan el Switcher y la vista Quick Resume.
    QuickResumeState,
    SessionSuspend {
        id: String,
    },
    SessionResume {
        id: String,
    },
    /// Cierre ordenado del juego (WM_CLOSE). Sin `confirm` devuelve `CONFIRM_CLOSE`.
    /// Si estaba suspendido se reanuda primero (un proceso congelado no puede cerrarse solo).
    /// La sesión pasa a `CLOSING`; si el juego no termina a tiempo vuelve a `RUNNING` con aviso.
    SessionClose {
        id: String,
        #[serde(default)]
        confirm: bool,
    },
    /// Termina los procesos de la sesión (comprobando su identidad) **sin** dar al juego ocasión de
    /// guardar. Solo con `confirm`; sin él devuelve `CONFIRM_FORCE_CLOSE`.
    SessionForceClose {
        id: String,
        #[serde(default)]
        confirm: bool,
    },
    /// Deja de esperar la verificación de una reanudación o de un cierre en curso (los procesos no
    /// se tocan: solo se deja de esperar y se informa lo comprobado hasta ese momento).
    QrCancel,
    /// «Traer al frente» un juego en marcha: el agente localiza y valida su ventana, la restaura y
    /// pide el primer plano. Si Windows no se lo permite, la respuesta incluye `activation` para
    /// que la interfaz (que recibió la pulsación del usuario) active la ventana.
    SessionFocus {
        id: String,
    },
    /// Resultado del intento de activación hecho por la interfaz. El agente comprueba el primer
    /// plano real y deja la sesión en `FOREGROUND_CONFIRMED` o `BACKGROUND_ACTIVE`.
    SessionFocusReport {
        id: String,
        #[serde(default)]
        ui: serde_json::Value,
    },
    /// Descarta una sesión guardada o con error. Si hay estado guardado exige `confirm`.
    SessionDiscard {
        id: String,
        #[serde(default)]
        confirm: bool,
    },
    SessionEvents {
        id: String,
    },
    /// Suspende el juego activo (si es compatible) y abre o reanuda `game_id`.
    /// Si el activo es QR-0 y no hay `confirm_qr0`, devuelve `CONFIRM_QR0`.
    SwitchTo {
        game_id: String,
        #[serde(default)]
        confirm_qr0: bool,
    },
    /// Pide a las ventanas de NOVA que muestren el Switcher.
    SwitcherShow,
    /// `0` = automático según recursos medidos; 1–8 = límite manual.
    QrSetMaxSuspended {
        value: usize,
    },
    /// Suspensión profunda (recortar el working set tras congelar).
    QrSetDeep {
        enabled: bool,
    },
    /// Perfil de recursos: `BALANCED`, `PERFORMANCE` (más margen para el juego activo) o
    /// `CAPACITY` (más juegos suspendidos; nunca menos de 1 GB de margen).
    QrSetResourceProfile {
        profile: String,
    },
    /// Atajo del Switcher: combinación, si está registrado y por qué no.
    SwitcherConfig,
    /// Cambia el atajo (`Ctrl+Alt+Space`). Comprueba reservas y conflictos antes de guardar.
    SwitcherSetHotkey {
        accelerator: String,
    },
    /// Combinación del mando para abrir NOVA desde cualquier juego (y estado del lector).
    PadComboConfig,
    /// Cambia la combinación. Se valida (mínimo dos botones, con un modificador) antes de guardar.
    PadComboSet {
        combo: nova_core::padcombo::PadCombo,
    },
    QrResetGameCompat {
        game_id: String,
    },
    /// Estado de compatibilidad de Quick Resume de un juego y su historial de intentos.
    QrGameCompat {
        game_id: String,
    },
    /// «No suspender nunca este juego» (preferencia del usuario; el juego sigue en seguimiento).
    QrSetNever {
        game_id: String,
        never: bool,
    },
    /// Modo de foco y overlay del juego: `STANDARD` o `CONTROLLED` («Activación controlada»: el
    /// juego se minimiza antes de mostrar la capa de NOVA, sin ocultar ventanas al suspender y con
    /// más tiempo para confirmar el primer plano).
    QrSetWindowMode {
        game_id: String,
        mode: String,
    },
    /// Continuidad ante suspensión/hibernación de Windows: fase, configuración de energía,
    /// último resultado de recuperación, diario y niveles de Quick Resume.
    PowerState,
    /// Volumen maestro del dispositivo de salida predeterminado de Windows.
    VolumeGet,
    /// Cambia el volumen: `level` absoluto (0–1) o `delta` relativo; `muted` opcional.
    VolumeSet {
        #[serde(default)]
        level: Option<f32>,
        #[serde(default)]
        delta: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
    },
    /// Cómo arranca NOVA con Windows (`OFF`, `AGENT`, `TRAY`, `HUB`).
    StartupConfig,
    StartupSet {
        mode: String,
    },
    /// Hibernar Windows conservando las sesiones. Sin `confirm` devuelve `CONFIRM_HIBERNATE` con
    /// lo que se conserva; con `confirm`, responde y hiberna al momento.
    SystemHibernate {
        #[serde(default)]
        confirm: bool,
    },
    // ---- QR-X
    /// Lo que QR-X sabe de un juego: mecanismo, pruebas de hibernación, estados guardados y ajustes.
    QrxGame {
        game_id: String,
    },
    /// El usuario confirma lo que NOVA no puede comprobar tras hibernar: imagen, sonido y mando.
    S4Confirm {
        cycle_id: i64,
        image: bool,
        audio: bool,
        input: bool,
        #[serde(default)]
        note: Option<String>,
    },
    /// Acepta cargar el estado de una sesión aunque el núcleo o el emulador hayan cambiado (después
    /// de un `ENVIRONMENT_MISMATCH` con `can_accept`). No carga nada.
    SessionAcceptEnvironment {
        id: String,
    },
    /// Guarda un estado con nombre de un juego de emulador en marcha, sin cerrarlo.
    StateSave {
        session_id: String,
        name: String,
    },
    /// Abre el juego con un estado guardado.
    StateRestore {
        id: String,
        #[serde(default)]
        accept_environment: bool,
    },
    StateRename {
        id: String,
        name: String,
    },
    /// Borra un estado guardado. Sin `confirm` devuelve `CONFIRM_STATE_DELETE`.
    StateDelete {
        id: String,
        #[serde(default)]
        confirm: bool,
    },
    /// Guardado automático de juegos de emulador: minutos entre guardados (`0` = desactivado).
    QreSetAutosave {
        minutes: u32,
    },
    /// Laboratorio de VRAM (experimental): permisos, tarjeta, experimento en curso y último informe.
    GpuLabState,
    /// `mode`: `DISABLED` (de fábrica), `PASSIVE` o `CONTROLLED`. `real_games` permite además
    /// observar juegos suspendidos bajo presión.
    GpuLabSetPolicy {
        mode: String,
        #[serde(default)]
        real_games: bool,
    },
    /// Empieza un experimento. Sin `session_id` usa el juego de prueba del laboratorio.
    /// `CONTROLLED` exige `confirm`. `full_vram` pide más VRAM de la que hay libre.
    GpuLabRun {
        mode: String,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        full_vram: bool,
        #[serde(default)]
        confirm: bool,
    },
    GpuLabCancel,
    /// Estado de las bibliotecas de las cuentas (Steam, Epic): conexión y última sincronización.
    LibraryAccounts,
    /// Sincroniza la biblioteca de las cuentas (y vuelve a escanear lo instalado). `force`: ignora
    /// la caché local.
    LibrarySync {
        force: bool,
    },
    /// Conecta la biblioteca de Steam con un SteamID y una clave Web API (la clave va al almacén
    /// seguro del sistema; nunca se devuelve).
    SteamConnect {
        steam_id: String,
        api_key: Option<String>,
    },
    SteamDisconnect,
    /// Usar (o no) la caché del Epic Games Launcher de este PC como biblioteca de Epic.
    EpicLibraryEnabled {
        enabled: bool,
    },
    /// Abre el flujo oficial de instalación del cliente del proveedor.
    GameInstall {
        id: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GamePatchDto {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub reset_name: bool,
    #[serde(default)]
    pub source_override: Option<SourceKind>,
    #[serde(default)]
    pub reset_source: bool,
    #[serde(default)]
    pub favorite: Option<bool>,
    #[serde(default)]
    pub hidden: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiError {
    /// Código estable para la UI (`NOT_FOUND`, `INVALID_INPUT`, `LAUNCH_FAILED`, …).
    pub code: String,
    /// Mensaje en español, listo para mostrar.
    pub message: String,
    /// Datos para que la UI ofrezca una acción (p. ej. la sesión candidata a cerrar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into(), data: None }
    }

    pub fn with_data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    LibraryChanged,
    ScanStarted,
    ScanFinished {
        providers: serde_json::Value,
    },
    /// Cambió el estado de sincronización de una biblioteca de cuenta.
    LibraryAccountsChanged {
        accounts: serde_json::Value,
    },
    GameLaunched {
        id: String,
    },
    /// Una sesión de Quick Resume cambió (estado, procesos o juego activo).
    SessionChanged {
        id: String,
    },
    /// El usuario pulsó el atajo del Switcher (o lo pidió otra ventana).
    SwitcherRequested,
    /// El usuario pulsó la combinación del mando para abrir NOVA HUB (ventana principal).
    HubRequested,
    /// Aviso del agente para mostrar al usuario (p. ej. la interfaz no se pudo abrir).
    AgentNotice {
        level: String,
        message: String,
    },
    /// Cambió la fase de energía (`NORMAL`, `SYSTEM_SUSPENDING`, `RECONCILING`).
    PowerChanged {
        phase: String,
    },
    /// Cambiaron los estados guardados o las pruebas de hibernación de un juego.
    QrxChanged {
        game_id: String,
    },
    /// Cambió el laboratorio de VRAM: permisos, progreso o resultado.
    GpuLabChanged,
    /// Cambió el volumen del sistema desde NOVA (la UI muestra el OSD).
    VolumeChanged {
        level: f32,
        muted: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Request {
        id: u64,
        request: Request,
    },
    /// Conexión dedicada a eventos. `ui`: es la interfaz de NOVA (puede mostrar el Switcher).
    Subscribe {
        #[serde(default)]
        ui: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Response {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<ApiError>,
    },
    Event {
        event: Event,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        let f = ClientFrame::Request { id: 7, request: Request::LibraryList { include_hidden: false } };
        assert_eq!(
            serde_json::to_string(&f).unwrap(),
            r#"{"type":"request","id":7,"request":{"method":"library_list","params":{"include_hidden":false}}}"#
        );
        let unit: ClientFrame = serde_json::from_str(r#"{"type":"request","id":1,"request":{"method":"library_scan"}}"#).unwrap();
        assert_eq!(unit, ClientFrame::Request { id: 1, request: Request::LibraryScan });
        let ev = ServerFrame::Event { event: Event::LibraryChanged };
        assert_eq!(serde_json::to_string(&ev).unwrap(), r#"{"type":"event","event":{"kind":"library_changed"}}"#);
    }

    /// Nombres que acepta un enum etiquetado de serde, leídos de su propio mensaje de error.
    fn variants<T: serde::de::DeserializeOwned>(probe: &str) -> Vec<String> {
        let e = serde_json::from_str::<T>(probe).err().expect("la sonda no existe en el protocolo").to_string();
        e.split('`').skip(1).step_by(2).skip(1).map(str::to_string).collect()
    }

    fn ui_sources(dir: &std::path::Path, out: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                ui_sources(&path, out);
            } else if path.extension().is_some_and(|x| x == "ts" || x == "tsx") {
                out.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }

    /// Valores de `key: "valor"` en el TypeScript de la interfaz.
    fn literals(src: &str, key: &str) -> std::collections::BTreeSet<String> {
        src.split(&format!("{key}: \"")).skip(1).filter_map(|r| r.split('"').next()).map(str::to_string).collect()
    }

    /// Contrato interfaz ↔ agente: cada método que la interfaz pide y cada evento que declara
    /// existen en este protocolo. Sin esto, un nombre mal escrito solo falla al pulsar el botón.
    #[test]
    fn the_ui_only_uses_methods_and_events_that_exist() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/nova-ui/src");
        let mut src = String::new();
        ui_sources(&ui, &mut src);
        let methods = variants::<Request>(r#"{"method":"__sonda"}"#);
        // En mayúsculas solo está el «POST» del puente de desarrollo.
        let used: Vec<_> = literals(&src, "method").into_iter().filter(|m| m.starts_with(|c: char| c.is_ascii_lowercase())).collect();
        assert!(used.len() > 40, "no se leyó la interfaz: {used:?}");
        let missing: Vec<_> = used.iter().filter(|m| !methods.contains(m)).collect();
        assert!(missing.is_empty(), "métodos que el agente no conoce: {missing:?}");

        let types = std::fs::read_to_string(ui.join("lib/types.ts")).unwrap();
        let from = types
            .find("export type AgentEventPayload")
            .or_else(|| types.find("| { kind: \"library_changed\""))
            .expect("los eventos del agente en types.ts");
        let decl = &types[from..];
        let decl = &decl[..decl.find(";\n").or_else(|| decl.find(";\r\n")).unwrap_or(decl.len())];
        let events = variants::<Event>(r#"{"kind":"__sonda"}"#);
        let declared = literals(decl, "kind");
        assert!(!declared.is_empty());
        let missing: Vec<_> = declared.iter().filter(|k| !events.contains(k)).collect();
        assert!(missing.is_empty(), "eventos que el agente no emite: {missing:?}");
    }

    #[test]
    fn custom_add_accepts_partial_input() {
        let s =
            r#"{"type":"request","id":2,"request":{"method":"custom_add","params":{"input":{"name":"X","target":"steam://rungameid/1"}}}}"#;
        let f: ClientFrame = serde_json::from_str(s).unwrap();
        let ClientFrame::Request { request: Request::CustomAdd { input }, .. } = f else { panic!() };
        assert_eq!(input.name, "X");
        assert!(!input.confirm_script);
    }
}
