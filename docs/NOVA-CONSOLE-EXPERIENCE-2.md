# NOVA — Console Experience 2.0

Navegación con mando, gestión del foco y transiciones entre NOVA, los juegos y el Switcher (diciembre de 2026).

## 1. Problemas encontrados (auditoría)

| # | Problema | Causa real |
|---|---|---|
| 1 | No siempre se veía qué estaba seleccionado | Cada pulsación del mando se enviaba como una tecla sintética. El detector de modalidad la tomaba por teclado y cambiaba `data-input` de `pad` a `keys`. En ese modo el anillo dependía de `:focus-visible`, que Chromium no aplica cuando el foco lo mueve un script. |
| 2 | El foco se perdía | Si el elemento enfocado se desmontaba (una sesión termina, una lista se redibuja), el foco caía en `body` y la siguiente flecha saltaba al primer elemento de la página. |
| 3 | Elementos atrapados o inaccesibles | En un campo de texto las flechas se ignoraban: desde la búsqueda no se podía salir con el mando. Los deslizantes no se podían ajustar, porque un evento sintético no mueve un `<input type=range>`. |
| 4 | Movimientos ilógicos en cuadrículas | Una sola puntuación global, sin zonas: al volver a una fila no se recuperaba la tarjeta en la que estabas. |
| 5 | Desplazamiento | `scrollIntoView({block:"nearest"})` dejaba el anillo cortado en los bordes. LT/RT desplazaban la pantalla, pero el foco quedaba fuera de vista. |
| 6 | Sonidos duplicados | El Switcher reproducía su propio sonido al pulsar una flecha, además del de la navegación. Menu en NOVA sonaba dos veces (NOVA y Switcher). |
| 7 | Lanzamientos duplicados | Pulsar A varias veces podía repetir la petición de abrir el juego. |
| 8 | Lanzar un juego «abandonaba» NOVA | No había transición. NOVA no esperaba a ver el juego delante, y con NOVA en pantalla completa un juego abierto a través de Steam podía quedar detrás, porque Windows no le da el primer plano a un proceso lanzado por Steam. |
| 9 | Switcher | Salir con B no devolvía el primer plano al juego (un juego a pantalla completa exclusiva se minimiza al perder el foco). No había transición de entrada, salida ni cambio, ni forma de ir a Inicio. Un juego que tardaba en abrirse se daba por «cambiado» antes de tener ventana. |
| 10 | Pasar el ratón por el Switcher movía la selección | `onMouseEnter` enfocaba la tarjeta aunque estuvieras usando el mando. |

## 2. Controlador central de foco (`src/lib/nav.ts`)

Un único sistema para la ventana principal y el Switcher; `useSpatialNav` y `useInputModality` solo lo instalan. Gestiona:

- **Zonas (`data-nav-zone`):** barra superior, héroe, cada fila de Inicio, categorías, barra y cuadrícula de la Biblioteca, acciones y paneles del detalle, índice y panel de Ajustes, filas del Switcher.
  - Dentro de una zona se navega por la geometría real. Derecha e izquierda se mueven por la fila; arriba y abajo van a la tarjeta más alineada de la fila vecina, sin cruzar a otra zona si dentro hay destino.
  - Al entrar en otra zona se vuelve a **su último elemento enfocado**: una fila conserva su posición.
- **Ámbito modal (`data-nav-modal` o `dialog[open]`):** el foco no sale del modal superior. B o Escape le envían `nova-cancel`.
- **Recuperación:** si el elemento enfocado desaparece, el foco pasa al más cercano de su misma zona (o al de la misma `data-focus-key`).
- **Desplazamiento (`reveal`):** el elemento queda entero a la vista con 28 px de margen. En vertical se intenta mostrar la fila entera con su título.
- **LT/RT (`page`):** desplazan una pantalla y el foco acompaña al contenido visible.
- **Controles:**
  - los deslizantes se ajustan con izquierda y derecha;
  - de un campo de texto se sale con arriba o abajo;
  - A añade un estado de pulsado (`.is-pressed`).
- **Modalidad (`data-input`):** solo el teclado real (`isTrusted`) pone `keys`; solo un clic pone `mouse`. Mover el ratón no oculta el foco, y en el Switcher el paso del ratón solo mueve la selección si se está usando el ratón.
- **Memoria por pantalla:** se mantiene la existente (`useFocusMemory` en `App.tsx`, por ruta y con desplazamiento). Al volver de un juego, el foco se restaura donde se dejó.

**Estados visuales** (`styles/base.css` y bloque «Sistema de foco» de `styles/app.css`):

| Estado | Cómo se ve |
|---|---|
| Foco | Anillo de luz de estrella de 2 px con separación, halo, elevación y escala sutil. No depende de `:focus-visible`. |
| Hover (solo ratón) | Fondo; nunca anillo. |
| Seleccionado (`aria-current` / `aria-checked`) | Relleno. |
| Pulsado | Escala 0,96. |
| Deshabilitado | 45 % de opacidad; el controlador lo salta. |
| Cargando | Pulso de opacidad. |

Con «Movimiento: reducido o desactivado» no hay escalas.

## 3. Transiciones (arquitectura)

La animación pertenece a NOVA. El cambio real de ventana lo hacen NOVA Agent y la capa nativa con Win32, y el estado visual solo avanza con lo que Windows confirma.

**Máquina de estados de la ventana principal** (`src/state/transition.tsx`):

| Estado del spec | Estado en NOVA | Qué pasa |
|---|---|---|
| NOVA_HOME | `idle` | — |
| NOVA_TRANSITION_TO_GAME | `entering` | Capa al instante: la portada se expande desde su tarjeta (FLIP con `transform`), el arte ocupa la pantalla con un empuje de cámara, aparece el título y suena «Entrar a un juego». La operación real se lanza a la vez, sin esperar a la animación. |
| GAME_LAUNCHING / GAME_RESUMING | `waiting` | Sesión aún sin proceso o sin ventana (p. ej. Steam). Cada 1,2 s se consulta la sesión; cuando está en marcha, se pide su ventana al frente (`session_focus`). La carga discreta aparece solo si tarda (0,9 s). |
| GAME_ACTIVE | `active` | Windows confirmó el juego delante (`FOREGROUND_CONFIRMED`): suena «Juego iniciado» y NOVA **se minimiza** (no se cierra; agente y sesión siguen). |
| GAME_ACTIVE_BACKGROUND | `background` | En marcha, pero Windows lo dejó detrás: la capa ofrece «Traer al frente» y «Quedarme en NOVA». |
| — | `untracked` | Abierto sin seguimiento: «Minimizar NOVA» o «Volver a NOVA». |
| TRANSITION_FAILED | `failed` | Error o 120 s sin ventana: «Seguir esperando» o «Volver a NOVA». Suena «Error de transición». |
| NOVA_RETURNING_HOME | `returning` | NOVA vuelve a verse (desde el Switcher, la combinación del mando, Alt+Tab o la barra de tareas): la interfaz se posa con escala y opacidad, suena «Volver a Inicio» y el foco vuelve donde estaba. |

**Garantías:**

- **Una transición a la vez:** pulsar A varias veces no abre el juego dos veces. Probado: cuatro pulsaciones dejaron una sola sesión.
- **Sin espera artificial:** si el juego llega enseguida, la capa desaparece con él.
- **B siempre tiene salida:** vuelve a NOVA y el juego sigue como esté. Nunca se cierra ni se suspende un juego por una transición.
- **Confirmaciones:** QR0 y «cerrar para hacer sitio» vuelven a pasar por la transición (`registerLauncher`).

## 4. Coordinación con Windows

**Mismo mecanismo de primer plano que Quick Resume:** NOVA cede el derecho con `AllowSetForegroundWindow(agente)`; el agente o la interfaz usan `SetForegroundWindow` (máx. 3 intentos); el agente verifica con `GetForegroundWindow` y `GetWindowThreadProcessId`.

**Mientras la capa de espera está delante,** NOVA tiene el derecho de primer plano y puede cederlo al juego en cuanto aparece su ventana. Así se resuelve el caso «juego de Steam que se abre detrás de NOVA en pantalla completa».

**Si el juego toma el primer plano por sí mismo,** la consulta lo confirma y NOVA se aparta.

**Al minimizar NOVA:** solo `ShowWindow(SW_MINIMIZE)` de su propia ventana, y únicamente después de la confirmación. No se toca la ventana del juego, su modo de pantalla ni su resolución.

**Juegos que recrean su HWND:** los localiza `recover_window` por PID, igual que antes.

**Ventana sin bordes, en ventana o pantalla completa exclusiva:** la transición no depende de eso. Para la pantalla completa exclusiva, la salida del Switcher devuelve el primer plano al juego (ver abajo).

## 5. Switcher

Es el mismo Switcher de siempre (Ctrl+G, la combinación del mando o Menu en NOVA), sin duplicados. Sigue siendo una ventana overlay propia: creada al iniciar, oculta hasta que React está listo, siempre encima mientras está abierta, fuera de la barra de tareas y oculta al perder el foco frente a otra aplicación. Es la opción más estable en Windows, porque nunca muestra una capa vacía y no duplica instancias.

**Novedades:**

- **Fondo del juego actual:** su arte, difuminado detrás de los paneles, con entrada escalonada (aire, paneles y tarjetas) y sonido «Abrir Switcher».
- **B, Esc o Menu:** devuelven el primer plano al juego activo (`session_focus`, mientras el Switcher aún tiene el derecho) y luego se ocultan con una salida de 170 ms. Así vuelve de verdad un juego a pantalla completa que se minimizó.
- **A sobre otro juego:** el resto del Switcher se retira y la portada elegida se expande con su arte detrás (sonido «Cambiar de juego») mientras el agente suspende y reanuda o abre. Pulsar otra vez no hace nada.
  - Si Windows confirma el juego delante, el Switcher desaparece.
  - Si el juego aún se está abriendo, **NOVA toma el relevo** con su capa de espera (`main_show("enter:<juego>:<sesión>")`) y no se da por hecho el cambio.
  - Si queda en segundo plano, se dice y se puede reintentar.
- **View o la tecla Inicio:** van a NOVA Home (sonido «Volver a Inicio»). El juego sigue en marcha y queda marcado como activo en segundo plano.
- **Foco:** el mismo anillo de luz de estrella que en NOVA. Las tarjetas de sesiones perdidas siguen siendo navegables (Y las descarta).

## 6. Audio y vibración

**Siete sonidos originales nuevos,** sintetizados en `scripts/sound/make_nova_sounds.py`:

- `game-enter` (entrar a un juego);
- `game-start` (juego iniciado);
- `sw-open` y `sw-close` (abrir y cerrar el Switcher);
- `game-switch` (cambiar de juego);
- `home-return` (volver a Inicio);
- `transition-error` (error de transición).

Pertenecen a la categoría «Acciones» y se pueden probar en Ajustes → NOVA Sound. Cada acción suena una sola vez.

**Vibración opcional, desactivada por defecto** (Ajustes → Mandos): un pulso de 110 ms al entrar a un juego con `XInputSetState`. Solo funciona con mandos XInput con vibración y no añade dependencias.

## 7. Archivos

- **Nuevos:**
  - `src/lib/nav.ts`
  - `src/state/transition.tsx`
  - `src/components/GameTransition.tsx`
  - `public/sounds/{game-enter,game-start,sw-open,sw-close,game-switch,home-return,transition-error}.wav`
  - este documento
- **Modificados (interfaz):**
  - `src/App.tsx`, `src/main.tsx`
  - `src/hooks/useSpatialNav.ts`, `src/hooks/useGamepad.ts`
  - `src/state/store.tsx` (`launch` devuelve el resultado real), `src/state/actions.ts`
  - `src/lib/focus.ts`, `src/lib/sound.ts`, `src/lib/prefs.ts`, `src/lib/pad.ts`
  - `src/switcher/SwitcherApp.tsx`, `src/switcher/sound.ts`
  - `src/styles/{base,app,switcher}.css`
  - zonas en `src/components/TopBar.tsx` y `src/views/{Home,Library,GameDetail,QuickResume,Settings}View.tsx`
- **Modificados (nativo):** `src-tauri/src/pad.rs` (`pad_rumble`), `src-tauri/src/lib.rs`.
- **Sonido:** `scripts/sound/make_nova_sounds.py`.

## 8. Pruebas ejecutadas

**En Linux (navegador + agente real con datos de demostración; mando simulado con las mismas pulsaciones que envía la capa nativa):**

- **Recorrido completo (`navtest`): 43 de 43 comprobaciones.** Tras cada pulsación se comprueba que hay foco navegable, que su anillo es visible y que está entero a la vista. El recorrido cubre:
  - **Inicio:** filas, y volver a una fila conserva la posición.
  - **Biblioteca:** cuadrícula, categorías y búsqueda (entra con X, sale con abajo).
  - **Detalle:** A lo abre; B vuelve a la misma portada.
  - **Quick Resume** y las **9 secciones de Ajustes**.
  - **Deslizante:** el mando lo ajusta (70 → 60).
  - **Diálogo:** el foco no sale de él y B lo cierra.
  - **Elemento eliminado:** se borró una portada enfocada y el foco pasó a su vecina.
  - **Ratón:** moverlo no oculta el foco.
- **Switcher: 6 de 6.** Filas, Quick Resume, biblioteca y pie, con el anillo visible.
- **Transición:**
  - pasa por `entering → waiting`;
  - cuatro pulsaciones de A dejan una sola sesión;
  - B cierra la capa, deja el juego abriéndose (con aviso) y devuelve el foco a la acción principal.
- `cargo test --workspace` (111), `clippy` en Linux y con `nova_check_windows`, `tsc` y `vite build`.

**Pendiente en Windows real (no ejecutado aquí):**

1. Con un juego que tarde en abrirse (Steam): confirmar que la capa espera y NOVA se minimiza cuando la ventana está delante.
2. Pantalla completa exclusiva (p. ej. Sifu): abrir el Switcher, pulsar B y confirmar que el juego vuelve.
3. Juegos sin bordes y en ventana.
4. Desconectar y reconectar el mando.
5. Ciclo repetido Inicio → juego → Switcher → otro juego → Inicio.
6. La vibración.

## 9. Limitaciones

- **El arte detrás del Switcher es del juego, no una captura de su pantalla:** capturar la imagen de otro proceso no se hace (ni inyección ni capturas del juego).
- **Juegos sin ventana o sin seguimiento:** NOVA no puede confirmar cuándo están delante. La capa lo dice y ofrece minimizar NOVA a mano.
- **Windows puede negar el primer plano en casos concretos** (otro programa a pantalla completa con el foco). NOVA lo muestra como «en segundo plano» y no lo oculta.
- **La transición de regreso solo se ve si NOVA estaba minimizada o detrás:** depende de los eventos de visibilidad y foco de WebView2.
