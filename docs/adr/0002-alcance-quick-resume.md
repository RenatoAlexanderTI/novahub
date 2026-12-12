# ADR-0002 — Alcance de Quick Resume: QR-1 + QR-E (D1)

- **Estado:** Aceptada
- **Fecha:** 2026-12-02

## Decisión

- **QR-1 (juegos nativos):** suspensión en memoria mientras el proceso siga vivo. Congelar el árbol
  de procesos y recortar su working set. Restaurar = reanudar el mismo proceso.
- **QR-E (emuladores):** save states nativos del emulador, persistentes en disco.
- **No** se ofrece checkpoint persistente para juegos nativos. Objetivo de producto: estar lo más
  cerca posible de la experiencia de Xbox Quick Resume **sin simular capacidades inexistentes**.

## Condiciones obligatorias (UI, motor y documentación)

1. **RAM residente ≠ memoria comprometida.** Se muestran siempre por separado y con su nombre:
   - *RAM residente* (working set): lo que QR-1 sí libera.
   - *Memoria comprometida* (commit charge): lo que QR-1 **no** libera; sigue reservada
     (RAM + archivo de paginación).
2. **QR-1 no libera VRAM.** Ningún texto, métrica o animación puede sugerirlo. Si se muestra VRAM,
   es una medición del uso actual, nunca "VRAM liberada".
3. **Las sesiones nativas se pierden al reiniciar Windows.** Se indica en la tarjeta de cada sesión
   QR-1, en la confirmación de "Guardar y cambiar" y en Ajustes. Al iniciar, toda sesión cuyo
   proceso ya no existe pasa a `Failed: proceso terminado`.
4. **Máximo inicial: 1 sesión nativa suspendida** (equipo de referencia: 16 GB RAM, RTX 4060 8 GB).
   Ampliable en Ajustes solo después de la fase de pruebas, con advertencia de VRAM y memoria
   comprometida. Las sesiones QR-E no cuentan para este límite (están en disco).

## Consecuencias

- Los estados `Suspended` (QR-1) y `Saved` (QR-E) se distinguen visualmente: "En memoria — se
  pierde al reiniciar" frente a "Guardada en disco".
- La métrica "RAM liberada" solo existe como diferencia **medida** de working set.
