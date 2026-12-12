# NOVA Quick Resume 2.0 — Arquitectura propuesta

Estado: **propuesta** (2026-12-02). No hay código nuevo; describe cómo evolucionar lo que existe sin
rehacerlo. Se apoya en `QUICK-RESUME-TECHNICAL-FEASIBILITY.md`.

Principios que no cambian: agente independiente (`nova-agent`), IPC real, sin inyección, sin drivers,
sin tocar anticheat, sin cerrar juegos sin permiso, nada de «restaurado» si no se comprobó.

---

## 1. Modelo de compatibilidad

| Nivel | Nombre en la interfaz | Qué garantiza | Sobrevive al reinicio de NOVA | Sobrevive al reinicio de Windows | Libera |
|---|---|---|---|---|---|
| **QR-1** | «En memoria» | El proceso se congela y se reanuda con el mismo PID. | Sí (ya probado) | **No** → `LOST_REBOOT` | RAM física (profunda); no commit ni VRAM |
| **QR-P** | «Guardado» | Estado en disco con integridad comprobada que un adaptador carga en un proceso nuevo con confirmación. | Sí | **Sí** | Todo (el proceso se cierra) |
| **QR-E** | «Guardado (emulador)» | Subtipo de QR-P cuyo adaptador es un emulador. | Sí | Sí | Todo |
| **QR-0** | «Sin Quick Resume» | Nada. Cambiar exige confirmación y cerrar es decisión del usuario. | — | — | — |

QR-E pasa a ser un caso de QR-P. Un futuro adaptador cooperativo (un juego que ofrezca guardar y
reanudar) sería otro QR-P. No existe QR-P para juegos nativos sin cooperación.

---

## 2. Componentes

```
nova-ui (Tauri/React) ──IPC──► nova-agent
                                 ├─ SessionEngine (existente: estados, vigilancia, admisión)
                                 ├─ CapabilityProbe (nuevo, solo lectura)
                                 ├─ StrategySelector (nuevo)
                                 ├─ ResumeAdapter (nuevo trait)
                                 │    ├─ NativeSuspend      → QR-1 (nova-restore actual)
                                 │    ├─ RetroArchAdapter   → QR-E (existente, se adapta al trait)
                                 │    ├─ PineAdapter        → QR-E (PCSX2; prototipo P3)
                                 │    ├─ CooperativeAdapter → QR-P (interfaz, sin implementaciones)
                                 │    └─ NoResume           → QR-0
                                 ├─ CheckpointStore (nuevo: manifiestos + integridad)
                                 └─ ResourceMonitor (existente: RAM, commit, VRAM, compartida)
```

### 2.1 CapabilityProbe (solo lectura)
Produce, por juego y por sesión, un `CapabilityReport`:

| Campo | Cómo se obtiene | Notas |
|---|---|---|
| `anticheat` | Señales actuales de `compat.rs` (carpeta, procesos del árbol, ruta del proveedor) | Si hay señal → QR-0 y **no se abre nada más** del proceso. |
| `elevated` | `is_elevated` (existente) | Elevado → QR-0 (NOVA no se eleva). |
| `emulator` | Perfil de emulador del juego (`EmuProfile`) | Activa adaptadores QR-E. |
| `savestate_supported` | `.info` del núcleo (`savestate = "true"`) y *quirks* | `SINGLE_SESSION` → solo QR-1. |
| `graphics_api` | Módulos cargados (`d3d11.dll`, `d3d12.dll`, `vulkan-1.dll`, `opengl32.dll`) | Solo informativo; se consulta **solo si no hay anticheat**. No cambia el nivel. |
| `cooperative` | Manifiesto declarado por el usuario/adaptador | Vacío hoy. |
| `measured` | Pico de commit, VRAM, tiempos de suspensión/reanudación | Ya en `qr_measurements`. |

### 2.2 StrategySelector
Regla fija y explicable:
1. `anticheat` o `elevated` → **QR-0**.
2. Adaptador QR-P disponible y verificado (`readiness` OK) → **QR-P/QR-E**.
3. Suspensión segura posible → **QR-1** (profunda según ajuste).
4. Resto → **QR-0**.
El usuario puede bajar de nivel (p. ej. forzar QR-1 en un emulador), nunca subir.

### 2.3 Interfaz `ResumeAdapter` (Rust, propuesta)

```rust
pub trait ResumeAdapter: Send + Sync {
    fn id(&self) -> &'static str;                       // "native", "retroarch", "pine-pcsx2"
    fn tier(&self) -> Tier;                             // QR1 | QRE | QRP | QR0
    fn readiness(&self, game: &GameCtx) -> Readiness;   // por qué sí / por qué no
    fn park(&self, s: &SessionCtx) -> Result<Parked, AdapterError>;      // suspender o guardar+cerrar
    fn resume(&self, s: &SessionCtx, p: &Parked) -> Result<ResumeProof, AdapterError>;
    fn discard(&self, s: &SessionCtx, p: &Parked) -> Result<(), AdapterError>; // solo tras verificar copia
}

pub enum Parked {
    InMemory(SuspendReceipt),          // QR-1: identidad de procesos + mediciones
    Persisted(CheckpointManifest),     // QR-P/QR-E: estado en disco
}

pub struct ResumeProof {               // nada de «restaurado» sin prueba
    pub threads_resumed: bool,         // QR-1
    pub window_responsive: bool,
    pub render_activity: Option<bool>, // motor 3D activo (PDH)
    pub load_confirmed_by: Option<String>, // QR-E: «log: Loaded state from slot #1», respuesta PINE…
    pub elapsed_ms: u64,
}
```

`NativeSuspend` envuelve `ProcessController::suspend_tree/resume` sin cambiar su lógica.
`RetroArchAdapter` envuelve `emulators/retroarch.rs` (`launch_spec`, `load_state`,
`log_confirms_load`).

---

## 3. CheckpointStore

Ubicación: `%LOCALAPPDATA%\NOVA\checkpoints\<session-id>\`.

```
manifest.json      # ver abajo
state.bin          # o el archivo que produzca el emulador (state1, p2s…)
preview.png        # opcional, si el emulador lo genera
```

`manifest.json`:
```json
{
  "version": 1,
  "session_id": "…",
  "game_id": "…",
  "adapter": "retroarch",
  "adapter_version": "1.18.0",
  "core": "genesis_plus_gx", "core_version": "…",
  "content_sha256": "…",
  "state_file": "state.bin",
  "state_sha256": "…",
  "state_bytes": 1647,
  "created_at": "2026-12-02T…Z",
  "boot_id": "…",
  "verified_at": "…"
}
```

Reglas:
- Se escribe en un directorio temporal y se renombra al final (atómico).
- Antes de cargar: comprobar hash, versión del adaptador y del núcleo, y hash del contenido. Si algo
  no coincide → `CORRUPT` o `INCOMPATIBLE`, nunca se carga.
- **Nunca** se borra un checkpoint sin verificar su integridad y que exista otro recuperable o que el
  usuario lo confirme (regla del proyecto).
- Permisos: carpeta del usuario; no se comparte por red.

---

## 4. Máquina de estados

```
LAUNCHING ─► RUNNING ─► CAPTURING ─┬─► SUSPENDED (QR-1) ─► RESTORING ─► RUNNING
                                   └─► SAVED (QR-P)     ─► RESTORING ─► RUNNING
SUSPENDED ── reinicio de Windows ─► FAILED(LOST_REBOOT)
SUSPENDED ── proceso muere       ─► FAILED(LOST)
SAVED     ── hash incorrecto     ─► FAILED(CORRUPT)
SAVED     ── versión distinta    ─► FAILED(INCOMPATIBLE)   (nuevo)
RESTORING ── sin confirmación    ─► FAILED(RESTORE_FAILED) (el estado SAVED se conserva)
cualquier ── usuario cierra      ─► ENDED
```

Cambios respecto a la Fase 4: `SAVED` ya sobrevive a reinicios (`reconcile` en
`nova-engine/src/quick_resume.rs` lo conserva si el archivo existe y lo marca `CORRUPT` si falta).
Falta que al arrancar compruebe también hash y versiones (hoy solo comprueba que el archivo existe;
el hash se verifica al cargar), y se añade `INCOMPATIBLE`.

---

## 5. Flujos

**Cambiar de juego A (QR-1) a B (QR-E guardado):**
1. UI → `switch_to(B)`.
2. Admisión: margen de commit y reserva de B.
3. `NativeSuspend.park(A)` → recibo + mediciones → `SUSPENDED`.
4. `RetroArchAdapter.resume(B)` → proceso nuevo, `LOAD_STATE`, confirmación por log → `RUNNING`.
5. Si 4 falla: B queda `SAVED` (intacto) y A se reanuda (*rollback* del cambio).

**Reinicio de Windows:** `reconcile` al arrancar → QR-1 a `LOST_REBOOT` (ya implementado); QR-P
intactos tras verificar el manifiesto (hoy: presencia del archivo).

---

## 6. Errores

| Código | Cuándo | Mensaje al usuario |
|---|---|---|
| `ANTICHEAT` | Señal de anticheat | «Este juego usa anticheat; NOVA no lo pausa.» |
| `ELEVATED` | Proceso elevado | «El juego corre como administrador; NOVA no lo pausa.» |
| `RESOURCES` | Sin margen de commit | «No cabe otro juego en memoria. Cierra uno.» |
| `ADAPTER_NOT_READY` | Falta núcleo, comandos de red, PINE desactivado | Causa concreta y cómo activarlo. |
| `CORRUPT` / `INCOMPATIBLE` | Manifiesto | «El guardado no coincide; no se cargó.» |
| `RESTORE_UNCONFIRMED` | Sin prueba de carga | «No se pudo confirmar la carga; el guardado sigue a salvo.» |

---

## 7. Recursos y seguridad

- Métricas: *working set* antes de minimizar y tras recortar, commit, VRAM dedicada y compartida por
  proceso (PDH), con «desplazada» en vez de «liberada».
- Sockets de adaptadores solo en `127.0.0.1`; puertos por configuración del emulador, no arbitrarios.
- Configuración de emuladores siempre por archivo añadido (`--appendconfig`) o parámetros de línea de
  comandos; nunca se reescribe la configuración del usuario.
- Sin `OpenProcess` con permisos de lectura de memoria sobre juegos con señal de anticheat.

## 8. Integración con la interfaz

- Insignia por juego: «En memoria», «Guardado», «Guardado (emulador)», «Sin Quick Resume», con el
  motivo al pasar el ratón.
- En sesiones QR-1: «Se perderá al reiniciar Windows».
- Detalles avanzados (existentes): RAM, commit, VRAM, compartida, tiempos.
