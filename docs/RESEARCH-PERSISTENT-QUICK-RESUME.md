# Investigación: Quick Resume persistente (guardar, cerrar, restaurar)

Fecha: 2026-12-02. Fase de investigación, auditoría y diseño. **No se integró código externo en NOVA
ni se cambió su funcionamiento.** Los repositorios se clonaron aparte como datos no confiables y
**no se compiló ni ejecutó** ninguno. La única ejecución fue una POC aislada con RetroArch
(ya instalado) y una ROM de prueba propia (`poc/persistent-qr/`).

Leyenda: **[DOC]** documentado · **[CÓD]** observado en el código · **[PRUEBA]** probado ·
**[INF]** inferencia técnica · **[HIP]** hipótesis pendiente.

## Conclusión en una frase

Cerrar el juego y restaurarlo después **solo es posible cuando el programa sabe serializarse a sí
mismo**: hoy eso son los emuladores. Para NOVA, RetroArch está probado (5 ciclos en esta fase),
xbased y PCSX2 son los siguientes candidatos realistas, xemu es posible pero sin API externa
documentada, y **Xenia no sirve todavía**: su guardado solo existe en compilaciones DEBUG y está
incompleto.

## URLs

| Proyecto | URL pedida | ¿Existe? | Commit revisado |
|---|---|---|---|
| xbased | github.com/crazyriddler/xbased | Sí | `84c7542` (2026-12-02) |
| xemu | github.com/mborgerson/xemu | Sí (repositorio de desarrollo; la web oficial es xemu.app) | `fd0ae0c` (2026-05-25) |
| Xenia | github.com/xenia-project/xenia | Sí | `95a5c3e` (2026-02-18) |
| RetroArch | github.com/libretro/RetroArch | Sí | `2449b54` (2026-12-03) |
| Nyrna | github.com/Merrit/nyrna | Sí | `c395aae` (2026-05-26) |
| Process Governor | github.com/Nimba-Solutions/Process-Governor | Sí | `e116f97` (2026-03-13) |

Aviso sobre nombres: existe otro proyecto distinto llamado «Process Governor» (procgov, de Sebastian
Solnica). Aquí se analizó **solo** el de Nimba-Solutions, que es el pedido.

---

## 1. xbased (Xbox original)

1. **Licencia:** GPL-3.0 o posterior [DOC, `LICENSE`, `COPYING`]; incluye componentes con sus
   propias licencias en `licenses/` (SDL3, zlib, zstd, Zydis, glslang, libchdr…). Reutilizar código
   obliga a GPL-3.0; usarlo como **programa externo** no.
2. **Lenguaje y arquitectura:** C (núcleo `native/`) y C/C++ en `hw/xbox/hle`. Emulador HLE: reimplementa
   el kernel de Xbox y dibuja la GPU NV2A en Vulkan («push-buffer mode»). **No necesita BIOS, MCPX ni
   disco duro** [DOC]. Dependencias: SDL3, Vulkan 1.1+, zlib, xxHash… [DOC].
3. **Cómo guarda:** archivo `states/<TITLE ID>.<versión>/slot<N>.hxs` + imagen `.jpg` [CÓD,
   `native/app/win_main.c::state_path`]. Cabecera + **secciones versionadas** descritas por tablas de
   campos (`.def`), con CRC32 por sección y lista de cambios por versión que permite cargar estados
   antiguos [CÓD, `native/state/state.h`, `state.c`, `CHANGELOG.md`]. Las unidades de caché del Xbox
   que usa el juego se guardan como *blobs* comprimidos (gzip nivel 1) con nombre XXH3-128 en
   `blobs/`, compartidos entre ranuras [CÓD, `native/state/cache.c`].
4. **Qué serializa:** secciones ACI y APU (audio), CACHE, FILE (ficheros abiertos), KERN (kernel,
   tabla de handles), MISC, MM (memoria), NV2A y PBD (GPU y decodificador del push buffer), PAGE,
   RAM, THRD (hilos), TIMR, USB (mandos), VM, NIC (red), MODS [CÓD, `native/state/*.def`].
5. **Cómo restaura:** **reinicia su propio proceso** con `loadstate=<archivo>`: arranca el XBE del juego
   hasta su primera instrucción, sustituye cada sección y continúa desde el contexto guardado [CÓD,
   `win_main.c::load_state` → `run_again`, `save.c`].
6. **¿Cerrar y restaurar después?** **Sí por diseño**: la carga siempre ocurre en un proceso nuevo y
   existe la opción `loadstate=FILE` en la línea de comandos («start from a save state») [CÓD/DOC,
   ayuda `-h`]. Comprueba antes la compatibilidad (`nc_state_compat`: otro juego, otro disco,
   secciones desconocidas) [CÓD].
7. **Windows 11:** sí, Windows 10/11 x64 y Linux (AppImage) [DOC].
8. **Integración:**
   - Cargar: `xbased <imagen> loadstate=<archivo>` — **documentado** [DOC].
   - Guardar: tecla F5, menú del juego o mando [DOC]. No hay comando externo estable. Existen dos
     vías de depuración: la variable de entorno `XBASED_AUTO_CMD` (archivo de órdenes que acepta
     `save N`, activa también en compilaciones normales) y la propiedad `debug.xbased.state`
     (`props.ini`, «debug switches for dev builds and investigations») [CÓD, `win_auto.c`,
     `core/props.h`]. El control por TCP (`win_devctl.c`) existe **solo en compilaciones de
     desarrollo** [CÓD].
9. **Tamaños y tiempos:** no hay mediciones publicadas de estados. El autor midió los *blobs* de caché:
   9 juegos de 4,5 GB a 2,4 GB [DOC en código]. Tamaño de un estado: no medido [HIP; la RAM del Xbox
   es de 64 MB, así que se espera del orden de decenas de MB, INF].
10. **Limitaciones:** solo en «push-buffer mode» y cuando el núcleo está en marcha
    («savestate: not available now») [CÓD]. El modo online se limita a propósito [DOC]. Cambios de
    formato frecuentes, aunque con migración [DOC]. **Debe guardarse también la carpeta `blobs/`**
    para que el estado sea restaurable [CÓD].

**Valoración:** el mejor candidato para Xbox original. Carga en proceso nuevo documentada; falta un
disparador de guardado estable para programas externos (se propone pedirlo al proyecto o usar
`XBASED_AUTO_CMD` como opción experimental, ver arquitectura).

---

## 2. xemu (Xbox original)

1. **Licencia:** QEMU: GPL-2.0 en conjunto, ficheros con GPL-2.0-o-posterior o compatibles; el código
   de xemu (`ui/xemu-*.c`) GPL-2.0-o-posterior [DOC/CÓD]. Solo como programa externo.
2. **Lenguaje y arquitectura:** C/C++ sobre QEMU; interfaz ImGui; GPU NV2A emulada (OpenGL/Vulkan)
   [CÓD]. Requiere MCPX Boot ROM, BIOS (flash) e imagen de disco duro volcados de una consola
   propia [INF: conocimiento previo; la página de archivos requeridos de xemu.app no se pudo
   consultar en esta fase].
3. **Cómo guarda:** instantáneas de máquina de QEMU (`save_snapshot`) dentro de **la imagen de disco
   duro** con la que se arrancó; xemu añade ruta del disco, título del XBE y miniatura PNG
   [DOC, CÓD `ui/xemu-snapshots.c`].
4. **Qué serializa:** la máquina completa: CPU, RAM, dispositivos (incluida la GPU emulada y audio),
   estado del disco duro; el disco del juego **no** se vuelve a montar desde el monitor [DOC].
5. **Cómo restaura:** `load_snapshot` sobre la máquina en marcha (menú o monitor `loadvm`) [CÓD/DOC].
6. **¿Cerrar y restaurar después?** Sí: la instantánea vive en la imagen del disco duro y sobrevive al
   cierre [DOC]. Para restaurar hay que arrancar xemu con el **mismo** disco duro, montar el mismo
   juego y los mandos en los mismos puertos [DOC].
7. **Windows 11:** sí; xemu publica versiones para Windows, macOS y Linux [INF: conocimiento previo,
   no verificado en esta fase].
8. **Integración:** monitor de QEMU en la interfaz (`savevm`, `loadvm`, `delvm`, `info snapshots`)
   [DOC]. Argumentos extra se pasan a QEMU [DOC], pero **no está documentado** que `-loadvm` o `-qmp`
   funcionen en xemu [HIP].
9. **Tamaños y tiempos:** no publicados [HIP]. La imagen de disco crece con cada instantánea [INF].
10. **Limitaciones:** volver a una instantánea antigua puede ocultar partidas guardadas posteriores
    porque viven en el mismo disco duro [DOC]; mandos distintos pausan la máquina con error [DOC];
    compatibilidad entre versiones no documentada [DOC: «no cubierto»].

**Valoración:** posible, pero sin API externa documentada y con riesgo para las partidas del disco
duro. Prioridad menor que xbased.

---

## 3. Xenia (Xbox 360)

Resumen (detalle en `XENIA-SAVE-RESTORE-AUDIT.md`):
1. **Licencia:** BSD de 3 cláusulas (Ben Vanik, 2015) [DOC]. Es permisiva: se podría adaptar código con
   aviso, pero no hay nada listo que adaptar.
2. **Lenguaje:** C++; backends Direct3D 12 y Vulkan [CÓD]; Windows oficial, Linux en progreso [DOC].
3–5. `Emulator::SaveToFile/RestoreFromFile` existen, pero F7/F8 están dentro de `#ifdef DEBUG`, con
   ruta fija `test.sav` [CÓD]. Gráficos: solo punteros del *ring buffer*; ni registros de GPU, ni
   EDRAM, ni cachés de texturas/render targets de D3D12/Vulkan [CÓD].
6. **Cerrar y restaurar:** no soportado de forma fiable: la restauración exige el mismo título ya en
   marcha y falla con temporizadores, sockets, sesiones y enumeradores [CÓD].
7. Windows 11: sí para jugar; el guardado no está disponible en Release [CÓD].
8. Sin CLI, API ni IPC para estados [CÓD].
9. Sin mediciones; archivo de hasta 2 GiB sin comprimir [CÓD].
10. **No apto** para NOVA sin trabajo de desarrollo profundo en Xenia.

Nota: el desarrollo activo de Xenia está en la bifurcación *Canary*; no se encontró documentación de
save states allí. No se auditó en esta fase [HIP].

---

## 4. RetroArch

1. **Licencia:** GPL-3.0; `libretro.h` MIT [DOC/CÓD]. NOVA lo usa como proceso externo.
2. C; núcleos libretro cargados como bibliotecas [CÓD].
3. `retro_serialize` del núcleo; archivo `.state` (comprimido por defecto, `savestate_file_compression`)
   [CÓD/PRUEBA].
4. Lo que serialice cada núcleo: CPU, RAM, vídeo y audio emulados; avisos `RETRO_SERIALIZATION_QUIRK_*`
   (`SINGLE_SESSION`, dependiente de plataforma…) [CÓD].
5. `LOAD_STATE` por red o carga al arrancar [CÓD/PRUEBA].
6. **Sí, probado**: 5 ciclos guardar → cerrar → proceso nuevo → cargar, con continuidad verificada
   (ver POC) [PRUEBA].
7. Windows 11: sí [DOC].
8. Comandos de red UDP (puerto 55355): `SAVE_STATE`, `LOAD_STATE`, `GET_STATUS`, `QUIT`,
   `VERSION`; en versiones recientes `SAVE_STATE_SLOT`/`LOAD_STATE_SLOT` [CÓD]. `--appendconfig`.
9. Medido aquí (Nestopia, RetroArch 1.18.0): estado de 5 088 bytes sin comprimir, guardado ≈150 ms,
   restauración ≈655 ms incluyendo arrancar el proceso [PRUEBA].
10. Depende del núcleo; los de `SINGLE_SESSION` no deben tratarse como persistentes [CÓD].

---

## 5. Nyrna

Ya analizado en `RESEARCH-OPEN-SOURCE-QUICK-RESUME.md`. Para esta pregunta: GPL-3.0, Flutter/Dart +
C++; **no guarda estado**: congela con `NtSuspendProcess`/`SIGSTOP` y su README dice que no libera
RAM ni puede suspender a disco [DOC]. No cierra ni restaura procesos. Sin CLI/IPC para terceros
(atajo global propio) [DOC]. Windows 11: sí [DOC].

---

## 6. Process Governor (Nimba-Solutions)

1. **Licencia: Business Source License 1.1** (Cloud Nimbus LLC), que pasa a Apache-2.0 cuatro años
   después de cada versión [DOC]. **No es open source** aunque el README diga «open-source». La
   concesión de uso exige mantener la atribución y la marca «Powered by Cloud Nimbus LLC» en la
   interfaz de cualquier obra derivada [DOC].
2. Electron + Node.js (`main.js`, `process-guard.js`) [CÓD].
3–6. **No guarda ni restaura estado.** Limita CPU con afinidad (`ProcessorAffinity`) y prioridad
   `BelowNormal`, y la memoria con `MaxWorkingSet`, ejecutando PowerShell cada 5 segundos [DOC/CÓD].
7. Windows 10/11, pide administrador [DOC, `package.json`: `requireAdministrator`].
8. Sin API para terceros.
9. No aplica.
10. Riesgos observados en el código: construye órdenes de PowerShell interpolando el nombre del
    proceso (`Get-Process -Name '${processName}' …`) y **mata todos los `powershell.exe`** con
    `taskkill /f /im powershell.exe` si cuenta demasiados [CÓD, `main.js`, `process-guard.js`].

**Valoración:** no aporta nada a Quick Resume persistente y su licencia impide reutilizarlo en NOVA.

---

## 7. PCSX2 (proveedor pedido en la arquitectura)

- Licencia: GPL [INF: verificar `COPYING` antes de integrar]. Uso como programa externo.
- Guardar: protocolo **PINE** (`MsgSaveState`, `MsgLoadState`) [DOC]. Cargar al arrancar:
  `-statefile <archivo>` o `-state <índice>`, con `-batch`/`-nogui` [DOC].
- Requiere BIOS de PS2 volcada por el usuario [DOC].
- Los estados no están garantizados entre versiones de PCSX2 [DOC].
- No probado en esta fase [HIP].

---

## 8. Conclusiones para NOVA

| Proveedor | Estado recomendado | Motivo |
|---|---|---|
| RetroArchProvider | **Estable** | Probado: 5/5 ciclos con continuidad comprobada. |
| XbasedProvider | **Experimental, opcional** | Carga en proceso nuevo documentada; guardado externo solo por vías de depuración. |
| PCSX2Provider | **Prototipo** | API documentada (PINE + `-statefile`), falta probar. |
| XemuProvider | **Investigación** | Sin API externa documentada; riesgo para las partidas del disco duro. |
| XeniaProvider | **No disponible** | Guardado solo DEBUG, gráficos sin restaurar, objetos del kernel sin soporte. |

Comparación medible con la suspensión nativa: ver `PERSISTENT-QUICK-RESUME-POC.md`.
