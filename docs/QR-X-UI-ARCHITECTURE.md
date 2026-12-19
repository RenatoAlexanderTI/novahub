# NOVA QR-X — arquitectura de la interfaz

Estado: 2026-12-18. Sistema visual: [`/DESIGN.md`](../DESIGN.md).

## Principio

La interfaz **no deduce nada** sobre una partida. El mecanismo, la persistencia y lo que sobrevive los
dice NOVA Agent; `lib/qrx.ts` solo los traduce a palabras. Lo que no se midió aparece como «no medida».

## Capas

| Archivo | Papel |
|---|---|
| `lib/types.ts` | Tipos de las peticiones, respuestas y eventos |
| `lib/qrx.ts` | Textos de cada mecanismo, fallo y nivel S4; `useQrxGame` |
| `lib/tint.ts` | Color dominante del arte, con límites de brillo y saturación |
| `state/{store,actions}` | Datos, diálogos y acciones |
| `components/Backdrop.tsx` | Arte a pantalla completa con fundido cruzado |
| `components/game/{HomeTile,SessionCard,GameCard,LibraryPanel}.tsx` | Fichas y tarjetas |
| `components/qrx/{Mechanism,SessionActions,SavedStates,HibernationPanel}.tsx` | Piezas de QR-X |
| `switcher/SwitcherApp.tsx` | Overlay, en su propia ventana |
| `styles/tokens.css` → `shell.css`, `qrx.css`, `focus.css`, `switcher.css` | Tokens, pantallas, QR-X, foco y overlay |

## Pantallas

| Pantalla | Qué ofrece |
|---|---|
| Inicio | Último juego y sus acciones, fila principal, Quick Resume, Seguir jugando, Favoritos y Tu equipo |
| Biblioteca | Búsqueda, categorías, filtros por proveedor y estado, panel del juego elegido |
| Quick Resume | Sesiones, inspector con acciones y datos técnicos, memoria del equipo, hibernación |
| Ficha | Sesión, compatibilidad, prueba de hibernación o estados guardados, información y ruta |
| Overlay | Juego actual, suspendidos, RAM y VRAM, suspender, reanudar, guardar, cerrar e ir a NOVA |
| Ajustes | Once secciones; funciones sin cambios |

## Memoria y disco no se confunden

| | En memoria | En disco |
|---|---|---|
| Estado | Suspendido | Guardado |
| Señal | Azul, icono de RAM | Violeta, icono de disco |
| Cifras | RAM y VRAM que retiene | Tamaño del archivo. Nunca RAM ni VRAM |
| Qué aguanta | Todo salvo apagar o reiniciar | Todo |

## Entrada

Teclado, ratón y mando comparten el motor de `nav/`. Al subir desde el contenido, el foco entra en la
barra por la sección actual. Las acciones destructivas enfocan «Cancelar».

## Qué se comprobó y cómo

| Comprobación | Estado |
|---|---|
| Compilación y tipos | Correcto |
| Métodos y eventos que usa la interfaz | Prueba automática en `nova-ipc` |
| Inicio, Biblioteca, Quick Resume, ficha, Ajustes y overlay a 1080p | Vistas en el navegador |
| Inicio y Biblioteca a 1440p y 720p | Vistas en el navegador |
| Contraste de texto sobre superficies lisas | Medido: ningún caso por debajo de 4,5:1 (3:1 en texto grande) a 1080p |
| Contraste sobre el arte del juego | Revisado a la vista, no medido |
| Juegos reales de la biblioteca (LIMBO, God of War) | Con el agente real y una copia de los datos |
| Sesiones suspendidas, estados guardados y ciclos S4 | Con **datos de muestra** fuera del repositorio. No prueban el motor |
| Ventana real de Tauri, transparencia del overlay sobre un juego y mando físico | **Sin probar** |
| `scripts/e2e-browser.mjs` | **Sin ejecutar**: cambia el inicio con Windows y el volumen |

## Segunda iteración

Tras la primera revisión se corrigió: un juego en disco decía «Suspendido»; su ficha enseñaba memoria
que ya no retenía; el overlay llamaba «En memoria» a un juego en marcha; el arte deslumbraba detrás del
texto al bajar; la Biblioteca gastaba tres filas antes de las portadas; la etiqueta del proveedor era
ilegible a distancia; y el foco entraba en la barra por una sección cualquiera.
