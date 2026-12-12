# Quick Resume — pruebas

Fecha: 2026-12-03. Esta página dice qué se ejecutó y dónde. **Nada de lo que figura como pendiente se
ha probado.**

## 1. Ejecutado (Linux, entorno de desarrollo en la nube)

Las pruebas de integración usan **procesos reales**: copias de `python3` y `nova-testgame` que
actúan como juegos controlados. No se usan mocks para afirmar que la integración funciona. La
plataforma simulada (`FakePlatform`) solo aparece en las pruebas unitarias de la lógica
transaccional.

| Comando | Resultado |
|---|---|
| `cargo test --workspace` (3 ejecuciones seguidas, para detectar inestabilidad) | **79 pruebas, 0 fallos** en las tres. El motor (11 pruebas con procesos reales) tarda unos 33 s. |
| `cargo clippy --workspace --all-targets` | Sin avisos. |
| `RUSTFLAGS="--cfg nova_check_windows" cargo clippy --workspace --all-targets` (compila el código Windows en Linux) | Sin avisos. Comprueba **tipos**, no comportamiento. |
| `npm run build` en `apps/nova-ui` (`tsc --noEmit` + Vite) | Correcto. |
| `nova-qr-lab qr1` | **15/15.** Incluye: PID con otra identidad → `Err(Gone)` sin tocarlo; CPU durante la suspensión = 0 ms; WS privado medido. |
| Extremo a extremo por IPC real: `nova-devbridge` → `nova-agent` → motor, con la UI en Chromium (Playwright) | Ver 1.2. |

### 1.1 Pruebas nuevas de esta fase

- `nova-core`
  - `transitions_are_explicit`
  - `lifecycle_marks_orphans_as_not_recoverable`
- `nova-database`
  - roundtrip de los campos nuevos
  - `closing_counts_as_live_and_blocks_a_second_session`
- `nova-restore`
  - `admission::{levels, rising_trend_requires_more_margin, ram_critical_and_unknown, candidate_without_measurements_is_the_oldest}`
  - `preflight::insufficient_memory_proposes_a_session_to_close`
  - `process::{reused_pid_is_never_touched, pid_reused_midway_cancels_and_rolls_back}`
  - `compat::certainty_levels`
- `nova-memory`
  - `paging_files_config`
- `nova-engine`, con procesos reales:
  - `suspended_game_uses_no_cpu_and_is_closed_in_order`: el juego consume CPU; suspendido, 0 ticks; el cierre lo reanuda y lo cierra de forma ordenada.
  - `game_that_ignores_close_is_reported_and_force_closed_only_on_confirmation`: ignora SIGTERM, sigue vivo tras el timeout, sin `confirm` el agente devuelve `CONFIRM_FORCE_CLOSE`, con `confirm` termina.
  - `external_resume_is_detected_and_switching_never_duplicates_sessions`
  - `agent_restart_while_closing_keeps_the_game_running`

### 1.2 Recorrido extremo a extremo (agente real + UI)

Se hizo con tres juegos controlados registrados en una base de datos aislada:

1. Se abre «Spinner», un bucle de CPU. Con `switch_to` se cambia a «Idle», que tiene 300 MB residentes, y Spinner queda `SUSPENDED`.
   - `quick_resume_state` devuelve `lifecycle`, `private_ws`, `cpu_ms_while_suspended: 0`, `capacity` y `suspended_totals.cpu_ms`.
   - La vista Quick Resume y el Switcher lo muestran: «0 ms de CPU desde que se suspendió», «Margen no medible», «no disponible» donde no hay medición.
2. Cierre de Spinner (suspendido) desde el Switcher con Supr y confirmación: se reanuda, se cierra y la sesión desaparece. El proceso ya no existe.
3. «Stubborn» ignora SIGTERM.
   - `session_close` → `CLOSING`: la UI muestra «Cerrando», «Dejar de esperar» y «Forzar cierre».
   - A los 20 s la sesión vuelve a `RUNNING` con la explicación.
   - «Forzar cierre» con confirmación → `ENDED` «Cierre forzado por el usuario.». El proceso ya no existe.

Este recorrido **no** se automatizó como prueba del repositorio. Se ejecutó a mano con un registro de
juegos fuera del repositorio.

### Diciembre de 2026: foco al reanudar y rediseño de consola

- `cargo test --workspace`: **98 pruebas verdes** (incluye 7 de `window_tests` con plataforma guionizada para las etapas de ventana, 7 de `nova-restore::window` y 4 de `padcombo`).
- `cargo clippy --workspace --all-targets` limpio en Linux y con `--cfg nova_check_windows` (comprobación de tipos del código Windows, sin ejecutarlo).
- `nova-qr-lab focus` en Linux: verde (sin ventanas: la etapa termina en `NO_WINDOW`, como debe).
- Interfaz: `tsc --noEmit` y `npm run build` verdes; recorrido con teclado y capturas a 1100×680, 1280×760, 1440×900, 1920×1080, 2560×1440 y 3440×1440 con datos de demostración **fuera del repositorio**.
- **No ejecutado:** nada de Windows. Que Geometry Dash vuelva al frente **no está confirmado**.

## 2. Pendiente: Windows en hardware real

No se ha ejecutado nada en Windows en esta fase. Equipo previsto: Ryzen 7 5700X, RTX 4060, 16 GB.

| Prueba | Cómo | Qué comprobar |
|---|---|---|
| Laboratorio y tests | `powershell -ExecutionPolicy Bypass -File scripts\\verify-qr.ps1` | `cargo test` verde; `qr1` con `NtSuspendProcess`; WS privado (`PROCESS_MEMORY_COUNTERS_EX2`); csrss.exe aparece como `Protected`; CPU suspendido = 0. |
| Motor completo | `nova-qr-lab engine` | Cambiar, volver, límite, sesión perdida. |
| Pagefile | Ver `memory.pagefile` en `quick_resume_state` | Con «Administrado por el sistema»: `system_managed: true` y una estimación razonable. Con tamaño personalizado: `configured_max_bytes`. |
| Dos juegos Steam reales, un jugador, sin anticheat | Abrir A, atajo del Switcher (Ctrl+Alt+Espacio de fábrica o el que tengas configurado), cambiar a B, volver a A | Suspensión verificada, RAM liberada **medida**, VRAM retenida, ventana visible y foco al volver, latencia de reanudación. |
| Cambio de dispositivos | Con A suspendido, desconectar o conectar un mando y reanudar | El historial de la sesión dice «Los dispositivos cambiaron mientras estaba congelado: aviso repetido a N ventana(s).» y el mando funciona en el juego. |
| «Siempre encima» | Juego en pantalla completa sin bordes | Al suspender no tapa el escritorio. |
| Cierre ordenado | Cerrar un juego suspendido | Se reanuda, se cierra, sesión `ENDED`. Si muestra «¿Salir?», a los 20 s aparece «Forzar cierre». |
| Admisión | Llenar la memoria (varios juegos) | «Margen justo» o «Sin margen» y la propuesta de cierre; NOVA no cierra nada sin confirmar. |
| Anticheat | Un juego con EAC/BattlEye instalado | Se bloquea con la evidencia y su certeza; no se piden permisos de suspensión. |
| Foco al reanudar (Geometry Dash) | Suspender GD con el Switcher, volver a él | La tarjeta pasa por «Reanudando» y queda en «Jugando» **solo** si GD está delante (`window_stage = FOREGROUND_CONFIRMED`). Si Windows no lo permite: «El juego está activo en segundo plano…» y «Traer al frente» lo trae. Ver [QUICK-RESUME-FOCUS.md](QUICK-RESUME-FOCUS.md). |
| Paso `focus` del laboratorio | `scripts\verify-qr.ps1` | El paso de foco crea una ventana Win32 real (`nova-testgame --window`) y confirma `GetForegroundWindow`. |
| Combinación del mando | Mando XInput conectado; mantener View + Menu 0,5 s dentro de un juego | NOVA aparece delante en Inicio; con «Switcher» elegido, abre el Switcher. Cambiar la combinación en Ajustes → Mandos y repetir. |
| NOVA Sound | Navegar con mando y teclado | Se oyen los sonidos (WebView2 con `--autoplay-policy=no-user-gesture-required`), el volumen y las categorías se respetan y se guardan. |
| Interfaz de escritorio | `npm run tauri:build` | No compilado en esta fase: el entorno es Linux y no tiene las bibliotecas WebKit/GTK de Tauri. |

## 3. Formato del código

`cargo fmt --check` **no está limpio**, y ya no lo estaba antes de esta fase: rustfmt cambiaría 42 de
los 48 archivos `.rs`, incluidos muchos que esta fase no tocó. El repositorio no tiene
`rustfmt.toml`. No se reformateó todo para no mezclar miles de líneas de cambios de estilo con los
funcionales. Pendiente de decidir: fijar un `rustfmt.toml` y formatear todo en un commit aparte.

## 4. Cómo repetir las pruebas

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
RUSTFLAGS="--cfg nova_check_windows" CARGO_TARGET_DIR=target/wincheck cargo clippy --workspace --all-targets
cargo run -p nova-qr-lab --bin nova-qr-lab -- qr1
(cd apps/nova-ui && npm run build)
```

En Windows, lo mismo con `scripts\verify-qr.ps1`. Prueba manual con juegos reales:
`npm run tauri:dev` desde `apps/nova-ui`, abre dos juegos desde NOVA y usa el atajo del Switcher.
