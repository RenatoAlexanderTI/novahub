# Viabilidad técnica de Quick Resume 2.0 y del checkpoint persistente (QR-P)

Fecha: 2026-12-02. Leyenda de evidencia: **[DOC]** documentado · **[CÓD]** observado en código ·
**[PRUEBA]** probado · **[INF]** inferencia técnica · **[HIP]** hipótesis pendiente
(ver `RESEARCH-OPEN-SOURCE-QUICK-RESUME.md`).

Equipo de referencia: Ryzen 7 5700X, RTX 4060 8 GB, 16 GB RAM, Windows 11, SSD.

---

## 0. Conclusiones (presentación final)

**1. Proyectos más útiles.** RetroArch/libretro (save states reales, ya integrado y probado) y PCSX2
por su protocolo PINE (segundo candidato QR-E). Como referencia de ingeniería, Pavise (disciplina de
restauración) y cuda-checkpoint (demuestra qué hace falta para vaciar una GPU: el propio driver).

**2. Qué se puede usar directamente.** RetroArch como **proceso externo** controlado por línea de
comandos y comandos de red (lo que NOVA ya hace). El protocolo PINE (especificación de un protocolo,
implementable sin copiar código GPL). APIs documentadas de Windows: `NtSuspendProcess`,
`EmptyWorkingSet`, `SetProcessInformation(ProcessMemoryPriority)`, contadores PDH de GPU.

**3. Solo referencia.** Nyrna (GPL-3.0), Pavise (GPL-3.0-only), CRIU (GPL-2.0, Linux),
cuda-checkpoint (propietario, Linux), SuspendedNTime (MIT, pero NOVA ya lo supera; solo ideas de Game
Bar y mando).

**4. Mejor combinación.** Alternativa F (híbrida): QR-1 con suspensión profunda para juegos nativos
compatibles + QR-E/QR-P con adaptadores de emulador + interfaz de adaptadores cooperativos para el
día en que un juego ofrezca guardado/reanudación + QR-0 explícito para anticheat y online.

**5. Límites insuperables (sin inyección, drivers ni manipular juegos).**
- Windows no tiene API para **restaurar** un proceso desde una instantánea: `PssCaptureSnapshot`
  solo captura [DOC]. Sin eso no hay QR-P para juegos nativos.
- El estado de Direct3D/Vulkan/OpenGL vive en el driver de usuario, el driver de núcleo y
  `dxgkrnl`; solo la propia aplicación puede recrear su dispositivo tras un *device removed/lost*
  [DOC]. Nadie de fuera puede serializarlo ni reconstruirlo.
- La VRAM y la memoria comprometida de un proceso vivo no se pueden liberar desde fuera [DOC/INF].
- Una sesión online o protegida por anticheat no se puede congelar ni restaurar con seguridad.

**6. Primer prototipo.** P1 «Sonda de capacidades» de solo lectura + P2 «QR-P de RetroArch tras
reiniciar Windows» (ver `QR-P-PROTOTYPE-ROADMAP.md`). Son pequeños, verificables y no tocan juegos
protegidos.

**7. Cambios que NOVA necesita.** Separar la *estrategia* de reanudación de la *sesión*
(`ResumeAdapter`), manifiesto de checkpoint con integridad, estado `SAVED` persistente que sobreviva
al reinicio, sonda de capacidades y etiquetas honestas en la interfaz (ver
`NOVA-QR2-ARCHITECTURE.md`).

**8. Expectativas realistas en tu PC.** Ver §6: varios juegos suspendidos en memoria son posibles
mientras quepan en la memoria comprometida; la RAM física de los suspendidos baja mucho, la VRAM no
se libera (Windows puede desplazarla a memoria compartida); nada sobrevive a un reinicio salvo los
emuladores.

---

## 1. Tecnologías investigadas

| Tecnología | ¿Qué hace realmente? | ¿Restaura? | Evidencia | ¿Sirve para NOVA? |
|---|---|---|---|---|
| `NtSuspendProcess` / `NtResumeProcess` | Congela/descongela todos los hilos. No toca memoria. | Sí, en memoria | [DOC/PRUEBA] 13/13, 15/15 | Sí (QR-1) |
| `NtCreateProcessStateChange` + `NtChangeProcessState` (Windows 11) | Suspende con un objeto: si el proceso que suspendió muere y se libera el objeto, el sistema **deshace** la suspensión automáticamente [DOC, NtDoc]. NtDoc marca `NtSuspendProcess` como «usar NtCreateProcessStateChange en su lugar». | Sí, en memoria | [DOC] | **Mejora candidata**: evita juegos congelados para siempre si el agente se cae; pero entonces la suspensión **no sobrevive** a un reinicio del agente [INF]. Hay que decidir (§5). |
| Job Objects | Límites de CPU, E/S, memoria comprometida, afinidad. `JOBOBJECT_FREEZE_INFORMATION` existe solo en cabeceras no documentadas [DOC: solo phnt]. | No | [DOC] | Útil para limitar; congelar por Job no está documentado → no usar. |
| `PssCaptureSnapshot` + `PSS_CAPTURE_VA_CLONE` | Clona las páginas privadas y secciones compartibles para diagnóstico/volcados [DOC]. | **No existe API de restauración** | [DOC] | No |
| `EmptyWorkingSet` | Saca páginas de la RAM física a las listas modificada/standby; Windows las comprime o pagina y las devuelve al tocar la memoria. | — | [DOC/PRUEBA] 409 MB | Sí (suspensión profunda) |
| `SetProcessInformation(ProcessMemoryPriority)` | Baja la prioridad de las páginas del proceso: salen primero de RAM cuando hay presión, sin recorte forzado. | — | [DOC] | Candidata suave [HIP] |
| Compresión de memoria / standby / pagefile | Gestionadas por Windows. Vaciar la standby global requiere privilegio y afecta a todo el sistema. | — | [DOC/CÓD Pavise] | No se tocan (prohibido) |
| Presupuesto DXGI (`QueryVideoMemoryInfo`) | Presupuesto y uso **del proceso que llama** [DOC]. Si una app supera su presupuesto, el sistema puede congelarla y paginarla [DOC]. | — | [DOC] | Solo informativo; PDH para terceros |
| D3D11/D3D12 *device removed* | La app debe recrear dispositivo y recursos [DOC]. | Solo la app | [DOC] | Prueba de que la GPU no se puede «reanudar» desde fuera |
| Vulkan `VK_ERROR_DEVICE_LOST` | El dispositivo lógico deja de ser usable; la app debe recrearlo [DOC]. | Solo la app | [DOC] | Idem |
| NVML | Bajo WDDM, la memoria GPU por proceso siempre «no disponible» [DOC]. | — | [DOC] | No para métricas por proceso |
| CUDA checkpoint (driver) | Vacía/rehace estado **CUDA** en **Linux** [DOC]. | Sí (CUDA) | [DOC] | No aplica a juegos |
| CRIU | Checkpoint completo de procesos **Linux** con inyección ptrace [DOC/CÓD]. | Sí | [DOC] | No aplica |
| WSL2 | Linux en VM ligera; CUDA vía GPU-PV; checkpoint CUDA no documentado ahí [DOC/HIP]. | — | — | No aplica a procesos Windows |
| Hyper-V + GPU-P | Soporte documentado en Windows Server 2025 / Azure Local; live migration con GPU-P, pero «el driver NVIDIA no soporta aún GPU partitioning para live migration» [DOC]. | No demostrado para juegos | [DOC] | No |
| QEMU/libvirt + VFIO | Un dispositivo pasado por VFIO bloquea en general instantáneas/migración salvo GPUs con soporte de migración específico [INF]. | No demostrado | [INF] | No |
| Save states de emulador | Serializan el estado completo de la máquina emulada [DOC/CÓD]. | Sí, desde disco | [PRUEBA] 9/9 | Sí (QR-E/QR-P) |

---

## 2. QR-P (checkpoint persistente) por caso

| Caso | ¿QR-P posible? | Motivo |
|---|---|---|
| Todos los juegos de Windows | **No** | No hay API de restauración de procesos; habría que reconstruir estado de núcleo, handles, sockets y GPU [DOC/INF]. |
| DirectX 11 | **No** | El dispositivo solo lo recrea la propia aplicación [DOC]. |
| DirectX 12 | **No** | Idem; además residencia y presupuesto los gestiona la app [DOC]. |
| Vulkan | **No** | `VK_ERROR_DEVICE_LOST` obliga a la app a recrear [DOC]. |
| OpenGL | **No** | Contexto ligado al driver y a la ventana [INF]. |
| Juegos con anticheat | **No (y prohibido)** | Además QR-1 tampoco: QR-0 [DOC del propio NOVA]. |
| Juegos offline | **Solo cooperativo** | Si el juego ofrece guardar/reanudar (guardado rápido, CLI, API). No se conoce ninguno en la biblioteca del usuario [HIP]. |
| Juegos online | **No** | La sesión del servidor no se puede congelar ni restaurar [INF]. |
| Emuladores | **Sí** | RetroArch probado [PRUEBA]; PCSX2 documentado [DOC]; mGBA con script [DOC]; Dolphin solo carga [DOC]. |
| Apps CUDA en Linux | Sí (fuera del alcance) | CRIU + cuda-checkpoint [DOC]. No extrapolable a DirectX. |

---

## 3. Alternativas A–F

| | Alternativa | Viable | Libera RAM | Libera VRAM | Sobrevive reinicio | Riesgo | Veredicto |
|---|---|---|---|---|---|---|---|
| A | Suspensión profunda (QR-1 + recorte) | Sí | Parcial (física sí, commit no) | No | No | Bajo con transacción y lista QR-0 | **Mantener** |
| B | Checkpoint de proceso | No en Windows | — | — | — | — | Descartada |
| C | Checkpoint de VM | No para juegos | Sí (toda la VM) | No demostrado | No demostrado | Anticheat, rendimiento, GPU-P no soportado en GeForce/cliente [DOC/INF] | Descartada |
| D | Cooperativo por juego | Solo si el juego lo ofrece | Sí (se cierra) | Sí (se cierra) | Sí | Bajo (API del propio juego) | **Preparar la interfaz**, sin adaptadores inventados |
| E | Emulador | Sí | Sí | Sí | Sí | Bajo | **Ampliar** (PCSX2 PINE) |
| F | Híbrida A+D+E (+QR-0) | Sí | Según tipo | Según tipo | Según tipo | Bajo | **Recomendada** |

---

## 4. Qué requiere hardware, drivers o privilegios

| Función | RTX/NVIDIA | Driver | CUDA | WSL2 | Hyper-V | Elevación |
|---|---|---|---|---|---|---|
| QR-1 / suspensión profunda | No | — | No | No | No | No (juegos del mismo usuario; NOVA rechaza procesos elevados) |
| Métricas VRAM por proceso (PDH) | No | WDDM 2.x | No | No | No | No |
| NVML | Sí | NVIDIA | No | No | No | No — pero sin memoria por proceso bajo WDDM |
| QR-E RetroArch / PCSX2 | No | — | No | No | No | No |
| cuda-checkpoint | Sí | ≥ 550 (570+ para CRIU 4 y API) | Sí | No soportado/documentado | No | Root/CAP para CRIU |
| Hyper-V GPU-P | GPU compatible SR-IOV | Drivers de virtualización | No | No | Windows Server 2025 | Sí |
| Vaciar standby global (Pavise) | No | — | No | No | No | Sí → **prohibido en NOVA** |

---

## 5. Decisiones técnicas que salen de la investigación

1. **API de suspensión.** `NtCreateProcessStateChange` deshace la suspensión si muere quien la hizo
   [DOC]. Ventaja: nunca quedan juegos congelados huérfanos. Inconveniente: si NOVA se reinicia,
   la sesión se reanuda sola (hoy NOVA conserva la sesión suspendida tras reiniciarse, probado).
   Propuesta: mantener `NtSuspendProcess` y estudiarla como opción «modo seguro» [HIP].
2. **Prioridad de memoria** como paso previo o alternativa a `EmptyWorkingSet` [HIP; medir].
3. **QR-P = persistencia verificable**, no «checkpoint de proceso». Se define como: un estado en disco
   con integridad comprobada, que un adaptador sabe cargar en un proceso nuevo, y cuya carga queda
   confirmada por el programa (log, respuesta IPC). Hoy solo lo cumplen los emuladores.

---

## 6. Expectativas realistas en tu PC (16 GB RAM, RTX 4060 8 GB)

Datos medidos en tu equipo:
- Proceso de prueba: 409 MB de RAM física liberados al suspender, 16/16 hilos en 66 ms [PRUEBA].
- Sifu suspendido: 205 MB liberados, 3,4 GB de memoria comprometida, 1,1 GB de VRAM (captura de la
  vista Quick Resume) [PRUEBA].
- Fortnite: QR-0 por EasyAntiCheat [PRUEBA].

Estimación [INF, a confirmar con P6]:
- El límite real es la **memoria comprometida** (RAM + pagefile). Un juego suspendido sigue
  ocupando todo su commit. Con un pagefile gestionado por el sistema, juegos del tamaño de Sifu
  (≈3,5 GB) permiten varias sesiones; juegos grandes (8–12 GB de commit) permiten una o dos además
  del activo. NOVA ya lo calcula con su política de admisión (margen 1,5 GiB + reserva del siguiente
  juego).
- La **RAM física** de los suspendidos baja con la suspensión profunda; volver a ellos cuesta leer
  esas páginas de la memoria comprimida o del SSD (reanudación más lenta que sin recorte).
- La **VRAM** (8 GB) no se libera. Si el juego activo necesita más, WDDM puede desplazar asignaciones
  de los suspendidos a memoria compartida (RAM del sistema). Se mostrará como «desplazada».
- **Reinicio de Windows:** se pierden todas las sesiones QR-1. Solo QR-E (emuladores) vuelve.

---

## 7. Pruebas de concepto (POC)

### POC 1 — Comparar la suspensión de Nyrna, SuspendedNTime y NOVA

- **Objetivo:** saber si alguno suspende mejor o más seguro que QR-1.
- **Requisitos:** código fuente de los tres (leído). Ejecutar Nyrna/SuspendedNTime en tu PC no se hizo:
  esta fase prohíbe instalar software, y ambos usan la misma llamada que NOVA.
- **Procedimiento:** lectura comparada de las funciones de suspensión (archivos citados).
- **Código comparado:**
  - Nyrna `win32_process_repository.dart::suspend` → `OpenProcess(PROCESS_SUSPEND_RESUME)`,
    `NtSuspendProcess`, luego hijos directos de forma recursiva.
  - SuspendedNTime `GameSuspendController.cs::SuspendProcessTree` → igual, solo registra el NTSTATUS.
  - NOVA `crates/nova-restore/src/process.rs::suspend_tree` → árbol completo del juego (hijos y
    procesos en su carpeta), identidad PID + hora de creación, verificación de que todos los hilos
    quedan suspendidos (`system_threads`), detección de procesos nuevos durante la operación,
    `rollback` ante cualquier fallo, recorte opcional (`K32EmptyWorkingSet`) medido.
- **Resultados:**

  | Aspecto | Nyrna | SuspendedNTime | NOVA |
  |---|---|---|---|
  | Mecanismo | NtSuspendProcess | NtSuspendProcess | NtSuspendProcess |
  | Árbol | Hijos directos recursivos | Hijos directos recursivos | Árbol + procesos de la carpeta del juego |
  | Identidad | PID | PID | PID + hora de creación |
  | Verifica hilos | No | No | Sí |
  | Rollback | Restaura si falla el proceso principal | No | Sí, transaccional |
  | Anticheat | Aviso | Aviso | Bloqueo QR-0 por señales |
  | Libera RAM | No (declarado) | No (declarado) | Sí, física (medido) |
  | Retardo fijo | 500 ms | 500 ms | No |
- **Limitaciones:** comparación de código, no de ejecución.
- **Conclusión:** ninguno aporta un mecanismo mejor; NOVA ya es más seguro. No hay nada que adoptar
  salvo ideas de interfaz (Game Bar, mando).

### POC 2 — Reducción de RAM

- **Objetivo:** medir cuánta RAM física libera un juego suspendido sin técnicas agresivas.
- **Requisitos:** Windows 11, `nova-qr-lab`.
- **Procedimiento:** ya ejecutado en Fases 3–4: `nova-qr-lab qr1` y `engine` (medición antes de
  minimizar, recorte, medición después).
- **Código:** `crates/nova-restore/src/process.rs` (`suspend_tree(..., trim)`),
  `crates/nova-restore/src/win.rs` (`K32EmptyWorkingSet`, `K32GetProcessMemoryInfo`).
- **Resultados [PRUEBA]:** 409–410 MB liberados en el proceso de prueba; Sifu 205 MB. La memoria
  comprometida no baja (esperado).
- **Limitaciones:** falta la medición con dos juegos de Steam reales y la comparación profunda/ligera
  en tiempos de reanudación (pendiente de tu verificación de la Fase 4).
- **Conclusión:** la reducción de RAM física es real y segura; el límite de sesiones lo marca el
  commit. `ProcessMemoryPriority` queda como hipótesis a medir (P6).

### POC 3 — Checkpoint persistente de una app simple (CRIU)

- **Objetivo:** observar un checkpoint/restore real de proceso.
- **Requisitos:** Linux con CRIU instalado y root o `CAP_CHECKPOINT_RESTORE`.
- **Estado: NO EJECUTADO.** CRIU no está instalado en este entorno y esta fase prohíbe instalar
  dependencias. Tampoco aplicaría a Windows.
- **Procedimiento (para otro equipo Linux):** `criu dump -t <pid> --images-dir d --shell-job`;
  `criu restore --images-dir d --shell-job`; comprobar que un contador continúa.
- **Conclusión:** aunque funcionara, no hay equivalente en Windows; no cambia el diseño de NOVA.

### POC 4 — CUDA checkpoint

- **Objetivo:** comprobar el ciclo lock → checkpoint → restore → unlock.
- **Requisitos:** Linux, GPU NVIDIA, driver ≥ 570, root para CRIU.
- **Estado: NO EJECUTADO.** Este entorno no tiene GPU NVIDIA ni `cuda-checkpoint`, y no se instalan
  dependencias. En tu PC solo cabría vía WSL2, donde no está documentado [HIP].
- **Procedimiento (documentado por NVIDIA):** compilar `src/counter.cu`, `cuda-checkpoint --toggle
  --pid <pid>`, `criu dump`, `criu restore`, `cuda-checkpoint --toggle`, comprobar el contador.
- **Conclusión:** demuestra checkpoint de estado **CUDA**. **No se extrapola a DirectX ni a Vulkan.**

### POC 5 — RetroArch

- **Objetivo:** guardar, cerrar, abrir un proceso nuevo y cargar el estado con confirmación.
- **Requisitos:** RetroArch 1.18.0, núcleos Genesis Plus GX y Nestopia, ROM de prueba propia.
- **Procedimiento:** `nova-qr-lab qre <retroarch> <núcleo> <rom>` (2026-12-02, Linux).
- **Código:** `crates/nova-restore/src/emulators/retroarch.rs`.
- **Resultados [PRUEBA]:** 9/9 con Genesis Plus GX y 9/9 con Nestopia: juego en curso, estado
  guardado con SHA-256, cierre, integridad, proceso nuevo, carga confirmada por RetroArch, estado
  alterado rechazado, `retroarch.cfg` intacto. Un primer intento sin sesión D-Bus falló porque
  RetroArch no respondía a comandos de red (problema del entorno, no de NOVA).
- **Limitaciones:** no se probó tras un reinicio de Windows; núcleos con `SINGLE_SESSION` no deben
  considerarse persistentes.
- **Conclusión:** QR-E es hoy la única restauración persistente demostrada.

---

Fuentes: ver §9 de `RESEARCH-OPEN-SOURCE-QUICK-RESUME.md` (repositorios con commit, Microsoft Learn, NtDoc, NVIDIA, Khronos, documentación de emuladores).
