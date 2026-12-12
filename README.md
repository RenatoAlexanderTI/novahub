# NOVA HUB

Centro de videojuegos universal para Windows, con biblioteca unificada y **NOVA Quick Resume**.

> **Estado:** Fase 2 — NOVA Hub. Biblioteca funcional con Steam y juegos personalizados,
> NOVA Agent independiente, identidad visual. Quick Resume todavía **no** está implementado
> (Fase 5). Puesta en marcha: [docs/SETUP.md](docs/SETUP.md).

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
apps/     nova-agent (proceso residente) · nova-ui (Tauri 2 + React) · nova-devbridge (solo desarrollo)
docs/     arquitectura, investigación, ADR, diseño, puesta en marcha
scripts/  check-env.ps1
```

## Documentación

1. [ARQUITECTURA.md](docs/ARQUITECTURA.md) — arquitectura, crates, modelo de datos, procesos, decisiones pendientes y plan de fases.
2. [QUICK-RESUME.md](docs/QUICK-RESUME.md) — investigación técnica: qué se puede guardar, liberar y restaurar realmente en Windows 11.
3. [PROVEEDORES.md](docs/PROVEEDORES.md) — detección y lanzamiento por plataforma (Steam, Epic, Xbox, GOG…).
4. [DESIGN.md](docs/DESIGN.md) — sistema visual de NOVA.
5. [SETUP.md](docs/SETUP.md) — requisitos, ejecución y pruebas.
6. ADR: [0001 Biblioteca vs Quick Resume](docs/adr/0001-biblioteca-vs-quick-resume.md) ·
   [0002 Alcance QR](docs/adr/0002-alcance-quick-resume.md) · [0003 NOVA Agent](docs/adr/0003-nova-agent.md) ·
   [0004 ProcessController](docs/adr/0004-process-controller.md) · [0005 Portadas](docs/adr/0005-portadas.md) ·
   [0006 Atajo](docs/adr/0006-atajo-switcher.md)
