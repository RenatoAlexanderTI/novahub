# Auditoría del guardado y restauración de estado en Xenia

Repositorio: https://github.com/xenia-project/xenia, commit `95a5c3e` (2026-02-18). Licencia BSD de
3 cláusulas. Lectura del código solamente: **no se compiló, no se ejecutó y no se modificó**.

Leyenda: **[CÓD]** observado en el código · **[INF]** inferencia · **[HIP]** pendiente.

## Veredicto

El mecanismo es un **esqueleto experimental**. No sirve para un Quick Resume persistente:
- solo se puede activar en compilaciones **DEBUG**;
- la GPU no se guarda (ni registros, ni EDRAM, ni recursos de Direct3D 12/Vulkan);
- varios tipos de objetos del kernel no tienen guardado ni restauración;
- los errores durante el guardado se ignoran y el archivo puede quedar incompleto sin aviso;
- la restauración exige el mismo juego ya en marcha y no tiene marcha atrás si falla.

## 1. Funciones pedidas

| Función | Archivo | Qué hace | Problemas |
|---|---|---|---|
| `Emulator::Pause()` | `src/xenia/emulator.cc` | Pausa gráficos y audio y suspende los hilos del juego que el depurador puede suspender. | Bien para pausar en memoria. |
| `Emulator::Resume()` | idem | Reanuda gráficos, audio y hilos. | — |
| `Emulator::SaveToFile(path)` | idem | Pausa, crea un archivo mapeado de **2 GiB**, escribe `XSAV`, el *title id* y llama a `Save` de procesador, gráficos, audio, kernel y memoria; recorta el archivo y reanuda. | **Ignora el resultado** de cada `Save` y siempre devuelve `true` si el archivo se pudo abrir. Sin versión de formato, sin hash, sin compresión, escritura no atómica. |
| `Emulator::RestoreFromFile(path)` | idem | Pausa, **termina el título en curso**, comprueba `XSAV` y que el *title id* coincide con el del juego cargado, y llama a `Restore` en el mismo orden. | Si un paso falla devuelve `false` **después** de haber terminado el título y restaurado parte: no hay *rollback*. Con ambos *title id* vacíos, `title_id_.value()` se evalúa sobre un `optional` vacío [CÓD; INF: lanzaría `bad_optional_access`]. Comentario en el código: «Swapping between titles is unsupported». |
| `EmulatorWindow` F7/F8 | `src/xenia/app/emulator_window.cc` | F7 → `SaveToFile("test.sav")`, F8 → `RestoreFromFile("test.sav")`. | Dentro de `#ifdef DEBUG`. Ruta fija. Se ejecuta en el hilo de la interfaz (TODO del propio código: «Spawn a new thread»). |

## 2. Subsistemas

| Subsistema | `Save` | `Restore` | Qué falta |
|---|---|---|---|
| Procesador (`cpu/processor.cc`) | Solo escribe una firma | Limpia datos de hilos «zombi» | El estado de cada hilo se guarda en el kernel (abajo). |
| Hilos (`kernel/xthread.cc`) | Lleva cada hilo a un punto seguro (`StepToGuestSafePoint`) y guarda registros PPC (r, f, v, cr, fpscr, xer, vscr), pila y PC | Recrea el hilo | Si un hilo no llega a un punto seguro se descarta **y el guardado sigue** (`num_threads--`) [CÓD, `kernel_state.cc`]. |
| Kernel (`kernel/kernel_state.cc`) | Tabla de objetos, mapa TLS, hilos y demás objetos | Igual | Los objetos sin `Save` se descartan («Did not save object») y el guardado continúa. |
| Objetos con soporte | Event, File, Module, Mutant, NotifyListener, Semaphore, SymbolicLink, Thread | idem | — |
| Objetos **sin** soporte | **Timer, Enumerator, IOCompletion, Session, Socket** | `assert_always("No restore handler…")` | Un juego que use temporizadores o red no se restaura [CÓD, `kernel/xobject.cc`]. |
| Memoria (`memory.cc`) | Recorre las páginas de cada *heap* y copia las comprometidas (TODO: comprimir con snappy) | Recompromete y copia | Sin compresión: hasta los 512 MB de la consola y más [INF]. |
| Gráficos (`gpu/graphics_system.cc`, `command_processor.cc`) | Callback de interrupción y **seis punteros del *ring buffer*** | Los mismos seis valores | **No** guarda el archivo de registros de la GPU, la EDRAM, la caché de texturas, los *render targets*, la memoria compartida ni las *pipelines*. `D3D12CommandProcessor` y `VulkanCommandProcessor` no implementan `Save`/`Restore` [CÓD: no hay `Save(ByteStream` en `gpu/d3d12` ni `gpu/vulkan`]. |
| Audio (`apu/audio_system.cc`) | Clientes de audio (callbacks) | Recrea los *drivers* | El descodificador XMA no se guarda [CÓD: sin `Save` en `apu/xma*`]. |

## 3. Respuestas

| Pregunta | Respuesta |
|---|---|
| ¿Funciona en Release? | **No**: los únicos llamadores son F7/F8 bajo `#ifdef DEBUG` [CÓD]. Las funciones se compilan, pero nada las invoca. |
| ¿Qué está incompleto? | GPU casi entera, XMA, temporizadores, sockets, sesiones, enumeradores, puertos de E/S, comprobación de errores, versión de formato, atomicidad. |
| ¿Restaura gráficos en D3D12 y Vulkan? | **No**: ningún backend guarda ni reconstruye sus recursos [CÓD]. |
| ¿Recursos GPU no reconstruibles? | Los que no se guardan (EDRAM, registros) no se pueden reconstruir desde el archivo. Las cachés (texturas, *shaders*) sí podrían regenerarse desde la memoria del juego **si** se guardara el estado de registros [INF]. |
| ¿Restaurar en una instancia nueva? | Solo arrancando primero **el mismo juego** y luego llamando a `RestoreFromFile` (exige el mismo *title id*); no hay opción de línea de comandos para ello [CÓD]. |
| ¿API IPC segura para NOVA? | No existe ninguna. Habría que crearla dentro de Xenia (por ejemplo, tubería con nombre local con autenticación por token) [INF]. |

## 4. Qué haría falta para que fuera estable

1. Exponer guardar/cargar en Release con ruta configurable y en un hilo propio.
2. Comprobar el resultado de cada subsistema y abortar el guardado si alguno falla; escribir a un
   archivo temporal y renombrar.
3. Cabecera con versión de formato, versión de Xenia, *title id*, hash del contenido y hash del estado.
4. Guardar y restaurar el archivo de registros de la GPU, la EDRAM y el estado del *command processor*;
   regenerar en cada backend (D3D12, Vulkan) las cachés de texturas, *render targets* y *pipelines*.
5. Implementar `Save`/`Restore` de Timer, Enumerator, IOCompletion, Session y Socket (o rechazar el
   guardado si existen).
6. Guardar el descodificador XMA.
7. Opción de línea de comandos para arrancar un juego y restaurar un estado.
8. Un canal IPC local y autenticado para que un lanzador pida guardar/cargar y reciba confirmación.
9. Batería de pruebas por juego.

Es trabajo de desarrollo en Xenia (o su bifurcación *Canary*), no algo que NOVA pueda añadir desde
fuera. Conforme a lo pedido, **no se modificó Xenia**.
