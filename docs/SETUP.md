# Puesta en marcha (Windows 11)

## 1. Requisitos

Estado detectado en tu PC (2026-12-02, a partir de `target\\.rustc_info.json` y de la compilación existente):

| Herramienta | Estado | Cómo instalar |
|---|---|---|
| Node.js + npm | ✅ instalado | — |
| WebView2 | ✅ instalado | — |
| Rust + Cargo | ✅ instalado (rustc 1.100.1, MSVC) | `winget install --id Rustlang.Rustup -e` |
| MSVC Build Tools | ✅ (la app ya compiló) | [Build Tools for Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/) → marca **Desarrollo para el escritorio con C++** |

Después de instalar, comprueba todo:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check-env.ps1
```

Si `rustup` no eligió MSVC: `rustup default stable-msvc`.

## 2. Ejecutar en desarrollo

### App (Tauri)

```powershell
cd apps\nova-ui
npm install
npm run tauri:dev        # compila nova-agent, arranca Vite y abre la ventana
```

La ventana inicia `nova-agent.exe` (junto a `nova-hub.exe`) como proceso independiente y habla con
él por el named pipe `\\.\pipe\nova-agent-v1`. **No usa ningún puerto.**

### Navegador (solo desarrollo)

```powershell
cd apps\nova-ui
npm run dev:browser      # compila agente + puente, inicia nova-devbridge en 127.0.0.1:5174 y Vite
```

Abre http://localhost:1420. Vite reenvía `/rpc`, `/events` y `/art` al puente, y el puente al agente.
Si abres `localhost:1420` con `npm run dev` a secas, la UI mostrará que el puente no responde (HTTP 502).

### Verificar el agente en Windows

```powershell
powershell -ExecutionPolicy Bypass -File scripts\verify-agent.ps1
```

Informe en `scripts\verify-agent.log`. Diagnóstico completo del problema de arranque:
[DIAGNOSTICO-AGENTE.md](DIAGNOSTICO-AGENTE.md).

### Instalador

```powershell
npm run tauri:build      # incluye nova-agent.exe como sidecar (tauri.bundle.conf.json)
```

## 3. Pruebas

```powershell
cargo test --workspace
cd apps\nova-ui; npm run build
```

## 4. Variables útiles

| Variable | Uso |
|---|---|
| `NOVA_DATA_DIR` | Carpeta de datos alternativa (por defecto `%LOCALAPPDATA%\NOVA`) |
| `NOVA_STEAM_PATH` | Forzar la raíz de Steam |
| `NOVA_AGENT_IDLE_SECS` | Segundos sin clientes antes de que el agente termine (Fase 2) |
| `NOVA_LOG` | Nivel de log (`info`, `debug`) — logs en `%LOCALAPPDATA%\NOVA\logs` |
| `NOVA_AGENT_PATH` | Ruta explícita de `nova-agent.exe` |
| `NOVA_DEVBRIDGE_ADDR` | Dirección del puente (por defecto `127.0.0.1:5174`; solo loopback) |

`nova-agent --stay` desactiva el cierre por inactividad.
