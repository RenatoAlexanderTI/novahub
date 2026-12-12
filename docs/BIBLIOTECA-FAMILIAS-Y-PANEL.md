# Biblioteca completa: Steam Families, panel lateral y glifos del mando

Versión de esquema SQLite: **8**. Fecha: 2026-12-05.

## Steam Families

| Caso | Fuente | ¿Documentada por Valve? | Qué hace NOVA |
|---|---|---|---|
| Préstamo **instalado** | `LastOwner` del `appmanifest_*.acf` (SteamID64 de la cuenta cuya licencia usó Steam) | No: campo interno estable, el que usa el propio cliente | Si difiere de tu SteamID → `FAMILY_SHARED` y guarda el dueño; si coincide → `OWNED` |
| Préstamo **no instalado** | `IFamilyGroupsService/GetFamilyGroupForUser` + `GetSharedLibraryApps` | No: aparece en listados comunitarios (steamapi.xpaw.me) | Lo intenta **solo con tu clave Web API**. Si Steam la rechaza (lo habitual según la comunidad: pide un token de sesión del navegador), el estado pasa a «no facilitado» y no se reintenta en 24 h |
| Tus juegos | `IPlayerService/GetOwnedGames` | Sí | `OWNED` (manda sobre cualquier préstamo) |

- Tu SteamID: el conectado en NOVA o, sin cuenta conectada, el `MostRecent` de `config/loginusers.vdf` (solo el número; nada de credenciales).
- **NOVA no usa cookies, tokens de sesión ni contraseñas, y no modifica ningún archivo de Steam.** Leer `LastOwner` es solo lectura.
- Un AppID = una fila (la clave de la tabla es `source + source_id`). Un préstamo instalado aparece solo en «Instalados».
- Fin de un préstamo (solo se sabe si la API familiar responde): el no instalado pasa a `UNAVAILABLE` sin borrarse; el instalado conserva su estado y se marca `loan_ended_at` (la ficha avisa de que Steam decidirá si puede abrirse).
- Desconectar Steam borra los préstamos no instalados no personalizados, igual que los juegos de la cuenta.
- Epic no tiene préstamos: sus juegos son `OWNED`.

### Origen (`games.origin`)

`OWNED` · `FAMILY_SHARED` · `UNKNOWN` (sin pruebas o sin saber tu cuenta; NOVA nunca supone que algo es tuyo). Lo calcula `LibraryRepo::classify_origins` tras cada escaneo y cada sincronización.

### Migración v8 (solo añade columnas)

```sql
ALTER TABLE games ADD COLUMN origin TEXT;
ALTER TABLE games ADD COLUMN origin_owner TEXT;
ALTER TABLE games ADD COLUMN loan_ended_at INTEGER;
-- confirmados por la API o por el launcher de Epic → OWNED; resto de Steam → UNKNOWN hasta el próximo escaneo
```

Probada sobre una copia de tu `nova.db` actual: v7 → v8, 192 juegos y 41 sesiones intactos.

## Panel lateral de la Biblioteca

- Sustituye a la barra inferior (`.ctxbar`, eliminada junto con su `scroll-padding`): ya no queda hueco abajo.
- Contenido: portada grande (2:3, se reduce en pantallas bajas), nombre completo (hasta 4 líneas, letra menor si es largo), proveedor, estado (con barra de progreso si instala o actualiza), origen (tuyo / Steam Families con dueño abreviado / sin determinar), última partida, tamaño y Quick Resume.
- Acciones reales: principal (`Jugar` / `Instalar` / `Ver progreso` / `Reanudar` / `Ir al juego` / `Ver detalles`, la misma regla que la portada), `Detalles`, `Opciones`. En modo mando cada botón muestra su glifo (Y, A, X).
- **No toma el foco:** va después de la cuadrícula en el DOM, sin `autoFocus`; el foco inicial es la primera portada. Se entra con ← desde la primera columna, ratón o teclado. Antes de salir a la ficha, la selección vuelve a la portada, así que al volver se recuperan portada y desplazamiento.
- Fijo (`position: sticky`) mientras la cuadrícula se desplaza.
- Las categorías pasan a una fila de pivotes sobre la cuadrícula; los filtros y el estado de las cuentas, a la fila siguiente.

## Glifos del mando

Causa del desfase: glifos y etiquetas usaban la caja de línea de Geist (ascendente y descendente asimétricos), así que la letra quedaba bajo el centro del círculo y la etiqueta bajo el eje del glifo. En el Switcher, además, el glifo era `inline-flex` sin centrar (lo forzaba `.only-pad`).

Corrección en el origen, sin desplazamientos por pantalla:

- `.glyph` es una caja flexible centrada (`box-sizing: border-box`).
- El texto de glifos y etiquetas se recorta a la altura de las mayúsculas (`text-box: trim-both cap alphabetic`).
- `PadHint` es el único componente «glifo + acción». Lo usan el Switcher, Inicio y la Biblioteca.

Medido en Chromium: centro del glifo, centro de su letra y centro de la etiqueta coinciden (diferencia < 0,02 px).

Familias de mando:

- `xbox`: A/B/X/Y, la predeterminada (XInput no informa el fabricante).
- `playstation`: cruz, círculo, cuadrado y triángulo en SVG, más L1/R1/Create/Options. Se activa cuando la API Gamepad informa un mando de Sony (054c).
- `generic`: letras.

Solo cambia el dibujo; los bindings no se tocan.
