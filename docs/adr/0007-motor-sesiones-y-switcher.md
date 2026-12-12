# ADR-0007 — Motor de sesiones, QR-E verificable y Switcher

Estado: aceptada (Fase 3, 2026-12-02).

## Contexto

La Fase 3 pide un Switcher real: cambiar de juego suspendiendo el anterior y volver sin
reiniciarlo, con estados visibles y sin simular restauraciones.

## Decisiones

1. **El motor de sesiones vive en `nova-engine`**, dentro de NOVA Agent. Las operaciones que tocan
   procesos se serializan con un único cerrojo. Cada transición se guarda en `session_events`.
2. **Tres niveles**: QR1 (memoria), QRE (save state), QR0 (se sigue, nunca se suspende). Un
   bloqueo estable del preflight (anticheat, elevado, acceso denegado, árbol enorme) o una
   suspensión incompleta convierte la sesión en QR0 y se recuerda por juego.
3. **Identificación del juego**: proceso raíz propio + carpeta de instalación, solo si la carpeta
   es específica del juego. Nunca por nombre de ejecutable.
4. **QR-E RetroArch**: `--appendconfig` con `nova.cfg` por sesión (sin escribir la configuración
   del usuario), carga con `LOAD_STATE` y confirmación en el registro de RetroArch. Sin
   confirmación no hay «restaurado».
5. **Atajo global con `RegisterHotKey`** en el agente (no hooks de teclado). El agente cede el
   primer plano a la interfaz y la abre si no está abierta.
6. **Ventana del Switcher separada** (transparente, siempre encima) en el mismo proceso de la
   interfaz; la ventana principal se oculta al cerrar y NOVA queda en la bandeja.
7. **VRAM por PDH** solo como dato informativo; si no hay contador, «no disponible».

## Consecuencias

- El agente no se cierra mientras haya sesiones vivas.
- Durante una sesión QR-E, los cambios de ajustes de RetroArch no se guardan.
- Juegos sin proceso identificable se abren sin Quick Resume.
