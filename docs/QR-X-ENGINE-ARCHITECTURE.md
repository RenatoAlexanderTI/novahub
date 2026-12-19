# NOVA QR-X Engine — arquitectura

Estado: 2026-12-18. Qué es, qué garantiza y qué no. El detalle de código está en
[QR-X-ENGINE-IMPLEMENTATION.md](QR-X-ENGINE-IMPLEMENTATION.md).

**Etiquetas de evidencia:** `[DOC-PUB]` documentación pública · `[API]` contrato de una API usada por
el código · `[OBS]` observado en este equipo o en una prueba del repositorio · `[INF]` inferencia ·
`[DESC]` desconocido. Una inferencia nunca se presenta como hecho.

## Qué problema resuelve

Windows no ofrece una forma pública de guardar en disco un proceso Win32 cualquiera y restaurarlo
después de apagar `[INF]` (no se ha encontrado ninguna API que lo haga; la ausencia no se puede
documentar). QR-X no finge lo contrario: coordina los tres mecanismos que sí existen y dice, para cada
partida, dónde está y a qué sobrevive.

| Mecanismo | Qué conserva | Cambiar de juego | Suspender Windows | Hibernar (S4) | Apagar o reiniciar |
|---|---|:-:|:-:|:-:|:-:|
| **QR1** | El mismo proceso, congelado en la RAM | Sí | Sí | Sí, ver S4 | **No** |
| **QR1 + S4** | El mismo proceso, dentro de la imagen de memoria de todo Windows | Sí | Sí | Sí, comprobado | **No** |
| **QRE** | Un estado guardado por el emulador, en un archivo verificado | Sí | Sí | Sí | Sí |
| **QR0** | Nada: NOVA sigue el juego sin congelarlo | — | — | — | — |

- QR1 **no libera la VRAM** ni la memoria comprometida `[OBS]`. Lo que baja es la RAM residente.
- S4 guarda la memoria del sistema, no la del juego `[DOC-PUB]`. No es un mecanismo por juego: es la
  hibernación de Windows con los juegos dentro.
- Que un juego gráfico vuelva bien de S4 depende del juego y del driver `[DESC]` hasta probarlo. Por
  eso existe el [protocolo de validación](QR-X-S4-VALIDATION.md).

## Capas

```
nova-ui (Tauri 2 + React)         textos y acciones; no deduce estados
        │ IPC (named pipe, JSON)
nova-agent → nova-engine
        ├─ quick_resume           sesiones: suspender, reanudar, cerrar
        ├─ recovery               transiciones de energía y reconciliación
        └─ qrx                    QR-X: une lo anterior
             ├─ inventory         copia de seguridad de las sesiones en disco
             └─ states            estados de emulador: con nombre, automáticos, copias
nova-core::qrx                    reglas puras: estados, estrategia, veredictos (sin E/S)
nova-restore                      procesos, ventanas, checkpoints, huella del entorno, emuladores
nova-database                     SQLite (migración v10)
```

`Session` es la única fuente de verdad. El estado público `QrxState` se **deriva** de ella, así que no
puede contradecirla.

## Máquina de estados

```
Discovered → Running ⇄ Suspending → Suspended ─┬─ QR1 → Resuming ──→ Running
                 ▲                              └─ QRE → Restoring → Running
                 ├── SuspendFailed       la suspensión se deshizo; el juego sigue en marcha
                 └── RecoveryRequired    el proceso vive, pero la ventana no aparece o no responde
Suspended → Lost | LostReboot | CheckpointCorrupted | EnvironmentMismatch | ResumeFailed
Running   → Closing → Closed             Incompatible: en marcha, pero NOVA no lo suspende
```

Son 16 estados. `can_transition_to` define las transiciones válidas y una prueba recorre todas las
combinaciones.

## Selección de estrategia

Una sola regla, en `select_strategy`:

1. Hay un motivo para no suspender (anticheat, preferencia, incompatibilidad confirmada) → **QR0**.
2. Hay un emulador con adaptador y está listo → **QRE**, la persistencia más fuerte disponible.
3. El emulador no está listo → **QR1**, y se explica qué falta.
4. En otro caso → **QR1**.

## Validación después de reanudar

Que el proceso exista no basta. Se observan cinco señales desde fuera del juego `[API]`: misma
identidad (PID y hora de creación), si se esperaba ventana, si está, si atiende mensajes y si la GPU
recibe trabajo 3D del proceso. El veredicto es `Healthy`, `Unconfirmed` (nada falla, pero falta una
señal), `NotResponding`, `NoWindow` o `Gone`.

**Límite:** un error del dispositivo gráfico (`DXGI_ERROR_DEVICE_REMOVED`) solo lo ve el propio juego.
NOVA no inyecta código ni intercepta DirectX, así que no puede detectarlo. Por eso imagen, sonido y
mando los confirma el usuario.

## Seguridad de los datos

- **Dos copias de las sesiones.** SQLite y un inventario con SHA-256 (actual y anterior), escrito en
  cada cambio y justo antes de hibernar. Si la base pierde una sesión con un juego congelado, se
  recupera del inventario. Solo se acepta con la misma identidad de proceso y el mismo arranque.
- **Estados en disco verificados.** Manifiesto, SHA-256 y volcado a disco antes de publicarlo. Un
  archivo dañado no se carga.
- **Huella del entorno.** Cambió el juego: se rechaza. Cambió el núcleo o PCSX2: se pide permiso.
  Cambió algo menor: se avisa.
- **Sin pérdidas silenciosas.** Restaurar otro estado guarda antes una copia del que había en pausa.
  Borrar un estado exige confirmación en el propio agente, no solo en la interfaz.

## Lo que QR-X no hace

No vuelca procesos, no inyecta DLL, no intercepta DirectX, no modifica ejecutables, no usa
`PssCaptureSnapshot` para restaurar y no cambia la configuración de energía de Windows. No contiene
código del GDKX ni de OpenEra.
