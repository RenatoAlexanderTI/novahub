# Arquitectura: Quick Resume persistente (`PersistentSessionProvider`)

Estado: **diseño**, no implementado. Sustituye la parte persistente (QR-P/QR-E) de
`NOVA-QR2-ARCHITECTURE.md`; la suspensión nativa (QR-1) **no se toca**.

## 1. Objetivo y límites

Liberar todo lo que ocupa un juego (RAM, memoria comprometida, CPU, VRAM) **cerrando su proceso**
después de guardar un checkpoint validado, y restaurarlo más tarde en un proceso nuevo.

Solo es posible cuando el programa sabe serializarse: hoy, emuladores. Juegos nativos de Windows
siguen en QR-1 (suspensión) o QR-0. No se promete compatibilidad universal.

## 2. Interfaz

```rust
/// Un proveedor por emulador. Cada uno declara lo que puede hacer de verdad.
pub trait PersistentSessionProvider: Send + Sync {
    fn id(&self) -> &'static str;                         // "retroarch", "xbased", ...
    fn maturity(&self) -> Maturity;                       // Stable | Experimental | Prototype | Unavailable

    /// ¿Puede hacer checkpoint de este juego? Siempre con motivo.
    fn can_checkpoint(&self, game: &GameCtx) -> Capability;

    /// Comprobaciones previas: proceso vivo, juego en marcha, canal de control listo,
    /// espacio en disco suficiente para el tamaño esperado.
    fn prepare_checkpoint(&self, s: &SessionCtx) -> Result<Prepared, ProviderError>;

    /// Pide guardar y espera a que el archivo esté escrito y estable. No cierra nada.
    fn save_checkpoint(&self, s: &SessionCtx, dest: &CheckpointDir) -> Result<RawCheckpoint, ProviderError>;

    /// Valida sin tocar el proceso: tamaño, hash, cabecera/firma del formato,
    /// juego correcto, ficheros auxiliares (p. ej. blobs de xbased) presentes.
    fn validate_checkpoint(&self, m: &CheckpointManifest) -> Result<Validated, ProviderError>;

    /// Solo con un `Validated` del checkpoint actual. Cierre ordenado del emulador
    /// (comando QUIT, cierre de ventana); comprueba que el proceso desapareció.
    fn terminate_original_process(&self, s: &SessionCtx, proof: &Validated) -> Result<Terminated, ProviderError>;

    /// Arranca un proceso nuevo y carga el checkpoint.
    fn restore_checkpoint(&self, m: &CheckpointManifest) -> Result<RestoredSession, ProviderError>;

    /// Prueba de que el juego continúa: confirmación del emulador (log, respuesta IPC)
    /// y, si el proveedor puede, una comprobación de contenido.
    fn verify_restored_session(&self, s: &RestoredSession) -> Result<RestoreProof, ProviderError>;

    /// Borra un checkpoint solo si hay otro válido o el usuario lo confirma.
    fn delete_checkpoint(&self, m: &CheckpointManifest, policy: DeletePolicy) -> Result<(), ProviderError>;
}
```

`TerminateOriginalProcess` recibe un `Validated` como argumento: el compilador impide cerrar un
proceso sin un checkpoint validado.

## 3. Proveedores

| Proveedor | `can_checkpoint` | Guardar | Validar | Cerrar | Restaurar | Verificar |
|---|---|---|---|---|---|---|
| `RetroArchProvider` | Núcleo con `savestate = "true"` y sin `SINGLE_SESSION` | `SAVE_STATE` (UDP local) | Hash + log «Saving state» | `QUIT` | Proceso nuevo + `LOAD_STATE` | Log «Loading state» |
| `XbasedProvider` (experimental) | xbased instalado y juego en el modo que admite estados | `save N` por `XBASED_AUTO_CMD` (vía de depuración) | CRC de secciones por xbased; hash del `.hxs` y de `blobs/` usados | Cierre de la ventana | `xbased <imagen> loadstate=<archivo>` | `xbased.log` |
| `PCSX2Provider` (prototipo) | PINE activado | `MsgSaveState` | Hash + archivo nuevo | Cierre ordenado | `-statefile <archivo>` | Respuesta PINE + versión |
| `XemuProvider` (investigación) | Siempre «no» hasta demostrar control externo | — | — | — | — | — |
| `XeniaProvider` | Siempre «no»: guardado solo en DEBUG e incompleto | — | — | — | — | — |

Ningún proveedor usa inyección, *hooks* ni manipulación de memoria del emulador.

## 4. Ciclo de vida

```
RUNNING
  → CHECKPOINTING          (save_checkpoint)
  → CHECKPOINT_VALIDATING  (validate_checkpoint)
  → TERMINATING_ORIGINAL   (terminate_original_process; solo con Validated)
  → CHECKPOINTED           (proceso desaparecido, recursos liberados medidos)
  → RESTORING              (restore_checkpoint)
  → RESTORE_VALIDATING     (verify_restored_session)
  → RUNNING
```

Errores recuperables (nunca se pierde el checkpoint anterior):

| Falla en | Estado resultante | El juego |
|---|---|---|
| CHECKPOINTING / CHECKPOINT_VALIDATING | `RUNNING` + aviso `CHECKPOINT_FAILED` | Sigue abierto; el checkpoint nuevo se descarta, el anterior queda |
| TERMINATING_ORIGINAL (no se cierra) | `RUNNING` + aviso | Sigue abierto; el checkpoint es válido; el usuario decide |
| RESTORING / RESTORE_VALIDATING | `CHECKPOINTED` + `RESTORE_FAILED` | Se cierra el proceso nuevo si no confirmó; el checkpoint sigue |
| Manifiesto o hash no coinciden | `CORRUPT` | No se carga |
| Otra versión de emulador o núcleo | `INCOMPATIBLE` | No se carga; se ofrece la versión original |

Correspondencia con los estados actuales de NOVA: `CHECKPOINTED` = `SAVED`; los estados intermedios se
añaden al motor sin cambiar QR-1.

## 5. Almacenamiento

Dentro del directorio de datos configurado por NOVA (hoy `%LOCALAPPDATA%\NOVA`, sin rutas fijas en el
código): `checkpoints/<session-id>/<checkpoint-id>/`.

```
manifest.json
state.bin          # o el nombre del emulador (.state, .hxs, .p2s)
aux/               # ficheros auxiliares (p. ej. blobs de xbased que el estado usa)
preview.jpg        # si el emulador la genera
```

Manifiesto (los campos pedidos + los necesarios para validar):

```json
{
  "format_version": 1,
  "session_id": "…",
  "checkpoint_id": "…",
  "provider": "retroarch",
  "emulator": "RetroArch", "emulator_version": "1.18.0",
  "core": "nestopia_libretro", "core_version": "…",
  "game": "…", "game_id": "…", "game_sha256": "…",
  "executable": "C:/…/retroarch.exe",
  "state_file": "state.bin", "state_bytes": 5088, "state_sha256": "…",
  "aux_files": [{"path": "aux/…", "sha256": "…"}],
  "created_at": "…", "boot_id": "…",
  "hardware": {"gpu": "…", "driver": "…", "os_build": "…"},
  "compatibility": "validated | incompatible | unknown"
}
```

Reglas:
- Escritura en `<id>.tmp` y renombrado atómico al final.
- Un checkpoint nuevo nunca sobrescribe el anterior; el anterior se borra solo cuando el nuevo está
  validado **y** restaurado al menos una vez, o si el usuario lo pide.
- Antes de restaurar: hash del estado, de los auxiliares y del juego; versión del emulador/núcleo.

## 6. Métricas

Por sesión, antes y después de `TERMINATING_ORIGINAL`: *working set*, memoria comprometida, CPU, VRAM
dedicada y compartida (PDH en Windows). Se muestra lo **medido**; si una métrica no está disponible
se dice «no disponible», no se estima.

## 7. Seguridad

- Canales de control solo en `127.0.0.1` / tuberías locales; puertos de la configuración del
  emulador.
- Configuración del emulador por archivo añadido o línea de comandos; nunca se reescribe la del
  usuario.
- Emuladores siempre como **procesos externos** que instala el usuario (licencias GPL).
- Proveedores experimentales desactivados por defecto, con aviso en la interfaz.

## 8. Plan de integración (tras aprobar los resultados)

1. Trait y `RetroArchProvider` envolviendo el adaptador actual, sin cambiar su comportamiento.
2. Estados intermedios en el motor y manifiesto v1.
3. Prueba tras reinicio de Windows en tu PC.
4. `XbasedProvider` experimental con POC en Windows.
5. `PCSX2Provider`.
