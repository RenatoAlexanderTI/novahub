# Diagnóstico: NOVA Agent no arrancaba en Windows (2026-12-02)

## Síntomas informados

- Puerto 5174 sin escuchar; `Get-NetTCPConnection -LocalPort 5174` vacío.
- `Get-Process` sin procesos `nova*`.
- Ningún `*nova-agent*.exe` dentro de `nova-hub`.
- Vite en `localhost:1420` funciona, pero `/rpc` devuelve **502**.

## Evidencia (archivos reales del PC)

| Archivo | Hallazgo |
|---|---|
| `target\debug\` | Solo `nova-hub.exe` (+ `nova_ui_lib.*`). **No existen** `nova-agent.exe` ni `nova-devbridge.exe` |
| `target\debug\nova-hub.d` | Crates compilados: `nova-core`, `nova-ipc`, `nova-detection`, `nova-providers` y la app Tauri. Ni `nova-agent` ni `nova-engine`, `nova-database`, `nova-memory` |
| `target\.rustc_info.json` | rustc 1.100.1, host `x86_64-pc-windows-msvc`: la toolchain funciona |
| `Cargo.toml`, `tauri.conf.json`, `lib.rs`, `vite.config.ts`, `package.json` | Idénticos a lo entregado en la Fase 2 |

## Respuestas

1. **¿Existe el binario `nova-agent`?** Sí, como paquete: `apps/nova-agent` (`Cargo.toml` + `src/main.rs`).
   Pero **nunca se había compilado** en el PC.
2. **¿Es miembro del workspace?** Sí (`members` incluye `apps/nova-agent`).
3. **¿Tauri lo compila e inicia?** Lo iniciaba, pero **no lo compilaba**. `tauri dev` solo compila el
   paquete de la app (`nova-hub`) y `beforeDevCommand` era solo `npm run dev`. La compilación del
   agente dependía de un paso manual (`cargo build -p nova-agent`) escrito en `SETUP.md`.
   **Ese era el defecto de integración.**
4. **¿Mecanismo?** Propio: `std::process::Command` desde la capa Tauri, buscando `nova-agent.exe`
   junto a `nova-hub.exe`. No había `externalBin` ni sidecar, así que el instalador tampoco lo habría
   incluido.
5. **¿Nombre y ruta?** Correctos (`nova-agent.exe` en `target\debug\`), pero el archivo no existía.
   El error de arranque (“no se pudo iniciar …nova-agent.exe”) llegaba a la UI solo como un banner
   genérico: **se perdía la causa**.
6. **¿Se compila el agente?** No. Solo se compiló `nova-hub` (ver `nova-hub.d`).
7. **¿RPC en 5174?** **El agente no escucha en 5174 por diseño.** Escucha en el named pipe
   `\\.\pipe\nova-agent-v1` (ADR-0003). El puerto 5174 pertenece a `nova-devbridge`, un puente HTTP
   **solo de desarrollo** que tampoco se había compilado ni iniciado.
8. **¿Por qué la UI espera 5174?** Solo cuando se abre en un **navegador**: sin `__TAURI_INTERNALS__`
   la UI usa `/rpc`, `/events` y `/art`, que Vite reenvía a `127.0.0.1:5174`. Dentro de la ventana
   Tauri la UI usa `invoke("nova_request")` y no toca ningún puerto. El 502 es Vite sin puente.

## Por qué el agente no escucha en un puerto TCP

Un servidor HTTP en `127.0.0.1` del agente aceptaría peticiones de **cualquier** proceso local y de
páginas web que apunten a localhost (CSRF, DNS rebinding). Ese canal puede lanzar juegos y, en la
Fase 5, congelar procesos. El named pipe queda dentro del espacio del usuario y no es alcanzable
desde un navegador. Por eso el HTTP existe solo en `nova-devbridge`, que no se distribuye.

## Corrección

| Cambio | Efecto |
|---|---|
| `scripts/prepare-agent.mjs` + `npm run agent:dev` | Compila `nova-agent`. Antes, si hay un agente corriendo, le pide cierre ordenado (Windows no deja reemplazar un .exe en uso) |
| `beforeDevCommand: npm run agent:dev && npm run dev` | `npx tauri dev` ahora compila el agente antes de la UI |
| `tauri.bundle.conf.json` (`bundle.externalBin`) + `npm run tauri:build` | El instalador incluye `nova-agent.exe` junto a `nova-hub.exe` (sidecar de Tauri) |
| `nova_ipc::agent_process::AgentSupervisor` | Un solo código de arranque para la UI y el puente: proceso independiente (`DETACHED_PROCESS`), sin duplicados, informa la ruta buscada y el código de salida si el agente muere |
| Petición `agent_shutdown` | Cierre ordenado (rechazado si hay sesiones de Quick Resume vivas) |
| `npm run dev:browser` | Modo navegador en un comando: compila, inicia el puente en 5174 (que inicia el agente), comprueba `/health` y arranca Vite |
| `nova-devbridge`: `/health`, errores 503 con causa | El puente inicia el agente si falta y devuelve el error real |
| UI: banner con la causa exacta + «Reintentar» | Ya no se ocultan errores: p. ej. “nova-devbridge no responde en 127.0.0.1:5174 (HTTP 502)…” o “No existe …\nova-agent.exe…” |
| Reintentos con espera creciente (1 → 15 s) | La UI no lanza agentes en bucle si algo falla |
| `scripts/verify-agent.ps1` | Prueba en Windows: compilación, proceso, pipe, 5174, `/rpc`, `/events`, independencia y cierre |

## Consecuencias

- `npx tauri dev` tarda más la primera vez (compila también el agente).
- Iniciar `tauri dev` o `dev:browser` **cierra el agente en ejecución** para poder recompilarlo.
  Hoy no hay sesiones que perder; desde la Fase 5 el agente rechazará ese cierre si hay sesiones vivas.
- Al cerrar la UI o el puente, el agente sigue vivo y termina solo a los 30 s sin clientes (Fase 2).

## Verificación en Windows (2026-12-02 19:27, `scripts/verify-agent.ps1`)

Resultado: **13 de 13 pruebas correctas** en el PC (rustc 1.100.1 MSVC, Node 24).

| Prueba | Resultado |
|---|---|
| Compilación de `nova-agent` y `nova-devbridge` | OK |
| `nova-agent.exe` y `nova-devbridge.exe` en `target\debug` | OK |
| Puente responde `/health`; puerto 5174 en escucha (dueño: `nova-devbridge`) | OK |
| `nova-agent` en ejecución como proceso propio, iniciado por el puente | OK |
| Named pipe `\\.\pipe\nova-agent-v1` | OK |
| `/rpc` `agent_info`, `providers_status`, `library_list` | OK — Steam real en `C:\Program Files (x86)\Steam`, 4 juegos |
| `/events` durante un escaneo | OK — `scan_started`, `scan_finished` |
| El agente sigue vivo al cerrar el puente | OK |
| Cierre ordenado (`agent_shutdown`) | OK |

Los dos primeros intentos fallaron solo en `/events` por un error del propio script de prueba
(PowerShell 5.1 no carga `System.Net.Http` por defecto); no era un fallo del agente.
