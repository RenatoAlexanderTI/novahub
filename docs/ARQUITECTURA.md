# NOVA HUB — Arquitectura (Fase 1)

## 0. Estado del entorno inspeccionado

Revisión del 2026-12-02 (inicio de Fase 2), hecha leyendo las carpetas del PC (sin terminal):

| Elemento | Estado |
|---|---|
| Node.js / npm | Instalado (`C:\Program Files\nodejs`) |
| WebView2 | Instalado (`EdgeWebView`) |
| Rust / Cargo | **No instalado** (no existen `~\.cargo` ni `~\.rustup`) |
| MSVC Build Tools | **No instalado** (no existe `Microsoft Visual Studio`) |
| Steam | `C:\Program Files (x86)\Steam` |
| Anticheat presentes en el equipo | Riot Vanguard, EasyAntiCheat (EOS), BattlEye — relevantes para Fase 5 |

Instalación y verificación: [SETUP.md](SETUP.md) y `scripts/check-env.ps1`.

| Skills | Estado |
|---|---|
| Diseño | `frontend-design`, `ui-ux-pro-max`, `design-system`, `ui-styling`, `impeccable`, `apple-design`, `brand`, `design-taste-frontend`, `pick-ui-library` |
| Animación | `animate`, `animation-vocabulary`, `animation-performance`, `choreograph`, `gestures`, `improve-animations`, `find-animation-opportunities`, `review-animations` |

## 1. Principios

1. **El motor no conoce la UI.** Toda la lógica de procesos vive en Rust, independiente de React y Tauri.
2. **Biblioteca y Quick Resume son dominios separados** ([ADR-0001](adr/0001-biblioteca-vs-quick-resume.md)).
3. **Nada simulado.** Cada estado y cada número que ve el usuario sale de una medición o de un hecho.
4. **Fallo aislado.** Un proveedor o una sesión que falla no tumba el resto.
5. **Bajo consumo en segundo plano.** Objetivo del agente en reposo: < 1 % CPU, < 50 MB RAM.
6. **Seguridad primero.** Sin inyección, sin evasión de anticheat/DRM, sin drivers de kernel,
   sin modificar ejecutables, sin leer credenciales.

## 2. Procesos (propuesta recomendada, ver D2)

```
┌──────────────────────────────┐        ┌────────────────────────────────────┐
│  NOVA HUB (Tauri 2)          │        │  nova-agent (servicio de usuario)  │
│  ┌────────────────────────┐  │  IPC   │                                    │
│  │ WebView2 · React · TS  │◄─┼────────┼─► nova-engine (orquestador)        │
│  └────────────────────────┘  │ named  │    ├─ Library  (providers, launch) │
│  src-tauri: adaptador fino   │ pipe   │    ├─ Sessions (suspend/restore)   │
│  (comandos ↔ IPC)            │        │    ├─ Memory   (métricas)          │
└──────────────────────────────┘        │    ├─ Storage  (cuotas, checkpoints)│
┌──────────────────────────────┐        │    └─ Hotkeys + mando (Switcher)   │
│  NOVA Switcher (ventana      │◄───────┤                                    │
│  flotante Tauri, siempre     │        │  SQLite (nova.db)                  │
│  precargada, oculta)         │        └────────────────────────────────────┘
└──────────────────────────────┘
```

Por qué un agente separado: si el usuario cierra la ventana de NOVA, las sesiones suspendidas, el
atajo global y el mando siguen funcionando, y la WebView (que es lo que más memoria consume) se
puede liberar. El agente corre **sin privilegios de administrador**.

## 3. Workspace de Rust

```
nova-hub/
├─ Cargo.toml                 (workspace)
├─ crates/
│  ├─ nova-core/              dominio puro: library::Game, sessions::Session, IDs, errores, eventos. Sin I/O ni Windows.
│  ├─ nova-database/          SQLite (rusqlite, migraciones), LibraryRepo y SessionRepo separados.
│  ├─ nova-detection/         utilidades de lectura: VDF/ACF, JSON, registro, rutas conocidas.
│  ├─ nova-providers/         un módulo por proveedor implementando GameProvider.
│  ├─ nova-launcher/          lanzar (URI/exe/AUMID) y vincular lanzamiento → PID(s) del juego.
│  ├─ nova-memory/            métricas del sistema y por proceso (RAM, comprometida, WS, VRAM, disco).
│  ├─ nova-restore/           primitivas Win32 de suspender/recortar/reanudar + comprobaciones previas.
│  │                          Único crate con `unsafe` de gestión de procesos.
│  ├─ nova-storage/           directorios, cuotas, integridad (hash) y política de limpieza de checkpoints QR-E.
│  └─ nova-engine/            orquestador: máquina de estados de sesión, políticas, comandos y eventos.
├─ apps/
│  ├─ nova-agent/             binario del agente (usa nova-engine).
│  └─ nova-ui/                Tauri 2 + React + TypeScript (src-tauri = adaptador IPC).
└─ docs/
```

Reglas de dependencia:

- `nova-core` no depende de nadie.
- `nova-ui` **solo** habla con el agente por IPC; no enlaza `nova-engine`.
- `nova-providers` no conoce sesiones; `nova-restore` no conoce proveedores.
- `nova-engine` es el único que combina Biblioteca y Quick Resume.

Librerías previstas: `windows` (crate oficial de Microsoft), `tokio`, `serde`, `rusqlite`
(bundled), `tracing` + `tracing-appender` (logs JSON rotativos), parser VDF (evaluar crate
existente vs. propio, el formato es pequeño), `tauri-plugin-global-shortcut`, XInput vía `windows`
para el mando en el agente.

## 4. Modelo de datos (SQLite)

```sql
-- ===== BIBLIOTECA =====
CREATE TABLE games (
  id              TEXT PRIMARY KEY,          -- UUID propio
  name            TEXT NOT NULL,
  source          TEXT NOT NULL,             -- STEAM | EPIC | XBOX | GOG | … | CUSTOM
  source_id       TEXT,                      -- App ID, AppName, PFN…
  source_override INTEGER NOT NULL DEFAULT 0,-- el usuario cambió el origen
  install_path    TEXT,
  executable      TEXT,
  install_state   TEXT NOT NULL,             -- INSTALLED | NOT_INSTALLED | PATH_MISSING
  favorite        INTEGER NOT NULL DEFAULT 0,
  hidden          INTEGER NOT NULL DEFAULT 0,
  last_played_at  TEXT,
  added_at        TEXT NOT NULL,
  UNIQUE (source, source_id)
);
CREATE TABLE game_launch (
  game_id         TEXT PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
  kind            TEXT NOT NULL,             -- URI | EXECUTABLE | AUMID | SCRIPT
  target          TEXT NOT NULL,
  args_json       TEXT NOT NULL DEFAULT '[]',
  working_dir     TEXT,
  needs_launcher  TEXT NOT NULL DEFAULT 'UNKNOWN'
);
CREATE TABLE game_artwork (
  game_id TEXT REFERENCES games(id) ON DELETE CASCADE,
  kind    TEXT NOT NULL,                     -- COVER | HERO | LOGO | ICON
  path    TEXT NOT NULL,
  origin  TEXT NOT NULL,                     -- LOCAL_CACHE | USER | SERVICE
  PRIMARY KEY (game_id, kind)
);
CREATE TABLE game_compat (
  game_id     TEXT PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
  level       TEXT NOT NULL,                 -- QR1 | QRE | RELAUNCH_ONLY | UNKNOWN
  reasons     TEXT NOT NULL DEFAULT '[]',    -- p. ej. ["ANTICHEAT:EAC"]
  checked_at  TEXT NOT NULL
);

-- ===== QUICK RESUME =====
CREATE TABLE sessions (
  id                 TEXT PRIMARY KEY,
  game_id            TEXT,                   -- sin FK con CASCADE: la sesión sobrevive como huérfana
  source_id          TEXT,
  tier               TEXT NOT NULL,          -- QR1 | QRE
  state              TEXT NOT NULL,          -- RUNNING | CAPTURING | SAVED | SUSPENDED | RESTORING | FAILED | INCOMPATIBLE
  pids_json          TEXT,                   -- árbol de procesos (QR1)
  captured_at        TEXT,
  checkpoint_path    TEXT,                   -- solo QRE
  checkpoint_bytes   INTEGER,                -- solo QRE, medido
  checkpoint_hash    TEXT,                   -- integridad QRE
  ram_freed_bytes    INTEGER,                -- medido; NULL si no se pudo medir
  integrity_state    TEXT,                   -- OK | CORRUPT | UNVERIFIED
  priority           INTEGER NOT NULL DEFAULT 0,
  pinned             INTEGER NOT NULL DEFAULT 0, -- "conservar"
  last_restore_result TEXT,
  orphaned           INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX one_live_session_per_game
  ON sessions(game_id) WHERE state IN ('RUNNING','CAPTURING','SUSPENDED','SAVED','RESTORING');

CREATE TABLE session_events (
  id         INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  at         TEXT NOT NULL,
  from_state TEXT, to_state TEXT,
  detail     TEXT
);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
```

## 5. Máquina de estados de una sesión

```
            launch
  (nada) ──────────► RUNNING ──"guardar y cambiar"──► CAPTURING ──ok──► SUSPENDED (QR1)
                        ▲                                  │            SAVED     (QRE)
                        │                                  └─preflight falla─► INCOMPATIBLE
                        │                                                      (el juego sigue RUNNING)
                        └──────── ok ── RESTORING ◄── "continuar" ── SUSPENDED / SAVED
                                           │
                                           └─ fallo ─► FAILED (motivo + opción de relanzar)
  SUSPENDED ── PID desaparece (reinicio, cierre) ──► FAILED: proceso terminado
```

Desde 2026-12-03 existe también `CLOSING` (RUNNING/SUSPENDED/FAILED → CLOSING → ENDED, o vuelta a
RUNNING si el juego no se cierra). Las transiciones válidas están en
`SessionState::can_transition_to`. Ver [QUICK-RESUME.md](QUICK-RESUME.md#quick-resume-hoy-2026-12-03).

## 6. Contrato IPC (agente ↔ UI)

Comandos: `library.list`, `library.scan`, `library.add_custom`, `library.update`,
`library.remove`, `game.play`, `session.list`, `session.save_and_switch`, `session.resume`,
`session.discard`, `session.pin`, `metrics.snapshot`, `settings.get/set`, `providers.status`.

Eventos: `library.changed`, `scan.progress`, `session.state_changed`, `metrics.tick` (solo con
UI visible, 1 Hz), `provider.error`.

Formato: JSON con versión de protocolo; errores tipados con código + mensaje para el usuario.

## 7. Políticas de memoria y almacenamiento

- Límite de sesiones suspendidas (defecto **1** en 16 GB RAM / 8 GB VRAM; configurable).
- Límite de almacenamiento para checkpoints QR-E y directorio configurable.
- Prioridad y "conservar" (pinned) por sesión.
- Limpieza automática: solo sesiones no fijadas, de menor prioridad y más antiguas; **antes de
  borrar un checkpoint QR-E se verifica su hash** y, si la política lo exige, que exista otra copia
  válida. Si no se cumple, no se borra y se avisa.

## 8. NOVA Switcher

- Ventana Tauri precargada y oculta → aparece en < 100 ms.
- Muestra: en ejecución, sesiones recuperables, recientes. Acciones: Continuar · Abrir · Guardar y cambiar.
- Teclado, ratón y mando (XInput leído por el agente, ya que la API Gamepad del WebView solo
  funciona con la ventana enfocada).
- **Atención al atajo:** `ALT+SPACE` ya lo usa Windows para el menú de ventana y PowerToys Run lo
  trae por defecto. Ver decisión D5.
- El botón Xbox/Guide lo reserva Game Bar; no se captura.
- Sobre un juego en pantalla completa exclusiva una ventana no puede superponerse: el Switcher
  minimiza el juego primero.

## 9. Dirección visual (para Fase 2)

De la referencia se toman **principios**, no la interfaz: fondo oscuro con tinte, tarjetas
horizontales grandes con arte a sangre, insignia de origen discreta en la esquina, una sola acción
flotante, navegación lateral mínima. Se descarta la columna de amigos (requeriría acceder a cuentas
de los launchers, excluido por seguridad). La identidad propia de NOVA (color, tipografía,
movimiento) se define en Fase 2 con las skills de diseño disponibles.

Navegación propuesta: **Inicio** · **Biblioteca** · **Quick Resume** · Ajustes, y abajo el estado
de memoria/almacenamiento con datos medidos.

## 10. Decisiones aprobadas (2026-12-02)

| # | Decisión | Resultado | ADR |
|---|---|---|---|
| **D1** | Alcance de Quick Resume | QR-1 (suspensión en memoria mientras el proceso vive) + QR-E (save states de emuladores). Condiciones: RAM residente ≠ memoria comprometida; nunca afirmar que QR-1 libera VRAM; avisar que las sesiones nativas se pierden al reiniciar; máximo inicial **1** sesión nativa suspendida (revisado: límite automático por recursos y perfiles, [0009](adr/0009-limite-automatico-y-perfiles.md)) | [0002](adr/0002-alcance-quick-resume.md) |
| **D2** | Topología | NOVA Agent independiente; mantiene Switcher, atajos y sesiones con la ventana cerrada; sin administrador | [0003](adr/0003-nova-agent.md) |
| **D3** | Suspensión | `NtSuspendProcess` experimental tras `ProcessController`. **Sin** fallback automático a `SuspendThread` en juegos reales. Suspensión todo-o-nada con rollback; si no es segura → `Incompatible` | [0004](adr/0004-process-controller.md) |
| **D4** | Portadas | Locales por defecto; servicio externo opcional con API key del usuario guardada en Windows Credential Manager | [0005](adr/0005-portadas.md) |
| **D5** | Atajo | `CTRL+ALT+SPACE`, configurable, con detección de conflictos | [0006](adr/0006-atajo-switcher.md) |

## 10.1 Ajustes al workspace aprobados en Fase 2

- **`nova-ipc`** (crate nuevo): protocolo versionado agente ↔ clientes y transporte de socket local.
  Se separa de `nova-core` para que el dominio siga sin I/O.
- **`apps/nova-devbridge`** (solo desarrollo, no se distribuye): puente HTTP en `127.0.0.1:5174` que
  permite abrir la UI en un navegador contra un agente real (`npm run dev:browser`).

## 10.2 Canales de comunicación

| Cliente | Canal | Puerto |
|---|---|---|
| Ventana Tauri | `invoke` → capa Rust → named pipe `\\.\pipe\nova-agent-v1` | ninguno |
| Navegador (desarrollo) | `/rpc`, `/events`, `/art` → Vite :1420 → `nova-devbridge` → named pipe | 127.0.0.1:5174 |

El agente nunca escucha en TCP. Diagnóstico del fallo de arranque en Windows y su corrección:
[DIAGNOSTICO-AGENTE.md](DIAGNOSTICO-AGENTE.md).

## 11. Plan de fases con puertas de calidad

| Fase | Entregable | Puerta para avanzar |
|---|---|---|
| 1 | Esta documentación | Aprobación de D1–D5 |
| 2 | Proyecto Tauri + identidad + biblioteca con datos reales de **Custom** y **Steam** | Compila, tests de dominio y repos, revisión visual con capturas |
| 3 | Resto de proveedores (por nivel de confianza A → B → C) | Tests con fixtures reales de cada formato; un proveedor ausente no rompe nada |
| 4 | Switcher, atajos, mando | Latencia de apertura medida; funciona con teclado, ratón y mando |
| 5 | PoC QR-1 en el banco de pruebas → motor real → QR-E | Criterios de [QUICK-RESUME.md §7](QUICK-RESUME.md) |
| 6 | Optimización | Agente < 1 % CPU y < 50 MB en reposo; sin fugas tras 50 ciclos |

**Ningún botón se publica sin su funcionalidad.** Si una función de Quick Resume no está lista, el
botón no aparece (no se deja deshabilitado "próximamente").

## 12. Estado de la Fase 2 (2026-12-02)

### Construido

| Componente | Estado |
|---|---|
| Workspace Rust (10 crates + 3 apps) | Compila; 35 tests pasan; `clippy` sin avisos |
| `nova-agent` | Instancia única, IPC por socket local, escaneo inicial, cierre por inactividad (30 s sin clientes), logs JSON rotativos |
| Steam | `libraryfolders.vdf` (formato nuevo y antiguo) + `appmanifest_*.acf` + arte de `librarycache` (plano y por carpetas); estados instalado / no instalado / carpeta no encontrada; detección de anticheat en la carpeta |
| Juegos personalizados | `.exe` (firma MZ), `.lnk`, `.bat/.cmd` (vista previa + confirmación + argumentos sin metacaracteres), URI (lista permitida, bloqueados `file:` y similares, desconocidos con confirmación); editar, cambiar origen, portada propia, eliminar |
| Persistencia | SQLite con migraciones versionadas, WAL, transacción por escaneo; probada reabriendo la base |
| UI (Tauri 2 + React) | Inicio, Biblioteca (cuadrícula/lista, búsqueda, filtros por plataforma/estado/favoritos, orden), Detalle, Quick Resume (informativa, sin simulación), Ajustes; teclado, ratón y mando; métricas medidas |
| Adaptador Tauri | Arranca el agente si no está, reenvía peticiones y eventos, sirve arte por `nova-art` — verificado con la app real en Linux (Xvfb) |

### Verificado y pendiente de verificar

- **Verificado en este entorno (Linux):** tests, compilación de la app Tauri, ejecución real de la
  ventana, autoarranque del agente, eventos en vivo, protocolo `nova-art`.
- **Código Windows verificado solo por tipos** (`--cfg nova_check_windows`): lectura del registro y
  métricas de memoria/disco. El entorno no pudo descargar la librería estándar de Windows para
  compilar contra el target real.
- **Pendiente en tu PC:** instalar Rust y MSVC Build Tools, compilar y ejecutar con tu instalación
  real de Steam (`docs/SETUP.md`).

### Fuera de la Fase 2 (sin botones ni simulaciones)

Quick Resume (Fase 5), Switcher y atajo global (Fase 4), resto de proveedores y servicio de portadas
(Fase 3), bandeja del sistema e inicio con Windows (Fase 4).

## 13. Estado de la Fase 3 (2026-12-02)

Construido: motor de sesiones (estados, historial, vigilante, reconciliación), QR-1 integrado,
QR-E con RetroArch verificable, QR-0, Switcher (atajo global, ventana, bandeja, UI con teclado,
ratón y mando), vista Quick Resume real, memoria/presión/VRAM. Detalle, pruebas y limitaciones en
[FASE3.md](FASE3.md); decisiones en [ADR-0007](adr/0007-motor-sesiones-y-switcher.md).

Protocolo IPC: nuevas peticiones `quick_resume_state`, `session_suspend`, `session_resume`,
`session_close`, `session_discard`, `session_events`, `switch_to`, `switcher_show`,
`switcher_config`, `switcher_set_hotkey`, `qr_set_max_suspended`, `qr_reset_game_compat`; eventos
`session_changed` y `switcher_requested`; `subscribe` indica si el cliente es la interfaz.
Base de datos: migración v2 (sesiones).

## 14. Integración basada en Scarlett (2026-12-03)

- Peticiones IPC nuevas: `session_force_close` (exige `confirm`) y `qr_cancel`.
- `ApiError.data` puede llevar `close_candidate`.
- `quick_resume_state` añade `capacity`, `commit_trend_per_min`, `nova_commit_bytes` y, por sesión,
  `lifecycle`, `private_ws` y `cpu_ms_while_suspended`.
- Base de datos: migración v4.
- Detalle en [SCARLETT-NOVA-INTEGRATION.md](SCARLETT-NOVA-INTEGRATION.md) y pruebas en
  [QUICK-RESUME-TESTING.md](QUICK-RESUME-TESTING.md).

## 15. NOVA HUB 2.0 (2026-12-18)

Plan, investigación y clasificación de alternativas en
[NOVA-2-IMPLEMENTATION-PLAN.md](NOVA-2-IMPLEMENTATION-PLAN.md). Resumen:

- **QR-S**: continuidad ante suspensión/hibernación/apagado de Windows con reconciliación por
  identidad y diario de energía ([ADR-0008](adr/0008-continuidad-energia-qr-s.md)).
- **QR-E de PCSX2 por PINE** (`nova-restore/src/emulators/{pine,pcsx2}.rs`,
  [ADR-0010](adr/0010-pcsx2-pine.md)): guardar en una ranura propia, copia verificada, restaurar con
  `-statefile` y confirmar por PINE.
- **Activación controlada** (`nova-engine/src/window_mode.rs`, [ADR-0011](adr/0011-activacion-controlada.md)):
  modo de foco y overlay por juego para juegos que no toleran que otra ventana se active encima.
- **Botón «Hibernar»**: `system_hibernate` (confirmación obligatoria, `SetSuspendState` con
  `SeShutdownPrivilege`) para conservar los juegos en memoria al apagar el equipo.
- **QR-P para emuladores**: almacén de checkpoints con manifiesto, sha256 y reparación
  (`nova-restore/src/checkpoint.rs`).
- **Integración con Windows**: inicio con Windows (clave `Run` del usuario), volumen (Core Audio),
  bandeja con estado, arranque `--tray`, notificación de energía en el agente.
- **Recursos**: perfiles `BALANCED`/`PERFORMANCE`/`CAPACITY` ([ADR-0009](adr/0009-limite-automatico-y-perfiles.md)).
- **Seguridad del canal**: DACL del named pipe (usuario + SYSTEM) y `AllowSetForegroundWindow`
  solo para la interfaz suscrita.
- **Protocolo IPC 2**: `qr_set_never`, `power_state`, `volume_get`, `volume_set`,
  `startup_config`, `startup_set`, `qr_set_resource_profile`; eventos `power_changed` y
  `volume_changed`; el cliente comprueba la versión al conectar (`PROTOCOL_MISMATCH`).
- **Base de datos**: migración v9 (`sessions.continuity`, `sessions.continuity_at`, `power_events`).
- **SQLite en código asíncrono (AR1)**: `with_db` recibe un cierre síncrono, así que el candado no
  cruza ningún `.await`; un pánico dentro de una consulta ya no deja la base bloqueada.
- **Calidad**: CI en `.github/workflows/ci.yml`, `rustfmt.toml`, E2E `scripts/e2e-browser.mjs`,
  laboratorio de energía `scripts/verify-power.ps1`.

## 16. NOVA QR-X Engine e interfaz 4.0 (2026-12-18)

- **QR-X** une QR1, la continuidad al hibernar y QRE bajo una máquina de estados pública, con
  inventario de seguridad, huella del entorno, validación tras reanudar y estados guardados:
  [arquitectura](QR-X-ENGINE-ARCHITECTURE.md) e [implementación](QR-X-ENGINE-IMPLEMENTATION.md).
- **Base de datos:** migración v10 (`sessions.qrx_fault`, `s4_cycles`, `saved_states`).
- **IPC:** `qrx_game`, `s4_confirm`, `session_accept_environment`, `state_save`, `state_restore`,
  `state_rename`, `state_delete`, `qre_set_autosave`; evento `qrx_changed`.
- **Interfaz 4.0 «Aurora»:** [QR-X-UI-ARCHITECTURE.md](QR-X-UI-ARCHITECTURE.md).
- **Pendiente de equipo real:** [validación con hibernación](QR-X-S4-VALIDATION.md) y
  [matriz de compatibilidad](QR-X-COMPATIBILITY-MATRIX.md).

## 17. Laboratorio de VRAM (2026-12-18, experimental)

- Mide si Windows saca de la tarjeta la VRAM de un proceso suspendido. Desactivado de fábrica; Quick
  Resume no lo usa. [Arquitectura](QRX_GPU_PRESSURE_ARCHITECTURE.md).
- **Proceso aparte** `nova-gpu-lab`; el agente solo lo abre, lo lee y lo cancela.
- **IPC:** `gpu_lab_state`, `gpu_lab_set_policy`, `gpu_lab_run`, `gpu_lab_cancel`; evento
  `gpu_lab_changed`. Sin migraciones.
- **Sin demostrar:** que Windows mueva esa memoria
  ([mediciones](QRX_GPU_PRESSURE_BENCHMARKS.md)).
