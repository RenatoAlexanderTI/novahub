# Quick Resume Engine — ampliación de compatibilidad, fiabilidad de la suspensión y memoria

Fecha: 2026-12-05 · Verificador v2 · Estado: **compilado y probado en Linux; pendiente de pruebas reales en Windows.**

> Nada de este documento afirma que Spider-Man sea compatible. La excepción controlada se probó con
> pruebas unitarias, con procesos reales en Linux y **reproduciendo las muestras reales** que Windows
> dio en el PC. No se ha ejecutado el juego con esta versión.

## 1. Diagnóstico confirmado

Evidencia: `nova-qr-lab suspend-diag` (5 intentos) y `agent.log` del 2026-12-05 (2 sesiones más).

| | Spider-Man: Miles Morales |
|---|---|
| Árbol | `crs-video.exe` → `crs-handler.exe` → `MilesMorales.exe` (raíz) |
| Lo que falla | 2 de 11 hilos de `crs-handler.exe` (gestor de fallos, **auxiliar**) |
| Estado de esos hilos | `Waiting / Executive`, creados al arrancar el proceso |
| Contador de suspensión | 0 → 1 (la petición de suspensión **sí** está encolada) |
| Actividad | CPU de usuario 0, CPU de núcleo 0, 1 cambio de contexto: sin cambios en 3 s |
| Repetición | 7 de 7 intentos, en 3 lanzamientos; los TID cambian en cada lanzamiento |
| Resto del árbol | `MilesMorales.exe` (101–111 hilos) y `crs-video.exe` (49–53) suspendidos por completo |
| Tras reanudar | ningún contador residual; todos los procesos vivos |

Causa: `NtSuspendProcess` encola la suspensión en cada hilo. Un hilo bloqueado en una espera del
núcleo que no admite esa petición no pasa a `Waiting/Suspended` hasta que despierta, y al despertar
la atiende **antes** de volver a modo usuario. El verificador v1 solo aceptaba `Waiting/Suspended` y
daba la suspensión por insegura, con razón: no tenía forma de distinguir ese caso de un hilo activo.

Otros fallos confirmados:
- **Ventana equivocada**: NOVA eligió y restauró una ventana oculta de `crs-handler.exe` (PID 26220)
  creyendo que era la del juego.
- **Bloqueo permanente tras un único fallo**: v1 guardaba `qr.blocked.<juego>` en el primer fallo.

Descartado con datos: `WrSuspended`, `Transition`, hilos nuevos, hilos terminados, presión de memoria
como causa directa (memoria al 89–93 %, comprometida 30,2/31,4 GB en las pruebas).

## 2. Archivos modificados

Nuevos:
- `crates/nova-restore/src/kernel_wait.rs` — evaluador puro de la excepción controlada.
- `crates/nova-restore/tests/kernel_wait_replay.rs` + `tests/fixtures/spiderman-kernel-wait.json` — reproducción con las muestras reales de Windows.
- `crates/nova-engine/src/qr_compat.rs` — historial y clasificación por juego.
- `apps/nova-ui/src/components/QrCompatPanel.tsx` — estado, proceso afectado, recuperación e historial.

Modificados:
- `crates/nova-restore/src/process.rs` — foto previa por hilo, excepción, rollback verificado, tiempos.
- `crates/nova-restore/src/window.rs` — ventana principal sin ventanas ocultas de auxiliares.
- `crates/nova-restore/src/diag.rs`, `lib.rs`, `Cargo.toml` (`serde_json` solo en pruebas).
- `crates/nova-core/src/sessions.rs` — `SessionProc.kernel_pending`.
- `crates/nova-database/src/settings.rs` — `list_prefix` (migración).
- `crates/nova-engine/src/quick_resume.rs`, `lib.rs`, `qr_tests.rs`, `window_tests.rs`.
- `crates/nova-ipc/src/protocol.rs` — `qr_game_compat`.
- `apps/nova-qr-lab/src/main.rs`, `suspend_diag.rs` — veredicto de la excepción con las mismas muestras.
- `apps/nova-ui/src/lib/types.ts`, `lib/sessions.ts`, `views/GameDetailView.tsx`, `styles/views.css`.

## 3. Cambios realizados (auditoría → responsables)

| Responsabilidad | Código |
|---|---|
| Enumerar el árbol | `nova_restore::tree::game_tree` (sin cambios) |
| Ordenarlo | hojas → raíz en `game_tree` (sin cambios) |
| Suspender | `ProcessController::suspend_tree` → `NtSuspendProcess` (sin cambios en la llamada) |
| Enumerar hilos | `diag::threads` (`NtQuerySystemInformation`), `ProcessPlatform::threads` |
| Verificar | `suspend_tree` (12 × 50 ms) + **nuevo** `confirm_kernel_wait` |
| Rollback | **reescrito**: `ProcessController::rollback` / `cancel` |
| Registrar resultado | **nuevo** `Engine::record_attempt` + diagnóstico por sesión |
| Clasificar | **nuevo** `qr_compat::assess`; `plan_tier` lo consulta |
| Restaurar procesos | `ProcessController::resume` (+ comprobación por contador de hilos pendientes) |
| Recuperar la ventana | `recover_window` + `pick_main_window` (**con ejecutable principal**) |

## 4. Nuevos mecanismos de verificación (excepción controlada)

Solo se usa **después** de que la verificación normal (12 × 50 ms) haya fallado con `Incomplete`.
Geometry Dash y Sifu pasan la verificación normal en la primera o segunda lectura y nunca la usan
(prueba `normal_games_never_enter_the_exception`).

1. **Foto previa** (antes de `NtSuspendProcess`, solo lectura): TID, PID, hora de creación y contador
   de cada hilo del árbol. Su coste queda en la nota de la sesión («foto previa de hilos N ms»).
2. **Observación adicional**: 3 muestras en 300 ms (0, 150, 300 ms) de todos los hilos; contador de
   los no verificados en cada muestra. Tiempo acotado: no se reintenta ni se alarga.
3. **Condiciones**, todas, en todas las muestras (`kernel_wait::evaluate`, código de rechazo entre paréntesis):
   1. sigue existiendo (`THREAD_GONE`);
   2. es del proceso esperado y del árbol (`WRONG_PROCESS`);
   3. estaba en la foto inicial con la misma hora de creación (`NOT_IN_INITIAL`);
   4. contador leído, ≥ 1 y mayor que el inicial (`COUNT_NOT_INCREASED`; ilegible → `COUNT_UNREADABLE`, inconclusa);
   5. espera del núcleo de una lista cerrada — `Executive`, `WrExecutive` — y sin cambiar de motivo
      (`NOT_WAITING`, `WAIT_REASON_NOT_ACCEPTED`, `WAIT_REASON_CHANGED`);
   6. CPU de usuario sin cambios (`USER_CPU`);
   7. CPU de núcleo sin cambios (`KERNEL_CPU`);
   8. cambios de contexto sin cambios (`CONTEXT_SWITCHES`);
   9. ningún hilo nuevo sin suspender y ningún hilo verificado que deje de estarlo (`NEW_THREAD`, `VERIFIED_REGRESSED`);
   10. al menos 2 muestras y 300 ms entre la primera y la última (`TOO_FEW_SAMPLES`, `WINDOW_TOO_SHORT`).
4. **Límite de alcance**: como mucho 4 hilos pendientes en el árbol; 1 de cada 4 hilos del proceso
   principal del juego y 1 de cada 2 de un proceso auxiliar (`TOO_MANY_PENDING`). `crs-handler.exe`:
   2 de 11 con Spider-Man: Miles Morales y 2 de 7 con God of War (2026-12-18: `GoW.exe` 96/96
   suspendido; con el límite antiguo de 1 de cada 4 se rechazaba y el juego quedaba en QR0).
5. Lista cerrada de motivos: solo los observados. Los de modo usuario (`UserRequest`, `DelayExecution`,
   `WrQueue`…) se rechazan: esos hilos sí atienden la suspensión. Para ampliar la lista hace falta
   evidencia de `suspend-diag`.
6. Aceptada → los hilos se guardan en la sesión (`kernel_pending`) y al reanudar se comprueba que su
   contador vuelve al inicial. Rechazada → rollback completo y motivo exacto en el historial.
7. Después de la excepción se sigue comprobando que no apareció ningún proceso nuevo.

Todas las muestras se guardan en `%LOCALAPPDATA%\NOVA\sessions\<sesión>\diag\` (aceptadas y rechazadas).

## 5. Cambios en el rollback

- Solo reanuda los procesos que NOVA suspendió con éxito, en orden inverso, **una vez** cada uno.
  `NtResumeProcess` resta exactamente lo que `NtSuspendProcess` sumó: una suspensión ajena previa se
  conserva (prueba `rollback_never_resumes_a_suspension_that_was_not_novas`).
- PID + hora de creación en cada llamada: un PID reutilizado no se toca; un proceso que terminó a
  mitad se informa como desaparecido.
- Una llamada fallida se reintenta una vez (no restó nada). Una llamada correcta **no** se repite.
- Verificación posterior: hilos suspendidos de cada proceso de vuelta a su línea base y, con foto
  previa, **contador de cada hilo de vuelta al inicial** (cubre los hilos pendientes, que nunca se ven
  «suspendidos»).
- Si algo no se puede confirmar → `recuperación incompleta` (nunca se da por bueno). Solo se ofrece
  reintentar sobre los procesos cuya reanudación falló; los que se reanudaron y siguen suspendidos no
  se vuelven a reanudar (restaría una suspensión ajena).
- La línea base se guarda en la sesión **antes** de suspender: si NOVA se cierra a mitad, al arrancar
  reanuda lo que quedó por encima de esa línea base (antes solo si estaba suspendido al 100 %, lo que
  dejaba sin reanudar un árbol parcial).

## 6. Cambios en la clasificación

Estados: Compatible · Compatibilidad pendiente de pruebas · Suspensión fallida temporal · Suspensión
parcial · Verificación inconclusa · Error de permisos · Recuperación incompleta · Incompatibilidad
confirmada.

- Un fallo aislado nunca bloquea el juego. La sesión sigue en QR-1; tras **2 fallos con la misma firma
  en la misma partida** deja de intentarlo en esa partida y lo vuelve a intentar en el siguiente lanzamiento.
- **Incompatibilidad confirmada**: misma firma (tipo + proceso + motivo) **3 veces en ≥ 2 lanzamientos**,
  sin ningún éxito entre medias, con el verificador actual. Justificación en `qr_compat.rs`: una causa
  pasajera rara vez repite la firma en dos instancias distintas; en Spider-Man la firma se repitió 7/7.
  Los intentos inconclusos o de permisos no cuentan.
- **Compatible**: ≥ 3 ciclos completos (suspender + reanudar verificados) con el verificador v2. Antes de
  eso: «pendiente de pruebas» (también Geometry Dash y Sifu al actualizar: el historial empieza ahora).
- **Recuperación incompleta** detiene las suspensiones automáticas de ese juego hasta reevaluarlo.
- Se registra: fecha, sesión, versión del verificador, resultado, causa, tipo, proceso y papel
  (principal/auxiliar), hilos, resultado del rollback, tiempo de recuperación y ruta del diagnóstico.
- El historial **no se borra**. «Volver a evaluar» solo marca desde cuándo se cuenta.
- Migración: los bloqueos v1 «La suspensión no fue segura…» pasan al historial como «heredados» (no
  cuentan) y el juego vuelve a «pendiente de pruebas». **Spider-Man queda desbloqueado al arrancar.**
  Los bloqueos por anticheat, procesos protegidos o del sistema se mantienen.
- `ELEVATED` / `ACCESS_DENIED` ya no son permanentes: «Error de permisos» en esa partida y se vuelve a
  comprobar en el siguiente lanzamiento.
- Interfaz: la ficha del juego muestra estado, motivo, proceso que falló **con su papel real**, si se
  canceló, cómo fue la recuperación, si se reintentará y el historial. El chip de una sesión QR-0 dice
  «Sin Quick Resume» (antes «No compatible»), y el Switcher ya no afirma «no es compatible» ante un
  fallo temporal. Los tonos separan aviso (temporal) de bloqueo (confirmada / recuperación incompleta).

## 7. Memoria (auditoría)

| API | Uso | Decisión |
|---|---|---|
| `K32EmptyWorkingSet` | por proceso, solo con todo el árbol suspendido y verificado (suspensión profunda) | **Se mantiene** |
| `K32GetProcessMemoryInfo` (`EX2`) | working set, privada comprometida, working set privado | Se mantiene |
| `SetProcessWorkingSetSizeEx` | no se usa; `(-1,-1)` equivale a vaciar; límites duros alterarían el juego al reanudar | No se añade |
| `QueryWorkingSetEx` | no se usa; `PrivateWorkingSetSize` ya separa la parte privada | No se añade |

Medido en el PC (v1, 2026-12-05): Geometry Dash 24–265 MB de RAM residente liberados (privada → 0 MB);
Sifu 475–2550 MB liberados (privada → 0–1 MB). La memoria comprometida no cambia, la VRAM queda
retenida y las páginas recortadas van a la lista standby/modificada de Windows: NOVA no vacía la lista
standby global, no toca el archivo de paginación ni cierra procesos. La excepción no cambia el recorte:
se recorta solo después de aceptar la suspensión.

## 8. Resultados de pruebas

Ejecutadas en Linux (2026-12-05):

| Tipo | Qué | Resultado |
|---|---|---|
| Unitarias | `kernel_wait` (14): cada condición y su rechazo, una sola lectura, datos ilegibles, límites | OK |
| Unitarias | `process` (28): excepción aceptada/rechazada/inconclusa, juegos normales sin excepción, proceso nuevo tras la excepción, rollback en primer/secundario/raíz, proceso que termina a mitad, reintento, reanudación parcial, contador que no baja, suspensión ajena previa, 5 ciclos fallidos seguidos | OK |
| Unitarias | `qr_compat` (12): temporal, confirmada, firmas distintas, éxito intermedio, inconclusos/permisos, ciclos, recuperación incompleta, reevaluación, heredados | OK |
| Unitarias | ventana (3 nuevas): auxiliar oculta nunca, hijo visible sí (Sifu), desempate por principal | OK |
| Reproducción con datos reales de Windows | 2 intentos de Spider-Man: acepta exactamente los 2 hilos de `crs-handler.exe`; rechaza CPU/núcleo/contexto/contador/una lectura | OK |
| Integración (procesos reales, Linux) | 3 ciclos reales → Compatible; migración del bloqueo v1; confirmada → QR-0; reevaluación → QR-1 con historial | OK |
| Total del workspace | `cargo test --workspace` | **167 OK, 0 fallos** (antes 118) |
| Estático | `cargo clippy` Linux y comprobación de Windows (`nova_check_windows`) | sin avisos |
| Interfaz | `npm run build` (`tsc --noEmit` + Vite) | OK |

**No ejecutado (pendiente, en Windows):** suspender/reanudar Spider-Man, Geometry Dash y Sifu con esta
versión; ventana tras reanudar; continuidad de la partida; tiempos reales de la foto previa.

## 9. Compilación

- Linux: `cargo build`, `cargo test`, `cargo clippy` y `npm run build`, OK.
- Windows: no se puede compilar ni empaquetar desde aquí. El instalador se genera en el PC:

```powershell
cd C:\Users\undox\Desktop\nova-hub
# Cierra NOVA (bandeja → Salir) antes de instalar: no se instala sobre una copia en uso.
npm run tauri:build
```

## 10. Limitaciones pendientes

- **Spider-Man no está probado con esta versión.** Hacen falta ciclos reales en Windows (abajo).
- El evaluador acepta solo `Executive`/`WrExecutive`. Si otro juego muestra otro motivo, se rechaza
  (y el lab lo dice): ampliar requiere evidencia.
- Si `OpenThread` no deja leer el contador de un hilo, la excepción no se aplica (inconclusa).
- La foto previa añade lecturas de solo lectura antes de cada suspensión (~1 por hilo). Coste en
  Windows aún sin medir; queda en la nota de cada suspensión.
- El fallo con excepción rechazada tarda ~0,3 s más que antes (observación adicional).
- Geometry Dash y Sifu aparecerán como «pendiente de pruebas» hasta 3 ciclos con v2.
- Al reanudar, si el contador de un hilo pendiente no se puede leer, esa comprobación concreta no se
  hace (no se da por fallida ni por buena); la comprobación por proceso sí se hace.

## Comparación antes/después

| | Antes (v1, medido en el PC) | Después (v2) |
|---|---|---|
| Spider-Man | 7/7 suspensiones canceladas → bloqueado para siempre tras el 1.er fallo | Excepción acepta el patrón medido (reproducción con datos reales). **Real: pendiente** |
| Geometry Dash | 349–417 ms, 9/9 | Misma ruta (sin excepción). **Real: pendiente** |
| Sifu | 405–585 ms (una vez 6,9 s), 5/5 | Misma ruta (sin excepción). **Real: pendiente** |
| Coste en un fallo | ~0,6 s + rollback sin verificar | ~0,9 s + rollback verificado por contador |
| Ventana de auxiliar oculta | se elegía y se restauraba | nunca se elige |
| Un fallo aislado | «No compatible» permanente | «Suspensión fallida temporal», se reintenta |

## Prueba en Windows (paso a paso)

1. Cierra NOVA, genera e instala el instalador (`npm run tauri:build`).
2. Abre NOVA: en `agent.log` debe aparecer «bloqueo heredado tras un único fallo: migrado al historial».
3. Ficha de Spider-Man → Quick Resume: «Compatibilidad pendiente de pruebas».
4. Con el juego en marcha (en partida, no en un menú de carga), usa el Switcher para cambiar a otro
   juego. Anota lo que diga la tarjeta. Vuelve a Spider-Man. Repite **5 ciclos** y, después, cierra y
   abre el juego y repite **5 más** (2 lanzamientos).
5. En cada ciclo comprueba: la partida sigue donde estaba, la ventana que vuelve es la de
   `MilesMorales.exe`, el juego responde y nada queda congelado.
6. Repite 3 ciclos con Geometry Dash y 3 con Sifu (regresión).
7. Opcional, sin NOVA: `cargo run -p nova-qr-lab --bin nova-qr-lab --release -- suspend-diag MilesMorales.exe --repeat 5 --gap 20 --observe 3000`
   — ahora imprime «Excepción controlada de NOVA con estas muestras: ACEPTADA/RECHAZADA (motivo)».
8. Envía `agent.log` y la carpeta `sessions\<sesión>\diag\` de las sesiones de Spider-Man.
