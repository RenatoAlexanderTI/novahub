# Quick Resume — diagnóstico de suspensiones no verificadas

Caso de partida: *Marvel's Spider-Man: Miles Morales* (5 de diciembre de 2026). La suspensión se canceló con «13/15 hilos» y el juego quedó marcado como no compatible.

## 1. Evidencia del caso

Fuentes: `agent.log.2026-12-05` y `nova.db` del equipo, sesión `s18ee61c7623075542df80002`.

**Árbol que NOVA suspendió, en orden hojas → raíz:**

| PID | Proceso |
|---|---|
| 12584 | `crs-video.exe` |
| 21412 | `crs-handler.exe` |
| 12120 | `MilesMorales.exe` (ejecutable principal) |

**Qué falló:** `crs-handler.exe` (#21412), un **proceso auxiliar** (gestor de fallos del juego) con 15 hilos. No falló el ejecutable principal.

**Límites de la verificación de entonces:**
- Se detenía en el primer proceso con problemas, así que nunca llegó a comprobar `MilesMorales.exe`.
- Solo guardaba recuentos: ni qué hilos fallaron, ni en qué estado estaban.

**Condiciones:**
- Era el primer y único intento, a los 41 s de abrir el juego.
- 31 s antes, NOVA había avisado de «Memoria crítica».

**Comparación (mismo día, misma versión):**

| Juego | Procesos | Resultado |
|---|---|---|
| Geometry Dash | 1 | 9 de 9 suspensiones verificadas (349–417 ms) |
| Sifu | 2 | 5 de 5 verificadas (406–585 ms; una vez 6,9 s) |

**Límite conocido del mecanismo.** `NtSuspendProcess` encola la suspensión de cada hilo y vuelve sin esperar. Un hilo que está dentro del núcleo se detiene al volver a modo usuario. Un hilo inactivo puede tener su pila del núcleo paginada.

La causa exacta de los 2 hilos **sigue sin demostrarse**. Hipótesis abiertas:
- suspensión pendiente en el núcleo;
- pila del núcleo paginada;
- `WrSuspended`;
- hilo nuevo;
- hilo terminado o que no se pudo abrir;
- hilo realmente no suspendido.

## 2. Cambio aplicado: registro hilo a hilo (aprobado: punto 1)

Cuando la verificación de una suspensión falla, NOVA guarda la evidencia **antes de deshacer** la suspensión:

- **Por cada hilo del árbol:**
  - TID y PID;
  - estado (`KTHREAD_STATE`) y motivo de espera (`KWAIT_REASON`), con número y nombre;
  - tiempo en espera;
  - CPU de usuario y de núcleo;
  - hora de creación;
  - si se creó durante la suspensión;
  - contador de suspensión (`NtQueryInformationThread(ThreadSuspendCount)`) o el error de Windows si no se pudo abrir;
  - si cumple el criterio actual.
- **Por cada proceso:** hilos verificados / totales en la última comprobación, línea base y resultado de su `NtSuspendProcess` («ok», el error, o «no llamado»).
- **Datos generales:** número de comprobaciones, tiempo transcurrido, proceso que falló o proceso nuevo.

**Dónde queda:**
- **`agent.log`:** línea `WARN` «suspensión no verificada: evidencia por hilo», con el informe completo en JSON.
- **Historial de la sesión:** un resumen legible con todos los procesos y solo los hilos sin verificar. Ejemplo:

  > Verificación de la suspensión (12 comprobación(es), 612 ms): crs-video.exe #12584 (auxiliar) 7/7 hilos · crs-handler.exe #21412 (auxiliar) 13/15 hilos · MilesMorales.exe #12120 (principal) 140/140 hilos. Hilos sin verificar: TID … (crs-handler.exe): Waiting/WrQueue, contador 1; …

- **Mensaje de error:** nombra el proceso y su papel en vez de un PID suelto: «el proceso auxiliar crs-handler.exe (#21412) no quedó completamente suspendido (13/15 hilos)».

**Lo que no cambia** (condiciones de la aprobación):

- Mecanismo de suspensión y reanudación (`NtSuspendProcess` / `NtResumeProcess`), orden del árbol y rollback.
- Criterio de verificación (solo `Waiting` + `Suspended`) y su ventana (12 × 50 ms).
- Criterios de compatibilidad: un fallo sigue marcando el juego como no compatible, como antes.
- Árbol de procesos: no se excluye ningún auxiliar.
- Selección de ventanas.

**Efecto en juegos que se suspenden bien (Geometry Dash, Sifu):**
- La evidencia solo se toma en los tres caminos de fallo.
- En el camino correcto se añadieron una marca de tiempo (`GetSystemTimeAsFileTime`) y una tabla con el resultado de cada llamada. Son microsegundos y no cambian ninguna decisión.

## 3. Herramienta de laboratorio: `nova-qr-lab suspend-diag`

```
cargo run -p nova-qr-lab --bin nova-qr-lab --release -- suspend-diag <ejecutable.exe> [--repeat N] [--gap S] [--observe MS]
```

- **Cómo suspende:** igual que NOVA (mismo árbol, mismo orden y misma llamada).
- **Qué observa:** cada hilo cada 50 ms durante `--observe` ms (2000 por defecto; entre 600 y 8000).
- **Qué informa:** qué habría concluido NOVA a los 0,6 s, y la clase de cada hilo:
  - suspendido (o cuándo llegó a estarlo);
  - `WrSuspended`;
  - suspensión pendiente en el núcleo (contador subido, sin CPU de usuario);
  - **no suspendido** (su CPU de usuario avanza);
  - creado durante la suspensión;
  - terminado durante la operación;
  - estado desconocido (no se pudo abrir);
  - contador que no subió.
- **Al terminar:** reanuda siempre y comprueba contadores, procesos vivos, ventanas y respuesta. Escribe `suspend-diag-<hora>.json` con todas las muestras.
- **Requisitos:** no usa inyección, controladores ni privilegios de administrador. Solo lee hilos en Windows.

## 4. Archivos modificados

| Archivo | Cambio |
|---|---|
| `crates/nova-restore/src/diag.rs` | **Nuevo.** Lectura de hilos, contador de suspensión, memoria y nombres de estado y motivo. |
| `crates/nova-restore/src/lib.rs` | Módulo `diag`. |
| `crates/nova-restore/src/platform.rs` | `thread_details` y `thread_suspend_count`: solo lectura y con implementación por defecto (sin efecto en otras plataformas). |
| `crates/nova-restore/src/win.rs` | Implementación Windows de esos dos métodos (delega en `diag`). |
| `crates/nova-restore/src/unix.rs` | Implementación Linux (procfs), para desarrollo y pruebas. |
| `crates/nova-restore/src/process.rs` | `SuspendFailureReport`, `ThreadEvidence`, `ProcessVerification`; `take_failure_report()`; evidencia en los caminos `Failed`, `Incomplete` y `NewProcess` antes del rollback; 4 pruebas nuevas. |
| `crates/nova-engine/src/quick_resume.rs` | Registro en `agent.log` y en el historial; mensaje con proceso y papel (`proc_role`, `failure_summary`); 3 pruebas nuevas. |
| `apps/nova-qr-lab/src/suspend_diag.rs` | **Nuevo.** Comando `suspend-diag`. |
| `apps/nova-qr-lab/src/main.rs` | Registro del comando. |

## 5. Pruebas ejecutadas

En Linux:
- `cargo test --workspace`: **118 correctas, 0 fallidas** (111 anteriores + 7 nuevas).
- `cargo clippy --workspace --all-targets`: sin avisos.
- Comprobación de tipos de Windows (`--cfg nova_check_windows`) de `nova-restore`, `nova-engine` y `nova-qr-lab`: sin avisos.

Pruebas nuevas:
- **Verificación incompleta:** la evidencia incluye todos los procesos (no solo el primero), y cada hilo con su estado, motivo, contador o error y si se creó después. Se entrega una sola vez. El rollback no cambia.
- **Llamada fallida:** registra qué proceso falló, con el error, y «ok» para el resto. Sin detalle de la plataforma, `threads` es `None`: no se inventa.
- **Proceso nuevo:** se registra su PID.
- **Suspensión correcta:** no deja informe y borra uno anterior sin recoger.
- **Papel del proceso:** el ejecutable principal y los auxiliares se nombran correctamente con el árbol real de Spider-Man.
- **Resumen:** lista todos los procesos y solo los hilos sin verificar. Si Windows no entregó detalle, lo dice.

**Pendiente en Windows** (requiere el juego): `suspend-diag` con Spider-Man (al poco de abrirlo y tras varios minutos, con varias repeticiones), Geometry Dash y Sifu. Las decisiones sobre los puntos 2, 3 y 4 se tomarán con esos resultados.

> Continuación: la corrección (excepción controlada, rollback verificado y clasificación por historial) está en [QUICK-RESUME-COMPAT-EXPANSION.md](QUICK-RESUME-COMPAT-EXPANSION.md).
