# Comparación de mecanismos de checkpoint en emuladores

Fecha: 2026-12-02. Detalle y fuentes en `RESEARCH-PERSISTENT-QUICK-RESUME.md` y
`XENIA-SAVE-RESTORE-AUDIT.md`. Valores: **Sí / Parcial / No / No demostrado / No aplicable**.

## 1. Capacidades

| | RetroArch | xbased | xemu | PCSX2 | Xenia | Nyrna | Process Governor |
|---|---|---|---|---|---|---|---|
| Sistema | Varios | Xbox | Xbox | PS2 | Xbox 360 | — (nativo) | — (nativo) |
| Licencia | GPL-3.0 (`libretro.h` MIT) | GPL-3.0+ | GPL-2.0 (QEMU) | GPL (verificar) | BSD-3 | GPL-3.0 | BSL 1.1 (no open source) |
| Windows 11 | Sí | Sí | Sí | Sí | Sí | Sí | Sí |
| Guarda CPU | Sí | Sí | Sí | Sí | Parcial | No | No |
| Guarda RAM | Sí | Sí | Sí | Sí | Parcial | No | No |
| Guarda GPU emulada | Sí (según núcleo) | Sí (NV2A/PBD) | Sí | Sí | **No** | No | No |
| Guarda audio | Sí (según núcleo) | Sí (APU/ACI) | Sí | Sí | Parcial (sin XMA) | No | No |
| Guarda dispositivos | Según núcleo | Sí (USB, NIC, ficheros, caché) | Sí (máquina completa) | Sí | Parcial | No | No |
| Cerrar y restaurar en proceso nuevo | **Sí (probado)** | Sí (por diseño, `loadstate=`) | Sí (instantánea en el disco duro) | Sí (`-statefile`) | No | No | No |
| Disparar guardado desde fuera | Sí (`SAVE_STATE` UDP) | Parcial (solo vías de depuración) | No demostrado (monitor en la interfaz) | Sí (PINE `MsgSaveState`) | No | No aplicable | No aplicable |
| Cargar desde fuera | Sí (`LOAD_STATE`) | Sí (`loadstate=FILE`) | No demostrado (`-loadvm` sin documentar) | Sí (`-statefile`, PINE) | No | No aplicable | No aplicable |
| Confirmación verificable | Sí (log + hash) | Parcial (log `xbased.log`) | No demostrado | Parcial (respuesta PINE) | No | No aplicable | No aplicable |
| Versionado del formato | Por núcleo | Sí, por sección, con migración | No documentado | No garantizado entre versiones | No | No aplicable | No aplicable |
| Requiere archivos del usuario | ROM | Imagen del disco | MCPX + BIOS + disco duro + imagen (INF) | BIOS + imagen | Imagen | — | — |
| Persistencia tras reiniciar Windows | Sí (INF; probado tras reiniciar proceso) | Sí (archivo en disco) | Sí (en la imagen del disco duro) | Sí | No | No | No |

## 2. Tamaños y tiempos

| Emulador | Tamaño del estado | Guardar | Restaurar | Fuente |
|---|---|---|---|---|
| RetroArch + Nestopia (ROM de prueba) | 5 088 B sin comprimir | ≈150 ms | ≈655 ms (arrancar + cargar) | [PRUEBA] POC, 5 ciclos |
| RetroArch + Nestopia, comprimido | 451 B | — | — | [PRUEBA] sonda |
| xbased | No publicado; se esperan decenas de MB (RAM de 64 MB) + *blobs* | No publicado | Reinicia el proceso | [INF] |
| xemu | No publicado; crece la imagen del disco duro | No publicado | No publicado | [INF] |
| PCSX2 | No medido | — | — | [HIP] |
| Xenia | Hasta 2 GiB, sin comprimir | — | — | [CÓD] |

## 3. Proveedores para NOVA

| Proveedor | Clasificación | Próximo paso |
|---|---|---|
| `RetroArchProvider` | Estable | Adaptarlo a `PersistentSessionProvider` y probar tras reiniciar Windows en tu PC. |
| `XbasedProvider` | Experimental | POC en Windows con un juego tuyo: `XBASED_AUTO_CMD` para guardar, `loadstate=` para cargar, copiar también `blobs/`. Pedir al proyecto un disparador de guardado estable. |
| `PCSX2Provider` | Implementado (`emulators/pcsx2.rs`, ADR-0010) | Probado contra un servidor PINE simulado; falta PCSX2 real en Windows. |
| `XemuProvider` | Investigación | Probar si `-qmp`/`-loadvm` funcionan como paso a QEMU; si no, descartar. |
| `XeniaProvider` | No disponible | `CanCheckpoint` devuelve siempre «no» con el motivo. |
