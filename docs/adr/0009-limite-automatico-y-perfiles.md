# ADR-0009 — Límite automático de sesiones suspendidas y perfiles de recursos (revisa D1)

- **Estado:** Aceptada
- **Fecha:** 2026-12-18
- **Revisa:** la condición «máximo inicial **1** sesión nativa suspendida» de D1 ([ADR-0002](0002-alcance-quick-resume.md))

## Contexto

D1 fijó un máximo inicial de una sesión nativa suspendida hasta tener mediciones. El motor ya mide
memoria comprometida, RAM disponible, crecimiento posible del archivo de paginación, tendencia y el
pico de cada juego, y decide con esas mediciones (`nova-restore/src/admission.rs`).

## Decisión

1. **Automático por defecto**: se permite suspender otro juego mientras quede margen medido de
   memoria comprometida para el siguiente (su pico medido, o 3 GB de reserva de política) más un
   margen de seguridad. Techo de seguridad: 8 sesiones. El usuario puede fijar un límite manual (1–4).
2. **Perfil de recursos** (`qr.resource_profile`): `BALANCED` (1,5 GB de seguridad), `PERFORMANCE`
   (3 GB y +25 % de reserva), `CAPACITY` (1 GB, nunca menos). Solo cambia el margen.
3. NOVA **nunca cierra juegos por su cuenta**: sin margen, propone una sesión candidata y el usuario
   decide.
4. Las reglas de seguridad (anticheat, procesos del sistema o protegidos, RAM < 5 %) no dependen
   del perfil ni del límite.
