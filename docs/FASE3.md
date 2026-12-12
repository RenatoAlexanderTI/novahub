# NOVA HUB — Fase 3: Game Switcher y Quick Resume

Estado al 2026-12-02. Este documento registra la auditoría inicial, lo construido en cada etapa,
cómo se verificó y qué sigue limitado. Nada de lo que aparece como «verificado» se probó con datos
simulados: las pruebas usan procesos reales (copias de `sleep`, `nova-testgame`) y RetroArch real.

## 1. Auditoría inicial

| Área | Estado encontrado | Acción |
|---|---|---|
| Biblioteca, Steam, juegos personalizados | Funcional y verificado en Windows (13/13) | Sin cambios de dominio |
| `nova-restore` | ProcessController transaccional, preflight, árbol de procesos y plataforma Windows ya escritos (etapa previa), verificados con procesos reales en Linux | Se integran en el motor |
| Sesiones | Solo tipos; ningún código creaba sesiones; sin estados `LAUNCHING`/`ENDED` | Motor completo (etapa 2) |
| QR-E | Adaptador RetroArch sin guardado real conseguido | Causa encontrada y corregida (etapa 4) |
| Switcher | Inexistente | Atajo global, ventana, UI (etapa 5) |
| Agente | Se cerraba a los 30 s sin clientes | No se cierra con sesiones vivas |

## 2. Lo construido

### Etapa 2 — Motor de sesiones (`crates/nova-engine/src/quick_resume.rs`)

- Estados: `LAUNCHING → RUNNING ⇄ CAPTURING → SUSPENDED/SAVED ⇄ RESTORING → RUNNING`, con
  `FAILED` (`LOST`, `LOST_REBOOT`, `RESTORE_FAILED`, `CORRUPT`) y `ENDED`.
- Niveles: `QR1` (memoria), `QRE` (save state de emulador), `QR0` (sin Quick Resume: se sigue,
  nunca se suspende).
- Identificadores únicos, historial `session_events` con cada transición y su motivo.
- Migración v2 (columnas nuevas, índice «una sesión viva por juego» que incluye `LAUNCHING`).
- Lanzamiento con seguimiento: proceso raíz propio o carpeta de instalación, hasta 3 minutos. Las
  carpetas compartidas (`System32`, `/usr/bin`, `Program Files`, la carpeta personal…) nunca se usan
  para identificar procesos.
- Vigilante cada 2 s (sin coste si no hay sesiones vivas): juego cerrado → `ENDED`; proceso
  suspendido terminado → «Sesión perdida»; estado QR-E borrado o alterado → «Error de recuperación».
- Reconciliación al arrancar el agente: reinicio de Windows → `LOST_REBOOT`; procesos vivos → la
  sesión sigue recuperable; operación interrumpida → se reanuda lo que NOVA dejó congelado.
- Juego activo: el último proceso de juego visto en primer plano.
- Operaciones serializadas (nunca dos a la vez): lanzar, suspender, reanudar, cambiar, cerrar,
  descartar. Cerrar exige confirmación y es ordenado (`WM_CLOSE`), nunca `TerminateProcess`.
- Limpieza: sesiones terminadas de más de 7 días; su carpeta solo se borra si no contiene estados.
- El agente no se cierra solo mientras haya sesiones vivas.

### Etapa 3 — QR-1

- Árbol del juego → preflight (anticheat en carpeta y en procesos, proceso elevado, acceso
  denegado, árbol demasiado grande, límite, presión de memoria) → minimizar ventanas → suspender
  (`NtSuspendProcess`, todo o nada, verificación hilo a hilo, sin procesos nuevos) → recortar
  working set → registrar RAM residente liberada **medida**, memoria comprometida y VRAM dedicada.
- Si la suspensión es incompleta o insegura: rollback, el juego sigue en marcha y queda marcado
  como no compatible (se recuerda por juego; «Volver a evaluar» lo olvida).
- Reanudar: mismo PID + misma hora de creación, verificación de hilos contra la línea base,
  ventana al frente y comprobación de que responde (`SendMessageTimeout`).

### Etapa 4 — QR-E (RetroArch)

Hallazgos reales con RetroArch 1.18 (documentados en el adaptador):

1. **«Core does not support save states»** no era un fallo del núcleo: RetroArch solo guarda si
   encuentra la ficha `.info` del núcleo con `savestate = "true"` **y** el núcleo está en
   `libretro_directory`. `readiness` lo comprueba y explica cómo arreglarlo.
2. `--appendconfig` + `config_save_on_exit` activo **escribe los valores de NOVA en el
   `retroarch.cfg` del usuario**. NOVA desactiva el guardado al salir durante la sesión (efecto
   documentado: los cambios de ajustes hechos en esa partida no se guardan).
3. `--entryslot` no deja constancia verificable de la carga y `0` no es válido. NOVA carga con el
   comando `LOAD_STATE` una vez el juego está en marcha y **confirma** la línea
   `[State]: Loading state "<archivo>"` en el registro de la sesión. Sin esa línea: error, nunca
   «restaurado».

Flujo: guardar (`SAVE_STATE`) → esperar archivo estable → SHA-256 → cerrar el emulador (libera RAM
y VRAM de verdad) → `SAVED` (sobrevive a reinicios). Restaurar: verificar huella → abrir RetroArch
aislado → `LOAD_STATE` → confirmación en el registro. Huella distinta → «Error de recuperación», no
se carga. Emuladores sin interfaz verificable (Dolphin, PCSX2, DuckStation, PPSSPP) no tienen QR-E:
usan QR-1 como cualquier programa.

### Etapa 5 — Switcher

- **Atajo global** en NOVA Agent con `RegisterHotKey` (sin ganchos de teclado): `Ctrl+Alt+Espacio`
  por defecto, configurable en Ajustes. Se rechazan combinaciones reservadas (Alt+Tab, Win+G…) y
  sin modificador; si otra aplicación ya lo usa se informa y se mantiene el anterior.
- Al pulsarlo, el agente cede el primer plano (`AllowSetForegroundWindow`) y avisa a la interfaz;
  si no hay interfaz abierta, la abre con `--switcher` (solo el Switcher, sin la ventana principal).
- Tauri: ventana `switcher` transparente, siempre encima, fuera de la barra de tareas; se oculta al
  perder el foco. La ventana principal se oculta al cerrarla (NOVA queda en la bandeja: Abrir NOVA ·
  Mostrar Switcher · Salir de la interfaz). Instancia única.
- UI: filas **Ahora** (juego activo), **Quick Resume** (sesiones), **Biblioteca** (juegos
  instalados recientes) con portadas, estados visibles (Jugando, Suspendiendo, Suspendido,
  Reanudando, Iniciando, No compatible, Sesión perdida, Error de recuperación), detalle del foco con
  cifras medidas, confirmaciones (QR-0, cerrar, descartar), teclado (flechas, Enter, Supr, Esc),
  ratón y mando (A, B, Y). Sonidos opcionales (desactivados por defecto). Animaciones solo de
  opacidad/transform, respetando «reducir movimiento».
- Vista Quick Resume con sesiones reales, acciones, historial y memoria; Biblioteca y Quick Resume
  siguen separadas (la biblioteca solo muestra el indicador).

### Etapa 6 — Recursos

- RAM, memoria comprometida, presión (normal/alta/crítica) en Switcher, vista y preflight.
- VRAM dedicada con contadores PDH (`GPU Process Memory`, `GPU Adapter Memory`): total del sistema y
  del juego al suspender. Si Windows no los ofrece se muestra «no disponible».
- Límite de sesiones en memoria configurable 1–3 (por defecto 1).

## 3. Verificación

| Prueba | Dónde | Resultado |
|---|---|---|
| `cargo test --workspace` (61 pruebas) | Linux | OK |
| Motor con procesos reales: lanzar, cambiar, volver (mismo PID), límite, sesión perdida, cerrar, historial | Linux (`qr_tests.rs`) | OK |
| Reinicio de NOVA con sesión suspendida viva; reinicio de Windows → `LOST_REBOOT` | Linux | OK |
| QR-0: nunca se suspende; cambiar exige confirmación | Linux | OK |
| QR-E RetroArch real: guardar, cerrar, nuevo proceso, carga confirmada, huella alterada rechazada, `retroarch.cfg` intacto | Linux (lab 9/9 + motor) | OK |
| Switcher en navegador contra el agente real (cambio real con confirmación QR-0) | Linux | OK |
| Tipos para Windows (`--cfg nova_check_windows`) y clippy sin avisos | Linux | OK |
| QR-1 con NtSuspendProcess (`nova-qr-lab qr1`): árbol, 16/16 hilos suspendidos en 66 ms, 409 MB de RAM residente liberada medida, latido congelado, mismo PID al reanudar, csrss rechazado | **Windows 11, RTX 4060** | 13/13 OK |
| VRAM dedicada por PDH | Windows | OK (2,0 GB en uso medidos) |
| Atajo global | Windows | Detecta el conflicto: otra aplicación usa `Ctrl+Alt+Espacio` |
| Motor completo (`nova-qr-lab engine`): lanzar, cambiar (410 MB liberados medidos), latido congelado mientras corre el otro, volver con el mismo PID y el contador intacto, límite, reinicio de NOVA con sesión viva, sesión perdida, historial | Windows | 15/15 OK |
| Juego real con anticheat abierto (Fortnite), revisión de solo lectura (`scripts\inspect-game.ps1`) | Windows | Bloqueado por dos señales independientes: carpeta `EasyAntiCheat` y `FortniteClient-Win64-Shipping_EAC_EOS.exe` en su árbol → QR-0, nunca se suspende ni se piden permisos de suspensión |

### Fallos encontrados en Windows y corregidos

1. **conhost.exe como «proceso nuevo».** Windows crea un `conhost.exe` hijo de cada programa de
   consola. La verificación «ningún proceso nuevo durante la suspensión» lo tomaba como nuevo y
   cancelaba (con rollback correcto). Ahora solo cuenta un proceso creado después de empezar.
2. **Anticheat siempre activo bloqueaba todo.** Vanguard (desde el arranque) y el servicio de EAC
   de otro juego estaban en marcha, y NOVA marcaba cualquier juego como no compatible. Ahora el
   anticheat en ejecución solo cuenta si pertenece al árbol del juego o arrancó después que él;
   además siguen las firmas de la carpeta y los juegos en `…\Riot Games\…` (Vanguard) quedan
   bloqueados por ruta.
3. **Sesión perdida con procesos auxiliares vivos.** Si se terminaba el proceso principal de un
   juego suspendido pero quedaba un auxiliar, la sesión seguía «Suspendido». Ahora la sesión se
   marca perdida cuando muere el proceso principal.
4. El script de verificación esperaba indefinidamente si un proceso de prueba quedaba vivo y perdía
   el código de salida del laboratorio; ahora usa tiempo máximo, conserva el código y limpia.

## 4. Procedimiento con juegos reales (Windows)

Antes: `scripts\verify-qr.ps1` debe terminar sin fallos.

1. `npm run tauri:dev` en `apps\nova-ui`. Comprueba en Ajustes → Quick Resume que el atajo
   aparece como activo.
2. Juego A sin anticheat y sin conexión obligatoria (p. ej. Geometry Dash o Sifu): ábrelo **desde
   NOVA**. En Quick Resume debe aparecer «Jugando».
3. Juega 1 minuto, pulsa `Ctrl+Alt+Espacio`, elige el juego B en Biblioteca. A debe pasar a
   «Suspendido» con la RAM liberada medida.
4. Con B en marcha, vuelve con el Switcher a A: debe reanudarse donde estaba, sin pantalla de carga
   ni proceso nuevo (el PID en el historial es el mismo).
5. Un juego con anticheat (p. ej. Diablo IV) debe abrirse normal y mostrarse «No compatible»; al
   cambiar desde él, NOVA pide confirmación y no lo suspende.
6. Reinicia Windows con un juego suspendido: al volver, la sesión aparece como «Sesión perdida»
   explicando el reinicio.

Juegos en pantalla completa exclusiva: Windows los minimiza al mostrar el Switcher; es el
comportamiento esperado. Si un juego no se recupera bien de una suspensión, NOVA lo marca como no
compatible y no vuelve a suspenderlo.

## 5. Limitaciones conocidas

- QR-1 no sobrevive a reinicios, al cierre del juego ni al fin de su proceso (por diseño, ADR-0002).
- La VRAM no se libera al suspender; la memoria comprometida tampoco.
- El atajo de mando global (abrir el Switcher desde el mando) no está implementado: el botón Xbox
  lo reserva Windows. Dentro del Switcher el mando funciona.
- La detección del juego activo se basa en la ventana en primer plano; juegos sin ventana propia
  (consolas) usan la sesión iniciada más recientemente.
- Juegos lanzados por URI sin carpeta de instalación conocida se abren sin Quick Resume (NOVA no
  puede identificar su proceso con seguridad).
- QR-E solo con RetroArch; requiere comandos de red activados y la ficha del núcleo.
- `Ctrl+Alt+Espacio` está ocupado por otra aplicación en el PC de pruebas; hasta liberarlo, el
  Switcher se abre desde la bandeja o se puede cambiar el atajo (Ajustes o `-Hotkey`).
- Un anticheat que arranca *antes* que el propio juego y sin firma en su carpeta no se detecta
  por proceso (se detecta si el juego lo trae en su carpeta, que es lo habitual).
