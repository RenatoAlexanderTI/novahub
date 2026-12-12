# ADR-0006 — Atajo del Switcher: CTRL + ALT + SPACE (D5)

- **Estado:** Aceptada
- **Fecha:** 2026-12-02

## Decisión

- Atajo predeterminado: **CTRL + ALT + SPACE**, configurable en Ajustes.
- Se registra con `RegisterHotKey` desde el agente.

## Detección de conflictos

- Si `RegisterHotKey` falla, el atajo ya pertenece a otra aplicación: NOVA lo informa en Ajustes y
  no reintenta en silencio.
- Comprobación adicional de combinaciones conocidas: `ALT+SPACE` (menú de ventana de Windows,
  PowerToys Run), `WIN+G` / botón Xbox (Game Bar), `ALT+Z` (overlay de NVIDIA),
  `SHIFT+TAB` (overlay de Steam), `CTRL+SHIFT+M` (Discord). Se avisa antes de guardar un atajo que
  coincida.
- El usuario puede probar el atajo desde Ajustes antes de confirmarlo.

## Estado

Implementación en Fase 4 (Switcher).
