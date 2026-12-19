# NOVA QR-X Engine — implementación

Estado: 2026-12-18. Arquitectura: [QR-X-ENGINE-ARCHITECTURE.md](QR-X-ENGINE-ARCHITECTURE.md).

## Dónde está cada cosa

| Archivo | Contenido |
|---|---|
| `crates/nova-core/src/qrx.rs` | `QrxState`, `QrxFault`, `Persistence`, `select_strategy`, `assess_health`, `s4_summary`. Sin E/S |
| `crates/nova-engine/src/qrx/mod.rs` | Vista QR-X de cada sesión, validación al reanudar, ciclos S4, entorno |
| `crates/nova-engine/src/qrx/inventory.rs` | Inventario con SHA-256 y copia anterior |
| `crates/nova-engine/src/qrx/states.rs` | Estados con nombre, automáticos y copias de seguridad |
| `crates/nova-restore/src/environment.rs` | Huella del juego, del núcleo y del emulador |
| `crates/nova-restore/src/checkpoint.rs` | Manifiesto v2 (lee v1) y escritura duradera |
| `crates/nova-database/src/{migrations,qrx}.rs` | Migración v10 y sus consultas |
| `crates/nova-ipc/src/protocol.rs` | Peticiones y evento `qrx_changed` |

## Base de datos (migración v10, solo añade)

- `sessions.qrx_fault`: aviso de la última operación (`SUSPEND_FAILED`, `RECOVERY_REQUIRED`).
- `s4_cycles`: un registro por ciclo de hibernación, con sus medidas en `data_json`.
- `saved_states`: estados de emulador con nombre, automáticos (`AUTO`) y copias (`BACKUP`).

## Peticiones IPC

| Petición | Qué hace |
|---|---|
| `qrx_game` | Mecanismo, persistencia, ciclos, estados guardados y autoguardado de un juego |
| `s4_confirm` | Registra si imagen, sonido y mando funcionan tras hibernar |
| `session_accept_environment` | Acepta un cambio de núcleo o emulador. No carga nada |
| `state_save`, `state_restore`, `state_rename`, `state_delete` | Estados guardados de un emulador |
| `qre_set_autosave` | 0, 5, 10, 15, 30 o 60 minutos; desactivado de fábrica |

Errores que la interfaz trata de forma especial: `ENVIRONMENT_MISMATCH`, `CONFIRM_STATE_DELETE` y
`CONFIRM_HIBERNATE`. El resto se muestra tal cual. Otros códigos: `CHECKPOINT_CORRUPT`,
`QRE_SAVE_FAILED`, `QRE_NOT_READY`, `UNSUPPORTED`, `INVALID_STATE`, `INVALID_INPUT`, `NOT_FOUND`.

## Flujos

**Suspender.** Si algo falla, los procesos vuelven a su estado anterior, la sesión sigue en marcha y
queda el aviso `SUSPEND_FAILED`.

**Reanudar (QR1).** Se comprueba la identidad del proceso, se descongela, se restaura la ventana y se
valida durante un máximo de 6 s. Un veredicto malo deja `RECOVERY_REQUIRED`: el juego **no** se cierra.

**Restaurar (QRE).** Archivo íntegro → entorno compatible o aceptado → copia del estado actual → abrir
el emulador con el estado.

**Hibernar.** NOVA escribe el inventario, pide la hibernación a Windows y, al volver, abre un ciclo por
cada juego congelado. Solo cuentan las hibernaciones pedidas desde NOVA en los 120 s anteriores; una
suspensión normal no suma ciclos.

## Retención

Tres automáticos y cinco copias por juego. Los estados con nombre no se borran nunca solos.

## Qué está probado y cómo

Todas las pruebas de QR-X usan una **plataforma simulada**: procesos, ventanas e hibernación son
dobles de prueba. Demuestran la lógica, no que un juego concreto vuelva bien.

| Comprobación | Resultado (2026-12-18, Windows 11) |
|---|---|
| `cargo test --workspace --exclude nova-hub` | 246 correctas, 0 fallos |
| `cargo clippy` con `nova_check_windows`, `--all-targets` | Sin avisos |
| `cargo fmt --check` | Correcto |
| `cargo check -p nova-hub` | Compila |
| `npm run build` | Compila |

Cobertura por área: transiciones de estado y estrategia (`nova-core`); migración y consultas
(`nova-database`); manifiestos, integridad y huella (`nova-restore`); ciclos S4, reinicio, inventario,
suspensión fallida, estados con nombre, entorno cambiado y archivo dañado (`nova-engine/src/qrx/tests.rs`);
y que todo método y evento que usa la interfaz existe en el agente (`nova-ipc`).

**Sin probar:** juegos reales con este código, hibernación real, RetroArch y PCSX2 reales con los
estados con nombre. `qr_tests.rs` solo se ejecuta en Linux (CI).

## Limitaciones conocidas

- La VRAM de un juego suspendido no se puede liberar.
- Los errores del dispositivo gráfico no son observables desde fuera.
- Un juego nativo no sobrevive a apagar ni a reiniciar, tampoco con Inicio rápido.
- Una hibernación iniciada desde Windows conserva el juego, pero no suma un ciclo de validación.
