# NOVA — Console Experience 3.0

Revisión de Inicio, Biblioteca, Quick Resume y Ajustes, con un sistema de navegación con mando centralizado (diciembre de 2026).

## Skills de diseño usadas

Están instaladas y se consultaron:

- **impeccable:** contexto del proyecto (PRODUCT.md, DESIGN.md), umbral de calidad (`craft-floor`) y la regla «refinar conserva la identidad».
- **animate / choreograph / animation-performance:** criterios para el movimiento: solo `transform` y `opacity`, interrumpible, y respeta «Movimiento reducido».

`pick-ui-library` y `review-animations` existen en disco pero no se pueden invocar en esta sesión: no se usaron. No se añadió ninguna dependencia.

## 1. Auditoría (resumen)

Fuentes: las cuatro capturas reales de Windows y el código.

| Sección | Problemas |
|---|---|
| **Inicio** | **Héroe:** comprimido a la izquierda, con mucho espacio vacío a la derecha. Sus acciones quedaban pegadas al título «Quick Resume». **Tarjetas de Quick Resume:** muy pequeñas (≈200 px, 25 % del ancho), sin plataforma. Una sola sesión quedaba perdida. **Línea de estado:** entera en rosa. |
| **Biblioteca** | **Cuadrícula:** 4 portadas en el 60 % del ancho y el resto vacío. **Portadas:** sin plataforma, nombres cortados. **Barra contextual:** a 450 px de la cuadrícula. **Mando:** «Ordenar» era un `<select>` nativo que el mando no puede abrir (y al abrirse mostraba el menú del navegador); la X de borrar la búsqueda no era navegable. |
| **Quick Resume** | **Métricas:** apretadas en una tabla de 12–15 px, con un párrafo técnico a todo el ancho. **Sesiones:** tarjetas pequeñas. **Panel:** mezclaba datos en líneas largas; las acciones quedaban bajo el pliegue. **Mando:** «Detalles técnicos» (`<summary>`) no era navegable; el foco podía caer en los botones de la ventana con un recuadro improvisado. |
| **Ajustes** | **Mandos:** no mostraba qué mando hay ni si está conectado; la combinación era texto dentro de una caja. Leyenda de controles con glifos diminutos y una cuadrícula irregular. Explicaciones largas. |
| **Foco (transversal)** | **Estilos:** 43 reglas `:focus` repartidas en 3 hojas; cada componente dibujaba su propio anillo. Los carruseles recortaban el anillo de las portadas. **Diálogos:** nativos en la capa superior del navegador. **Escala:** tamaños fijos en px, sin escala para 1440p ni 4K. |

## 2. Decisiones de diseño

- **Se conserva la identidad:** logotipo, cielo oscuro, rosa y crema, Archivo ancho en títulos, la cúpula, el arte de los juegos y la barra superior. Es un refinamiento, no un cambio de mundo.
- **Escala de consola (`--u`):** un píxel de diseño equivale a 1/1080 de la altura de la pantalla (1 px a 1080p, 1,33 px a 1440p, 2 px a 4K). Todo el sistema nuevo se mide en `--u`, así la interfaz se ve igual desde el sofá en cualquier pantalla. En ultrapanorámicas, el ancho extra se convierte en más columnas, no en elementos estirados.
- **Tarjetas protagonistas:**
  - Portadas 2:3 de 232 u (antes 200 px fijos).
  - Quick Resume con tarjetas panorámicas 16:9 de 420 u (600 u si hay una sola sesión), con el arte ancho y el logotipo del juego: se reconoce de un vistazo.
- **Un solo indicador de foco con identidad NOVA:**
  - anillo de luz de estrella con filete oscuro (se lee sobre arte claro y oscuro) y halo desplazado;
  - el destello de cuatro puntas en las portadas;
  - las portadas se elevan y crecen un 4,5 %.

  Nunca es solo un cambio de color y nunca mueve el layout.
- **Seleccionado ≠ enfocado:**
  - seleccionado: relleno (la categoría activa, la opción elegida de un segmentado o selector, el interruptor encendido);
  - enfocado: el anillo.
- **Datos reales o «No disponible»:** las cifras de memoria siguen saliendo del agente. La RAM liberada y la memoria comprometida van en filas distintas y nunca se suman. La ficha del héroe solo muestra datos que existen (plataforma, última partida, tamaño, ventanas ocultas).

## 3. Sistema de navegación (`src/nav/`)

**Motor (`engine.ts`).** Es el único sistema de navegación de NOVA: ventana principal, ficha del juego, formularios y Switcher.

- **Jerarquía:** pantalla (`main`) → ámbito (documento, o el modal, menú o selector superior) → región (`data-nav-region`, la barra superior frente al contenido) → zona (`data-nav-zone`, con eje) → elemento (`data-nav`, con tipo `data-nav-kind`). Un único foco por ámbito.
- **Ejes de zona:**
  - `x` (fila o carrusel) retiene izquierda y derecha;
  - `y` (lista) retiene arriba y abajo;
  - `grid` retiene todas las direcciones.

  Las zonas anidadas (un segmentado dentro del panel de Ajustes) cuentan como parte de su zona.
- **Movimiento:**
  - arriba y abajo van siempre a la fila inmediata (por bandas) y, dentro de ella, al elemento más alineado;
  - izquierda y derecha nunca cambian de región;
  - al entrar en una zona se vuelve a su último elemento enfocado.
- **Ámbitos (`pushScope`):** en modales, menús contextuales y selectores, el foco no sale y Tab no escapa. B o Escape cierran, y el foco vuelve en el acto a quien los abrió (sin competir con la recuperación).
- **Visibilidad:**
  - nunca se elige un elemento oculto o recortado por un contenedor sin desplazamiento;
  - `reveal()` deja el elemento entero a la vista respetando `scroll-padding`, así nada queda bajo la barra contextual;
  - en una fila se muestra también su título;
  - cerca del principio de la página se vuelve arriba del todo para que reaparezcan las cabeceras.
- **Recuperación:** si el elemento enfocado desaparece, el foco va al de la misma clave o al más cercano de su zona. Una animación de entrada no saca a un elemento de la navegación.
- **Controles:**
  - los deslizantes reciben izquierda y derecha como ajuste (`nova-adjust`);
  - de los campos de texto se sale por arriba o abajo, o por los lados cuando el cursor está en el borde;
  - X o la tecla Menú abren las opciones del elemento (`nova-options`);
  - A marca el estado de pulsado.
- **Modalidad (`data-input`):** solo el teclado real pone `keys`, solo un clic pone `mouse` y el mando pone `pad`. Mover el ratón no oculta el foco. Conectar o desconectar el mando se anuncia.

**API para las vistas (`react.tsx`).** Ninguna vista escribe `data-nav` a mano. La prueba e2e falla si queda alguno sin tipo.

```tsx
<button {...focusable("card", "lib:" + id, { ring: ".gcard__art", options: true })} />
<NavZone id="row-qr" axis="x">…</NavZone>
<FocusScope label="Opciones" onCancel={close}>…</FocusScope>
```

**Anillo único (`FocusRing.tsx` y `styles/focus.css`).**

- Es una sola capa en `<body>`, por encima de menús y modales.
- Toma el rectángulo y el radio reales del elemento (o del hijo o ancestro indicado). No lo recortan los carruseles, pero no se pinta sobre la barra superior.
- Se actualiza por ráfagas mientras algo se mueve y se para cuando el elemento está quieto.
- Muestra el nombre de los botones de solo icono.
- `focus.css` es el único archivo que define el foco. Las demás hojas no contienen ninguna regla `:focus`.

## 4. Componentes

**Nuevos:**

| Ubicación | Componentes |
|---|---|
| `components/ui/` | `Button` (star, glass, quiet, danger · sm, md, lg, xl · icono), `Toggle`, `Slider` (propio, sin control nativo), `Segmented`, `Select` (sustituye al `<select>` nativo), `Menu` (menú contextual y lista de selector), `Modal` (sustituye a `<dialog>`), `MetricCard`, `SettingsGroup` y `SettingsRow`, `EmptyState` y `LoadingState`, `PadGlyph` y `PadCombo` |
| `components/game/` | `GameCard` (cover y wide; estado, plataforma y opciones), `GameMenu` (acciones reales del juego y su sesión; favoritos con `game_update`), `GameCarousel` y `GameGrid` |
| `src/nav/` | `engine.ts`, `react.tsx`, `FocusRing.tsx`, `index.ts` |
| Estilos | `styles/focus.css`, `styles/components.css`, `styles/views.css` |

**Modificados:**

- `views/HomeView.tsx`:
  - héroe con ficha de datos y relevo animado;
  - Quick Resume con tres estados (vacío, una sesión, varias);
  - Jump Back In con «Jugando / Suspendido / Cerrado / No instalado»;
  - favoritos;
  - módulos configurables (`prefs.home`, Ajustes → Apariencia → Inicio).
- `views/LibraryView.tsx`:
  - rail con iconos;
  - cuadrícula adaptable;
  - búsqueda navegable con botón de borrar;
  - `Select` de orden;
  - barra contextual con miniatura y acciones;
  - estados vacíos.
- `views/QuickResumeView.tsx`:
  - cinco métricas;
  - nota técnica plegable;
  - sesiones panorámicas;
  - panel con cifras agrupadas (memoria, tiempos, proceso), acciones e historial en `Modal`.
- `components/SessionResources.tsx`: `SessionFigures` y `ResourceDetails` (desplegable navegable).
- `views/SettingsView.tsx`:
  - controles del sistema de diseño;
  - tarjeta del mando (detectado, conexión, tipo XInput, combinación con glifos, acción);
  - grupos; mapa de controles con glifos;
  - módulos de Inicio.
- `views/GameDetailView.tsx`, `views/GameFormDialog.tsx` (todos los campos navegables y un `Select` para el origen), `components/TopBar.tsx` (región), `components/GameTransition.tsx`, `switcher/SwitcherApp.tsx` (misma API y mismo anillo), `App.tsx` (anillo, `Modal` de confirmación, aviso de mando), `hooks/useGamepad.ts` (X → opciones).
- `components/Dialog.tsx`: ahora es un alias de `Modal`.
- `lib/sessions.ts`: `gameStatus`.
- `lib/prefs.ts`: `home`.
- `styles/tokens.css`: sistema 3.0 con escala, tipografía, espaciado, radios, superficies, elevación, foco, movimiento y tamaños.
- `styles/base.css`, `styles/app.css` y `styles/switcher.css`: se quitaron los estilos de foco y los bloques sustituidos.

**Eliminado:** `components/Tile.tsx`, sustituido por `GameCard`.

## 5. Mapa del mando

| Botón | Acción |
|---|---|
| Cruceta / stick | Moverse |
| A | Seleccionar |
| B | Volver o cerrar el menú o modal |
| X | Opciones del juego (sobre una portada) · buscar en la Biblioteca |
| Y | Jugar, reanudar o ir al juego |
| LB / RB | Sección anterior / siguiente (bloqueadas con un modal abierto) |
| LT / RT | Una pantalla arriba o abajo |
| Menu | Switcher |
| View | Inicio |

Ctrl+G y la combinación del mando no cambian.

## 6. Problemas corregidos durante la validación

Los encontró la prueba con el mando simulado:

1. Una cuadrícula grande se consideraba «zona que cabe» y al enfocar la primera portada se escondía la cabecera. Ahora el contexto de zona solo se muestra en filas, y se vuelve arriba del todo cerca del principio.
2. La barra contextual tapaba la segunda fila. `reveal` ahora respeta `scroll-padding`.
3. Moverse a los lados desde el rail podía saltar a una pestaña de la barra superior. Se añadieron regiones.
4. Subir desde la cuadrícula saltaba a la barra superior. Ahora se prefiere la misma región.
5. Bajar desde un interruptor de Ajustes ignoraba los segmentados y botones de la fila siguiente (zonas anidadas). Ahora cuentan como parte de la zona.
6. Al cerrar el historial, el foco iba a una tarjeta y no a «Historial» (dos rAF en carrera). Ahora se devuelve de forma síncrona.
7. De la búsqueda no se podía salir a los lados. Ahora se sale cuando el cursor está en el borde.
8. El botón de borrar la búsqueda quedaba dentro de la caja del campo y no era alcanzable a la derecha.
9. Una animación de entrada (opacidad 0) sacaba al botón del héroe de la navegación.
10. El panel de Ajustes era una «cuadrícula»: izquierda iba a un segmentado de otra fila en lugar de al índice. Ahora es una lista (eje y).
11. El anillo quedaba debajo de menús y modales (contexto de apilamiento de `.app`). Ahora está en `<body>`.
12. Subir desde el final de una fila se saltaba la fila de encima si estaba desplazada a un lado. Ahora se usan bandas de fila.

## 7. Pruebas ejecutadas

**En Linux.** Navegador real, NOVA Agent real con datos de demostración, mando simulado con las mismas pulsaciones que manda la capa nativa (`/tmp/e2e/nav3.py`). Tras cada pulsación se comprueba:

- el foco está en un elemento del motor;
- el anillo está encendido, ajustado a la forma (±2,5 px) y es la capa superior;
- el elemento está entero en la ventana, no queda bajo la barra superior ni bajo la barra contextual y nada lo tapa;
- no hay `data-nav` sin tipo.

**Recorrido con el mando simulado (62 pasos): 62 de 62 en las cinco resoluciones.**

| Resolución | Resultado |
|---|---|
| 1920 × 1080 | 62 / 62 |
| 2560 × 1440 | 62 / 62 |
| 3440 × 1440 (ultrapanorámica) | 62 / 62 |
| 1280 × 720 (ventana pequeña) | 62 / 62 |
| 3840 × 2160 (4K) | 62 / 62 |

Sin errores de página.

| Sección | Qué cubre el recorrido |
|---|---|
| Inicio | Héroe, Quick Resume, Jump Back In hasta el final sin salirse, Acceso rápido, volver a la misma portada, X → menú de opciones, B devuelve el foco a la portada, pestañas |
| Biblioteca | Cuadrícula, la segunda fila queda sobre la barra contextual, búsqueda, selector de orden (abrir, elegir, volver), escribir y bajar a resultados, borrar la búsqueda, categorías, A → ficha y B → la misma portada |
| Quick Resume | Métricas, desplegable navegable, sesiones, acciones del panel, historial en modal y vuelta a «Historial», detalles técnicos |
| Ajustes | Índice, interruptores, botón «Cambiar», dos segmentados, vibración (false → true), NOVA Sound, deslizante ajustado con el mando (70 → 60), acento, módulos de Inicio |
| Ratón | Un clic pasa a modo ratón (el anillo se apaga) y la siguiente pulsación del mando lo recupera |

**Switcher** (misma API y mismo anillo): 9 de 9.

**Otras comprobaciones:** `cargo test --workspace`: 111 correctas, 0 fallidas.

Otras comprobaciones:

- `tsc --noEmit` y `npm run build`.
- Capturas antes y después de las cuatro secciones a 1920 × 1080.

**Pendiente en Windows real (no ejecutado aquí):**

1. Mando XInput real: recorrido completo, desconexión y reconexión (aviso), vibración.
2. WebView2 con escalado de Windows al 100, 150 y 200 %, y una tele 4K.
3. Ctrl+G y combinación del mando con un juego delante. El Switcher usa el mismo anillo.
4. Juegos reales de Steam (arte, logotipos, Quick Resume con sesiones reales).

## 8. Limitaciones pendientes

- **Juegos fijados y accesos personalizados en Inicio:** la estructura de módulos ya existe, pero el agente aún no guarda fijados. No se añadió nada sin soporte en el backend.
- **CPU del panel de Quick Resume:** solo se mide mientras el juego está suspendido. En marcha se muestra «No disponible», no una estimación.
- **Tipo de mando:** NOVA solo sabe que es XInput (Xbox o compatible). Modelo y batería no se leen y no se muestran.
- **Reproductor de demostración en Linux:** las sesiones de prueba se ven «perdidas» al reiniciar el entorno. En Windows dependen de los juegos reales.
- **La ficha del juego y el formulario de añadir** usan el sistema nuevo para la navegación y los controles, pero su maquetación no se rediseñó en esta fase.
