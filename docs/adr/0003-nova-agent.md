# ADR-0003 — NOVA Agent como proceso independiente (D2)

- **Estado:** Aceptada
- **Fecha:** 2026-12-02

## Decisión

`nova-agent` es un proceso separado de la interfaz Tauri y es el dueño de:
biblioteca y base de datos, proveedores, lanzamiento, métricas, sesiones (Fase 5), atajos globales
y Switcher (Fase 4).

- La UI (`nova-ui`, Tauri 2) es un cliente: habla con el agente por IPC local y no contiene lógica
  de procesos.
- Transporte: socket local (*named pipe* en Windows, socket Unix en desarrollo Linux) con mensajes
  JSON por línea, versionados (`nova-ipc`).
- **Sin privilegios de administrador.** El agente corre como el usuario. Si una operación futura
  necesitara elevación, se documenta y se pide explícitamente; nunca se eleva en silencio.
- **Instancia única:** si el nombre del socket ya está en uso, el nuevo agente termina.
- La UI arranca el agente si no está corriendo (`nova-agent.exe` junto al ejecutable de la UI),
  con `nova_ipc::agent_process::AgentSupervisor`.

## Compilación y distribución (corrección del 2026-12-02)

- **Desarrollo:** `beforeDevCommand` ejecuta `npm run agent:dev` (`scripts/prepare-agent.mjs`), que
  compila `nova-agent` en el mismo `target` que la UI. Antes de esta corrección el agente no se
  compilaba con `tauri dev` (ver `docs/DIAGNOSTICO-AGENTE.md`).
- **Instalador:** `npm run tauri:build` usa `tauri.bundle.conf.json` con `bundle.externalBin`, de modo
  que Tauri copia `nova-agent.exe` junto a `nova-hub.exe`.
- **Puertos:** el agente **no** abre puertos TCP. `127.0.0.1:5174` es de `nova-devbridge`, solo para
  usar la UI en un navegador durante el desarrollo.

## Ciclo de vida por fases

| Fase | Comportamiento al cerrar la ventana principal |
|---|---|
| 2 (actual) | El agente sigue vivo mientras haya clientes; sin clientes y sin trabajo pendiente termina a los 30 s. Todavía no hay sesiones, atajos ni Switcher que mantener. |
| 4 | El agente permanece residente (icono en bandeja) para el Switcher y los atajos. Ajuste "Al cerrar NOVA": seguir en segundo plano / cerrar todo. |
| 5 | Nunca termina mientras exista una sesión QR-1 suspendida. |

## Seguridad del IPC

- El pipe se crea en el espacio del usuario; la DACL por defecto de Windows concede control total
  al creador, SYSTEM y administradores, y solo lectura a otros. En Fase 4 se fijará una DACL
  explícita (solo el usuario actual).
- Todas las peticiones se validan en el agente; la UI nunca envía comandos de shell.
