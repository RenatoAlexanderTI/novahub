# NOVA HUB

Centro de videojuegos universal para Windows, con biblioteca unificada y **NOVA Quick Resume**.

> **Estado:** NOVA HUB 2.0 (en validación). Biblioteca (Steam, Epic y juegos personalizados), NOVA
> Agent independiente, Switcher con atajo global y mando, y Quick Resume real:
>
> | Nivel | Qué hace | Sobrevive a |
> |---|---|---|
> | QR1 | Suspende el juego en memoria (todo o nada, con rollback) | cambiar de juego; suspensión e hibernación de Windows (comprobado al volver; validación en Windows real pendiente) |
> | QRE | Estados guardados verificados de emuladores (RetroArch; PCSX2 por PINE, validación en Windows real pendiente) | también apagar y reiniciar |
> | QR0 | Solo seguimiento (anticheat, incompatibilidad o preferencia) | — |
>
> Ningún juego nativo sobrevive a apagar o reiniciar Windows (tampoco con Inicio rápido): Windows
> no permite restaurar un proceso en otro arranque. Detalle, investigación y qué está validado en
> Windows real: [docs/NOVA-2-IMPLEMENTATION-PLAN.md](docs/NOVA-2-IMPLEMENTATION-PLAN.md).
> Puesta en marcha: [docs/SETUP.md](docs/SETUP.md).

## Los dos conceptos centrales

| | **Biblioteca** | **Quick Resume** |
|---|---|---|
| Qué es | Todos tus juegos, sin importar dónde los compraste | Las sesiones que puedes recuperar |
| Pregunta que responde | ¿Qué puedo jugar? | ¿Dónde puedo volver? |
| Unidad | `Game` | `Session` |
| Acción principal | **Jugar** | **Continuar** |
| Vive mientras… | el juego esté en tu biblioteca | la sesión sea recuperable |

Un juego instalado **no** es una sesión guardada. Ver [ADR-0001](docs/adr/0001-biblioteca-vs-quick-resume.md).

## Estructura

```
crates/   nova-core · nova-ipc · nova-database · nova-detection · nova-providers
          nova-launcher · nova-memory · nova-restore · nova-storage · nova-engine
          nova-gpulab (lógica del laboratorio de VRAM, experimental)
apps/     nova-agent (proceso residente) · nova-ui (Tauri 2 + React) · nova-devbridge (solo desarrollo)
          nova-qr-lab (laboratorio con procesos reales, no se distribuye)
docs/     arquitectura, investigación, ADR, diseño, puesta en marcha
scripts/  check-env · verify-agent · verify-qr · verify-power (PowerShell) · e2e-browser · dev-browser
```

## Documentación

1. [NOVA-2-IMPLEMENTATION-PLAN.md](docs/NOVA-2-IMPLEMENTATION-PLAN.md) — NOVA 2.0: investigación (Xbox, energía de Windows, GPU), alternativas clasificadas, arquitectura, pruebas y limitaciones.
1. [ARQUITECTURA.md](docs/ARQUITECTURA.md) — arquitectura, crates, modelo de datos, procesos, decisiones y plan de fases.
2. [QUICK-RESUME.md](docs/QUICK-RESUME.md) — investigación técnica: qué se puede guardar, liberar y restaurar realmente en Windows 11.
3. [PROVEEDORES.md](docs/PROVEEDORES.md) — detección y lanzamiento por plataforma (Steam, Epic, Xbox, GOG…).
4. [DESIGN.md](docs/DESIGN.md) — sistema visual de NOVA.
5. [SETUP.md](docs/SETUP.md) — requisitos, ejecución y pruebas.
1. QR-X: [arquitectura](docs/QR-X-ENGINE-ARCHITECTURE.md) · [implementación](docs/QR-X-ENGINE-IMPLEMENTATION.md) ·
   [validación S4](docs/QR-X-S4-VALIDATION.md) · [compatibilidad](docs/QR-X-COMPATIBILITY-MATRIX.md) · [interfaz](docs/QR-X-UI-ARCHITECTURE.md).
1. Laboratorio de VRAM (experimental, desactivado): [arquitectura](docs/QRX_GPU_PRESSURE_ARCHITECTURE.md) ·
   [implementación](docs/QRX_GPU_PRESSURE_IMPLEMENTATION.md) · [seguridad](docs/QRX_GPU_PRESSURE_SAFETY.md) ·
   [mediciones](docs/QRX_GPU_PRESSURE_BENCHMARKS.md) · [limitaciones](docs/QRX_GPU_PRESSURE_LIMITATIONS.md).
6. ADR: [0001 Biblioteca vs Quick Resume](docs/adr/0001-biblioteca-vs-quick-resume.md) ·
   [0002 Alcance QR](docs/adr/0002-alcance-quick-resume.md) · [0003 NOVA Agent](docs/adr/0003-nova-agent.md) ·
   [0004 ProcessController](docs/adr/0004-process-controller.md) · [0005 Portadas](docs/adr/0005-portadas.md) ·
   [0006 Atajo](docs/adr/0006-atajo-switcher.md) · [0007 Motor de sesiones](docs/adr/0007-motor-sesiones-y-switcher.md) ·
   [0008 Continuidad QR-S](docs/adr/0008-continuidad-energia-qr-s.md) · [0009 Límite automático y perfiles](docs/adr/0009-limite-automatico-y-perfiles.md)
