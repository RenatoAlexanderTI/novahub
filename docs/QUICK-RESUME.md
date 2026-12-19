# NOVA Quick Resume — Investigación técnica (Fase 1)

> **Integración basada en Scarlett (2026-12-03):** gestión de memoria, admisión dinámica, cierre
> ordenado/forzado y estados ampliados. El funcionamiento actual está descrito en
> [«Quick Resume hoy»](#quick-resume-hoy-2026-12-03) al final de este documento, con más detalle en
> [SCARLETT-NOVA-INTEGRATION.md](SCARLETT-NOVA-INTEGRATION.md) y las pruebas en
> [QUICK-RESUME-TESTING.md](QUICK-RESUME-TESTING.md).

> **Fase 3:** el motor descrito aquí está implementado. Estado real, hallazgos de RetroArch y
> limitaciones: [FASE3.md](FASE3.md).

> **Alcance aprobado (2026-12-02, [ADR-0002](adr/0002-alcance-quick-resume.md)):** QR-1 + QR-E.
> Condiciones: RAM residente y memoria comprometida siempre separadas · QR-1 **no** libera VRAM ·
> las sesiones nativas se pierden al reiniciar Windows y se avisa siempre · máximo inicial de
> **1 sesión nativa suspendida**. Suspensión con `NtSuspendProcess` detrás de `ProcessController`,
> sin fallback automático a `SuspendThread` en juegos reales ([ADR-0004](adr/0004-process-controller.md)).

Objetivo: determinar qué mecanismos de Windows 11 pueden **guardar**, **liberar** y **restaurar**
realmente el estado de un juego, sin evadir anticheat, sin inyectar código y sin drivers de kernel.

---

## 1. Resumen ejecutivo

| Pregunta | Respuesta honesta |
|---|---|
| ¿Se puede congelar un juego y liberar su RAM residente? | **Sí.** Congelando sus hilos y vaciando su *working set*. Las páginas pasan a la lista de espera / memoria comprimida / archivo de paginación y vuelven al reanudar. |
| ¿Se puede volver exactamente al mismo punto? | **Sí, mientras el proceso siga vivo.** Reanudar es descongelar: el estado nunca salió del proceso. |
| ¿Sobrevive a cerrar el proceso, apagar o reiniciar? | **No, para juegos nativos DX11/DX12/Vulkan.** No existe en Windows una API para reconstruir un proceso desde un checkpoint en disco. |
| ¿Se libera la VRAM? | **No de forma controlada.** La memoria de vídeo la gestiona el driver (WDDM); NOVA no puede liberarla desde fuera sin inyectar código en el juego. |
| ¿Hay algún caso con checkpoint persistente real? | **Sí: emuladores con *save states*** (RetroArch, Dolphin, PCSX2, PPSSPP, etc.). Ese estado sí sobrevive a reinicios porque lo serializa el propio emulador. |

**Conclusión:** NOVA puede ofrecer un Quick Resume *real* (no simulado) de tipo
**"suspensión en memoria paginada"** para juegos nativos, y uno **persistente** solo para juegos
emulados. Prometer un checkpoint persistente universal sería construir algo que aparenta Quick
Resume, cosa que el prompt prohíbe.

---

## 2. Por qué la Xbox puede y un PC no

Xbox Quick Resume funciona porque controla toda la pila:

- **Los juegos cooperan.** En plataformas Microsoft con *Process Lifetime Management* (PLM), el juego
  recibe un evento de suspensión, guarda lo que necesita y debe llamar a `IDXGIDevice3::Trim` para
  que el driver descarte sus búferes internos antes de quedar inactivo
  ([IDXGIDevice3::Trim](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nf-dxgi1_3-idxgidevice3-trim),
  [How to suspend an app (DirectX)](https://learn.microsoft.com/en-us/windows/uwp/gaming/how-to-suspend-an-app-directx-and-cpp)).
  Los juegos Win32 de Steam/Epic no reciben ese evento ni están obligados a manejarlo.
- **Hardware y driver fijos.** La GPU, el driver y el SO son idénticos en todas las consolas; el
  estado de GPU puede volcarse y recargarse porque no cambia entre sesiones.
- **SSD y E/S dedicados** (Velocity Architecture) para escribir y leer gigabytes de estado rápido.
- **Aislamiento del juego** respecto al sistema, lo que permite guardar el estado completo y que
  sobreviva a reinicios.

En un PC con Windows 11 ninguna de esas condiciones se cumple para un juego arbitrario.

---

## 3. Evaluación de mecanismos

| Mecanismo | Qué hace realmente | ¿Guarda estado? | ¿Libera RAM? | ¿Restaura? | Veredicto |
|---|---|---|---|---|---|
| **PSS** (`PssCaptureSnapshot`) | Captura información de un proceso (hilos, handles, espacio virtual) para **diagnóstico** | Parcial, solo para inspección | **No** (puede aumentarla) | **No existe API de restauración** | Solo diagnóstico / minidumps |
| **VA Clone** (`PSS_CAPTURE_VA_CLONE`) | Congela el proceso, crea un proceso clon con el mismo espacio de direcciones y marca las páginas como *copy-on-write* | Copia de memoria en RAM | **No**: añade memoria a medida que el original escribe | No | No sirve para Quick Resume |
| `MiniDumpWriteDump` | Escribe un dump a disco (opcionalmente desde un snapshot PSS) | Sí, como volcado | No | **No** se puede "cargar" un dump como proceso | Solo depuración |
| Suspensión de hilos | Detiene la ejecución en CPU | El estado queda dentro del proceso | No por sí sola | Sí (reanudar) | **Pieza base** |
| `EmptyWorkingSet` / `SetProcessWorkingSetSizeEx(-1,-1)` | Saca del working set todas las páginas posibles | — | **Sí** (RAM residente del proceso) | Las páginas vuelven por fallo de página al reanudar | **Pieza base** |
| Compresión de memoria de Windows | El SO comprime páginas recortadas antes de paginarlas | — | Sí, automática | Transparente | Aliado (no se controla, se aprovecha) |
| Job Objects | Agrupan procesos y aplican límites | No | Límite, no liberación | No | Útil solo para juegos lanzados directamente por NOVA |
| Memory-mapped files | Compartir/mapear memoria propia | No aplica a la memoria privada de otro proceso | No | No | Descartado |
| Checkpoints de Hyper-V | Guardan una VM completa | Sí (VM) | Sí | Sí (VM) | **Inviable** (ver §3.2) |
| `IDXGIDevice3::Trim` | Libera búferes temporales del driver | — | Parte de memoria gráfica | — | Solo lo puede llamar **el propio juego** → requeriría inyección: prohibido |
| Reconstrucción de recursos GPU (record/replay D3D/Vulkan) | Interceptar todas las llamadas gráficas y reproducirlas | Sí, en teoría | — | En teoría | Requiere hooking/inyección → prohibido y bloqueado por anticheat |

### 3.1 PSS en detalle

La documentación oficial describe el *process snapshotting* como un mecanismo para capturar y
analizar datos de procesos **típicamente con fines de diagnóstico**
([Overview of Process Snapshotting](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/proc_snap/overview-of-process-snapshotting)).
El VA clone congela el proceso original, crea un proceso snapshot con un clon de su espacio de
direcciones, marca todas las páginas como copy-on-write y lo descongela
([The Old New Thing, 2022](https://devblogs.microsoft.com/oldnewthing/?p=106346)).
Es decir: **duplica** memoria en lugar de liberarla, y no ofrece forma de convertir el snapshot de
vuelta en un proceso ejecutable. **PSS no permite restaurar un proceso.**

Uso previsto en NOVA: opcional, para generar un minidump de diagnóstico cuando una restauración falle.

### 3.2 Hyper-V / VM

Microsoft indica que DDA y GPU-P **no están soportados en hardware de escritorio ni en sistemas
cliente como Windows 10/11 Pro**, y la lista de GPUs compatibles con GPU-P se limita a tarjetas de
centro de datos (NVIDIA A2/A10/A16/A40/L-series)
([Troubleshoot Hyper-V GPU](https://learn.microsoft.com/en-us/troubleshoot/windows-server/virtualization/troubleshoot-hyper-v-gpu-assignment-partitioning-passthrough-issues)).
Una RTX 4060 en Windows 11 no entra. Además, la mayoría de los anticheat bloquean la ejecución en
máquinas virtuales. **Descartado.**

### 3.3 Por qué no se puede persistir un proceso nativo

Un juego en ejecución no es solo memoria. Su estado incluye:

- **Objetos de kernel**: handles a archivos, eventos, sockets, mutex, dispositivos de audio y entrada.
- **Estado de GPU**: dispositivo D3D/Vulkan, colas, heaps, swap chain y memoria de vídeo que viven en
  el driver de kernel y en la VRAM, no en el espacio de usuario.
- **Direcciones de módulos** (ASLR), TLS, estado de hilos en kernel.
- **Conexiones externas**: servidores, sesiones de Steam/Epic, DRM, anticheat.

Recrear todo eso tras cerrar el proceso requeriría un "CRIU para Windows" más reconstrucción de
GPU por driver, algo que no existe como API pública. Cualquier intento implicaría inyección o
drivers de kernel, ambos excluidos por las reglas de seguridad del proyecto.

---

## 4. Diseño propuesto: niveles de Quick Resume

| Nivel | Nombre en UI | Para quién | Persiste tras reiniciar | Estado |
|---|---|---|---|---|
| **QR-0** | Relanzar | Juegos incompatibles | No aplica | Siempre disponible |
| **QR-1** | Suspendida | Juegos nativos compatibles | **No** | **Núcleo del producto** |
| **QR-E** | Guardada (save state) | Emuladores con save states | **Sí** | Fase 5 |
| QR-X | Checkpoint persistente nativo | — | — | **No disponible.** Línea de investigación aislada; no se promete ni aparece en la UI |

### 4.1 Flujo QR-1 — "Guardar y cambiar"

1. **Comprobación previa** (si falla → `Incompatible` con motivo legible):
   - Anticheat detectado (EAC, BattlEye, Vanguard, Ricochet, FACEIT…) → bloqueado por defecto.
   - Juego marcado como online-only.
   - Proceso elevado o protegido que NOVA no puede abrir con permisos suficientes.
   - Carga de memoria comprometida insuficiente (RAM + archivo de paginación).
   - Límite de sesiones suspendidas alcanzado → proponer cuál liberar.
2. **Sacar al juego de primer plano** (minimizar). Los juegos en pantalla completa exclusiva
   antiguos (DX9/DX11) pueden perder el dispositivo al hacer alt-tab; se marcan como "riesgo".
3. **Capturing:** medir working set y memoria privada de todo el árbol de procesos.
4. **Congelar** todos los procesos del árbol con `ProcessController` (`NtSuspendProcess`).
   Transacción todo-o-nada: si algún proceso no queda completamente suspendido o no puede
   garantizarse un estado seguro, se **cancela**, se reanudan en orden inverso los ya
   suspendidos y la sesión queda `Incompatible` con el motivo. Nunca se reintenta con
   `SuspendThread` sobre un juego real.
5. **Recortar** el working set de cada proceso.
6. **Medir de nuevo** el juego: lo que bajó es la RAM *recortada*, todavía no libre.
7. Estado → `Suspended`.
8. Unos 3 s después, sin retrasar nada, medir la *RAM liberada*: lo recortado menos lo que crecieron
   la memoria comprimida y la lista de páginas modificadas (`nova-engine/src/ram_check.rs`).

### 4.2 Flujo de restauración

1. `Restoring` → reanudar todos los procesos (en orden inverso al congelado).
2. Restaurar la ventana y traerla al frente.
3. **Verificar**: proceso vivo + ventana responde (`SendMessageTimeout` con `WM_NULL`).
4. Éxito → `Running`. Fallo → `Failed` con motivo (proceso terminado, ventana colgada,
   dispositivo gráfico perdido según el propio juego) y opción de relanzar.

### 4.3 Al arrancar NOVA

Toda sesión `Suspended` cuyo PID ya no existe (reinicio, apagado, el usuario lo cerró) pasa a
`Failed: proceso terminado`. Nunca se muestra como recuperable algo que ya no lo es.

---

## 5. Riesgos conocidos

| Riesgo | Impacto | Mitigación |
|---|---|---|
| Juegos online | Desconexión o expulsión por timeout | Detectar y avisar; bloqueado por defecto en online-only |
| Anticheat de kernel | Posible expulsión o sanción | Bloqueo por defecto; nunca evasión |
| VRAM no liberada (8 GB en RTX 4060) | Con 2 juegos AAA suspendidos, el nuevo puede quedarse sin VRAM y usar memoria compartida (tirones) | Límite aprobado: **1 sesión nativa suspendida**; mostrar VRAM por proceso medida, nunca "VRAM liberada" |
| Carga comprometida | La memoria recortada sigue contando; con 16 GB + paginación pequeña puede faltar | Comprobar límite comprometido antes de suspender |
| Reinicio / Windows Update | Se pierden todas las sesiones QR-1 | Aviso claro en la UI: "se pierde al reiniciar" |
| Ventana "No responde" | Cosmético, Windows marca la ventana fantasma | Minimizar antes de congelar |
| Cambios de audio durante la suspensión | El juego puede quedar sin sonido al volver | Documentar; detectar cambio de dispositivo |
| Lanzadores que vigilan el proceso | Algunos pueden reaccionar al congelado | Lista de compatibilidad por juego, alimentada por pruebas |

---

## 6. Medición honesta

Solo se muestran valores **medidos**. Si algo no se puede medir, se muestra "no disponible", nunca
una estimación.

| Métrica | Fuente |
|---|---|
| RAM total / disponible | `GlobalMemoryStatusEx` |
| Carga comprometida y límite | `GetPerformanceInfo` |
| RAM residente por proceso (working set) y memoria privada | `GetProcessMemoryInfo` (`PROCESS_MEMORY_COUNTERS_EX`) |
| RAM liberada | Working set privado recortado menos el crecimiento de `\Memory\Modified Page List Bytes` y del proceso *Memory Compression*, medido de 3 a 12 s después. Windows comprime lo recortado dentro de la propia RAM: con 3 GB de datos de prueba quedó libre algo menos de la mitad |
| Memoria comprometida del juego | `PrivateUsage`; **no cambia** al suspender y se muestra junto a la anterior para que quede claro |
| VRAM por proceso | Contadores de rendimiento "GPU Process Memory" (PDH) — a validar en la PoC |
| VRAM total usada | DXGI `QueryVideoMemoryInfo` del adaptador / PDH |
| Espacio libre en SSD | `GetDiskFreeSpaceExW` |
| Tamaño de checkpoint | Solo QR-E (archivo real en disco). En QR-1 no hay archivo: se muestra "en memoria paginada" |

---

## 7. Plan de prueba de concepto (Fase 5, antes de cualquier UI de Quick Resume)

**Paso 0 — aplicaciones controladas (obligatorio antes de cualquier juego):** procesos de prueba
propios multihilo, con procesos hijo, con creación de hilos durante la suspensión y con ventana
DX11/DX12 mínima. Se valida la transacción todo-o-nada y el rollback.

Después, banco de pruebas con juegos un jugador, sin anticheat:

| Caso | Ejemplo de motor/API |
|---|---|
| DX11 | Juego Unity o Unreal 4 |
| DX12 | Juego Unreal 5 o motor propio |
| Vulkan | Juego con opción Vulkan |
| Pantalla completa exclusiva | Juego DX9/DX11 antiguo |
| Emulador | RetroArch / Dolphin con save states |

Criterios de éxito por caso: el juego vuelve al mismo frame, sin crash en 10 ciclos
suspender/reanudar, RAM residente liberada ≥ 80 % del working set, tiempo de reanudación medido.
Los resultados alimentan la base de compatibilidad.

---

## Fuentes

- Overview of Process Snapshotting — https://learn.microsoft.com/en-us/previous-versions/windows/desktop/proc_snap/overview-of-process-snapshotting
- PSS_CAPTURE_FLAGS — https://learn.microsoft.com/en-us/windows/win32/api/processsnapshot/ne-processsnapshot-pss_capture_flags
- How expensive is PssCaptureSnapshot? — https://devblogs.microsoft.com/oldnewthing/?p=106346
- EmptyWorkingSet — https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-emptyworkingset
- Working Set — https://learn.microsoft.com/windows/win32/memory/working-set
- SetProcessWorkingSetSizeEx — https://msdn.microsoft.com/en-us/library/ms686237
- IDXGIDevice3::Trim — https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_3/nf-dxgi1_3-idxgidevice3-trim
- How to suspend an app (DirectX and C++) — https://learn.microsoft.com/en-us/windows/uwp/gaming/how-to-suspend-an-app-directx-and-cpp
- Troubleshoot Hyper-V GPU assignment — https://learn.microsoft.com/en-us/troubleshoot/windows-server/virtualization/troubleshoot-hyper-v-gpu-assignment-partitioning-passthrough-issues

---

## Quick Resume hoy (2026-12-03)

Esta sección describe el funcionamiento **actual**. Lo anterior es la investigación de la Fase 1 y se
conserva como contexto.

### Componentes

Los nombres pedidos se corresponden con estos componentes. No hay un sistema de sesiones paralelo:
todo pasa por el motor de sesiones existente (`nova-engine`) y su base de datos.

| Componente | Dónde | Qué hace |
|---|---|---|
| ProcessSuspender | `nova-restore/src/process.rs` (`suspend_tree`, `resume`) sobre `Platform` (`win.rs`, `unix.rs`) | Suspende el árbol del juego de forma transaccional. Comprueba que todos los hilos quedan suspendidos y deshace todo si algo falla. Opera siempre sobre un handle cuya identidad (PID + hora de creación) se verificó en ese mismo handle. |
| WorkingSetManager | `Platform::trim` (`K32EmptyWorkingSet`) + medición antes/después | Pide a Windows que recorte el working set de cada proceso. **No fuerza** la escritura a disco: Windows decide si las páginas van a la lista standby, a memoria comprimida o al pagefile. Registra qué procesos rechazaron el recorte. |
| CommitMonitor | `nova-memory` (`GetPerformanceInfo`, `GlobalMemoryStatusEx`, registro `PagingFiles`) + muestras en `Engine::commit_samples` | Mide la memoria comprometida usada, el límite y el pico, la caché del sistema y la configuración del pagefile. Calcula la tendencia de los últimos 3 min. |
| MemoryAdmissionController | `nova-restore/src/admission.rs` | Clasifica la capacidad (ver más abajo) y propone qué sesión cerrar. |
| SuspendedProcessRegistry | Tabla `sessions` (SQLite, migración v4) + `SuspendReceipt` | Guarda por sesión: procesos (PID + hora), suspensiones previas, WS y WS privado antes/después, CPU al suspender y huella de dispositivos. |
| ResumeCoordinator | `nova-engine/src/quick_resume.rs::resume_locked` | Mide la CPU consumida mientras estuvo suspendido y reanuda. Si cambiaron los dispositivos, avisa al juego. Espera hasta 10 s a que vuelva una ventana visible (se puede cancelar), mide cuánto tarda en responder y le devuelve el foco. |

### Estados

`LAUNCHING · RUNNING · CAPTURING · SUSPENDED · SAVED · RESTORING · CLOSING · FAILED · ENDED`
(estado interno). Cada sesión expone además su ciclo de vida público (`lifecycle`):
`RUNNING · SUSPENDING · SUSPENDED · RESUMING · CLOSING · CLOSED · FAILED · ORPHANED`.
Las transiciones válidas están fijadas en `SessionState::can_transition_to`; cualquier otra devuelve
`INVALID_TRANSITION`. ORPHANED significa que la sesión figura como suspendida pero sus procesos ya
no existen.

### Admisión de memoria (sin reserva fija)

```
necesidad = 1,5 GB de seguridad
          + reserva del siguiente juego (su pico de commit medido; si no hay, 3 GB)
          + margen por tendencia (2 min de subida reciente, máximo 2 GB)
margen    = límite de commit − commit usado
```

- **Suficiente:** margen ≥ 1,5 × necesidad y al menos 15 % de RAM disponible.
- **Ajustado:** margen ≥ necesidad, o solo llega contando el crecimiento *estimado* del pagefile.
  Se permite suspender y queda anotado en la sesión.
- **Insuficiente:** no llega, o queda menos del 5 % de RAM. No se suspende. Se devuelve
  `RESOURCES`/`MEMORY_PRESSURE` con `data.close_candidate`: la sesión suspendida más antigua cuya
  commit medida cubre el déficit (o la más antigua, si ninguna basta). La UI pregunta antes de
  cerrarla.
- **Sin datos:** el sistema no mide o no impone el límite de commit (Linux sin
  `overcommit_memory=2`). Se decide solo con la RAM y se dice así.

### Cerrar un juego

1. La sesión pasa a `CLOSING`. Si estaba suspendido, primero se reanuda.
2. Se le pide que se cierre (`WM_CLOSE` / `SIGTERM`). NOVA no supone que el juego guarde.
3. Se espera como máximo 20 s en segundo plano. La UI sigue respondiendo y muestra «Cerrando».
4. Si el juego termina, la sesión pasa a `ENDED`. Si no, vuelve a `RUNNING` con la causa probable
   (diálogo «¿Salir?», guardado en curso) y aparece **Forzar cierre**.
5. «Forzar cierre» exige confirmación (`session_force_close` con `confirm: true`) y termina los
   procesos con identidad verificada. Nada se mata sin que el usuario lo pida.

### Métricas por sesión

Se muestran: working set, WS privado, commit, VRAM dedicada, memoria GPU compartida, CPU consumida
mientras está suspendido, duración de la suspensión y latencia de la reanudación. Del sistema:
RAM disponible, commit del sistema, tendencia y capacidad. **Lo que no se mide aparece como «no
disponible», nunca como 0.**

### Protecciones

- No se suspende:
  - un juego con anticheat de certeza alta o media;
  - un proceso protegido (PPL, `PROTECTED`);
  - un proceso crítico del sistema (`SYSTEM_PROCESS`: csrss, lsass, dwm, explorer, svchost, Game Bar…);
  - un launcher o proceso compartido (excluido del árbol);
  - un proceso que no se identifique por PID y hora.
- Sin administrador, drivers, inyección de código ni cambios del pagefile o de la lista standby.
- Si otro programa reanuda un juego suspendido, el watchdog lo detecta y la sesión pasa a `RUNNING`.
- Si NOVA se reinicia mientras espera un cierre y el juego sigue vivo, la sesión vuelve a `RUNNING`.
- La sesión QR1 **no sobrevive a un reinicio de Windows** (`LOST_REBOOT`).

