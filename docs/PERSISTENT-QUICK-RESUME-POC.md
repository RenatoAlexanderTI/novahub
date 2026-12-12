# POC: Quick Resume persistente frente a suspensión nativa

Fecha: 2026-12-02. POC **aislada** en `poc/persistent-qr/`: no forma parte de NOVA, no la modifica y
no integra código externo. RetroArch se usa como programa externo, ya instalado.

## 1. Qué se pudo probar y qué no

| Objetivo pedido | Estado | Motivo |
|---|---|---|
| xbased (Xbox) | **No ejecutado** | Necesita una imagen de un juego de Xbox volcada por ti; no se descarga software ni juegos. Procedimiento en §6. |
| xemu (Xbox) | **No ejecutado** | Necesita MCPX, BIOS, disco duro e imagen de juego volcados de una consola. |
| Xenia (Xbox 360) | **No ejecutable** | El guardado solo existe en DEBUG y no restaura la GPU (ver auditoría). |
| RetroArch | **Ejecutado**: 5 ciclos completos + control | Instalado; ROM de prueba propia. |
| Repetir tras reiniciar Windows | **Pendiente en tu PC** | Este entorno es Linux sin reinicio posible. |
| VRAM | **No medible aquí** | Entorno sin GPU (render por software en Xvfb). |

## 2. Montaje

- **ROM de prueba propia** (`gen_rom.py`): NES, mapper 0, sin software de terceros. Escribe la marca
  `NOVA` en su RAM y un contador de fotogramas de 24 bits que incrementa cada NMI. El contador se lee
  dentro del save state (compresión desactivada solo para la POC).
- **RetroArch 1.18.0 + Nestopia**, configuración propia por `--appendconfig` (sin tocar la del usuario).
- **Ciclo** (`poc_cycle.py`), por iteración:
  1. `RUNNING`: muestra de memoria y CPU del proceso y del sistema.
  2. Muestra de **suspensión nativa** del mismo proceso (`SIGSTOP`/`SIGCONT`, equivalente Linux de
     QR-1) para comparar en las mismas condiciones.
  3. `CHECKPOINTING`: `SAVE_STATE` y espera a archivo nuevo, estable y con «Saving state» en el log.
  4. `CHECKPOINT_VALIDATING`: marca presente, contador ≥ al anterior, SHA-256, copia a un directorio
     nuevo del almacén con hash verificado y manifiesto escrito con renombrado atómico.
  5. `TERMINATING_ORIGINAL`: `QUIT`, espera al fin del proceso y comprueba que `/proc/<pid>` no existe.
  6. `CHECKPOINTED`: muestra del sistema sin el proceso.
  7. `RESTORING`: comprueba hash del checkpoint y del juego, lo coloca, arranca un **proceso nuevo** y
     `LOAD_STATE`; confirmación «Loading state» en el log.
  8. `RESTORE_VALIDATING`: guarda de nuevo y comprueba que el contador **continúa** desde el guardado.
- **Control:** al final, arranque en frío del mismo juego sin cargar estado.

Si algún paso falla, la POC no cierra el proceso y conserva el checkpoint anterior.

## 3. Resultados (5 ciclos, Linux)

| Ciclo | Contador guardado | Contador tras restaurar | PID original → nuevo | ¿Proceso original desaparecido? |
|---|---|---|---|---|
| 0 | 1 488 | 1 703 | 790 → 833 | Sí |
| 1 | 2 407 | 2 632 | 833 → 870 | Sí |
| 2 | 3 350 | 3 578 | 870 → 907 | Sí |
| 3 | 4 301 | 4 524 | 907 → 945 | Sí |
| 4 | 5 240 | 5 470 | 945 → 982 | Sí |
| Control (arranque en frío) | — | **325** | — | — |

El contador sigue creciendo a través de cinco procesos distintos, mientras que un arranque en frío
vuelve a empezar desde cero. **El juego continúa desde el mismo punto** [PRUEBA]. La diferencia de
≈224 fotogramas entre guardar y comprobar es lo que el emulador avanzó en el segundo de espera tras
la carga.

Checkpoint: 5 088 bytes (451 bytes con la compresión normal de RetroArch). Manifiesto de ejemplo en
`poc/persistent-qr/results/manifest-example.json`; datos completos en
`results-nestopia-5cycles.json`.

## 4. Comparación medible

Medias de los 5 ciclos (mín.–máx.). Mismo proceso, mismas condiciones.

| Métrica | En marcha | Suspensión nativa | Checkpoint persistente (proceso cerrado) |
|---|---|---|---|
| RAM residente del proceso | 170,6 MiB | 170,6 MiB (sin cambio) | **0** (proceso inexistente) |
| Memoria comprometida privada del proceso | 190,9 MiB | 190,9 MiB (sin cambio) | **0** |
| Memoria comprometida del sistema liberada | — | 0 | **205,9 MiB** (205,0–206,1) |
| Memoria disponible del sistema recuperada | — | ≈0 | **74,5 MiB** (70,0–76,6) |
| CPU del proceso | 140 % (135–143) | **0 %** | **0 %** |
| VRAM | No medible aquí | — | — |
| Disco usado | — | 0 | 5 KB |
| Tiempo para pausar | — | < 1 ms | Guardar ≤ 151 ms + cerrar ≤ 200 ms |
| Tiempo para volver | — | **1,2 ms** (0,5–2,6) | **655 ms** (653–659): proceso nuevo + carga |
| ¿Sobrevive a cerrar NOVA? | — | Sí (probado en Fase 3) | Sí |
| ¿Sobrevive a reiniciar? | — | **No** | Sí (archivo en disco) [INF; pendiente en Windows] |

Notas de medición:
- Guardar y cerrar tienen una granularidad de 50 ms y una espera fija de 200 ms entre los dos `QUIT`
  que pide RetroArch: son **cotas superiores**.
- La memoria disponible recuperada es menor que la RAM residente porque parte de esa RAM son páginas
  compartidas (bibliotecas, memoria de archivos) que siguen en caché; la memoria comprometida sí
  baja casi entera.
- La CPU > 100 % se debe al render por software de este entorno; en tu PC será distinto.

Datos de la suspensión nativa en tu PC (fases anteriores, Windows 11 + RTX 4060), para comparar:
proceso de prueba 409 MB de RAM liberados con suspensión profunda y 66 ms para suspender; Sifu
205 MB liberados pero **3,4 GB de memoria comprometida y 1,1 GB de VRAM retenidos** mientras estaba
suspendido. Con un checkpoint persistente esos 3,4 GB y 1,1 GB se liberarían, porque el proceso deja
de existir, pero Sifu es un juego nativo y no tiene proveedor posible.

## 5. Conclusión

- El checkpoint persistente libera **todo** (RAM, compromiso, CPU y, por extensión, VRAM, ya que el
  proceso desaparece) a cambio de **≈0,65 s** para volver frente a ≈1 ms de la suspensión.
- Solo es viable con proveedores que se serializan: hoy RetroArch demostrado; xbased y PCSX2
  candidatos; xemu sin API externa documentada; Xenia no.
- Recomendación: mantener QR-1 para juegos nativos e implementar `PersistentSessionProvider` empezando
  por RetroArch, después xbased experimental.

## 6. Procedimiento para tu PC (pendiente)

### 6.1 RetroArch tras reiniciar Windows
1. Ejecutar la POC con un juego (tuyo) en RetroArch para Windows o, cuando esté integrado, desde NOVA.
2. Dejar un checkpoint `CHECKPOINTED`, reiniciar Windows, restaurar y comprobar el log y el hash.

### 6.2 xbased (Xbox)
1. Instalar xbased 1.2.29 desde su página de versiones; usar una imagen volcada de un disco tuyo.
2. Arrancar con la variable `XBASED_AUTO_CMD` apuntando a un archivo de órdenes vacío.
3. Añadir la línea `save 1` al archivo y esperar en `xbased.log` la línea `savestate 1: saved`.
4. Copiar `states/<TITLE ID>.<versión>/slot1.hxs` y la carpeta `blobs/` de ese juego al almacén;
   calcular hashes.
5. Cerrar xbased (ventana o menú), comprobar que el proceso desapareció y medir RAM, compromiso, CPU y
   VRAM (PDH) antes y después.
6. Arrancar `xbased <imagen> loadstate=<slot1.hxs>` y verificar en pantalla y en el log que continúa.
7. Repetir 5 veces y después de reiniciar Windows.

`XBASED_AUTO_CMD` es una vía de automatización interna del emulador, no una API estable: por eso
el proveedor sería experimental.
