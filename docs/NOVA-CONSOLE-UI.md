# NOVA — experiencia de consola

> **Actualización (2026-12-18):** las pantallas y el aspecto se rediseñaron en NOVA 4.0. Para ellos vale
> [QR-X-UI-ARCHITECTURE.md](QR-X-UI-ARCHITECTURE.md). Los controles, la combinación del mando, el sonido y
> las preferencias de este documento siguen vigentes.

Rediseño de la ventana principal (diciembre de 2026). El sistema visual está en [`/DESIGN.md`](../DESIGN.md). Este documento cubre el comportamiento: secciones, controles, la combinación del mando para abrir NOVA, NOVA Sound, preferencias y cómo probarlo.

## Secciones

| Sección | Qué hay |
|---|---|
| **Inicio** | Héroe con el juego destacado: el que está en marcha o suspendido más reciente, o si no el último jugado. Su arte se proyecta en la cúpula (héroe → cabecera → portada difuminada → tono derivado del nombre). Debajo: título, línea de catálogo (origen · estado · tiempo) y acciones según el estado real. Después vienen las filas Quick Resume (solo sesiones recuperables o en marcha), Jump Back In e Instalados (si no hay historial), y la leyenda de Acceso rápido. |
| **Biblioteca** | Categorías (Todos, Instalados, Recientes, Quick Resume, Favoritos y las plataformas que tienen juegos), búsqueda, orden persistido, portadas grandes y un pie con el juego enfocado y sus acciones. |
| **Detalle** | Portada, título, estado y acciones contextuales (Jugar / Reanudar / Ir al juego / Traer al frente / Suspender / Cerrar / Forzar cierre / Favorito). Incluye el panel Quick Resume (recursos, historial, restablecer compatibilidad) y el de Información (datos, abrir carpeta, editar, eliminar u ocultar). |
| **Quick Resume** | Memoria del sistema medida, sesiones como portadas grandes, panel de la sesión seleccionada con métricas y acciones, niveles y lista de bloqueados. |
| **Ajustes** | General, Apariencia, Mandos, NOVA Sound, Quick Resume, Memoria, Integraciones, Rendimiento y Acerca de NOVA. |

## Controles

| Mando | Teclado | Ratón | Acción |
|---|---|---|---|
| Cruceta / stick izq. | Flechas | — | Moverse (navegación espacial, con memoria de foco por pantalla) |
| A | Enter | Clic | Seleccionar |
| B | Escape | Botón «Volver» | Volver |
| X | Ctrl+F o `/` (Biblioteca) | — | Acción contextual (buscar en la Biblioteca) |
| Y | — | Botón principal | Acción secundaria (jugar, reanudar o cerrar) |
| LB / RB | Ctrl+Tab / Ctrl+Shift+Tab | Pestañas | Sección anterior / siguiente |
| LT / RT | Re Pág / Av Pág (desplazamiento normal) | Rueda | Desplazarse una pantalla |
| View | — | Pestaña Inicio | Ir a Inicio |
| Menu | Atajo del Switcher (por defecto Ctrl+Alt+Espacio; el tuyo si lo cambiaste, p. ej. Ctrl+G) | Quick Resume → Abrir Switcher | Abrir el Switcher |

**Lectura del mando en la interfaz (desde el 2026-12-05):** NOVA HUB lee los mandos XInput de forma nativa (`src-tauri/src/pad.rs`) y envía las pulsaciones a la ventana que está delante (principal o Switcher). La API Gamepad de WebView2 no veía los mandos de forma fiable: con ella el mando no navegaba ni se podía capturar la combinación. La lectura solo se hace mientras NOVA está en primer plano; con un juego delante, NOVA solo comprueba cada segundo si sigue habiendo mandos. View y Menu se envían al soltarlos y solo si se pulsaron solos, para que View + Menu (la combinación del agente) no abra también el Switcher. La API Gamepad queda como respaldo en el navegador de desarrollo y para mandos que XInput no ve.

La navegación detecta el último dispositivo usado (`data-input`): con ratón no se dibuja el anillo de foco; con mando o teclado aparecen el anillo de luz de estrella y la «nova».

## Pantalla completa

- **Al abrir:** NOVA HUB se abre en pantalla completa sin bordes en su monitor, sin cambiar la resolución. Se desactiva en Ajustes → General → «Abrir NOVA HUB en pantalla completa» (se guarda en `ui.json`, en la carpeta de configuración de la app).
- **Alternar:** F11 o el botón de la barra superior.
- **Switcher (Ctrl+G):** no cambia; sigue siendo su propia ventana superpuesta.

## Portadas

- **Steam:** NOVA busca la portada vertical como `library_600x900` (formato antiguo) y como `library_capsule` (cliente de Steam actual, p. ej. Diablo IV). Las variantes difuminadas (`library_hero_blur…`) se descartan.
- **Juego sin portada vertical pero con arte ancho real** (cabecera o hero): la tarjeta se compone con esa imagen sobre una versión difuminada de sí misma.
- **Juego sin arte:** portada tipográfica con el nombre. En miniaturas (listas) solo se muestran las iniciales, para que el texto no se salga.

## Abrir NOVA con el mando

- **Dónde:** Ajustes → Mandos.
- **Por defecto:** View + Menu mantenidos 0,5 s abren NOVA en Inicio.
- **Ajustable:** la combinación (2 a 4 botones, con al menos un modificador: View, Menu, LB, RB, un gatillo o un stick), el tiempo de pulsación (0,3 / 0,5 / 1 / 1,5 s) y qué abre (NOVA HUB o el Switcher). «Cambiar» captura la combinación pulsándola en el mando.
- **Cómo funciona:** NOVA Agent sondea XInput cada 33 ms (cada 2 s los puertos sin mando) solo para detectar la combinación. No toca el juego, no inyecta nada y no simula pulsaciones. Al detectarla emite `hub_requested`; la interfaz muestra la ventana y va a Inicio. Para ponerse delante, el agente usa `AttachThreadInput` acotado: solo si la ventana en primer plano responde en 250 ms, y siempre se desvincula después.
- **Límites:** el botón Xbox lo reserva Windows. Solo mandos XInput (los de Xbox y los compatibles). Un DualSense o DualShock necesita Steam Input o DS4Windows para verse como XInput.

## NOVA Sound

- **Origen:** 20 efectos originales sintetizados por `scripts/sound/make_nova_sounds.py` (senos, FM, ruido filtrado, reverberación propia), en `apps/nova-ui/public/sounds/` con [PROVENANCE.md](../apps/nova-ui/public/sounds/PROVENANCE.md). No hay muestras de terceros ni de Xbox. No dependen de internet.
- **Reproducción:** WebAudio con buffers precargados al arrancar. La navegación tiene 3 variantes y un límite de 45 ms para que mantener la cruceta no sature. Las ventanas WebView2 llevan `--autoplay-policy=no-user-gesture-required`, porque el mando no cuenta como gesto del usuario.
- **Preferencias:** en Ajustes → NOVA Sound: activar o desactivar todo, volumen general y volumen de interfaz, interruptor por categoría (navegación, acciones, Quick Resume, arranque) y botones de prueba. Se guardan en `localStorage` (`nova.prefs.v1`) y se sincronizan entre la ventana principal y el Switcher.

## Apariencia y movimiento

- **Acento:** Nova (rosa, por defecto), Luz azul, Nebulosa (verde azulado) o Sodio (ámbar).
- **Densidad:** cómoda o compacta.
- **Movimiento:** completo, reducido o desactivado. Respeta `prefers-reduced-motion`; solo anima `transform` y `opacity` con salida exponencial.
- **Fondo dinámico:** el fondo y su tinte siguen al juego enfocado; puede desactivarse en Rendimiento.

## Cómo probarlo

1. **Teclado:** abre NOVA y pulsa una flecha; aparece el foco en la acción principal del héroe. Baja a la fila Quick Resume y usa Ctrl+Tab para ir a Biblioteca. Pulsa `/`, escribe, Enter abre el detalle y Escape vuelve con el foco en la misma portada.
2. **Ratón:** pasa por las portadas (se elevan sin anillo), haz clic en pestañas y botones, y usa la rueda en las filas.
3. **Mando:** con el mando conectado, la cruceta mueve el foco con sonido, A abre, B vuelve y LB/RB cambian de sección. Y lanza la acción principal en la Biblioteca. Menu abre el Switcher. Dentro de un juego, mantén View + Menu 0,5 s: NOVA debe ponerse delante en Inicio.
4. **Quick Resume:** suspende un juego con el Switcher y vuelve a él desde Inicio. La portada pasa por «Reanudando» y queda en «Jugando» solo cuando el juego está realmente delante. Si Windows no lo permite, verás «El juego está activo en segundo plano. Selecciónalo para volver a él» y el botón «Traer al frente».

## Archivos

- **Interfaz:**
  - `apps/nova-ui/src-tauri/src/pad.rs` (mando nativo), `lib/pad.ts`
  - `apps/nova-ui/src/App.tsx`
  - `components/{TopBar,Backdrop}.tsx`
  - `views/{HomeView,LibraryView,GameDetailView,QuickResumeView,SettingsView}.tsx`
  - `state/{actions.ts,store.tsx}`
  - `hooks/{useGamepad,useSpatialNav}.ts`
  - `lib/{sound,prefs,focus,types}.ts`
  - `styles/{tokens,base,app}.css`
  - `switcher/sound.ts`
  - `public/nova-mark.svg`
  - `public/sounds/*`
- **Retirados:** `components/{Rail,TitleBar,Ambient,GameCard,SystemStatus}.tsx`, `views/QrSettings.tsx` (sus funciones viven en las vistas nuevas).
- **Mando:**
  - `crates/nova-core/src/padcombo.rs`
  - `crates/nova-engine/src/switcher.rs` (`pad.combo`)
  - `crates/nova-ipc/src/protocol.rs` (`pad_combo_config`, `pad_combo_set`, `hub_requested`)
  - `apps/nova-agent/src/{padcombo.rs,main.rs}`
  - `apps/nova-ui/src-tauri/src/lib.rs`
- **Configuración:** `apps/nova-ui/src-tauri/tauri.conf.json` (`additionalBrowserArgs`, `backgroundColor`, CSP `media-src 'self'`).
- **Sistema visual:** `DESIGN.md`, `.impeccable/design.json`, `PRODUCT.md`, `.impeccable/surfaces/apps-nova-ui-src-app-tsx.md`.
