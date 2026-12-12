# Investigación: proyectos open source relacionados con Quick Resume

Fecha: 2026-12-02. Fase exclusivamente de investigación: no se modificó código de NOVA ni se instaló
nada. Los repositorios se clonaron (superficiales o parciales) en una carpeta aparte como **datos no
confiables**: se leyeron, pero **no se compiló ni ejecutó** ninguno de sus programas.

## Leyenda de evidencia

Cada afirmación lleva una marca:

| Marca | Significado |
|---|---|
| **[DOC]** | Capacidad documentada por el proyecto o por el fabricante (README, manual, documentación oficial). |
| **[CÓD]** | Observada leyendo el código fuente (se indica archivo y función). |
| **[PRUEBA]** | Probada experimentalmente en esta investigación o en fases anteriores de NOVA (se indica dónde). |
| **[INF]** | Inferencia técnica razonada, no demostrada. |
| **[HIP]** | Hipótesis pendiente: requiere una prueba que no se pudo hacer aquí. |

## Resumen

| Proyecto | ¿Existe la URL? | Open source | Licencia | Qué aporta a NOVA |
|---|---|---|---|---|
| Nyrna | Sí | Sí | GPL-3.0 | Referencia de suspensión simple (mismo mecanismo que QR-1, sin transacción). |
| SuspendedNTime | Sí | Sí | MIT | Referencia de integración con Xbox Game Bar y mando; suspensión simple. |
| Pavise-Game | Sí | Sí | GPL-3.0-only | Referencia de gestión de recursos con registro de restauración; **no** es Quick Resume. |
| CRIU | Sí | Sí | GPL-2.0 (lib/ LGPL-2.1) | Checkpoint real de procesos, **solo Linux**; sin soporte de apps gráficas. |
| NVIDIA cuda-checkpoint | Sí | **No** (binario + EULA propietaria) | NVIDIA SDK EULA | Checkpoint de estado CUDA, **solo Linux**; no aplica a DirectX/Vulkan. |
| RetroArch / libretro | Sí | Sí | GPL-3.0 (libretro.h: MIT) | Save states verificables: base de QR-E, ya integrada y probada. |

Ninguna URL tuvo que corregirse. **cuda-checkpoint no es open source**: el repositorio publica un
binario y ejemplos bajo licencia propietaria de NVIDIA (ver §5).

---

## 1. Nyrna

- **URL:** https://github.com/Merrit/nyrna — revisado en el commit `c395aae` (2026-05-26).
- **Licencia:** GPL-3.0 [DOC].
- **Lenguajes:** Dart/Flutter (interfaz y lógica) + C++/CLI para una función nativa en Windows [CÓD].
- **Arquitectura:** aplicación de escritorio con una capa `native_platform` que abstrae procesos y
  ventanas por sistema operativo (`win32_process_repository.dart`, `linux_process_repository.dart`) y
  un `AppsListCubit` que coordina la interfaz [CÓD].

### APIs y archivos relevantes

| Archivo / función | Qué hace |
|---|---|
| `lib/native_platform/src/process/repository/src/win32_process_repository.dart` → `suspend(pid)` / `resume(pid)` | `OpenProcess(PROCESS_SUSPEND_RESUME)` + `NtSuspendProcess`/`NtResumeProcess` sobre el proceso y, recursivamente, sus hijos directos [CÓD]. |
| mismo archivo → `_getChildProcesses(pid)` | Enumera hijos con Toolhelp32 comparando el PID padre [CÓD]. |
| `.../win32/NativeLibrary/NativeLibrary/NativeLibrary.cpp` → `IsProcessSuspended` | Considera suspendido el proceso si algún hilo está en `Wait` con motivo `Suspended` [CÓD]. |
| `lib/apps_list/cubit/apps_list_cubit.dart` → `_suspend` / `_resume` | Minimiza la ventana (`SW_FORCEMINIMIZE`), espera 500 ms en Windows y suspende; al reanudar, reanuda y luego `SW_RESTORE`. Si la suspensión falla, intenta restaurar [CÓD]. |
| `linux_process_repository.dart` | `SIGSTOP`/`SIGCONT` y `pgrep -P` para hijos [CÓD]. |

Dependencia en Windows: paquete Dart `win32_suspend_process ^1.1.0` [CÓD, `pubspec.yaml`].

### Capacidades
- Congela CPU y GPU de un juego en Windows y Linux [DOC].
- Atajo global para suspender la ventana activa [DOC].

### Limitaciones (declaradas o observadas)
- El README dice explícitamente que libera recursos **excepto la RAM** y que no puede suspender a
  disco [DOC].
- Remite a criu.org/X_applications: CRIU no soporta aplicaciones gráficas [DOC].
- Avisa de que algunos juegos pueden fallar al reanudar y recomienda ejecutarse como administrador
  en Windows [DOC].
- Sin transacción: si falla un hijo, no se deshace lo ya suspendido; no verifica que todos los hilos
  queden suspendidos; identifica procesos solo por PID (sin hora de creación), con riesgo de
  reutilización de PID [CÓD].
- La espera fija de 500 ms tras minimizar es un retardo arbitrario [CÓD].

### Oportunidades para NOVA
- Confirma que el mecanismo de QR-1 (NtSuspendProcess) es el estándar de facto [DOC/CÓD].
- Idea aprovechable sin copiar código: minimizar antes de suspender reduce problemas con algunos
  juegos a pantalla completa. NOVA ya mide el *working set* antes de minimizar porque Windows recorta
  al minimizar (Fase 4).

### Riesgos
- GPL-3.0: no copiar código salvo que NOVA se distribuya bajo GPL-3.0 (ver
  `OPEN-SOURCE-LICENSE-COMPATIBILITY.md`).
- Recomendar ejecución como administrador contradice el principio de mínimo privilegio de NOVA.

---

## 2. SuspendedNTime

- **URL:** https://github.com/BassemMohsen/SuspendedNTime — commit `f220d8d` (2025-12-08).
- **Licencia:** MIT (Copyright 2025 Bassem Nomany) [DOC, `LICENSE.txt`].
- **Lenguajes:** C# (.NET). Widget UWP/XAML para Xbox Game Bar + backend de confianza total
  (`runFullTrust`) empaquetado como MSIX y publicado en Microsoft Store [CÓD, `Package.appxmanifest`].
- **Arquitectura:** el widget (sandbox AppContainer) habla con `Suspended.Backend` por una tubería con
  nombre en el espacio de objetos del paquete
  (`Sessions\<id>\AppContainerNamedObjects\<SID>\SuspendedPipe`) [CÓD, `Communication.cs`].

### APIs y archivos relevantes

| Archivo / función | Qué hace |
|---|---|
| `Suspended.Backend/GameSuspendController.cs` → `SuspendProcessTree` / `ResumeProcessTree` | `OpenProcess(PROCESS_SUSPEND_RESUME)` + `NtSuspendProcess`/`NtResumeProcess`, recursivo por hijos directos (Toolhelp32). Solo registra el NTSTATUS en consola [CÓD]. |
| mismo → `SuspendForegroundApp` / `SuspendApp` | Lista de exclusión por nombre (explorer, dwm, Discord, steamwebhelper, NVIDIA Overlay…), `SW_FORCEMINIMIZE`, `Task.Delay(500)` y suspensión [CÓD]. |
| mismo → `IsProcessSuspended` | Algún hilo en `Wait` + `Suspended` (igual criterio que Nyrna) [CÓD]. |
| `WindowProcessStateManager.cs` | Enumera ventanas, detecta cambio de primer plano y, si se activa, suspende el juego al perder el foco [CÓD]. Usa `Windows.Gaming.Preview.GamesEnumeration` para reconocer juegos. |
| `XboxComboListener.cs` | Combinación View + X del mando por XInput (SharpDX) [CÓD]. |
| `ModernStandbyMonitor.cs`, `PowerPolicyController.cs` | Detecta Modern Standby (S0ix) y **modifica el plan de energía** (`PowerWriteACValueIndex`, temporizadores de activación, ASPM…) [CÓD]. |

### Capacidades
- Pausa juegos desde Xbox Game Bar o con el mando [DOC].
- El README declara: CPU 0 %, GPU 0 %, **RAM sin cambios**; si se supera la RAM física, Windows
  pagina «como siempre» [DOC].
- Suspender antes de entrar en S0ix [DOC].

### Limitaciones
- Sin transacción, sin verificación de hilos, sin hora de creación (reutilización de PID) [CÓD].
- Retardo fijo de 500 ms [CÓD].
- El propio README avisa de anticheat y de motores no pensados para congelarse [DOC].
- Cambia configuración de energía del sistema (persistente) [CÓD].

### Oportunidades para NOVA
- Patrón útil de integración: **widget de Game Bar + backend full-trust** como alternativa futura al
  overlay propio, y combinación de mando para abrir el Switcher (XInput, sin inyección) [INF].
- Licencia MIT: fragmentos adaptables con aviso de copyright, aunque NOVA ya supera su lógica de
  suspensión.

### Riesgos
- Suspender al perder el foco de forma automática choca con la regla de NOVA de no actuar sin
  decisión del usuario.
- Modificar el plan de energía deja cambios permanentes (prohibido en NOVA).

---

## 3. Pavise-Game

- **URL:** https://github.com/dulaiduwang003/Pavise-Game — commit `ee28abc` (2026-12-02), versión de
  código 3.3.2.0.
- **Licencia:** GPL-3.0-only (SPDX en `NOTICE`) [DOC].
- **Lenguajes:** C# (.NET Framework 4.7.2) + C++ nativo (`src/Native/PaviseCpu.cpp`,
  `PaviseEtw.cpp`, objetos precompilados con Zig) [DOC/CÓD].
- **Qué es:** orquestador de recursos **durante** el juego: rebaja prioridad de procesos en segundo
  plano, afinidad de CPU, planes de energía, temporizadores, prioridades de E/S y de memoria. **No es
  Quick Resume** ni suspende juegos para cambiar entre ellos [DOC].
- **Requisitos:** Windows 10 2004+, **privilegios de administrador** [DOC].

### APIs y archivos relevantes

| Archivo | Qué hace |
|---|---|
| `src/Background/Jobs/BackgroundResourceJobPlatform.cs` | Job Objects con `JOBOBJECT_CPU_RATE_CONTROL_INFORMATION` (tope de CPU) y `SetIoRateControlInformationJobObject` para procesos de fondo [CÓD]. |
| `src/Background/Jobs/AntiCheatJobPlatform.cs` | Job con límites extendidos aplicado **a procesos de anticheat ACE** (opcional, apagado por defecto) [CÓD/DOC]. |
| `src/Tuning/Memory/Standby/StandbyMemoryControl.cs` | Vacía la lista standby **global** con `NtSetSystemInformation(80, 4)` tras adquirir el privilegio con `RtlAcquirePrivilege` [CÓD]. |
| `src/Tuning/Memory/Manual/WindowsManualMemoryNative.cs` | `SetSystemFileCacheSize` y combinación de páginas (`NtSetSystemInformation` clase 130) [CÓD]. |
| `src/Interop/Win32/Native.PowerThrottling.cs` | EcoQoS por `SetProcessInformation(ProcessPowerThrottling)` [CÓD]. |
| `src/Frame/NativeFrameThreads.cs` | `Get/SetThreadInformation` con `MEMORY_PRIORITY_INFORMATION` [CÓD]. |
| `docs/experiments/recovery.md`, `job-limits.md` | Protocolo de restauración: guardar valor original y propietario, verificar identidad (PID + hora de creación), leer de vuelta, presupuesto de reintentos, no cerrar el registro sin prueba de salida [DOC]. |

### Capacidades útiles como referencia
- **Disciplina de restauración** muy rigurosa (registro antes de modificar, lectura de comprobación,
  restauración tras salida anómala) [DOC]. Es la misma filosofía que el *rollback* de QR-1.
- Jobs con tope de CPU verificados en sus experimentos (11 objetos, datos del 2026-11-10) [DOC].

### Limitaciones y riesgos para NOVA
- Varias técnicas están **prohibidas** en NOVA: limpieza global de standby, tocar procesos de
  anticheat, cambiar nombres de GPU («GPU spoofing»), desactivar VBS/mitigaciones, requerir
  administrador [DOC].
- GPL-3.0-only: solo estudio e ideas, salvo que NOVA adopte GPL-3.0.
- No aporta nada para persistir o restaurar un juego.

### Oportunidad concreta
- Prioridad de memoria por proceso (`ProcessMemoryPriority`, documentada por Microsoft) como
  alternativa suave a `EmptyWorkingSet` para juegos suspendidos: marca sus páginas como primeras
  candidatas a salir de RAM sin forzar el recorte [INF; HIP: medir en el PC del usuario].

---

## 4. CRIU (+ plugins `cuda` y `amdgpu`)

- **URL:** https://github.com/checkpoint-restore/criu — commit `226caf4` (2026-11-30). Se leyó un
  subconjunto (README, COPYING, Documentation, `criu/cr-dump.c`, `cr-restore.c`, `mem.c`, `pie/`,
  `plugins/`).
- **Licencia:** GPL-2.0 (solo versión 2), salvo `lib/` bajo LGPL-2.1 [DOC, `COPYING`].
- **Lenguaje:** C. **Sistema:** solo Linux («checkpoint/restore functionality for Linux») [DOC].

### Cómo funciona
- Congela el árbol, inyecta un «parásito» en cada proceso (ptrace + `compel`) para leer su estado
  desde dentro, y vuelca memoria anónima, hilos, ficheros, sockets y tuberías a imágenes en disco
  [DOC]. En código: `cr-dump.c` → `dump_one_task` llama a `parasite_infect_seized` y después
  `compel_cure` [CÓD].
- Restaura recreando el árbol con `cr-restore.c` [CÓD].
- Requiere root o `CAP_SYS_ADMIN`/`CAP_CHECKPOINT_RESTORE` (`--unprivileged`) [DOC,
  `Documentation/criu.txt`].

### GPU
- `plugins/cuda`: usa la API de checkpoint del driver CUDA (r580+) o la utilidad `cuda-checkpoint`
  (r565/r570) [DOC, `plugins/cuda/README.md`].
- `plugins/amdgpu`: soporta **ROCm/KFD** (cómputo). Su README describe que CRIU no puede, de serie,
  con dispositivos con estado propio en el kernel, y el plugin trata objetos de memoria y *render
  nodes* para cómputo [DOC]. No hay soporte para restaurar una sesión gráfica (X11/Wayland,
  OpenGL/Vulkan de presentación) [DOC: criu.org/X_applications citado por Nyrna].

### Para NOVA
- **No aplicable a juegos de Windows**: es Linux, requiere privilegios y se basa en inyección de
  código (prohibida para NOVA) [DOC/CÓD].
- No se puede usar desde WSL2 para restaurar procesos nativos de Windows: CRIU solo ve procesos del
  núcleo Linux de la VM de WSL [INF sólida: los procesos Windows no existen en ese núcleo].
- Valor: referencia conceptual de qué significa un checkpoint completo (memoria + hilos + descriptores
  + dispositivos), útil para no llamar «checkpoint» a lo que no lo es.

---

## 5. NVIDIA cuda-checkpoint

- **URL:** https://github.com/NVIDIA/cuda-checkpoint — commit `ffac063` (2026-11-20).
- **Licencia:** **propietaria**. Binario en `bin/x86_64_Linux` y `bin/aarch64_Linux` bajo «NVIDIA
  Software License Agreement and CUDA Supplement»; los ejemplos de `src/` llevan
  `SPDX-License-Identifier: LicenseRef-NvidiaProprietary` [DOC/CÓD]. **No es open source.**
- **Sistema:** Linux («within a running Linux process») [DOC].

### Funcionamiento [DOC, README]
1. *lock*: bloquea las APIs del driver CUDA que lanzan trabajo.
2. Espera a que termine el trabajo ya enviado.
3. Copia la memoria del dispositivo a memoria del host gestionada por el driver.
4. Libera todos los recursos GPU del proceso.
Al restaurar: readquiere la GPU, copia la memoria de vuelta a las **mismas direcciones**, recrea
contextos y *streams*, y desbloquea. **No suspende los hilos de CPU**; para persistir a disco hay
que combinarlo con CRIU.

- Driver ≥ 550; integración con CRIU 4.0+, API del driver (`cuCheckpointProcessLock`,
  `…Checkpoint`, `…Restore`, `…Unlock`, `…GetState`) desde r570; migración entre GPU desde r580;
  almacenamiento propio desde r615 + CUDA 13.4 (`r615-custom-storage.c`) [DOC/CÓD].
- Limitaciones declaradas: sin memoria UVM ni IPC exportada con `cuMemExportToShareableHandle`; si
  hay error, no intenta dejar el proceso en buen estado [DOC].

### Para NOVA
- Es la **única prueba pública** de que el driver puede vaciar y reconstruir el estado GPU de un
  proceso, pero **solo para CUDA en Linux**. No dice nada de Direct3D, Vulkan ni OpenGL de
  presentación [DOC]. **No se debe extrapolar a DirectX.**
- La guía de CUDA en WSL de NVIDIA no menciona checkpoint/restore entre lo soportado; además en WSL
  `nvidia-smi` no soporta todas las consultas y no hay interoperabilidad OpenGL‑CUDA [DOC]. Uso en
  WSL2: **no documentado** [HIP].
- Bajo WDDM (Windows), NVML informa siempre «no disponible» para la memoria GPU por proceso [DOC,
  referencia NVML]. NOVA debe seguir usando PDH.

---

## 6. RetroArch / libretro

- **URL:** https://github.com/libretro/RetroArch — commit `2449b54` (2026-12-03). Lectura parcial.
- **Licencia:** GPL-3.0 [DOC, `COPYING`]. `libretro-common/include/libretro.h` tiene licencia
  **MIT** [CÓD].
- **Lenguaje:** C.

### APIs relevantes
| Archivo | Contenido |
|---|---|
| `libretro.h` → `retro_serialize_size`, `retro_serialize`, `retro_unserialize` | Interfaz que cada núcleo implementa para guardar y cargar su estado completo [CÓD]. |
| `libretro.h` → `RETRO_SERIALIZATION_QUIRK_*` | Avisos del núcleo: estado incompleto, debe inicializarse antes, tamaño variable, **solo misma sesión** (`SINGLE_SESSION`), dependiente de *endianness* o de plataforma [CÓD]. |
| `tasks/task_save.c` | Formato `RASTATE1` con bloques `MEM `, `ACHV`, `RPLY`, `END ` [CÓD]. |
| `command.h` / `command.c` | Comandos de red (puerto por defecto 55355): `SAVE_STATE`, `LOAD_STATE`, `GET_STATUS`, `QUIT`, `PAUSE_TOGGLE` y, en la versión actual, `SAVE_STATE_SLOT <n>` / `LOAD_STATE_SLOT <n>` [CÓD]. |

### Estado en NOVA
- Adaptador QR-E implementado (`crates/nova-restore/src/emulators/retroarch.rs`): `--appendconfig`
  con carpeta de estados propia, `config_save_on_exit=false`, guardado, verificación SHA-256, cierre,
  nuevo proceso, `LOAD_STATE` y confirmación por la línea del log [PRUEBA].
- Repetido hoy (POC 5): **9/9 con Genesis Plus GX y 9/9 con Nestopia**, RetroArch 1.18.0 en Linux.
- Oportunidad: cuando la versión instalada lo soporte, usar `LOAD_STATE_SLOT n` en vez de fijar la
  ranura por configuración [CÓD; HIP: comprobar desde qué versión existe].
- Riesgo: el *quirk* `SINGLE_SESSION` invalida la persistencia tras cerrar en algunos núcleos; NOVA
  debe leerlo (o consultarlo en el `.info`) y bajar ese núcleo a «solo en memoria» [INF].

---

## 7. Otros emuladores con save states controlables desde fuera

| Emulador | Mecanismo externo | Evidencia | Valoración |
|---|---|---|---|
| PCSX2 (PS2) | Protocolo **PINE** (IPC por TCP en Windows, socket Unix en Linux; ranura 28011): `MsgSaveState` (9), `MsgLoadState` (0xA), título, ID, versión | [DOC] wiki de PCSX2 y código del servidor PINE | Candidato fuerte para un segundo adaptador QR-E. No probado [HIP]. |
| RPCS3 (PS3) | IPC compatible con opcodes PINE (según herramientas de terceros) | [DOC terceros, sin verificar en RPCS3] | Verificar antes de usar [HIP]. |
| DuckStation (PS1) | Tuvo servidor PINE; el commit «System: Drop IPC server» lo eliminó | [DOC] | **Descartado** para control remoto. |
| mGBA (GBA) | API Lua (0.10+): `saveStateSlot`, `loadStateSlot`, `saveStateFile`, `loadStateFile`; sockets TCP propios | [DOC] mgba.io/docs/scripting | Posible, pero el usuario debe cargar un script dentro del emulador. |
| Dolphin (GC/Wii) | `-s/--save_state=<archivo>` carga un estado **al arrancar** | [DOC] | Solo carga; guardar exige acción del usuario o atajos de teclado → **parcial**. |
| PPSSPP (PSP) | API WebSocket de depuración | [DOC] existe la API; no se encontró documentación de comandos de save state | **No demostrado**. |

Licencias de estos emuladores: no se verificaron en sus repositorios durante esta fase; antes de
cualquier integración hay que leer su `LICENSE` (ver documento de licencias).

---

## 8. Matriz comparativa final

Valores: **Sí / Parcial / No / No demostrado / No aplicable**.

| Proyecto | SO | Checkpoint CPU | Checkpoint GPU | Liberación RAM | Liberación VRAM | Restauración desde SSD | DirectX | Vulkan | Persistencia tras reinicio | Licencia | Integración NOVA |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Nyrna | Windows, Linux | No | No | No | No | No | Parcial (congela, no guarda) | Parcial (congela, no guarda) | No | GPL-3.0 | Solo referencia |
| SuspendedNTime | Windows | No | No | No | No | No | Parcial (congela, no guarda) | Parcial (congela, no guarda) | No | MIT | Referencia; ideas de Game Bar/mando |
| Pavise-Game | Windows | No | No | No aplicable (gestiona fondo, no juegos suspendidos) | No | No | No aplicable | No aplicable | No | GPL-3.0-only | Solo referencia (restauración) |
| CRIU | Linux | Sí | Parcial (vía plugins CUDA/ROCm, solo cómputo) | Sí (el proceso deja de existir) | Parcial (solo con plugin) | Sí | No | No | Sí | GPL-2.0 / LGPL-2.1 | No aplicable (Linux, inyección) |
| cuda-checkpoint | Linux | No (por sí solo) | Sí (solo CUDA) | No | Sí (solo CUDA) | Sí con CRIU | No | No | Sí con CRIU | Propietaria NVIDIA | No aplicable |
| RetroArch | Windows, Linux, otros | Sí (estado del núcleo emulado) | Sí (el núcleo serializa su GPU emulada) | Sí (se cierra) | Sí (se cierra) | Sí | No aplicable | No aplicable | Sí (salvo núcleos `SINGLE_SESSION`) | GPL-3.0 | **Integrado (QR-E), probado** |
| PCSX2 (PINE) | Windows, Linux, macOS | Sí (documentado) | Sí (documentado) | Sí (al cerrar) | Sí (al cerrar) | Sí (documentado) | No aplicable | No aplicable | No demostrado | Verificar | Candidato; no probado |
| **NOVA QR-1 actual** | Windows | No (congela, no guarda) | No | Parcial (*working set*; commit no) | No (Windows puede desplazarla a compartida) | No | Parcial (congela) | Parcial (congela) | No | Sin licencia declarada | En producción, probado 13/13 y 15/15 |

En «DirectX/Vulkan», «Parcial» significa que el juego se congela y se reanuda en memoria; nadie de la
lista **guarda ni restaura** estado DirectX/Vulkan de un juego nativo.

---

## 9. Fuentes

- Repositorios leídos (commits indicados en cada sección).
- Microsoft Learn: `PSS_CAPTURE_FLAGS`, `PssCaptureSnapshot`, `SetInformationJobObject`, Job Objects,
  `IDXGIAdapter3::QueryVideoMemoryInfo`, `SetVideoMemoryReservation`, residencia D3D12, *device lost*
  en D3D11, GPU partitioning en Windows Server 2025.
- NtDoc (cabeceras phnt): `NtCreateProcessStateChange`, `NtChangeProcessState`,
  `NtSuspendProcess` («Use NtCreateProcessStateChange instead»).
- NVIDIA: README de cuda-checkpoint, CUDA on WSL User Guide, referencia NVML (`usedGpuMemory` bajo
  WDDM).
- Khronos: `VkResult` / *Lost Device*.
- PCSX2 wiki (IPC/PINE), mGBA scripting API, Dolphin opciones de línea de comandos, PPSSPP WebSocket API.
