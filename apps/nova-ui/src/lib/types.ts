// Tipos que reflejan el protocolo de NOVA Agent (crates/nova-ipc, crates/nova-core).

export type SourceKind =
  | "STEAM" | "EPIC" | "XBOX" | "GOG" | "BATTLE_NET" | "UBISOFT" | "EA"
  | "RIOT" | "ROCKSTAR" | "AMAZON" | "ITCH" | "CUSTOM";

/**
 * Estado de instalación. NOT_INSTALLED = tuyo y no está en este PC; UNAVAILABLE = ya no aparece en
 * tu cuenta; UNKNOWN = el launcher da datos contradictorios. Un juego que no es tuyo no aparece.
 */
export type InstallState = "INSTALLED" | "NOT_INSTALLED" | "PATH_MISSING" | "INSTALLING" | "UPDATING" | "UNAVAILABLE" | "UNKNOWN";
/** De dónde sale que el juego es tuyo. */
export type OwnershipSource = "LOCAL_INSTALL" | "ACCOUNT_API" | "LAUNCHER_CACHE" | "FAMILY_API";
/** A quién pertenece la licencia: tuya, préstamo de Steam Families o sin determinar. */
export type Origin = "OWNED" | "FAMILY_SHARED" | "UNKNOWN";
export type ArtworkKind = "COVER" | "HERO" | "LOGO" | "HEADER";

export type LaunchSpec =
  | { kind: "URI"; uri: string }
  | { kind: "EXECUTABLE" | "SCRIPT"; path: string; args: string[]; working_dir: string | null }
  | { kind: "SHORTCUT"; path: string };

export interface Artwork { kind: ArtworkKind; path: string; origin: "LOCAL_CACHE" | "USER" | "SERVICE" }

export interface CompatReport {
  level: "NOT_EVALUATED" | "BLOCKED";
  reasons: string[];
  checked_at: number;
}

export type SessionState =
  | "LAUNCHING" | "RUNNING" | "CAPTURING" | "SUSPENDED" | "SAVED" | "RESTORING" | "CLOSING" | "FAILED" | "ENDED";
/** Ciclo de vida público que calcula el agente (ORPHANED: sus procesos ya no existen). */
export type Lifecycle =
  | "RUNNING" | "SUSPENDING" | "SUSPENDED" | "RESUMING" | "CLOSING" | "CLOSED" | "FAILED" | "ORPHANED";
export type SessionTier = "QR1" | "QRE" | "QR0";
export type FailureKind = "LOST" | "LOST_REBOOT" | "RESTORE_FAILED" | "CORRUPT";
/** Etapa de la reanudación: el proceso y la ventana se recuperan por separado. */
export type ResumeStage =
  | "SUSPENDED" | "RESUMING" | "PROCESS_RESUMED" | "WINDOW_DISCOVERY" | "WINDOW_RESTORING"
  | "FOCUS_REQUESTED" | "FOREGROUND_CONFIRMED" | "BACKGROUND_ACTIVE" | "NO_WINDOW" | "RESUME_FAILED";
export type SessionAction = "resume" | "suspend" | "close" | "discard" | "focus" | "force_close" | "cancel_wait";

export interface SessionBadge { session_id: string; tier: SessionTier; state: SessionState }

export interface SessionProc { pid: number; start: number; name: string; baseline_suspended: number }

export interface Checkpoint { path: string; bytes: number; sha256: string; slot: number; saved_at: number }

/** Sesión de Quick Resume tal como la entrega el agente (SessionView). */
export interface Session {
  id: string;
  game_id: string | null;
  game_name: string;
  install_path: string | null;
  tier: SessionTier;
  state: SessionState;
  failure: FailureKind | null;
  detail: string | null;
  launched_at: number | null;
  captured_at: number | null;
  last_resumed_at: number | null;
  ended_at: number | null;
  boot_time: number | null;
  processes: SessionProc[];
  working_set_bytes: number | null;
  resident_ram_freed_bytes: number | null;
  committed_bytes: number | null;
  vram_bytes: number | null;
  gpu_shared_bytes: number | null;
  suspend_ms: number | null;
  resume_ms: number | null;
  deep: boolean;
  /** Working set privado antes y después del recorte (medidos). */
  private_ws_before: number | null;
  private_ws_after: number | null;
  main_hwnd: number | null;
  window_stage: ResumeStage | null;
  window_stage_at: number | null;
  /** Ventanas que NOVA ocultó de Alt+Tab y de la barra de tareas mientras está suspendido. */
  hidden_windows?: { hwnd: number; pid: number; main: boolean }[];
  checkpoint: Checkpoint | null;
  pinned: boolean;
  priority: number;
  orphaned: boolean;
  recoverable: boolean;
  recover_note: string | null;
  game_installed: boolean;
  emulator: string | null;
  active: boolean;
  actions: SessionAction[];
  /** Recursos que retiene ahora (medidos en esta consulta). */
  live: LiveMem | null;
  resume_median_ms: number | null;
  lifecycle: Lifecycle;
  resume_stage: ResumeStage | null;
  /** Continuidad ante suspensión/hibernación/apagado de Windows (QR-S). */
  continuity?: Continuity | null;
  continuity_at?: number | null;
}

export type Continuity = "SYSTEM_SUSPENDED" | "PRESERVED" | "LOST" | "RECOVERY_FAILED";
export type ResourceProfile = "BALANCED" | "PERFORMANCE" | "CAPACITY";
export type StartupMode = "OFF" | "AGENT" | "TRAY" | "HUB";
export interface VolumeState { level: number; muted: boolean }

/** Nivel de continuidad y lo que garantiza (tabla honesta del agente). */
export interface ContinuityTier { tier: string; label: string; survives: ("SWITCH" | "SLEEP" | "HIBERNATE" | "SHUTDOWN")[]; note: string }

export interface PowerEvent { id: number; at: number; kind: string; boot_time: number | null; detail: Record<string, unknown> | null }

export interface PowerState {
  phase: "NORMAL" | "SYSTEM_SUSPENDING" | "RECONCILING";
  capabilities: { hibernate_enabled: boolean | null; fast_startup: boolean | null; platform: string };
  boot_time: number | null;
  suspended_in_memory: number;
  checkpoints: number;
  last_recovery: { scenario: string; at: number; checked: number; preserved: number; lost: number } | null;
  events: PowerEvent[];
  tiers: ContinuityTier[];
  /** ¿Puede NOVA hibernar Windows ahora? (y, si no, por qué). */
  hibernate?: { available: boolean; reason: string | null };
}

/** Resultado de la coordinación de primer plano que hace la interfaz tras reanudar o «Ir al juego». */
export interface FocusResult {
  stage: ResumeStage | null;
  detail?: string | null;
  error?: string;
  ui?: unknown;
}

export interface LiveMem {
  working_set: number | null;
  commit: number | null;
  vram_dedicated: number | null;
  gpu_shared: number | null;
  /** Working set privado (páginas residentes no compartidas). */
  private_ws: number | null;
  /** CPU consumida desde que se suspendió (ms). `null`: no medida. */
  cpu_ms_while_suspended: number | null;
}

export type Capacity = "SUFFICIENT" | "TIGHT" | "INSUFFICIENT" | "UNKNOWN";

/** Sesión que NOVA propone cerrar para hacer sitio. Nunca se cierra sin confirmación. */
export interface CloseCandidate {
  session_id: string;
  game_name: string;
  commit: number | null;
  would_fix: boolean;
  policy: string;
}

export interface Admission {
  capacity: Capacity;
  headroom: number | null;
  potential_headroom: number | null;
  need: number;
  trend_margin: number;
  reasons: string[];
  candidate: CloseCandidate | null;
}

export type Pressure = "NORMAL" | "HIGH" | "CRITICAL" | "UNKNOWN";

export interface QuickResumeState {
  sessions: Session[];
  active_session_id: string | null;
  native_suspended: number;
  /** `null` = automático según recursos. */
  max_native_suspended: number | null;
  memory: SystemMetrics;
  pressure: Pressure;
  platform: string;
  policy: {
    mode: "AUTO" | "MANUAL";
    ceiling: number;
    deep: boolean;
    commit_headroom_bytes: number | null;
    safety_margin_bytes: number;
    default_launch_reserve_bytes: number;
    /** Perfil de recursos (margen exigido antes de suspender otro juego). */
    profile?: ResourceProfile;
  };
  suspended_totals: {
    working_set: number | null;
    private_ws: number | null;
    commit: number | null;
    vram_dedicated: number | null;
    gpu_shared: number | null;
    cpu_ms: number | null;
  };
  /** Capacidad para suspender otro juego y abrir el siguiente (reserva por defecto). */
  capacity: Admission | null;
  /** Tendencia de la memoria comprometida del sistema (bytes/min; negativa si baja). */
  commit_trend_per_min: number | null;
  /** Memoria comprometida del propio NOVA Agent (informativa). */
  nova_commit_bytes: number | null;
}

/** Clasificación de compatibilidad de Quick Resume (historial de intentos del juego). */
export type QrCompatStatus =
  | "COMPATIBLE"
  | "PENDING_TESTS"
  | "TEMPORARY_FAILURE"
  | "PARTIAL_SUSPENSION"
  | "INCONCLUSIVE"
  | "PERMISSION_ERROR"
  | "RECOVERY_INCOMPLETE"
  | "CONFIRMED_INCOMPATIBLE";

export type QrAttemptOutcome =
  | "SUSPENDED"
  | "SUSPENDED_KERNEL_WAIT"
  | "RESUMED"
  | "PARTIAL_SUSPENSION"
  | "INCONCLUSIVE"
  | "TEMPORARY_FAILURE"
  | "PERMISSION_ERROR"
  | "RECOVERY_INCOMPLETE"
  | "LEGACY";

export interface QrAttempt {
  at: number;
  session: string | null;
  verifier: number;
  outcome: QrAttemptOutcome;
  cause: string;
  kind: string | null;
  process: string | null;
  process_role: "main" | "auxiliary" | null;
  pid: number | null;
  threads: number[];
  rollback: string | null;
  recovery_ms: number | null;
  diagnostic: string | null;
}

export interface QrCompatAssessment {
  status: QrCompatStatus;
  label: string;
  reason: string;
  blocks: boolean;
  retry_automatic: boolean;
  process: string | null;
  process_role: "main" | "auxiliary" | null;
  successful_cycles: number;
  counted_attempts: number;
  total_attempts: number;
  confirmed_signature: string | null;
  last: QrAttempt | null;
}

export interface QrGameCompat {
  game_id: string;
  compat: QrCompatAssessment;
  attempts: QrAttempt[];
  reevaluations: number[];
  verifier: number;
  policy_block: string | null;
  /** «No suspender nunca» (preferencia del usuario). */
  never?: boolean;
  /** Modo de foco y overlay del juego. */
  window_mode?: WindowMode;
}

/** STANDARD: la capa de NOVA aparece encima del juego. CONTROLLED («Activación controlada»): el juego
 *  se minimiza antes, sus ventanas no se ocultan al suspender y el primer plano tiene más margen. */
export type WindowMode = "STANDARD" | "CONTROLLED";

export interface SessionEvent { at: number; from_state: SessionState | null; to_state: SessionState | null; detail: string | null }

export interface HotkeyStatus { accelerator: string; registered: boolean; error: string | null }

export type LaunchResult =
  | { action: "launched"; session_id: string; tier: SessionTier; delegated: boolean }
  | { action: "launched_untracked"; session_id: string; delegated: boolean }
  | { action: "launching" | "focused"; session_id: string; focused?: boolean }
  | Session;

export interface Game {
  id: string;
  name: string;
  detected_name: string | null;
  source: SourceKind;
  source_override: SourceKind | null;
  source_id: string | null;
  install_path: string | null;
  install_state: InstallState;
  launch: LaunchSpec;
  needs_launcher: "REQUIRED" | "NOT_REQUIRED" | "UNKNOWN";
  favorite: boolean;
  hidden: boolean;
  last_played_at: number | null;
  added_at: number;
  size_on_disk: number | null;
  artwork: Artwork[];
  compat: CompatReport | null;
  display_source: SourceKind;
  display_source_label: string;
  session: SessionBadge | null;
  owned_via: OwnershipSource | null;
  /** Progreso de instalación o actualización (0–100) si el cliente lo informa. */
  progress: number | null;
  /** Metadatos del proveedor (biblioteca, namespace de Epic, motivo del estado…). */
  meta: Record<string, string>;
  synced_at: number | null;
  /** Instalación pedida desde NOVA que el cliente aún no empezó. */
  install_requested_at: number | null;
  /** Origen de la licencia (`null`: juego personalizado). */
  origin: Origin | null;
  /** SteamID64 del miembro de la familia que presta el juego. */
  origin_owner: string | null;
  /** Préstamo instalado que la biblioteca familiar ya no lista (desde cuándo). */
  loan_ended_at: number | null;
}

export type AccountState = "NOT_CONFIGURED" | "SYNCING" | "SYNCED" | "DISCONNECTED" | "AUTH_ERROR" | "PRIVATE" | "PARTIAL" | "ERROR" | "CLIENT_MISSING";

/** Biblioteca de una cuenta (Steam, Epic). La clave nunca llega aquí: solo su pista. */
export interface AccountStatus {
  source: SourceKind;
  state: AccountState;
  detail: string;
  count: number | null;
  synced_at: number | null;
  origin: string;
  account: string | null;
  key_hint: string | null;
  /** true: confirmado con la cuenta (API); false: caché local del launcher. */
  verified: boolean;
  /** Steam Families (solo Steam con la cuenta conectada). */
  family?: FamilyStatus | null;
}

export interface FamilyStatus {
  state: "SYNCED" | "NOT_MEMBER" | "UNSUPPORTED" | "ERROR";
  detail: string;
  count: number | null;
  checked_at: number;
}

export interface LibraryAccounts {
  accounts: AccountStatus[];
  steam_local_accounts: { steam_id: string; persona_name: string; most_recent: boolean }[];
  epic_protocol: boolean;
}

export interface ProviderStatus {
  source: SourceKind;
  label: string;
  presence: { state: "DETECTED"; location: string } | { state: "NOT_DETECTED" };
  games_found: number;
  last_scan_at: number | null;
  warnings: string[];
  error: string | null;
}

export interface SystemMetrics {
  ram_total_bytes: number | null;
  ram_available_bytes: number | null;
  commit_used_bytes: number | null;
  commit_limit_bytes: number | null;
  commit_limit_enforced: boolean;
  gpu_dedicated_used_bytes: number | null;
  disk: { path: string; free_bytes: number; total_bytes: number } | null;
  commit_peak_bytes?: number | null;
  system_cache_bytes?: number | null;
  pagefile?: PagefileInfo | null;
}

export interface PagefileInfo {
  system_managed: boolean | null;
  configured_max_bytes: number | null;
  current_bytes: number | null;
  volume_free_bytes: number | null;
  /** Estimación, nunca garantía. */
  growth_estimate_bytes: number | null;
}

export interface MetricsSnapshot {
  system: SystemMetrics;
  quick_resume: { engine_available: boolean; max_native_suspended: number | null; deep: boolean; platform: string; pressure: Pressure };
}

export interface AgentInfo {
  version: string;
  protocol: number;
  pid: number;
  platform: string;
  data_dir: string;
  scanning: boolean;
}

export type TargetKind = "EXECUTABLE" | "SHORTCUT" | "SCRIPT" | "URI" | "UNSUPPORTED";

export interface TargetInfo {
  kind: TargetKind;
  exists: boolean;
  suggested_name: string | null;
  script_preview: string | null;
  needs_confirmation: boolean;
  message: string | null;
}

export interface CustomGameInput {
  name: string;
  target: string;
  args: string;
  working_dir: string | null;
  source_override: SourceKind | null;
  cover_path: string | null;
  confirm_script: boolean;
  confirm_uri: boolean;
}

export interface GamePatch {
  name?: string;
  reset_name?: boolean;
  source_override?: SourceKind;
  reset_source?: boolean;
  favorite?: boolean;
  hidden?: boolean;
}

export type NovaRequest =
  | { method: "agent_info" }
  | { method: "library_list"; params: { include_hidden: boolean } }
  | { method: "library_scan" }
  | { method: "library_sync"; params: { force: boolean } }
  | { method: "library_accounts" }
  | { method: "steam_connect"; params: { steam_id: string; api_key: string | null } }
  | { method: "steam_disconnect" }
  | { method: "epic_library_enabled"; params: { enabled: boolean } }
  | { method: "game_install"; params: { id: string } }
  | { method: "game_get"; params: { id: string } }
  | { method: "game_launch"; params: { id: string } }
  | { method: "game_open_folder"; params: { id: string } }
  | { method: "game_update"; params: { id: string; patch: GamePatch } }
  | { method: "game_set_cover"; params: { id: string; path: string } }
  | { method: "game_remove"; params: { id: string } }
  | { method: "custom_inspect"; params: { target: string } }
  | { method: "custom_add"; params: { input: CustomGameInput } }
  | { method: "custom_update"; params: { id: string; input: CustomGameInput } }
  | { method: "providers_status" }
  | { method: "metrics_snapshot" }
  | { method: "sessions_list" }
  | { method: "quick_resume_state" }
  | { method: "session_suspend"; params: { id: string } }
  | { method: "session_resume"; params: { id: string } }
  | { method: "session_close"; params: { id: string; confirm: boolean } }
  | { method: "session_discard"; params: { id: string; confirm: boolean } }
  | { method: "session_force_close"; params: { id: string; confirm: boolean } }
  | { method: "qr_cancel" }
  | { method: "session_focus"; params: { id: string } }
  | { method: "session_events"; params: { id: string } }
  | { method: "switch_to"; params: { game_id: string; confirm_qr0: boolean } }
  | { method: "switcher_show" }
  | { method: "qr_set_max_suspended"; params: { value: number } }
  | { method: "qr_set_deep"; params: { enabled: boolean } }
  | { method: "qr_set_resource_profile"; params: { profile: ResourceProfile } }
  | { method: "qr_set_never"; params: { game_id: string; never: boolean } }
  | { method: "qr_set_window_mode"; params: { game_id: string; mode: WindowMode } }
  | { method: "power_state" }
  | { method: "volume_get" }
  | { method: "volume_set"; params: { level?: number; delta?: number; muted?: boolean } }
  | { method: "startup_config" }
  | { method: "startup_set"; params: { mode: StartupMode } }
  | { method: "system_hibernate"; params: { confirm: boolean } }
  | { method: "qr_reset_game_compat"; params: { game_id: string } }
  | { method: "qr_game_compat"; params: { game_id: string } }
  | { method: "switcher_config" }
  | { method: "switcher_set_hotkey"; params: { accelerator: string } }
  | { method: "pad_combo_config" }
  | { method: "pad_combo_set"; params: { combo: { enabled: boolean; buttons: number; hold_ms: number; action: "HUB" | "SWITCHER" } } };

export type NovaEvent =
  | { kind: "library_changed" }
  | { kind: "scan_started" }
  | { kind: "scan_finished"; providers: ProviderStatus[] }
  | { kind: "library_accounts_changed"; accounts: AccountStatus[] }
  | { kind: "game_launched"; id: string }
  | { kind: "session_changed"; id: string }
  | { kind: "switcher_requested" }
  | { kind: "hub_requested" }
  | { kind: "agent_notice"; level: string; message: string }
  | { kind: "power_changed"; phase: PowerState["phase"] }
  | { kind: "volume_changed"; level: number; muted: boolean };

export interface ApiError { code: string; message: string; data?: { close_candidate?: CloseCandidate } & Record<string, unknown> }
