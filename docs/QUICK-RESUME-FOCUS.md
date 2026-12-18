# Quick Resume — recuperar la ventana y el primer plano

Fecha: 2026-12-03.

## 1. Problema observado

Al reanudar Geometry Dash, NOVA mostraba «Jugando» y el aviso «Reanudado, pero Windows no permitió
traer la ventana al frente», pero el juego no aparecía en primer plano.

## 2. Causa raíz

1. **El proceso equivocado pedía el primer plano.** `restore_focus` corría en **NOVA Agent**, un
   proceso sin ventanas que nunca recibe la entrada del usuario. Windows solo deja cambiar el
   primer plano a quien recibió la última pulsación (o a quien ese proceso autorice con
   `AllowSetForegroundWindow`). Así, `SetForegroundWindow` fallaba **siempre**, y repetirlo no
   cambiaba nada. Quien sí recibe la pulsación al pulsar «Reanudar» es la interfaz (NOVA HUB).
2. **La ventana estaba minimizada.** NOVA minimiza el juego al suspenderlo. El agente la
   restauraba con `ShowWindow`, pero sin derecho de primer plano la ventana se restauraba detrás de
   las demás.
3. **«Jugando» se mostraba al reanudar los hilos**, no cuando la ventana estaba realmente al frente.
4. **Esperas que no hacían falta.** Si el juego no tenía ventana, la reanudación esperaba 10 s a
   una ventana inexistente y 6 s más al renderizado: los ~16 s que aparecían en `verify-qr.log`.

## 3. Solución

### Etapas separadas (`ResumeStage`)

`SUSPENDED → RESUMING → PROCESS_RESUMED → WINDOW_DISCOVERY → WINDOW_RESTORING → FOCUS_REQUESTED →`
`FOREGROUND_CONFIRMED` | `BACKGROUND_ACTIVE` | `NO_WINDOW` (o `RESUME_FAILED`).

- Cada etapa se guarda en la sesión (`window_stage`, migración v5) y se anuncia a la UI en cuanto
  ocurre.
- **«Jugando» solo con `FOREGROUND_CONFIRMED`**, o con `NO_WINDOW` si el juego no tiene ventana.
- `BACKGROUND_ACTIVE` muestra «El juego está activo en segundo plano. Selecciónalo para volver a
  él.» y la acción «Traer al frente».
- Un fallo de activación **no** es un fallo de reanudación: el proceso sigue reanudado.

### Ventana correcta (`nova-restore/src/window.rs`)

- Al suspender se guarda la ventana principal (`main_hwnd`).
- Al reanudar se enumeran las ventanas de nivel superior sin dueño de los procesos verificados de
  la sesión, también ocultas y minimizadas.
- Se elige la recordada, si sigue siendo de esos procesos. Si no, la mayor ventana que se pueda
  mostrar. Se descartan las de herramientas, las auxiliares invisibles y las camufladas por DWM.
- Un HWND reutilizado por otro programa se ignora. Una ventana destruida y recreada se vuelve a
  buscar.
- Si el juego tenía ventana, se espera hasta 10 s a que reaparezca: Windows la oculta tras el
  «fantasma» de «No responde» hasta que el juego vuelve a atender mensajes. Si no tenía ventana, la
  búsqueda dura solo 0,6 s.

### Restaurar y activar (`recover_window`, en el agente)

1. Se valida la ventana: existe y pertenece a un proceso de la sesión.
2. Si está minimizada u oculta, `ShowWindowAsync`, que no se bloquea con un juego que aún no
   responde. Después se espera como máximo 2 s a que se vea.
3. Se comprueba si responde con `SendMessageTimeout(WM_NULL)` (máximo 3 s).
4. Una sola petición `SetForegroundWindow` y confirmación con `GetForegroundWindow` (máximo 0,4 s).
5. Si no se confirma, la etapa queda en `FOCUS_REQUESTED` y la respuesta incluye `activation`:
   HWND, PID y hora de creación del proceso.

El renderizado se comprueba después, en segundo plano, sin retrasar la vuelta al juego.

### Coordinación entre la interfaz y el agente

En `apps/nova-ui/src-tauri/src/foreground.rs` y `lib.rs::nova_request`:

1. Antes de `session_resume`, `switch_to`, `game_launch` o `session_focus`, la interfaz (que acaba
   de recibir el clic, el Enter o el botón A) llama a `AllowSetForegroundWindow(PID del agente)`.
   Con ese derecho, el agente suele poder activar la ventana él mismo.
2. Si el agente devuelve `activation`, la interfaz valida la ventana: que exista, que su dueño sea
   ese PID y que la hora de creación coincida. Después la restaura si hace falta y pide el primer
   plano, con un máximo de 3 intentos, cada uno comprobado con `GetForegroundWindow`.
3. La interfaz envía `session_focus_report`. El agente **no se fía del informe**: lee el primer
   plano real y decide `FOREGROUND_CONFIRMED` o `BACKGROUND_ACTIVE`.
4. Si la interfaz no informa (por ejemplo, desde el navegador de desarrollo), el vigilante lo
   resuelve a los 4 s con el primer plano real. Si el usuario cambia al juego más tarde, la sesión
   pasa a `FOREGROUND_CONFIRMED`.

No se añadió un segundo canal de IPC: se ampliaron las peticiones existentes con `session_focus` y
`session_focus_report`.

No se usa `AttachThreadInput`, ni pulsaciones simuladas (Esc, Alt), ni cambios de modo de pantalla,
ni administrador.

### Registros

El agente registra en `%LOCALAPPDATA%\NOVA\logs`:
- sesión y juego, PID y hora de creación de cada proceso;
- HWND y PID dueño, visible y minimizada;
- primer plano antes y después;
- resultado de `SetForegroundWindow` y `GetLastError`;
- tiempos de localización y de primer plano, y etapa final;
- el informe de la interfaz.

El historial de la sesión guarda cada etapa con su explicación.

## 4. Pruebas

| Prueba | Dónde | Estado |
|---|---|---|
| Elección de ventana: varios procesos, minimizada, «fantasma», HWND reutilizado, de herramientas, camuflada | `nova-restore/src/window.rs` (7) | Ejecutada (Linux) |
| Recuperación completa con plataforma guionizada: restaurar + primer plano, Windows lo niega (→ `activation`), ventana oculta que reaparece, ventana ajena nunca activada, juego sin ventana sin esperas, ventana destruida y recreada, ventana en proceso hijo | `nova-engine/src/window_tests.rs` (7) | Ejecutada (Linux) |
| Etapas públicas y su serialización | `nova-core` | Ejecutada |
| Ventanas reales (nova-testgame `--window` y `--window-child`), con minimizar → suspender 7 s → reanudar → recuperar → comparar con `GetForegroundWindow` | `nova-qr-lab focus` (en `verify-qr.ps1`) | **Pendiente en tu PC** |
| Motor completo con LabAlpha con ventana | `nova-qr-lab engine` | **Pendiente en tu PC** |
| Geometry Dash desde la app (Reanudar, Switcher, «Traer al frente») | Manual | **Pendiente en tu PC** |

`nova-qr-lab` no es la interfaz, así que Windows puede no concederle el primer plano. La prueba
comprueba que lo que NOVA dice coincide con Windows, y que la ventana correcta se localiza, se
restaura y responde. El camino de la interfaz solo se puede probar con la app.

## 5. Limitaciones

- Si mientras el juego se reanuda pulsas en otra aplicación, Windows le da a ella el derecho de
  primer plano. Entonces NOVA muestra «Activo en segundo plano» y «Traer al frente».
- Juegos en pantalla completa exclusiva: Windows hace el cambio de modo al activarlos, y eso puede
  tardar más que la confirmación de 0,4 s. El vigilante lo confirma después. Con «Activación
  controlada» (ADR-0011) la confirmación espera hasta 3 s y el juego se minimiza antes de que
  aparezca la capa de NOVA.
- La creación del proceso se valida en la interfaz y en el agente. Entre la respuesta del agente y
  la activación pasan milisegundos, así que una reutilización de PID en ese intervalo es teórica.

## Corrección (2026-12-05): el juego no volvía al cambiar y regresar

**Síntoma (Geometry Dash + Sifu en Windows):** al volver a Geometry Dash, la ventana seguía minimizada y Windows no tenía ninguna ventana en primer plano.

**Causa:** 22 s después de suspender Geometry Dash, el vigilante lo marcó como «reanudado por otro programa». Ocurrió porque vio en el proceso un hilo **no suspendido**. Ese hilo era nuevo: Windows y algunas superposiciones (Steam, Discord, grabadores) pueden crear hilos dentro de un proceso suspendido, y esos hilos nacen activos. El hilo principal del juego seguía congelado. NOVA lo trató como un juego en marcha, así que al volver solo intentó restaurar la ventana, y un juego congelado no puede restaurarla.

**Arreglo:**

- **Detección de reanudación externa:** ahora exige que **ningún** hilo congelado por NOVA siga suspendido (`externally_thawed`: hilos suspendidos ≤ línea base del juego). Además, debe verse en dos pasadas seguidas del vigilante (unos 4 s).
- **Red de seguridad:** «Ir al juego», «Traer al frente» y el Switcher hacia un juego «en marcha» reanudan primero cualquier proceso de la sesión que siga congelado por NOVA (`thaw_leftovers`). La condición es estricta: más hilos suspendidos que la línea base y al menos la mitad de sus hilos detenidos. Después esperan a que la ventana reaparezca. Queda registrado en el historial y en `agent.log` («el juego seguía congelado por NOVA»).
- **Pruebas:** dos nuevas en `window_tests.rs`, con el caso real de Geometry Dash (9 hilos, 8 congelados).
