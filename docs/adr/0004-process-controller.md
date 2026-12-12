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

En la Fase 2 solo existen los tipos y la interfaz; no hay implementación activa ni botones que la
usen.
