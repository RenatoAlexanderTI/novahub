# Hoja de ruta de prototipos QR-P

Fecha: 2026-12-02. Prototipos pequeños, cada uno con un criterio de éxito comprobable. Ninguno
requiere drivers, inyección, privilegios de administrador ni tocar juegos con anticheat. Nada de esto
está implementado todavía.

Recordatorio: «QR-P» significa **estado en disco con integridad verificada que un adaptador carga en
un proceso nuevo con confirmación**. Para juegos nativos sin cooperación no existe (ver
`QUICK-RESUME-TECHNICAL-FEASIBILITY.md`).

| # | Prototipo | Dónde se prueba | Depende de | Prioridad |
|---|---|---|---|---|
| P0 | QR-E RetroArch (hecho) | Linux, 9/9 ×2 | — | Hecho |
| P1 | Sonda de capacidades (solo lectura) | Windows (tu PC) | — | Alta |
| P2 | QR-P de RetroArch tras reiniciar Windows | Windows | P0 | Alta |
| P3 | Adaptador PINE para PCSX2 | Windows con PCSX2 | Interfaz `ResumeAdapter` | **Implementado** (ADR-0010); falta validarlo con PCSX2 real |
| P4 | Manifiesto de checkpoint e `INCOMPATIBLE` | Linux + Windows | P2 | Media |
| P5 | Interfaz `ResumeAdapter` y refactor sin cambio de comportamiento | Linux + Windows | — | Media |
| P6 | Estudio de memoria con dos juegos reales (profunda vs ligera vs prioridad de memoria) | Windows | — | Alta |
| P7 | mGBA por script / Dolphin solo carga | Windows | P5 | Baja |
| P8 | (Solo investigación) CRIU + cuda-checkpoint | Otro equipo Linux con NVIDIA | — | Opcional, no integrable |

---

## P1 — Sonda de capacidades
- **Objetivo:** clasificar cada juego de la biblioteca (QR-0/QR-1/QR-E) con el motivo, sin modificar
  nada.
- **Entrada:** carpeta de instalación, procesos en marcha, perfil de emulador.
- **Salida:** `CapabilityReport` (ver arquitectura §2.1) en JSON.
- **Seguridad:** si hay señal de anticheat, no se abren handles del proceso.
- **Éxito:** en tu PC, Fortnite → QR-0 (EAC); un juego de Steam sin anticheat → QR-1; RetroArch con
  núcleo con save states → QR-E; un núcleo sin `savestate` → QR-1. Cero escrituras (comprobado
  comparando la carpeta de datos antes y después).

## P2 — QR-P de RetroArch tras reiniciar Windows
- **Objetivo:** demostrar persistencia real.
- **Procedimiento:** jugar → cambiar (guardar y cerrar) → reiniciar Windows → abrir NOVA → volver.
- **Éxito:** la sesión aparece como «Guardado (emulador)», el hash coincide, RetroArch confirma la carga
  en el log, la partida continúa donde estaba. Con el archivo alterado a mano: `CORRUPT`, no se carga.

## P3 — Adaptador PINE (PCSX2)

> **Estado:** implementado según [ADR-0010](adr/0010-pcsx2-pine.md). La confirmación de carga
> elegida es «máquina virtual en marcha tras `-statefile` + mismo CRC y serie» (PCSX2 apaga la
> máquina si no puede cargar el estado al arrancar). Pendiente: prueba con PCSX2 real
> (`nova-qr-lab qre-pcsx2`).

- **Requisitos:** PCSX2 instalado por el usuario con el servidor PINE activado (ranura 28011).
- **Procedimiento:** conectar por TCP local; `MsgVersion`, `MsgTitle`/`MsgID` para comprobar que es el
  juego esperado; `MsgSaveState(slot)`; esperar al archivo de estado y calcular hash; cerrar PCSX2 a
  petición del usuario; abrir de nuevo con el juego; `MsgLoadState(slot)`.
- **Éxito:** respuesta `IPC_OK` + archivo nuevo con hash estable + confirmación de carga observable
  (p. ej. cambio del contador de fotogramas o lectura de una dirección de memoria del juego antes y
  después). Si no hay confirmación verificable, el adaptador se queda en «no listo».
- **Riesgo:** formato del estado dependiente de la versión de PCSX2 (documentado por PCSX2) → guardar
  la versión en el manifiesto.

## P4 — Manifiesto e incompatibilidad
- **Éxito:** cambiar la versión del núcleo o del emulador produce `INCOMPATIBLE` sin cargar; restaurar
  la versión original vuelve a permitir la carga.

## P5 — Interfaz `ResumeAdapter`
- **Objetivo:** mover QR-1 y QR-E detrás del trait sin cambiar comportamiento.
- **Éxito:** todas las pruebas actuales (`cargo test`, `nova-qr-lab qr1/engine/qre`) dan el mismo
  resultado antes y después.

## P6 — Estudio de memoria con juegos reales
- **Objetivo:** cifras reales para tu PC.
- **Procedimiento:** dos juegos de Steam sin anticheat; para cada modo (ligera, profunda y, como
  hipótesis, prioridad de memoria baja) medir durante 5 minutos: *working set*, commit, VRAM
  dedicada y compartida, tiempo hasta «operativo» al volver.
- **Éxito:** tabla con medias y peores casos; decidir el modo por defecto con datos.

## P7 — Otros emuladores
- mGBA: script Lua que el usuario carga; NOVA habla con él por socket local.
- Dolphin: solo carga al arrancar (`-s`); se etiqueta «solo carga», nunca QR-E completo.

## P8 — CRIU + cuda-checkpoint (solo investigación)
- En un equipo Linux con GPU NVIDIA y permisos de root, reproducir el ejemplo `counter.cu` del
  repositorio de NVIDIA. Sirve para documentar, **no** se integra en NOVA y no se ejecuta en tu PC
  (WSL2 no documentado).

---

## Criterios para no avanzar

- Un prototipo que necesite inyección, drivers, privilegios elevados o tocar anticheat se cancela.
- Un adaptador sin confirmación verificable de la carga no se activa.
- Ninguna interfaz muestra «Guardado» si el adaptador no superó P2/P4.
