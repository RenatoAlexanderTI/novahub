# ADR-0010 — QR-E de PCSX2 por PINE

Estado: aceptada · 2026-12-18

## Contexto

QR-E guarda la partida de un emulador con sus propios *save states*, cierra el emulador (libera RAM y
VRAM) y la restaura en un proceso nuevo, también después de apagar el equipo. Hasta ahora solo existía
el adaptador de RetroArch. PCSX2 (PS2) ofrece **PINE**, un protocolo local y documentado para
controlar el emulador desde fuera, y la opción `-statefile` para arrancar cargando un estado.

## Decisión

1. **Cliente PINE propio** (`nova-restore/src/emulators/pine.rs`), escrito desde la especificación
   pública. No se añade ninguna dependencia y no se copia código de PCSX2. El transporte es el
   mismo que usa el servidor: TCP `127.0.0.1:<ranura>` en Windows y socket Unix
   `$XDG_RUNTIME_DIR/pcsx2.sock[.<ranura>]` en Linux. Solo se usan órdenes de estado (`Status`,
   `ID`, `UUID`) y `SaveState`: NOVA no lee ni escribe la memoria del juego.
2. **Ranura 99** para guardar. PCSX2 muestra las ranuras 1-10, así que NOVA nunca pisa los estados
   del usuario. Al guardar, NOVA:
   - espera a que el archivo esté completo: tamaño estable y fin del directorio central del ZIP;
   - lo copia de forma atómica a la carpeta de la sesión;
   - comprueba con sha256 que la copia y el original son idénticos;
   - solo entonces retira el original y su `.backup`.
   Después entra el almacén de checkpoints (QR-P), igual que con RetroArch.
3. **Restaurar con `-statefile <copia verificada>`**, antes de los argumentos del usuario. Si PCSX2
   no puede cargar un estado al arrancar, apaga la máquina virtual y no empieza una partida nueva.
   Por eso NOVA confirma la carga cuando PINE informa de que la máquina está en marcha y el CRC y la
   serie del juego coinciden con los del estado. Si no, la sesión queda en `RESTORE_FAILED` y el
   estado se conserva.
4. **Cierre por la ventana.** PINE no tiene orden de salida. El adaptador devuelve
   `QuitRequest::CloseWindow` y el motor pide el cierre ordenado (WM_CLOSE) solo a los procesos de la
   sesión cuya identidad sigue comprobada. Nunca se termina PCSX2 a la fuerza, porque podría perderse
   lo que esté pendiente de escribirse en la tarjeta de memoria.
5. **Requisitos que explica `readiness`:** debe existir `inis/PCSX2.ini` (en modo portable o en
   «Documentos\PCSX2»), PINE debe estar activado (`[EmuCore] EnablePINE = true`, ranura
   `PINESlot`) y debe existir la imagen del juego. Si falta algo, se usa QR1 (suspensión en
   memoria) y se explica qué falta.

Cambios en la interfaz común: `launch_spec` recibe el estado que se va a restaurar
(`Option<&SavedState>`), y `request_quit` devuelve `QuitRequest`.

## Alternativas descartadas

- **`MsgLoadState` tras arrancar:** PINE responde al encolar la orden y no confirma si la carga
  terminó. `-statefile` sí da una señal clara, porque si la carga falla la máquina virtual se apaga.
- **Usar la ranura 1-10 del usuario:** podría sobrescribir sus partidas.
- **Terminar el proceso después de guardar:** riesgo para la tarjeta de memoria.
- **Simular teclas (F1/F3):** no es verificable y depende del foco.

## Consecuencias

- Si «Confirmar apagado» está activo, PCSX2 pregunta antes de cerrarse. NOVA avisa de que el estado
  se guardó pero PCSX2 sigue abierto.
- Los estados de PCSX2 dependen de su versión. Si se actualiza PCSX2 entre guardar y restaurar,
  puede rechazar el estado; NOVA informa del fallo y conserva el estado.
- La BIOS de PS2 no es redistribuible: hace falta una instalación de PCSX2 completa del usuario.
- **Validación:** probado contra un PCSX2 simulado que implementa PINE con el mismo formato y punto
  de conexión, mediante pruebas unitarias, la prueba del motor de extremo a extremo y
  `nova-qr-lab qre-pcsx2`. **Falta probarlo con PCSX2 real** en Windows: el formato exacto de los
  nombres de los estados, el apagado de la máquina virtual si falla la carga al arrancar y el cierre
  con WM_CLOSE.
