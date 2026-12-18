# ADR-0008 — Continuidad ante suspensión, hibernación y apagado de Windows (QR-S)

- **Estado:** Aceptada
- **Fecha:** 2026-12-18

## Contexto

Las sesiones QR1 (juegos suspendidos en memoria) siguen existiendo tras una suspensión (S3,
Modern Standby) o una hibernación (S4) de Windows, pero se pierden al apagar —también con Inicio
rápido, que cierra la sesión del usuario— y al reiniciar. Antes, el agente decidía con el instante
de arranque: con Inicio rápido ese instante puede no cambiar, y una hibernación larga podía hacer
que una sesión viva pareciera perdida.

## Decisión

1. **La identidad gana.** Una sesión es recuperable solo si su proceso principal es el mismo
   (PID + hora de creación, comprobados sobre el mismo handle). El arranque solo sirve para
   explicar por qué se perdió. Un PID reutilizado nunca se reanuda.
2. El agente recibe la suspensión y la reanudación con `PowerRegisterSuspendResumeNotification`
   (sin ventana). Al suspender, marca las sesiones vivas y lo anota; al volver, las comprueba con
   el candado de operaciones de procesos tomado (`qr_op`), para que nada suspenda o reanude a la vez.
3. Si la notificación no llega, un salto del reloj de más de 45 s entre pasadas del vigilante
   dispara la misma comprobación.
4. Todo queda en un diario persistente (`power_events`) visible en Ajustes → Energía y continuidad.
5. La UI muestra niveles distintos (QR0, QR1, QRE, QRS, QRP) con lo que sobrevive cada uno. QRP
   (checkpoint de procesos nativos) figura como **no disponible**: Windows no lo permite.

## Consecuencias

- Ninguna promesa de que un juego nativo sobreviva a apagar.
- Windows no distingue S3 de S4: los mensajes dicen «suspensión o hibernación».
- Pendiente de validar en Windows real con `scripts/verify-power.ps1` (ver
  [NOVA-2-IMPLEMENTATION-PLAN.md](../NOVA-2-IMPLEMENTATION-PLAN.md) §8–9).
