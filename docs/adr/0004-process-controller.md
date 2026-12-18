# ADR-0004 — ProcessController y suspensión con NtSuspendProcess (D3)

- **Estado:** Aceptada con modificación
- **Fecha:** 2026-12-02

## Decisión

- La suspensión se encapsula detrás de la interfaz `ProcessController` (crate `nova-restore`).
- Primera implementación **experimental**: `NtSuspendProcess` / `NtResumeProcess` (ntdll; no
  documentadas oficialmente).
- **`SuspendThread` no se usa como fallback automático en juegos reales.** Puede existir solo como
  implementación de laboratorio para aplicaciones controladas.

## Reglas de seguridad (no negociables)

1. **Primero aplicaciones controladas.** La implementación se valida con procesos de prueba propios
   (multihilo, con hijos, con ventana DX11/DX12 de prueba) antes de tocar un juego.
2. **Todo o nada.** La suspensión de un árbol de procesos es una transacción:
   - Se suspende cada proceso y se verifica que todos sus hilos quedaron suspendidos.
   - Si un proceso no se puede abrir, no se suspende por completo, aparece un hilo nuevo durante la
     operación o no se puede garantizar un estado seguro → **se cancela la operación**.
3. **Rollback.** Al cancelar se reanudan, en orden inverso, todos los procesos ya suspendidos
   (cuando sea posible) y se verifica que vuelven a responder.
4. **Resultado:** la sesión queda `Incompatible` con el motivo exacto, y el juego se marca para no
   volver a intentarlo automáticamente.
5. **Nunca** se suspenden procesos del sistema, servicios, procesos protegidos (PPL), procesos de
   anticheat ni procesos de otros usuarios.

## Interfaz prevista

```rust
pub trait ProcessController {
    fn suspend_tree(&self, tree: &ProcessTree) -> Result<SuspendReceipt, SuspendError>;
    fn resume(&self, receipt: &SuspendReceipt) -> Result<(), ResumeError>;
    fn verify_suspended(&self, tree: &ProcessTree) -> Verification;
}
```

En la Fase 2 solo existían los tipos y la interfaz.

## Estado actual (2026-12-18)

- Implementado en `nova-restore/src/process.rs` (`ProcessController` sobre `ProcessPlatform`:
  `WindowsPlatform` con `NtSuspendProcess`, `ProcfsPlatform` en Linux con SIGSTOP/SIGCONT para
  pruebas con procesos reales, y `FakePlatform`). La firma real es
  `suspend_tree(&[ProcId], trim) -> Result<SuspendReceipt, SuspendError>` y
  `resume(&SuspendReceipt) -> Result<ResumeReport, ResumeError>`; la verificación va dentro.
- La regla 4 evolucionó: el resultado de cada intento queda en un historial de compatibilidad por
  juego (`qr_compat`), que distingue fallo temporal de incompatibilidad confirmada; el usuario puede
  pedir reevaluarlo o marcar «No suspender nunca este juego».
- Las sesiones suspendidas sobreviven a la suspensión e hibernación de Windows y se comprueban por
  identidad al volver: [ADR-0008](0008-continuidad-energia-qr-s.md).
