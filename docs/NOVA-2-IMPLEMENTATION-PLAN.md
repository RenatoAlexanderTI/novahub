# NOVA HUB 2.0 — Plan de implementación y conclusiones de investigación

Fecha: 2026-12-18 · Rama: `claude/nice-carson-l1yad9` · Decisiones del propietario:
persistencia **SISTEMA**, interfaz **AMBAS** (Hub + Switcher), alcance **RESUME**.

Este documento separa en cada punto lo **implementado**, lo **probado en Linux** (procesos reales),
lo **compilado para Windows** (`x86_64-pc-windows-gnu`, enlazado con MinGW) y lo **validado en
Windows real**. En este ciclo no hubo un escritorio Windows interactivo: lo único ejecutado en
Windows real son las pruebas automáticas de la CI (Windows Server 2025, §8). La suspensión,
hibernación y apagado reales (también el botón «Hibernar»), Core Audio, la clave Run y la bandeja
siguen pendientes (§9).

---

## 1. La pregunta: ¿puede Quick Resume ser técnicamente igual al de Xbox?

**No para juegos nativos de Windows, y NOVA no lo promete.** Lo que sí es posible está implementado
y se nombra con niveles distintos (§4).

Xbox Series ejecuta cada juego en una partición de un hipervisor (el «Game OS», una VM ligera con
su propio núcleo). Quick Resume guarda **la partición entera** (memoria del invitado, estado de la
GPU virtualizada y de los dispositivos) en el SSD y la restaura después. Funciona porque:

1. el juego no comparte núcleo con nada: su estado completo está dentro de la partición;
2. la consola controla el hardware y el controlador de la GPU, y sabe serializar su estado;
3. las APIs del juego (GDK) incluyen eventos de suspensión que el juego debe respetar
   (certificación);
4. no hay anticheats de terceros ni drivers ajenos.

En Windows de escritorio un juego es un proceso más del sistema anfitrión:

- comparte el núcleo: tiene *handles* a objetos del kernel (archivos, secciones, eventos, sockets,
  ALPC, drivers de anticheat y de periféricos) que no se pueden serializar desde fuera ni recrear
  con la misma identidad en otro arranque;
- el estado de la GPU (contextos D3D11/D3D12/Vulkan, montones de descriptores, memoria de vídeo
  gestionada por WDDM) pertenece al controlador; no existe una API para volcarlo y restaurarlo
  en un proceso nuevo;
- no existe un equivalente de CRIU (checkpoint/restore de procesos) para Windows;
  `PssCaptureSnapshot` clona un proceso **para diagnóstico** (minidumps), no para restaurarlo;
- los anticheats (EAC, BattlEye, Vanguard…) detectan y castigan la manipulación de procesos.

Ejecutar los juegos dentro de una VM (Hyper-V con GPU-P) acercaría el modelo al de Xbox, pero los
anticheats bloquean las VM, el rendimiento cae y las VM con GPU particionada no admiten guardar
el estado. Por eso queda en la categoría D (§3).

## 2. Energía de Windows: qué sobrevive a qué (base de QR-S)

| Estado | Procesos de usuario | Cómo lo distingue NOVA |
|---|---|---|
| **S3** (suspensión clásica) | Se conservan: mismo PID y misma hora de creación | Evento de energía + identidad intacta |
| **S0ix / Modern Standby** | Se conservan; el *Desktop Activity Moderator* congela las apps de escritorio mientras la pantalla está apagada | Igual que S3 |
| **S4** (hibernación) | Se conservan: la RAM se escribe en `hiberfil.sys` y se restaura | Igual que S3. Windows **no** dice si fue S3 o S4 |
| **Apagar con Inicio rápido** | **Se pierden**: se cierra la sesión del usuario y solo se hiberna el núcleo | El arranque (`GetTickCount64`) puede no cambiar: por eso la **identidad gana** a la heurística de arranque |
| **Apagado completo / reinicio** | Se pierden | Arranque distinto e identidad ausente |

Consecuencias de diseño:

- La única fuente fiable es la **identidad del proceso** (PID + hora de creación comprobados sobre el
  mismo handle, ya existente en `alive(ProcId)`): un PID reutilizado nunca se reanuda.
- Las notificaciones de energía para un proceso sin ventana llegan con
  `PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK)` (powrprof). Las ventanas
  *message-only* no reciben `WM_POWERBROADCAST`, así que no se usan.
- Si la notificación se pierde (o el agente estaba bloqueado), un **salto del reloj** de más de 45 s
  entre dos pasadas del vigilante dispara la misma reconciliación.
- GPU: al suspender/hibernar, WDDM expulsa la memoria de vídeo a RAM y la restaura; los juegos
  normalmente sobreviven. Un juego congelado por NOVA no ejecuta su *present* durante la transición;
  si el controlador declarase el dispositivo perdido, es el juego quien lo gestiona al reanudarse.
  **Requiere validación en Windows** con juegos D3D11/D3D12 reales.

## 3. Alternativas de persistencia, clasificadas

| Cat. | Significado |
|---|---|
| **A** | Implementable y verificable ahora; implementada en este ciclo o antes |
| **B** | Implementable con límites claros; diseñada o parcialmente implementada |
| **C** | Solo investigación o prototipo; no se expone al usuario |
| **D** | No viable para juegos nativos en Windows |
| **E** | Prohibida por las reglas del proyecto |

| Alternativa | Cat. | Estado |
|---|---|---|
| QR1: suspensión en memoria (`NtSuspendProcess`, todo o nada con rollback, ADR-0004) | A | Existente; validada en Windows en ciclos anteriores |
| QR-S: continuidad de QR1 a través de S3/S0ix/S4 con reconciliación por identidad | A | **Implementada**; probada en Linux; compilada para Windows; **pendiente de validar en Windows** (laboratorio §8) |
| QRE: estados guardados de emuladores (RetroArch por comandos de red; PCSX2 por PINE) | A | Existente; **reforzada** con almacén verificado (QR-P) y probada con RetroArch real en Linux |
| QR-P para emuladores: checkpoint con manifiesto, sha256, rotación segura y reparación | A | **Implementada** (`nova-restore/src/checkpoint.rs`) |
| PCSX2 por PINE: guardar en la ranura 99 + `-statefile` al arrancar | A | **Implementado** (§5.7, ADR-0010); probado en Linux contra un PCSX2 simulado; compilado para Windows; **pendiente de validar con PCSX2 real** |
| Botón «Hibernar» en NOVA (`SetSuspendState(TRUE, …)`): conserva todas las sesiones QR1 | A | **Implementado** (§5.6); probado en Linux con un servicio simulado; compilado para Windows; **pendiente de validar en Windows** |
| Congelación por *Job Object* (`JobObjectFreezeInformation`, como PLM de UWP) | C | Alternativa a `NtSuspendProcess`; poco documentada para apps de escritorio |
| `PssCaptureSnapshot` / minidump para restaurar | D | Solo diagnóstico; no restaura un proceso |
| Checkpoint/restore de procesos nativos tras apagar (estilo CRIU) | D | No existe en Windows: handles del kernel, estado de GPU del controlador, ASLR/DRM |
| VM por juego (Hyper-V + GPU-P) con guardado de estado | D | Anticheats, rendimiento y GPU-P sin guardado de estado |
| Inyección de DLL, ganchos de DirectX, serializar memoria del juego | E | Prohibido (no se modifica ni se evade ningún mecanismo de protección) |
| Suspender juegos con anticheat o procesos protegidos/críticos | E | Prohibido; `preflight` los bloquea antes de pedir permisos |

## 4. Niveles que ve el usuario

El agente publica la tabla en `power_state.tiers` y la UI la muestra tal cual (Ajustes → Energía y
continuidad):

| Nivel | Nombre | Sobrevive a |
|---|---|---|
| QR0 | Seguimiento | nada (NOVA no lo suspende: anticheat, incompatibilidad o preferencia) |
| QR1 | En memoria | cambiar de juego, suspensión, hibernación |
| QRE | Estado guardado | lo anterior **y apagar/reiniciar** (solo emuladores con estado verificado) |
| QRS | Hibernación | las sesiones QR1 que Windows conserva al hibernar, comprobadas al volver |
| QRP | Checkpoint de proceso | **no disponible para juegos nativos** (§1) |

## 5. Arquitectura implementada

### 5.1 QR-S: coordinador de recuperación (`nova-engine/src/recovery.rs`)

- `PowerPhase` (`NORMAL`, `SYSTEM_SUSPENDING`, `RECONCILING`) con evento `power_changed`.
- `on_power(Suspending)`: toma el candado de operaciones de procesos (`qr_op`), marca las sesiones
  vivas con continuidad `SYSTEM_SUSPENDED` y lo anota en el diario (tabla `power_events`). El
  agente responde a Windows en ≤ 1,5 s.
- `on_power(Resumed)` y el salto del reloj → `recover(scenario)`: con `qr_op`, comprueba cada sesión
  marcada y aplica `assess_suspended` (función pura y probada): viva → `PRESERVED`; arranque distinto
  → perdida por reinicio; muerta tras una suspensión → perdida con motivo; Inicio rápido → perdida
  con explicación. Nunca se reanuda una sesión cuya identidad no se verifica.
- `reconcile_sessions` (arranque del agente) usa la misma regla: **la identidad gana** a la
  heurística de arranque (antes, un cambio de arranque daba por perdida una sesión viva).
- Diario persistente (`power_events`, últimas 500 entradas) y `power_state` para la UI.
- Agente: `apps/nova-agent/src/power.rs` registra la notificación de energía (powrprof).

### 5.2 QR-P: almacén de checkpoints (`nova-restore/src/checkpoint.rs`)

Correspondencia con los nombres de la directiva:

| Rol de la directiva | Implementación |
|---|---|
| CapabilityProbe | `preflight` + `qr_compat` (por juego) y `nova_memory::power_capabilities()` (sistema) |
| PersistentSessionProvider / ResumeAdapter | `nova_restore::emulators::EmulatorAdapter` (RetroArch y PCSX2) |
| CheckpointStore | `CheckpointStore` en `<datos>/checkpoints/<sesión>/` |
| CheckpointManifest | `CheckpointManifest` (versión, sesión, juego, adaptador, ranura, bytes, sha256, fecha, versión de NOVA) |
| CheckpointValidator | `CheckpointStore::validate` / `latest_valid` (tamaño + sha256; manifiesto actual y anterior) |
| RestoreCoordinator | restauración QRE en `quick_resume.rs`: verifica la copia de trabajo y, si está dañada, la **repara** desde el último checkpoint válido antes de cargar |

Reglas: escritura en temporal + `rename`; el manifiesto anterior pasa a `manifest.prev.json`; un
checkpoint antiguo solo se borra cuando hay **dos** más nuevos verificados («nunca eliminar el último
válido hasta verificar el nuevo»); se exige espacio libre de 2× el tamaño + 256 MB.

### 5.3 Integración con Windows

| Función | Dónde | Notas |
|---|---|---|
| Inicio con Windows (OFF / AGENT / TRAY / HUB) | `nova-engine/src/system.rs` (reglas) + `nova-agent/src/system.rs` (`HKCU\…\Run`, valor `NOVA`) | Por usuario, sin administrador; visible en Aplicaciones de inicio |
| Volumen del sistema | Core Audio: `IMMDeviceEnumerator` → `IAudioEndpointVolume` (COM por vtable) | Volumen maestro del dispositivo predeterminado; sin tocar otros procesos |
| Bandeja | `nova-ui/src-tauri/src/tray.rs` | Abrir, Switcher, juegos suspendidos, Ajustes, estado del agente/sesiones/continuidad; «Salir» no cierra juegos |
| Arranque `--tray` | `nova-ui/src-tauri/src/lib.rs` | Sin ventana; el agente se conecta |
| Energía | `nova-agent/src/power.rs` | `PowerRegisterSuspendResumeNotification` |
| Seguridad del canal | `nova-ipc/src/pipe_security.rs` | DACL: solo el usuario y SYSTEM; red denegada |
| Primer plano | `nova-agent/src/hotkey.rs` | `AllowSetForegroundWindow` solo a los PID de la UI suscrita (antes `ASFW_ANY`) |
| XInput | existente (`src-tauri/src/pad.rs`) | LT/RT ya llegan como `nova-page`; el Switcher los usa para el volumen |

### 5.4 Recursos (Fase E)

`ResourceProfile` en `nova-restore/src/admission.rs`: `BALANCED` (1,5 GB de seguridad),
`PERFORMANCE` (3 GB y +25 % de reserva para el siguiente juego), `CAPACITY` (1 GB, nunca menos).
Solo cambia el margen; las reglas de seguridad (anticheat, procesos del sistema, RAM < 5 %) no
dependen del perfil. Ajuste `qr.resource_profile`.

### 5.5 Estabilización (Fase B)

| Id | Corrección |
|---|---|
| R1 | Cambio de juego: si el destino no arranca, se reanuda el juego que se acababa de suspender (`rollback_switch`) |
| R2 | Primer plano: sin `ASFW_ANY` |
| R3 | Canal IPC con descriptor de seguridad (solo usuario + SYSTEM) |
| R4 | Versión de protocolo comprobada al conectar (`PROTOCOL_MISMATCH`, sustitución ordenada del agente si no hay sesiones) |
| R5 | «No suspender nunca este juego» (`qr.never.<juego>`) |
| T1 | CI (`.github/workflows/ci.yml`) |
| T2 | `rustfmt.toml` + formato aplicado |
| T3 | E2E reproducible: `scripts/e2e-browser.mjs` |
| AR1 | SQLite: el candado nunca cruza un `.await`; se recupera de un pánico en lugar de quedar bloqueado |
| AR2 | Esta documentación, ADR-0008/0009, README y ARQUITECTURA actualizados |

### 5.6 Botón «Hibernar»

Hiberna Windows desde NOVA para que los juegos en memoria (QR1) sigan donde estaban al encender:
la hibernación conserva los procesos, apagar o reiniciar los cierra (§2). Al volver, QR-S comprueba
la identidad de cada sesión como en cualquier otra hibernación.

| Pieza | Dónde | Comportamiento |
|---|---|---|
| Disponibilidad | `nova-agent/src/system.rs` → `IsPwrHibernateAllowed()` | Si no está permitida, el motivo: hibernación desactivada (`powercfg /hibernate on`) o no admitida por el equipo. Se publica en `power_state.hibernate {available, reason}` |
| Hibernar | `nova-agent/src/system.rs` → `SetSuspendState(TRUE, FALSE, FALSE)` | Activa antes `SeShutdownPrivilege` en el token del agente (sin administrador); si la cuenta no tiene ese privilegio, error claro |
| Reglas | `nova-engine/src/system.rs` → `hibernate_system` | 1) sin confirmar devuelve `CONFIRM_HIBERNATE` con el resumen (juegos en memoria, abiertos, guardados); 2) se niega (`BUSY`) si hay una transición de energía o una sesión abriéndose, suspendiéndose, reanudándose o cerrándose; 3) con `qr_op` tomado, anota `HIBERNATE_REQUESTED` y responde **antes** de llamar a Windows (700 ms), porque `SetSuspendState` solo vuelve al despertar; 4) si Windows se niega: `HIBERNATE_FAILED` en el diario y aviso `agent_notice` |
| Interfaz | `HibernateButton.tsx`, `SwitcherApp.tsx`, `SettingsView.tsx` | Quick Resume (cabecera), Switcher (pie) y Ajustes → Energía y continuidad. Siempre con confirmación y el texto del agente; el botón solo aparece si `available` |

No se añadió a la bandeja a propósito: un elemento de menú no tiene confirmación y la acción apaga
el equipo. NOVA nunca hiberna por su cuenta.

### 5.7 QR-E de PCSX2 por PINE (ADR-0010)

| Pieza | Dónde | Comportamiento |
|---|---|---|
| Cliente PINE | `nova-restore/src/emulators/pine.rs` | Escrito desde la especificación, sin dependencias. TCP `127.0.0.1:<ranura>` en Windows; socket Unix en Linux. Solo `Status`, `ID`, `UUID` y `SaveState` |
| Detección | `pcsx2.rs` → `detect` | Ejecutable `pcsx2*` con una imagen de disco como argumento. Quita `-state`/`-statefile` del usuario. Lee `inis/PCSX2.ini` (portable o «Documentos\PCSX2»): `EnablePINE`, `PINESlot`, `[Folders] Savestates` |
| Guardar | `save_state` | Comprueba que la máquina está en marcha, lee CRC y serie y pide `MsgSaveState(99)`. Espera al ZIP completo, lo copia a la sesión, verifica el sha256 de la copia y del original y retira el original. Las ranuras 1-10 del usuario no se tocan |
| Cerrar | `request_quit` → `QuitRequest::CloseWindow` | El motor pide WM_CLOSE solo a los procesos de la sesión con la identidad comprobada |
| Restaurar | `launch_spec(Some(estado))` + `wait_running` + `load_state` | `-statefile <copia verificada>`. Confirma cuando la máquina está en marcha y el CRC y la serie coinciden; si la máquina está apagada (la carga falló), RESTORE_FAILED y el estado se conserva |
| Laboratorio | `nova-qr-lab qre-pcsx2 <pcsx2-qt.exe> <iso>` | Guardar, cerrar, reabrir, confirmar, rechazar un estado alterado y comprobar la configuración intacta, con el PCSX2 real del usuario |

### 5.8 Modo de foco y overlay por juego: «Activación controlada» (ADR-0011)

Para juegos que no toleran que otra ventana se active encima (pantalla completa exclusiva). Se
elige en la ficha del juego y se guarda en `qr.window.<juego>`.

| Momento | Estándar | Activación controlada |
|---|---|---|
| Atajo del Switcher o de NOVA HUB con el juego delante | Capa encima del juego | `prepare_overlay`: el juego se minimiza (`ShowWindowAsync`, solo sus ventanas, identidad comprobada), espera ≤ 1,5 s y después aparece la capa |
| Suspender | Minimizar + ocultar de Alt+Tab | Solo minimizar |
| Confirmar el primer plano | 0,4 s | 3 s |

Código: `nova-engine/src/window_mode.rs` (`WindowMode`, `minimize_for_overlay`, `prepare_overlay`),
llamado por el agente antes de `SwitcherRequested`/`HubRequested`; `recover_window` recibe el tiempo
de confirmación. Laboratorio en Windows: `nova-qr-lab overlay`.

## 6. IPC (protocolo 2)

Peticiones nuevas: `qr_set_never`, `power_state`, `volume_get`, `volume_set {level?, delta?, muted?}`,
`startup_config`, `startup_set {mode}`, `qr_set_resource_profile {profile}`, `system_hibernate {confirm}`,
`qr_set_window_mode {game_id, mode}` (`STANDARD` | `CONTROLLED`; `qr_game_compat` devuelve `window_mode`).
Eventos nuevos: `power_changed {phase}`, `volume_changed {level, muted}`.
Errores nuevos: `PROTOCOL_MISMATCH` (capa nativa), `CONFIRM_HIBERNATE` (pide confirmar; `data.summary`),
`HIBERNATE_UNAVAILABLE`. Entradas nuevas del diario de energía: `HIBERNATE_REQUESTED`, `HIBERNATE_FAILED`.

## 7. SQL (migración 9, añadida al final; las anteriores no cambian)

- `sessions.continuity TEXT`, `sessions.continuity_at INTEGER`.
- Tabla `power_events(id, at, kind, boot_time, detail_json)` + índice `power_events_by_time`.

## 8. Pruebas

| Prueba | Resultado en este ciclo |
|---|---|
| `cargo fmt --all --check` | correcto |
| `cargo test --workspace --exclude nova-hub` (Linux, procesos reales) | 229 correctas, 0 fallos (local y CI ubuntu-26.04) |
| CI `windows` en Windows Server 2025 (MSVC): `clippy -D warnings` + `cargo test --workspace --exclude nova-hub` | 212 correctas, 0 fallos; incluye la «Activación controlada» (minimizado previo al overlay y confirmación de foco ampliada), el adaptador PCSX2 y PINE por TCP (como en Windows real), las reglas de «Hibernar», recuperación, almacén de checkpoints, servicio de sistema y la ida y vuelta por el **named pipe real con su DACL** (el propio usuario conecta; el PID del cliente lo verifica Windows) |
| `cargo clippy --workspace --exclude nova-hub --all-targets -- -D warnings` | 0 avisos |
| `RUSTFLAGS=--cfg nova_check_windows cargo clippy …` | 0 avisos |
| `cargo clippy --workspace --target x86_64-pc-windows-gnu -- -D warnings` (incluye Tauri) | 0 avisos |
| Enlazado de `nova-agent.exe`, `nova-qr-lab.exe`, `nova-testgame.exe` y pruebas para Windows | correcto (no ejecutados) |
| QRE + QR-P con RetroArch real (guardar, cerrar, «apagado» simulado, reparación, doble daño) | correcto en Linux |
| QRE de PCSX2 contra un PCSX2 simulado (PINE con el mismo formato y socket): pruebas unitarias, motor de extremo a extremo (`qre_pcsx2_pine_save_close_restore`) y `nova-qr-lab qre-pcsx2` | correcto en Linux (laboratorio 9/9). Las pruebas del adaptador también corren en Windows por TCP en la CI |
| `npm run build` (tsc + Vite) | correcto |
| `scripts/e2e-browser.mjs` contra el agente real (Linux) | 14/14 (incluye la fila «Hibernar» de Ajustes y el interruptor «Activación controlada» de la ficha del juego, guardado en el agente) |
| `nova-qr-lab power prepare/verify` (Linux, mismo arranque; proceso muerto) | conservado 7/7; perdido detectado |
| Tauri build (instalador), S3/S4/apagado reales, Core Audio y clave Run en un escritorio Windows | **no ejecutados** (sin equipo Windows interactivo) |

Laboratorio de energía en Windows (`scripts/verify-power.ps1`):

```powershell
cargo build -p nova-qr-lab
powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase prepare -Scenario hibernate [-Trigger]
# … hibernar y volver …
powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase verify -Scenario hibernate
```

Escenarios: `sleep` y `hibernate` → se espera **conservado**; `shutdown` (Inicio rápido), `full` y
`restart` → se espera **perdido**. Casos de fallo cubiertos por pruebas automáticas: PID reutilizado
(identidad), proceso muerto durante la suspensión, salto de reloj sin notificación, copia de trabajo
dañada (reparación), ambas copias dañadas (`CHECKPOINT_CORRUPT`), destino que no arranca en un cambio
de juego (rollback).

## 9. Pendiente de validar en Windows real

1. Notificación de energía del agente (S3, S0ix, S4) y su diario; respuesta ≤ 1,5 s.
2. Laboratorio de energía en los cinco escenarios, con y sin Inicio rápido.
3. Juegos D3D11/D3D12 suspendidos por NOVA a través de una hibernación (dispositivo perdido o no).
4. Core Audio (nivel, silencio, dispositivo predeterminado cambiado en caliente, sin dispositivo).
5. Clave `Run` en los cuatro modos; arranque `--tray`; bandeja con estado real.
6. DACL del canal: el propio usuario conecta (verificado en la CI de Windows); falta comprobar que
   otro usuario **no** puede y que nova-devbridge sí.
7. `AllowSetForegroundWindow` restringido: el Switcher y la vuelta al juego siguen cogiendo el foco.
8. Sustitución del agente por versión de protocolo distinta.
9. ~~Pruebas del workspace en Windows MSVC~~: hechas en la CI (212/212).
10. Botón «Hibernar»: `IsPwrHibernateAllowed` con la hibernación activada y desactivada; hibernación
    real con una cuenta estándar (privilegio `SeShutdownPrivilege`); sesiones QR1 conservadas y
    comprobadas al volver (diario `HIBERNATE_REQUESTED` → suspensión → reanudación); juego D3D
    suspendido a través de la hibernación; mensaje si Windows se niega (por ejemplo, por directiva).
11. PCSX2 real (`nova-qr-lab qre-pcsx2`): nombre del estado `<serie> (<CRC>).99.p2s` en `sstates`,
    apagado de la máquina si `-statefile` falla, cierre con WM_CLOSE (con y sin «Confirmar apagado»),
    instalación portable y en «Documentos\PCSX2» (también redirigida a OneDrive).
12. «Activación controlada»: `nova-qr-lab overlay`; con un juego real en pantalla completa
    exclusiva, Ctrl+G y la combinación del mando (el juego se minimiza antes de la capa, sin pantalla
    negra al volver), suspender y reanudar, y la confirmación del primer plano en ≤ 3 s.

## 10. Limitaciones conocidas

- Ningún juego nativo sobrevive a apagar o reiniciar Windows; con Inicio rápido, «Apagar» también
  los cierra. NOVA lo dice y no lo disimula.
- Windows no distingue S3 de S4: el diario dice «suspensión o hibernación».
- QRE para RetroArch y PCSX2. PCSX2 necesita PINE activado y la BIOS del usuario, y un estado puede
  no cargar si PCSX2 se actualiza entre guardar y restaurar (NOVA lo informa y conserva el estado).
- El volumen es el maestro del dispositivo predeterminado; no hay volumen por juego.
- La bandeja consulta el estado cada 5 s (no por eventos).
- Notificaciones: se usan los avisos del agente (`agent_notice`) y los de la interfaz; no hay
  notificaciones nativas de Windows (toasts) en este ciclo.

## 11. Hoja de ruta residual

1. Validación en Windows (§9) y publicación de resultados en `docs/QUICK-RESUME-TESTING.md`.
2. ~~Botón «Hibernar»~~: implementado (§5.6); falta validarlo en Windows (§9.10).
3. ~~Adaptador PCSX2 por PINE~~: implementado (§5.7); falta la prueba con PCSX2 real (§9.11).
4. ~~Modo de compatibilidad de foco/overlay por juego~~: implementado (§5.8); falta validarlo en Windows
   (§9.12). Notificaciones nativas (toasts): pendientes.
5. Volumen por aplicación (`IAudioSessionManager2`) si se demuestra útil.
6. Bandeja por eventos del agente en lugar de sondeo.
