# Quick Resume: juegos suspendidos fuera de Alt+Tab y de la barra de tareas

Mientras un juego está suspendido, sus ventanas se ocultan: no aparecen en Alt+Tab, en la barra de tareas ni en la vista de tareas. Siguen en NOVA (Inicio, Quick Resume, Switcher Ctrl+G y Biblioteca) y vuelven a Windows al reanudar.

NOVA **no cierra el juego, no destruye ventanas y no cambia estilos, dueños, fullscreen ni resolución**. Solo oculta (`SW_HIDE`) y vuelve a mostrar.

## Qué ventanas se ocultan

Solo las ventanas **sin dueño** de los procesos del juego que Windows muestra en Alt+Tab y en la barra de tareas. Para eso deben cumplir todo esto:

- son visibles y no están camufladas por DWM;
- no son ventanas de herramientas (`WS_EX_TOOLWINDOW`);
- tienen título o al menos 160×120 px.

No se tocan:

- **Ventanas de herramientas, auxiliares ocultas y de mensajes.**
- **Diálogos con dueño:** Windows los oculta y los muestra junto con su dueño, así que la relación entre ventanas se conserva.
- **Ventanas de otros procesos** (Steam, Discord, lanzadores, otros juegos). Ni siquiera se eligen como candidatas.

La regla está en `nova-restore/src/window.rs` (`windows_to_hide`, `in_task_switcher`).

## Al suspender (`suspend_locked`)

1. **Planificar:** se identifican la ventana principal y las ventanas a ocultar con `EnumWindows` y `GetWindowThreadProcessId`. Se guarda su estado original **antes** de tocarlas: HWND, PID dueño, si es la principal, si estaba minimizada o maximizada, y `GWL_STYLE`/`GWL_EXSTYLE` (solo para verificar).
2. **Minimizar:** como antes, se minimizan las ventanas y se quita el «siempre encima».
3. **Ocultar:** `ShowWindowAsync(SW_HIDE)`, y se espera como máximo 1 s a que el juego lo procese. Tiene que ser **antes** de congelar, porque un juego congelado ya no procesa mensajes.
4. **Suspender** con el mecanismo actual (`NtSuspendProcess`).
5. **Si la suspensión falla:** las ventanas vuelven a mostrarse y se restaura el foco, igual que antes.
6. **Si una ventana no se ocultó a tiempo:** el juego se suspende igual (como antes del cambio) y se informa en el historial, sin fingir que se ocultó.

El estado se guarda en la sesión: `hidden_windows`, columna `hidden_windows_json`, migración v6. Así el agente puede seguir administrando la sesión si NOVA se cierra o se reinicia.

## Al reanudar (`resume_locked`)

1. Se reanudan los procesos.
2. Se valida cada ventana guardada (`restorable`):
   - el HWND sigue existiendo;
   - pertenece al mismo PID;
   - ese proceso sigue vivo y con la misma identidad (PID + creación).

   Si no se cumple, no se toca: un HWND reutilizado por otro programa nunca se muestra.
3. Se vuelven a mostrar **sin activarlas** (`ShowWindowAsync`):
   - las secundarias, en su estado anterior: `SW_SHOWNOACTIVATE`, o `SW_SHOWMINNOACTIVE` si estaban minimizadas o maximizadas;
   - la principal al final, con `SW_SHOWMINNOACTIVE`.
4. La recuperación de foco existente (`recover_window`) restaura la principal. Windows recuerda si estaba maximizada. Después la trae al frente y confirma el resultado con `GetForegroundWindow`. Si Windows no lo permite, la ventana queda visible y la sesión pasa a «en segundo plano».
5. Se comprueba que los estilos no cambiaron (`styles_preserved`), sin contar los bits de estado visible/minimizada/maximizada.

Si el juego destruyó su ventana y creó otra, `recover_window` la localiza por PID, como antes.

## Otros caminos

- **Cerrar un juego suspendido:** se descongela, se muestran sus ventanas (sin activarlas, para que reciban `WM_CLOSE`) y se pide el cierre.
- **«Ir al juego» o «Traer al frente»** sobre una sesión en marcha que aún tenga ventanas ocultas: se muestran antes de pedir el primer plano.
- **Vigilante (red de seguridad):** si una sesión ya no está suspendida pero quedaron ventanas ocultas, se muestran. Esto cubre una reanudación hecha fuera de NOVA, una operación interrumpida o un cierre. Si sus procesos ya no existen (por ejemplo, tras reiniciar Windows), se descartan sin tocar nada.
- **Detección de reanudación externa:** la corrección del 2026-12-05 (`externally_thawed`, dos pasadas) se mantiene intacta.

## APIs de Win32

| API | Para qué |
|---|---|
| `EnumWindows`, `GetWindowThreadProcessId`, `GetWindow(GW_OWNER)` | Encontrar las ventanas del juego |
| `IsWindowVisible`, `IsIconic`, `IsZoomed`, `DwmGetWindowAttribute(DWMWA_CLOAKED)`, `GetWindowLongPtrW` | Leer su estado |
| `ShowWindowAsync(SW_HIDE / SW_SHOWNOACTIVATE / SW_SHOWMINNOACTIVE / SW_RESTORE)` | Ocultar y mostrar sin esperar a un juego que no responde |
| `SetForegroundWindow`, `GetForegroundWindow` | Recuperar el foco (sin cambios) |

No requiere administrador. No usa inyección de código, drivers, `ITaskbarList` ni cambios de estilo.

## Pruebas

**Automáticas (Linux, plataforma guionizada)** en `nova-engine/src/window_tests.rs` y `nova-restore/src/window.rs`:

- solo se ocultan las ventanas del juego que están en Alt+Tab, y las de otros procesos nunca;
- al reanudar, las secundarias se muestran primero y la principal al final, y después se recupera el foco;
- si la suspensión falla, las ventanas vuelven a verse;
- una ventana que no procesa «ocultar» se informa como tal;
- los HWND destruidos o reutilizados no se restauran;
- tras un reinicio no se restaura nada;
- persistencia (ida y vuelta en SQLite).

**Reales (Windows)** con `scripts\verify-qr.ps1`:

- **Paso `nova-qr-lab hide`:** usa ventanas reales de `nova-testgame --window --multi` (principal, panel, ventana de herramientas y diálogo con dueño) y un segundo juego. Comprueba:
  - qué ventanas se eligen;
  - que desaparecen de Alt+Tab y de la barra de tareas;
  - que el otro juego sigue visible;
  - que siguen ocultas tras 6 s y el juego está congelado;
  - que al reanudar vuelven, con la ventana restaurada y funcional;
  - que el primer plano coincide con el real;
  - que el contador continúa y los estilos están intactos;
  - que tras una suspensión fallida las ventanas vuelven a verse.
- **Paso `engine`:** el motor completo hace lo mismo con el Switcher. LabAlpha queda oculto pero sigue en Quick Resume, y al volver reaparece.
- **Paso del agente:** confirma que Ctrl+G sigue registrado.

**Con juegos reales:** Geometry Dash, Sifu y juegos en ventana, sin bordes, a pantalla completa y con varios procesos. Se prueban a mano en el PC y quedan registrados en `agent.log` («suspensión: ventanas ocultas…», «reanudación: ventanas visibles de nuevo»).
