# NOVA HUB — Fase 4: Game Switcher 2.0

Estado al 2026-12-02. Objetivo: acercarse a Xbox Quick Resume con lo que Windows permite de
verdad, sin aparentar capacidades que el sistema no tiene.

## 1. Informe de viabilidad (Windows 11)

| Técnica | ¿Sirve? | Qué hace realmente | Uso en NOVA |
|---|---|---|---|
| `NtSuspendProcess` | Sí | Congela todos los hilos. No toca la memoria. | Base de QR-1 (ya verificada: 13/13 y 15/15 en tu PC). |
| `EmptyWorkingSet` / `SetProcessWorkingSetSizeEx(-1,-1)` | Sí | Saca las páginas de la RAM física del proceso a la lista de modificadas/standby. Windows las comprime (Memory Compression) o las escribe en el archivo de paginación en segundo plano, y las devuelve al reanudar. | **Suspensión profunda** (activada por defecto, desactivable). Se mide antes de minimizar y después del recorte. |
| Lista standby / compresión de memoria | Indirecto | Gestionadas por Windows. Un proceso externo no debe vaciarlas (afectaría a todo el sistema). | No se tocan. |
| Archivo de paginación | Indirecto | Lo usa Windows al recortar. | No se manipula. |
| Memoria comprometida | **No reducible desde fuera** | Es memoria reservada por el propio juego; solo el juego puede liberarla. | Se mide y es el límite principal de cuántos juegos pueden quedar suspendidos. |
| `PssCaptureSnapshot` | **No** | Captura un clon para diagnóstico/volcados. No existe API para restaurar un proceso a partir de él. | Descartado. |
| VRAM (DX11/DX12/Vulkan, WDDM 2.x) | **No liberable desde fuera** | Los recursos GPU pertenecen al proceso. En DX12 el presupuesto lo gestiona la propia aplicación; bajo presión, Windows puede desplazar asignaciones a memoria del sistema («GPU compartida»). Sin inyección no hay forma de pedir a otro proceso que libere VRAM. | Se mide (dedicada y compartida por proceso, PDH). Si Windows desplaza VRAM, se muestra como «desplazada», nunca como «liberada». |
| `QueryVideoMemoryInfo` (presupuesto DXGI) | Solo para el propio proceso | Informa el presupuesto de la app que lo llama. | Contadores PDH en su lugar. |
| Checkpoint/restore de procesos (estilo CRIU) | **No existe en Windows** | — | Descartado. |
| Máquinas virtuales | No para juegos | Sin GPU completa ni anticheat, rendimiento inaceptable. | Descartado. |
| Save states de emulador | Sí, por adaptador | Guardado y carga verificables. | QR-E (RetroArch, verificado). |
| Soporte cooperativo del juego | Solo si el juego expone una API | Ningún juego de tu biblioteca lo hace. | Arquitectura de adaptadores lista; sin adaptadores inventados. |

Conclusión: la memoria **física** de un juego suspendido sí se puede reducir de forma segura; su
memoria **comprometida** y su **VRAM** no, mientras el proceso exista. Por eso varias sesiones
dependen sobre todo del margen de memoria comprometida, y QR-E (que cierra el emulador) es lo único
que libera todo.

## 2. Problema A: el primer Ctrl+G no mostraba el Switcher

Causa raíz (dos carreras):
1. La ventana se mostraba y se emitía `switcher://open` antes de que React registrara su escucha:
   el evento se perdía y quedaba una capa transparente vacía encima.
2. Al recibir el foco, WebView2 lo pasa a su ventana hija y Windows informa «la ventana perdió el
   foco»: el Switcher se ocultaba al instante.

Solución (sin retardos ni pulsaciones automáticas):
- La ventana se crea al iniciar NOVA para precargar su página.
- React registra sus escuchas y después llama a `switcher_ready`; la capa nativa solo muestra la
  ventana cuando React está listo, y si el atajo llegó antes, la abre en ese momento.
- Si la página se recarga, deja de estar lista hasta confirmarlo de nuevo.
- La pérdida de foco solo oculta el Switcher si el primer plano pertenece a otra aplicación
  (`GetForegroundWindow` + `GetAncestor`).

## 3. Suspensión inteligente QR-1

1. Árbol de procesos, compatibilidad (anticheat por carpeta y por procesos ligados al juego).
2. Memoria: RAM residente medida **antes de minimizar** (Windows recorta algo al minimizar, lo que
   antes ocultaba parte de la reducción real), memoria comprometida, VRAM dedicada y GPU compartida.
3. Política de recursos (§4). 4. Suspensión transaccional. 5. Recorte (si «profunda»).
6. RAM residente después, medida. 7. Registro de tiempos y cifras por sesión y por juego.

## 4. Varias sesiones: política dinámica

- **Automático** (por defecto): se permite suspender otro juego si queda margen de memoria
  comprometida para el juego siguiente: lo que ese juego **midió** en partidas anteriores (pico
  observado), o una reserva de seguridad de 3 GB si aún no hay mediciones, más 1,5 GB de margen.
  Reanudar un juego ya suspendido no necesita reserva. Techo de seguridad: 8 sesiones.
- **Manual**: límite fijo de 1 a 4 (Ajustes).
- El margen solo se aplica donde el sistema impone el límite de memoria comprometida (Windows).
- Presión crítica con juegos suspendidos → aviso una vez por episodio, sugiriendo cerrar el más
  antiguo. **NOVA nunca cierra juegos sin permiso.**
- Ninguna cifra se estima: las reservas son márgenes de política declarados como tales.

## 5. Tiempo de reanudación

Se mide desde la petición hasta que el juego está **operativo**:
- hilos reanudados y verificados (línea base),
- ventana al frente y respondiendo (`SendMessageTimeout`),
- **renderizado detectado**: el motor 3D de la GPU vuelve a registrar trabajo del juego
  (contador PDH `GPU Engine … engtype_3D`, sin tocar el proceso).

Límite de comprobación: 6 s. Si no hay renderizado (juego en pausa o menú estático) se informa.
Audio: no verificable desde fuera sin interfaces COM de sesiones de audio; no se afirma.
Cada reanudación queda en `qr_measurements` y la UI muestra la mediana por juego.

## 6. Estados

| Pedido | NOVA |
|---|---|
| Running | `RUNNING` |
| Suspending / Checkpointing | `CAPTURING` (QR-1 / QR-E) |
| Suspended | `SUSPENDED` |
| Checkpointed | `SAVED` (QR-E) |
| Resuming / Restoring | `RESTORING` |
| Lost | `FAILED` + `LOST` / `LOST_REBOOT` |
| Failed | `FAILED` + `RESTORE_FAILED` / `CORRUPT` |
| Incompatible | nivel `QR0` (se sigue, nunca se suspende) |

## 7. Pruebas

| Prueba | Dónde | Resultado |
|---|---|---|
| Dos juegos suspendidos a la vez, cambiar entre ellos, tiempos medidos, límite manual | Linux, procesos reales | OK |
| Agente real + Switcher con 2 suspendidos y 1 en marcha | Linux, navegador | OK |
| `cargo test --workspace` (63), clippy, tipos de Windows | Linux | OK |
| Primer Ctrl+G, dos juegos de Steam suspendidos, tiempos reales, VRAM | **Windows** | Pendiente (`scripts\verify-qr.ps1` + prueba manual) |
| Presión de VRAM, reinicio de Windows con varias sesiones | Windows | Pendiente (procedimiento en §8) |

## 8. Procedimiento con tus juegos

1. `npm run dev:browser` y déjalo abierto.
2. Abre Geometry Dash desde NOVA. Pulsa **Ctrl+G una sola vez**: debe aparecer el Switcher.
3. Abre Sifu desde el Switcher → Geometry Dash queda «Suspendido».
4. Con Sifu en marcha, Ctrl+G → abre un tercer juego → Sifu también queda suspendido (2 a la vez,
   si el margen medido lo permite; si no, NOVA explica las cifras).
5. Vuelve a cada uno desde el Switcher y anota el «vuelve en…»; en Quick Resume → Detalles
   técnicos están la RAM liberada, la VRAM retenida y los tiempos.
