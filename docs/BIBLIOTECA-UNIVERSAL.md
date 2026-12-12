# Biblioteca universal: Steam + Epic Games

Fecha: 2026-12-05 · Esquema SQLite v7 · Estado: **implementado y probado en Linux con datos reales de tu PC; pendiente de pruebas en Windows** (lista al final).

## 1. Causa del problema de Steam

- El proveedor de Steam solo leía `appmanifest_*.acf`, es decir, los juegos **instalados**. No había ninguna fuente para la biblioteca de la cuenta, así que en tu PC salían 3–4 juegos de los cientos que tiene tu cuenta (la caché de arte de Steam tiene unas 460 apps).
- Además, `libraryfolders.vdf` registra Diablo IV en `B:\SteamLibrary`, pero allí no existe su manifiesto. NOVA lo seguía mostrando como «instalado» con un dato viejo.

## 2. Causa del problema de Epic Games

No había proveedor de Epic. Solo existían el tipo `EPIC` y un texto en Ajustes («todavía no tiene integración propia»). En tu PC hay 2 juegos instalados (Fortnite y Rocket League®) y 104 juegos de Windows en la biblioteca que guarda el Epic Games Launcher.

## 3. Archivos modificados

**Nuevos**
- `crates/nova-providers/src/epic.rs`
- `crates/nova-providers/tests/real_data.rs`
- `crates/nova-engine/src/library.rs`
- `crates/nova-engine/src/secrets.rs`
- `crates/nova-engine/src/library_tests.rs`
- `crates/nova-database/tests/real_db.rs`
- `apps/nova-ui/src/components/LibraryAccounts.tsx`
- este documento

**Modificados**
- Rust: `Cargo.toml` (añade `reqwest` con `native-tls`, que en Windows usa SChannel), `Cargo.lock`
- `crates/nova-core/src/library.rs`
- `crates/nova-database/src/{migrations.rs, library.rs}`
- `crates/nova-providers/{Cargo.toml, src/lib.rs, src/steam.rs}`
- `crates/nova-engine/{Cargo.toml, src/lib.rs, src/quick_resume.rs}`
- `crates/nova-ipc/src/protocol.rs`
- `apps/nova-agent/src/main.rs`
- UI: `lib/{types.ts, format.ts, sessions.ts}`, `state/{store.tsx, actions.ts}`, `views/{LibraryView, HomeView, GameDetailView, SettingsView}.tsx`, `components/game/GameCard.tsx`, `styles/{components.css, views.css}`
- `docs/PROVEEDORES.md`

## 4. Cambios en la arquitectura

Se reutiliza lo existente: proveedor → `ScanOutput` → `upsert` en SQLite → `GameView` → UI. No hay una implementación paralela.

- **Proveedores** (lectura local):
  - `SteamProvider` amplía los estados.
  - Nuevo `EpicProvider`, con la misma interfaz `GameProvider`.
  - `ScanOutput.library` lleva la biblioteca de la cuenta cuando sale de una fuente **local** (la caché de Epic).
- **Motor** (`nova-engine/src/library.rs`):
  - sincroniza la cuenta de Steam con la API oficial;
  - aplica la biblioteca local de Epic;
  - abre la instalación en el cliente oficial;
  - vigila cambios en los manifiestos cada 5 s;
  - descarga las portadas que faltan.
- **Secretos** (`secrets.rs`): Administrador de credenciales de Windows (`CredWriteW`/`CredReadW`), por FFI y sin crates nuevos. En otras plataformas no se guarda nada; no hay ningún modo de texto plano.
- **Protocolo**:
  - nuevas peticiones `library_accounts`, `library_sync`, `steam_connect`, `steam_disconnect`, `epic_library_enabled` y `game_install`;
  - nuevo evento `library_accounts_changed`.
- **Estados** (`InstallState`): `INSTALLED`, `NOT_INSTALLED`, `INSTALLING`, `UPDATING`, `UNAVAILABLE`, `UNKNOWN`, más el `PATH_MISSING` que ya existía. Diferencias importantes:

  | Estado | Significa |
  |---|---|
  | `NOT_INSTALLED` | es tuyo y no está en este PC |
  | `UNAVAILABLE` | ya no aparece en tu cuenta (tras una sincronización **correcta**) |
  | `UNKNOWN` | el launcher da datos contradictorios |

  Un juego que no es tuyo nunca entra. Un error de sincronización no cambia ningún estado.
- **Propiedad** (`owned_via`):
  - `LOCAL_INSTALL`: manifiesto local.
  - `ACCOUNT_API`: confirmado por la API de Steam.
  - `LAUNCHER_CACHE`: según el Epic Games Launcher de este PC.
- **Identificadores**: `UNIQUE(source, source_id)`, ya existente. Steam usa el appid y Epic el `AppName`. Dos juegos de proveedores distintos con el mismo nombre nunca se mezclan.

## 5. Migración SQLite

v7: solo `ALTER TABLE games ADD COLUMN` (`owned_via`, `progress`, `meta_json`, `synced_at`) y un índice. No se borra ni se reescribe nada.

Se probó sobre una **copia de tu `nova.db`** (v6, 5 juegos, 39 sesiones): migra a v7 con los 5 juegos (mismos id, nombre y estado) y las 39 sesiones intactas.

Los juegos solo se eliminan cuando **desconectas** una cuenta, y solo los no instalados que no hayas personalizado (sin favorito, ocultación, nombre o arte propio, ni sesiones).

## 6. Cómo se obtiene la biblioteca completa

**Steam**
- Instalados: registro → `libraryfolders.vdf` → `appmanifest_*.acf` en cada biblioteca, sea cual sea la unidad.
- Cuenta: API oficial `IPlayerService/GetOwnedGames/v1` (`include_appinfo=1`, `include_played_free_games=1`) con tu SteamID64 y tu clave Web API.
- El SteamID se propone desde `config/loginusers.vdf` (solo SteamID y nombre visible; sin credenciales).
- La consulta se cachea 6 h; «Actualizar biblioteca» fuerza una nueva.

**Epic**
- Instalados: `Data\Manifests\*.item` (la ruta sale de cada manifiesto, así que vale cualquier unidad). Se excluyen DLC y motores.
- Biblioteca: `Data\Catalog\catcache.bin` (JSON en base64), que el launcher guarda con la biblioteca de la cuenta con la que inició sesión. Se filtran juegos de Windows sin DLC, móviles, betas de prueba, motores ni software.

**Portadas**
- Primero la caché local de Steam.
- Si falta, la CDN oficial de Steam o la imagen del catálogo de Epic, guardada en `%LOCALAPPDATA%\NOVA\artwork\remote`.
- Solo HTTPS, solo hosts de Steam o Epic, máximo 8 MB y firma de imagen comprobada.

## 7. Limitaciones de autenticación y privacidad

**Steam**
- La API respeta la privacidad: si en tu perfil «Detalles de juegos» no es **Público**, responde vacío. NOVA lo muestra como «Biblioteca privada» y explica cómo cambiarlo; los instalados se siguen mostrando.
- La clave Web API se obtiene en `steamcommunity.com/dev/apikey`.
- NOVA no pide ni guarda contraseñas.
- La clave nunca vuelve a la interfaz (solo `••••ABCD`), no se guarda en SQLite y no aparece en el registro: los errores de red se registran sin URL.

**Epic**
- No existe una API pública oficial para listar la biblioteca de un usuario.
- Las integraciones de terceros que la consultan (Legendary, Heroic, Playnite) usan el cliente OAuth interno del Epic Games Launcher. No es un mecanismo autorizado para terceros, así que **no se usa**.
- NOVA lee la caché del launcher oficial, sin credenciales, y lo indica: «según el Epic Games Launcher de este PC (no confirmado con la cuenta de Epic)».
- Si cierras sesión en el launcher o borras su caché, NOVA lo informa («Cuenta desconectada») y **no borra** lo guardado.
- «Desconectar» deja de usar esa fuente.
- El launcher escribe algunos títulos con «?» en lugar de «®/™» (`Rocket League?`). NOVA quita esos «?» sueltos y conserva el resto. Los instalados usan el nombre del manifiesto, que sí trae «®».

## 8. Instalación desde NOVA

- **Steam**:
  - «Instalar» abre `steam://install/<appid>`: el diálogo oficial de Steam (unidad, descarga, verificación y dependencias las gestiona Steam);
  - si Steam no está instalado, lo dice;
  - NOVA no descarga ni toca archivos.
- **Epic**:
  - Epic no documenta una acción de instalación directa.
  - NOVA abre el Epic Games Launcher en ese juego con el URI oficial `com.epicgames.launcher://apps/<ns>%3A<item>%3A<app>?action=launch`; con el juego sin instalar, el launcher muestra su propio flujo.
  - Si el launcher no está registrado, lo dice.
- **Cómo pasa a «Instalando»**:
  - Al pulsar «Instalar», NOVA **no** dice que la instalación empezó: muestra «Esperando a Steam / Epic».
  - Pasa a «Instalando» cuando el vigilante detecta un manifiesto nuevo (Steam: `StateFlags` con descarga en curso; Epic: `bIsIncompleteInstall`), con porcentaje si Steam lo informa.
  - Al terminar pasa a «Instalado».
  - Si lo desinstalas en el launcher, vuelve a «No instalado» y sigue en tu biblioteca.

## 9. Pruebas ejecutadas (Linux, 2026-12-05)

| Tipo | Qué | Resultado |
|---|---|---|
| Unitarias (proveedores) | Steam: instalando, actualizando, pausado, progreso, pendiente, registrado sin manifiesto, cuentas locales, privacidad y formato de la API, URI de instalación. Epic: manifiestos, DLC, motores, base64, títulos, URI sin inyección, caché ausente o rota | OK |
| Unitarias (BD) | migración, nombres provisionales, `upsert`, `mark_absent` | OK |
| Integración (motor, archivos reales en disco + HTTP simulado) | conectar Steam (validación, clave fuera de SQLite y de las respuestas), sin duplicados, la propiedad no baja de nivel, no se juega a lo no instalado, portadas, caché de 6 h, red caída, perfil privado, clave rechazada, juego que desaparece → «no disponible», desconectar; Epic instalados + caché, instalando → instalado → desinstalado, desconectar y reconectar, caché borrada; vigilante de manifiestos con progreso; cliente ausente | OK |
| Datos reales de tu PC | Epic: 2 instalados + **104** de la biblioteca, sin duplicados. Steam: tus manifiestos y `libraryfolders.vdf` (Diablo IV → «desconocido»). Migración de tu `nova.db` | OK |
| Visual (navegador con agente real y tus datos de Epic) | Biblioteca con secciones, chips de cuenta, «Mi biblioteca», búsqueda en toda la biblioteca, ficha con «Instalar», Ajustes → Biblioteca y cuentas; navegación con flechas de «Instalados» a «Mi biblioteca»; sin errores de consola | OK |
| Total | `cargo test --workspace` | **188 OK, 0 fallos** |
| Estático | `cargo clippy` Linux y comprobación de Windows; `npm run build` | sin avisos |

**No probado (requiere Windows):**
- llamada real a la API de Steam con tu clave;
- `CredWriteW`/`CredReadW`;
- apertura real de `steam://install` y del Epic Games Launcher;
- descarga real de portadas;
- instalación completa y cambio de estado;
- mando físico.

## 10. Pruebas que necesitan tu intervención en Windows

1. **Clave Web API de Steam**: créala en `steamcommunity.com/dev/apikey` y comprueba que en tu perfil de Steam, Privacidad → «Detalles de juegos» está en **Público**.
2. Ajustes → **Biblioteca y cuentas** → Steam:
   - elige tu cuenta (sale del Steam de tu PC), pega la clave y pulsa «Conectar Steam»;
   - debe decir «Sincronizada · N juegos»;
   - en el Administrador de credenciales de Windows aparecerá `NOVA HUB/steam-web-api-key`.
3. **Biblioteca**:
   - «Instalados» = Geometry Dash, Sifu, Spider-Man, Fortnite y Rocket League (Diablo IV como «Estado desconocido» hasta que Steam rehaga su manifiesto);
   - «Mi biblioteca» = tu cuenta de Steam + 104 de Epic;
   - ningún juego repetido.
4. **Instalación en Steam**: en un juego pequeño no instalado pulsa «Instalar». Debe abrirse el diálogo de Steam y la tarjeta decir «Esperando a Steam»; al empezar la descarga, «Instalando · N %»; al terminar, «Instalado» y «Jugar».
5. **Instalación en Epic**: igual con un juego pequeño. Anota si el launcher abre directamente el diálogo de instalación o solo la página del juego; es la parte que Epic no documenta.
6. **Desinstalación**: desinstala uno desde Steam o Epic y comprueba que vuelve a «No instalado» en unos segundos.
7. **Desconexión**: «Desconectar» en Steam borra la credencial; los juegos instalados siguen.
8. **Regresión**:
   - Quick Resume con Geometry Dash y Sifu;
   - Ctrl+G;
   - jugar a un instalado;
   - navegación con mando por filtros, tarjetas y ficha;
   - cerrar y abrir NOVA.

## 11. Compilar e instalar

```powershell
cd C:\Users\undox\Desktop\nova-hub
npm install                     # solo si cambió package.json (no cambió)
# Cierra NOVA (bandeja → Salir) antes de instalar: no se instala sobre una copia en uso.
npm run tauri:build
```

La primera compilación descarga crates nuevos (`reqwest`, `native-tls`, `schannel`…). Después, instala el `.msi`/`.exe` que deja `target\release\bundle`.
