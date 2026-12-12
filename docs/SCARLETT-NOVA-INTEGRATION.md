# Scarlett → NOVA: qué se estudió, qué se adoptó y qué no

Fecha: 2026-12-03 · Scarlett estudiado: 0.1.3 (2026-12-02), carpeta `scarlett/` del proyecto.

Scarlett es un shell para ROG Ally / Xbox Mode escrito en C# y WinUI. Su `Services/QuickResume.cs` (450 líneas) suspende juegos de PC.
Este documento explica qué mecanismos se reescribieron en Rust dentro de la arquitectura de NOVA
(agente independiente + motor de sesiones + IPC), cuáles se descartaron y por qué.

**No se copió código C#.** Cada idea adoptada se reimplementó desde cero en Rust sobre las
abstracciones de NOVA (`nova-restore::platform::Platform`, `nova-engine`, `nova-ipc`). La atribución
está en `THIRD_PARTY_NOTICES.md` y en los comentarios del código.

## 1. Licencia

- Scarlett: **MIT**, «Copyright (c) 2026 Hussein Eltarras» (`scarlett/LICENSE`, verificado).
- MIT permite reutilizar ideas y código con la condición de conservar el aviso de copyright y la
  licencia en las copias o partes sustanciales. NOVA no incluye código de Scarlett. Aun así, el aviso
  se reproduce en `THIRD_PARTY_NOTICES.md` porque varios mecanismos se basan en su diseño.
- Lo que Scarlett distribuye con licencia propia (PresentMon, imágenes de ASUS, paquetes NuGet)
  no se usa en NOVA.

## 2. Qué hace Scarlett (hallazgos)

| Área | Scarlett | Observación |
|---|---|---|
| Suspender | `NtSuspendProcess` por PID + `EmptyWorkingSet` | El comentario de la línea 168 dice que las páginas «se escriben en el archivo de paginación». En realidad `EmptyWorkingSet` solo saca las páginas del working set: Windows decide si van a la lista standby, a memoria comprimida o al disco. |
| Identidad | `SameProcess(pid, startTicks)` (l. 343) | Acepta `startTicks == 0` como «el mismo proceso», lo que admite reutilización de PID. Además comprueba la identidad y después abre otro handle, así que queda una carrera entre ambos pasos. |
| Reserva de memoria | `ReserveBytes = 10 GB` fijo (l. 25) | No depende del juego ni de la RAM del equipo. |
| `FreeCommit` | `GlobalMemoryStatusEx` y, si el pagefile es automático (consulta WMI), estima su crecimiento | Usa `min(3×RAM, disco/8)` y deja 2 GB de disco libres. |
| `MakeRoom` | Cierra los juegos suspendidos más antiguos hasta cumplir la reserva | Cierra sin preguntar. **En este commit no se llama desde ningún sitio** (código muerto). |
| `Refreeze`, `OnDevicesChanged`, descongelar para dormir | Existen | Tampoco se invocan en este commit. |
| Reanudar (`ResumeAsync`, l. 247) | `Unfreeze` → «nudge» de dispositivos si cambiaron → espera `WM_NULL` con `SMTO_ABORTIFHUNG` → espera a que la ventana real sea visible (Windows la oculta tras el «No responde») → trae al frente → reintento de foco → **pulsa Esc** si el juego estaba en pausa | La pulsación automática contradice un requisito de NOVA y no se adoptó. |
| Antes de suspender | Quita `TOPMOST` a la ventana (`SetWindowPos(HWND_NOTOPMOST)`, l. 152) | Un juego congelado no puede ceder el «siempre encima» y taparía el escritorio. |
| Anticheat (`Blocker`, l. 117) | Busca «EasyAntiCheat» o «BattlEye» en los nombres de carpeta | No contempla Vanguard, Ricochet, FACEIT ni procesos en ejecución, y no indica la certeza. |
| Cerrar | `CloseSuspended`: descongela y pide cierre (`WM_CLOSE`). `ForceCloseSuspended`: `TerminateProcess` | No hay espera acotada ni informe si el juego no se cierra. |
| `Prune` | Quita entradas cuyos procesos murieron | |
| Dependencias | WinUI 3, Xbox Mode, ROG Ally (Armoury Crate, mandos), `System.Management` | **Nada de esto se trajo a NOVA.** |

## 3. Qué tenía NOVA antes de esta fase

- Suspensión **transaccional** del árbol del juego, con rollback si falla un proceso o aparece un hijo nuevo.
- Verificación por recuento de hilos: un proceso solo se da por suspendido si lo están todos sus hilos.
- Identidad por PID + hora de creación.
- Recorte profundo opcional.
- Admisión AUTO/MANUAL con margen de commit.
- VRAM por PDH.
- Detección de reinicio.
- Sesiones persistentes en SQLite.
- Switcher (Ctrl+G) y vista Quick Resume conectados al agente por IPC.

## 4. Huecos cubiertos y mecanismos adoptados

| Mecanismo | Origen | Cómo quedó en NOVA |
|---|---|---|
| **Operación sobre el mismo handle verificado** | Mejora sobre `SameProcess` | `win.rs::open_verified`: abre con `access | PROCESS_QUERY_LIMITED_INFORMATION` y comprueba `STILL_ACTIVE` y la hora de creación **en ese mismo handle**. Suspender, reanudar, recortar y terminar usan ese handle. Hora 0 = no verificable = no se toca. En Linux se usa `pidfd_open` + hora de inicio y `pidfd_send_signal`. |
| Quitar TOPMOST antes de suspender | Scarlett l. 152 | `Platform::drop_topmost` (`SetWindowPos(HWND_NOTOPMOST, NOACTIVATE|ASYNCWINDOWPOS)`). |
| Huella de dispositivos + aviso al reanudar | Scarlett `OnDevicesChanged` / `NudgeDevices` | `device_fingerprint` (hash de `GetRawInputDeviceList`) se guarda al suspender. Al reanudar, si cambió, `notify_devices_changed` envía `WM_DEVICECHANGE/DBT_DEVNODES_CHANGED` a las ventanas del juego. Ninguna entrada se simula. |
| Esperar a la ventana real («ghost window») | Scarlett `ResumeAsync` | Tras reanudar se espera hasta 10 s a que la ventana vuelva a ser visible; el usuario puede cancelar con «Dejar de esperar» (`qr_cancel`). |
| Reintento de foco | Scarlett `ResumeAsync` | Un reintento cuando la ventana responde; se comprueba `GetForegroundWindow`. |
| Crecimiento del pagefile | Scarlett `FreeCommit` | Se lee la configuración del registro (`Memory Management\PagingFiles`) en lugar de WMI. La regla de Microsoft es 3×RAM o 4 GB (lo mayor), limitado a volumen/8, dejando 2 GB de disco libres. **Solo puede convertir «insuficiente» en «ajustado», nunca en «suficiente».** |
| Cierre ordenado | Scarlett `CloseSuspended` | Estado nuevo `CLOSING`. Se reanuda si estaba suspendido, se pide `WM_CLOSE`/`SIGTERM` y se espera como máximo 20 s en segundo plano. Si el juego no se cierra, vuelve a `RUNNING` con explicación y la opción «Forzar cierre». |
| Cierre forzado | Scarlett `ForceCloseSuspended` | `session_force_close` exige `confirm: true` (si no, `CONFIRM_FORCE_CLOSE`). Usa `TerminateProcess`/`SIGKILL` con identidad verificada. |
| Liberar sitio (`MakeRoom`) | **Rediseñado** | No hay reserva fija ni cierre automático. El `MemoryAdmissionController` (`nova-restore/src/admission.rs`) calcula la necesidad (1,5 GB de seguridad + pico medido del siguiente juego o 3 GB por defecto + margen por tendencia, máx. 2 GB). Si no cabe, **propone** una sesión (la más antigua cuya commit medida cubra el déficit) en `ApiError.data.close_candidate`. La UI pregunta y solo cierra si el usuario acepta. |
| Anticheat con certeza | Mejora sobre `Blocker` | `compat.rs`: certeza **Alta** (firmas en carpeta, proceso AC en el árbol o iniciado con el juego, ruta del fabricante), **Media** (títulos conocidos: CoD/Ricochet, Valorant/Vanguard, Overwatch, LoL, FACEIT) y **Baja** (servicios AC instalados en el sistema, multijugador competitivo). Alta y Media bloquean; Baja queda en el historial de la sesión. |
| Detección de deshielo externo | Nuevo (no existe en Scarlett) | El watchdog detecta que otro programa reanudó el juego y pasa la sesión a `RUNNING` con explicación. |

## 5. Qué no se adoptó y por qué

| Elemento de Scarlett | Motivo |
|---|---|
| Reserva fija de 10 GB | El requisito la prohíbe; la necesidad se calcula con mediciones. |
| Cierre automático de juegos (`MakeRoom`) | NOVA nunca cierra sin permiso. |
| Pulsar Esc al reanudar | El usuario rechaza las pulsaciones automáticas. |
| `startTicks == 0` aceptado como mismo proceso | Abre la puerta a tocar un proceso ajeno con PID reutilizado. |
| WMI (`System.Management`) | Innecesario: el registro da la misma información sin dependencia. |
| Descongelar antes de dormir / recongelar | Es código muerto en Scarlett y no está probado; NOVA no tiene ese flujo. |
| Ally, Xbox Mode, WinUI, PresentMon | No forman parte del objetivo y cambiarían las tecnologías principales. |

## 6. Límites que se mantienen

- La sesión en memoria (QR1) **no sobrevive a un reinicio de Windows**: se marca `LOST_REBOOT`.
- La memoria comprometida y la VRAM **no se liberan** al suspender. Solo puede bajar la RAM residente, y la cantidad la decide Windows.
- NOVA no modifica el pagefile, no purga la lista standby, no instala drivers, no inyecta código y no suspende procesos protegidos (PPL), del sistema ni con anticheat.
