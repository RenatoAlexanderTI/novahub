# Proveedores de juegos — detección y lanzamiento

Principios:

- Solo se leen **archivos locales de metadatos, registro de Windows y protocolos de lanzamiento
  oficiales**. Nada de scraping, nada de APIs inventadas.
- **Nunca** se leen contraseñas, tokens, cookies ni archivos de sesión de los launchers.
- Cada proveedor es independiente: si su launcher no está instalado o su formato cambia, ese
  proveedor queda en estado *No detectado* o *Error* y el resto sigue funcionando.

## Contrato común

```rust
pub trait GameProvider: Send + Sync {
    fn id(&self) -> SourceKind;                       // Steam, Epic, Xbox, …, Custom
    fn presence(&self) -> ProviderPresence;           // Instalado / No instalado + ruta del launcher
    fn scan(&self) -> Result<Vec<DetectedGame>, ProviderError>;
    fn launch_spec(&self, game: &GameRef) -> Result<LaunchSpec, ProviderError>;
    fn requires_launcher(&self, game: &GameRef) -> LauncherRequirement; // Sí / No / Desconocido
    fn local_artwork(&self, game: &GameRef) -> Option<ArtworkSet>;
}
```

- `LaunchSpec` es un enum: `Uri { scheme, uri }`, `Executable { path, args: Vec<String>, cwd }`,
  `Shell { aumid }` (apps empaquetadas). Los argumentos **siempre** son un vector, nunca una cadena
  concatenada que pase por una shell.
- Cada `scan()` corre en su propia tarea de Tokio con *timeout* y captura de errores. Un proveedor
  que falla no detiene el escaneo.
- `DetectedGame` incluye `source`, `source_id`, `name`, `install_path`, `executable` (si se conoce)
  y `confidence` (cómo se obtuvo el dato).

## Tabla de proveedores

Nivel de confianza: **A** = formato documentado o ampliamente verificado · **B** = formato conocido
por la comunidad, a validar con una instalación real en Fase 3 · **C** = requiere investigación en
Fase 3.

| Proveedor | Detección | Identificador | Lanzamiento | Conf. |
|---|---|---|---|---|
| **Steam** (implementado) | Ruta en registro (`HKCU\Software\Valve\Steam\SteamPath`) → `steamapps/libraryfolders.vdf` → `appmanifest_<appid>.acf` en cada biblioteca (estado por `StateFlags`, progreso `BytesDownloaded/BytesToDownload`). **Biblioteca de la cuenta**: API oficial `IPlayerService/GetOwnedGames` (SteamID + clave Web API en el Administrador de credenciales) | App ID | `steam://rungameid/<appid>` · instalar: `steam://install/<appid>` | A |
| **Epic Games** (implementado) | JSON `*.item` en `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests` (campos `DisplayName`, `InstallLocation`, `LaunchExecutable`, `AppName`, `CatalogNamespace`, `CatalogItemId`, `bIsIncompleteInstall`). **Biblioteca**: caché local del launcher `Data\Catalog\catcache.bin` (JSON en base64; sin credenciales; no es confirmación de la cuenta) | AppName | URI `com.epicgames.launcher://apps/<ns>:<item>:<app>?action=launch&silent=true` | A (detección) / B (URI) |
| **Xbox / Microsoft Store** | API de paquetes de Windows (`Windows.Management.Deployment.PackageManager`) para el usuario actual + juegos con *flat file install* en carpetas marcadas por `.GamingRoot`; `MicrosoftGame.config` en la carpeta del juego | Package Family Name | `shell:AppsFolder\<PFN>!<AppId>` (pasa por el bootstrapper de Gaming Services) | B |
| **GOG Galaxy** | Registro `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\<id>` + `goggame-<id>.info` en la carpeta del juego | GOG product ID | Ejecutable directo (no requiere Galaxy) o `GalaxyClient.exe /command=runGame /gameId=<id>` | B |
| **Battle.net** | `%ProgramData%\Battle.net\Agent\product.db` (protobuf) + claves de desinstalación | Product code | `Battle.net.exe --exec="launch <code>"` | C |
| **Ubisoft Connect** | Registro `HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs\<id>` (`InstallDir`) | Ubisoft game ID | `uplay://launch/<id>/0` | B |
| **EA App** | Claves de desinstalación + metadatos de instalación de EA Desktop | Content ID | Protocolo de EA App | C |
| **Riot Client** | `%ProgramData%\Riot Games\RiotClientInstalls.json` + metadatos por producto | Product + patchline | `RiotClientServices.exe --launch-product=<p> --launch-patchline=live` | B |
| **Rockstar Games Launcher** | Registro `HKLM\SOFTWARE\WOW6432Node\Rockstar Games\<título>` (`InstallFolder`) | Título | Launcher de Rockstar | C |
| **Amazon Games** | Base SQLite local en `%LOCALAPPDATA%\Amazon Games\Data\Games\Sql\` (solo lectura) | Product ID | `amazon-games://play/<id>` | C |
| **itch.io** | Base local de la app itch (`butler.db`, solo lectura) | Game/Cave ID | Ejecutable directo | C |
| **Custom** | Flujo manual del usuario | UUID propio | Ejecutable, LNK, URI permitida, BAT/CMD con confirmación | A |
| **Respaldo genérico** | Claves `Uninstall` del registro (solo como sugerencia para el usuario, nunca como juego confirmado) | — | — | A |

Notas:

- Bases de datos de otros launchers (Amazon, itch) se abren **en solo lectura** y copiándolas a un
  temporal para no bloquear el archivo del launcher.
- "Requiere launcher abierto": Steam, Epic, Ubisoft, EA, Battle.net, Riot y Rockstar normalmente sí;
  GOG generalmente no. Se guarda por juego y se puede corregir manualmente.
- **Juegos Xbox con protección**: los paquetes antiguos (UWP) tienen la carpeta protegida; los
  de *flat file install* (GDK) permiten leer la carpeta. El lanzamiento siempre va por el AUMID.

## Portadas y metadatos

| Opción | Pros | Contras |
|---|---|---|
| Solo local (caché de Steam `appcache/librarycache`, iconos del ejecutable, imagen del usuario) | Sin red, sin cuentas | Epic/Xbox/GOG quedan con arte pobre |
| Servicio opcional con clave del usuario (p. ej. SteamGridDB API) | Arte de calidad para todo | Requiere red y una API key que el usuario configura |

Recomendación: **local por defecto + servicio opcional desactivado** hasta que el usuario lo
active. Decisión pendiente D4 en [ARQUITECTURA.md](ARQUITECTURA.md).

## Juegos personalizados — validación

| Tipo | Validación |
|---|---|
| `.exe` | Existe, es PE válido, se muestra firmante si está firmado |
| `.lnk` | Se resuelve el destino y se valida como el tipo de destino |
| `.bat` / `.cmd` | Confirmación explícita mostrando el contenido; se lanza con `cmd.exe /c` y argumentos escapados |
| URI | Lista permitida de esquemas conocidos (`steam`, `com.epicgames.launcher`, `uplay`, `amazon-games`…); otros esquemas requieren confirmación |
| Emuladores | Plantilla: ejecutable del emulador + ROM + argumentos; habilita QR-E si el emulador tiene save states compatibles |
| Argumentos | Lista de argumentos; prohibidos `&`, `|`, `>`, `<` fuera de comillas en el modo texto |
| Directorio de trabajo | Por defecto, la carpeta del ejecutable |


Ver también [BIBLIOTECA-UNIVERSAL.md](BIBLIOTECA-UNIVERSAL.md) (biblioteca completa de Steam y Epic, instalación desde NOVA).
