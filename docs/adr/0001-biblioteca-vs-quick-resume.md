# ADR-0001 — Biblioteca y Quick Resume son dominios separados

- **Estado:** Aceptada
- **Fecha:** 2026-12-02
- **Origen:** decisión del producto, incorporada desde el inicio

## Contexto

En la mayoría de launchers, "estado del juego" mezcla cosas distintas: si está instalado, si se está
ejecutando, si tiene progreso guardado. En NOVA esa mezcla sería peligrosa, porque Quick Resume
maneja datos frágiles (procesos congelados, save states) cuyo ciclo de vida no tiene nada que ver con
la instalación del juego. Si el usuario confunde "lo tengo instalado" con "lo tengo guardado", puede
perder progreso o creer que tiene una sesión que no existe.

## Decisión

NOVA tiene dos dominios con vocabulario, datos, código y navegación propios.

| | Biblioteca | Quick Resume |
|---|---|---|
| Definición | Todos tus juegos, sin importar dónde los compraste | Las sesiones que puedes recuperar |
| Entidad | `Game` | `Session` |
| Identidad | `GameId` (+ `Source`, `SourceId`) | `SessionId` (+ `GameId`) |
| Estados | Instalado · No instalado · Ruta no encontrada · Actualizando (si el proveedor lo informa) | Running · Capturing · Saved · Suspended · Restoring · Failed · Incompatible |
| Origen de los datos | Proveedores (detección) y usuario (personalizados) | Motor de sesiones (nova-engine) |
| Crate dueño del modelo | `nova-core::library` | `nova-core::sessions` |
| Tablas | `games`, `game_artwork`, `game_launch` | `sessions`, `session_events`, `checkpoints` |
| Sección de UI | **Biblioteca** | **Quick Resume** |
| Verbo | Jugar | Continuar |

## Reglas

1. **La dependencia va en un solo sentido.** `Session` referencia `GameId`. `Game` nunca contiene
   campos de sesión. El indicador de sesión que se ve en una tarjeta de la biblioteca es una
   *proyección de lectura* (una consulta), no un dato del juego.
2. **Ciclos de vida independientes.** Instalar, desinstalar, mover o reescanear un juego no crea ni
   borra sesiones. Borrar una sesión no toca la biblioteca.
3. **Una sesión recuperable por juego** (igual que Xbox). Si el juego ya tiene una sesión
   suspendida y el usuario pulsa **Jugar**, NOVA pregunta: *Continuar sesión* o *Nueva sesión
   (descarta la anterior)*. Nunca se descarta en silencio.
4. **Sesiones huérfanas.** Si un juego se elimina de la biblioteca o se desinstala mientras tiene
   una sesión, la sesión sigue visible en Quick Resume marcada como *huérfana* hasta que el usuario
   decida qué hacer.
5. **Vocabulario estricto en la UI.** "Guardado", "suspendido" y "sesión" solo se usan en Quick
   Resume. En la Biblioteca se habla de "instalado", "origen", "ubicación".
6. **"En ejecución" pertenece a Quick Resume y al Switcher**, no a la Biblioteca. La sección Quick
   Resume muestra arriba lo que está corriendo y debajo lo recuperable.
7. **Compatibilidad** es una propiedad del juego (calculada, con motivo), y se muestra en la
   biblioteca solo como indicador. El estado `Incompatible` de una sesión aparece cuando se intentó
   capturar y la comprobación previa lo impidió.

## Consecuencias

- El modelo de datos y las APIs son más claros: `LibraryService` y `SessionService` no se llaman
  entre sí; los coordina `nova-engine`.
- La UI necesita dos secciones de primer nivel y un diálogo de conflicto (regla 3).
- Requiere una consulta de proyección (`library_with_session_badges`) para pintar las tarjetas sin
  acoplar dominios.
