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
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
cd apps\nova-ui; npm run build
```

Las mismas comprobaciones corren en la CI (`.github/workflows/ci.yml`), más el clippy del código de
Windows desde Linux (`--cfg nova_check_windows` y destino `x86_64-pc-windows-gnu`) y la prueba real
de RetroArch.

### PCSX2 con Quick Resume (QR-E por PINE)

1. En PCSX2: Ajustes → Avanzado → PINE → activar (ranura 28011 por defecto) y reiniciar PCSX2.
   Queda como `EnablePINE = true` en `[EmuCore]` de `inis\PCSX2.ini`.
2. Añade el juego a NOVA como acceso propio: ejecutable `pcsx2-qt.exe` y como argumento la imagen
   del disco (`.iso`, `.chd`…). NOVA lo reconoce y lo marca como «Guardada en disco».
3. Opcional: desactiva «Confirmar apagado» en PCSX2 (Ajustes → Interfaz) para que se cierre solo
   después de guardar; si no, PCSX2 pregunta y NOVA espera a que confirmes.

NOVA guarda en la ranura 99 (no aparece en los menús de PCSX2; tus ranuras 1-10 no se tocan), copia
el estado a su carpeta de sesión y retira el original. Al reanudar abre PCSX2 con `-statefile`. La
BIOS de PS2 es tuya: NOVA no la incluye. Prueba guiada con el emulador real:

```powershell
cargo build -p nova-qr-lab
target\debug\nova-qr-lab.exe qre-pcsx2 "C:\Program Files\PCSX2\pcsx2-qt.exe" "D:\PS2\juego.iso"
```

### Activación controlada (juegos en pantalla completa exclusiva)

Si un juego se queda en negro, se cuelga o pierde la imagen cuando aparece el Switcher encima,
activa «Activación controlada» en su ficha (Biblioteca → juego → Quick Resume). Prueba con ventanas
reales en Windows:

```powershell
cargo build -p nova-qr-lab
target\debug\nova-qr-lab.exe overlay
```

### Quick Resume con procesos reales

```powershell
powershell -ExecutionPolicy Bypass -File scripts\verify-qr.ps1
```

### Continuidad ante suspensión, hibernación y apagado (QR-S)

En dos fases, con un cambio de energía real entre medias (usa `nova-testgame`, nunca un juego):

```powershell
cargo build -p nova-qr-lab
powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase prepare -Scenario hibernate
# hibernar (o -Trigger para que lo haga el script, con confirmación) y volver a iniciar sesión
powershell -ExecutionPolicy Bypass -File scripts\verify-power.ps1 -Phase verify -Scenario hibernate
```

Escenarios: `sleep`, `hibernate` (se espera «conservado»), `shutdown` (Inicio rápido), `full`,
`restart` (se espera «perdido»). Informe en `scripts\verify-power.log`.

Botón «Hibernar» de NOVA (Quick Resume, Switcher o Ajustes → Energía y continuidad): solo aparece si
Windows permite hibernar. Si está desactivada, actívala una vez en una consola de administrador con
`powercfg /hibernate on`. Para probarlo, suspende `nova-testgame` desde NOVA, pulsa «Hibernar»,
confirma, enciende el equipo y comprueba en Ajustes que el diario muestra «Hibernación pedida desde
NOVA» y la sesión como conservada.

### Interfaz de extremo a extremo (modo navegador, agente real)

```powershell
cd apps\nova-ui; npm run dev:browser      # en otra terminal
$env:NODE_PATH = (npm root -g); node scripts\e2e-browser.mjs   # Playwright global: npm i -g playwright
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

`nova-agent --stay` desactiva el cierre por inactividad. `nova-hub --tray` arranca la interfaz solo
en la bandeja (lo usa «Iniciar con Windows → Bandeja»).
