# ADR-0005 — Portadas: locales por defecto, servicio externo opcional (D4)

- **Estado:** Aceptada
- **Fecha:** 2026-12-02

## Decisión

1. **Por defecto, solo arte local:**
   - Steam: caché local `appcache/librarycache` (portada vertical, cabecera, hero, logo).
   - Juegos personalizados: imagen elegida por el usuario, copiada a la carpeta de datos de NOVA.
   - Sin portada: tarjeta tipográfica generada (nombre + color derivado del juego), nunca una
     imagen inventada.
2. **Servicio externo opcional** (p. ej. SteamGridDB), desactivado por defecto, con API key del
   usuario.
3. **Almacenamiento seguro de la API key:** Windows Credential Manager (DPAPI, ámbito del usuario
   actual). Nunca en SQLite, archivos de configuración ni logs. La UI solo muestra si hay clave.
4. NOVA nunca lee tokens ni credenciales de los launchers.

## Estado

Fase 2 implementa el punto 1. El servicio externo se implementa en Fase 3, junto con el resto de
proveedores.
