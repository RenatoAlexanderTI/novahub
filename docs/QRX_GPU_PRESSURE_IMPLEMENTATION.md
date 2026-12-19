# QR-X GPU Pressure Lab: implementación

Estado: 2026-12-18. [Arquitectura](QRX_GPU_PRESSURE_ARCHITECTURE.md).

## Dónde está cada cosa

| Archivo | Contenido |
|---|---|
| `crates/nova-gpulab/src/model.rs` | Modos, fases, muestra, adaptador, presupuesto |
| `crates/nova-gpulab/src/safety.rs` | `Limits`, topes, `StopReason`, `SafetyController` |
| `crates/nova-gpulab/src/pressure.rs` | Controlador de presión: rampa, mantenimiento y liberación garantizada |
| `crates/nova-gpulab/src/telemetry.rs` | `WindowsTelemetry`: une contadores, presupuesto, RAM y NVML en una muestra |
| `crates/nova-gpulab/src/verify.rs` | Fases A–E y veredicto |
| `crates/nova-gpulab/src/report.rs` | Informe JSON, CSV de muestras y `resumen.csv` |
| `crates/nova-gpulab/src/experiment.rs` | Orden del experimento |
| `crates/nova-gpulab/src/protocol.rs` | Mensajes entre el agente y el laboratorio |
| `crates/nova-gpulab/src/sim.rs`, `tests.rs` | Tarjeta **simulada**, solo en pruebas (`simulated: true`) |
| `apps/nova-qr-lab/src/bin/nova-gpu-lab/gpu.rs` | DXGI y Direct3D 12 |
| `apps/nova-qr-lab/src/bin/nova-gpu-lab/nvml.rs` | NVML opcional |
| `apps/nova-qr-lab/src/bin/nova-gpu-lab/testgame.rs` | Juego de prueba |
| `apps/nova-qr-lab/src/gpu_lab_check.rs` | Comprobación del motor del agente con el proceso real |
| `crates/nova-engine/src/gpu_lab.rs` | Integración con NOVA Agent |
| `crates/nova-memory/src/gpu.rs` | Contadores por proceso y por adaptador, separados por LUID |
| `apps/nova-ui/src/components/GpuLab.tsx` | Sección de Ajustes |

## API de Windows utilizadas

| API | Para qué | Alcance |
|---|---|---|
| `CreateDXGIFactory2`, `EnumAdapters1`, `GetDesc1`, `CheckInterfaceSupport` | Adaptadores, VRAM, LUID y controlador | Sistema |
| `IDXGIAdapter3::QueryVideoMemoryInfo` | Presupuesto y uso | **Solo el proceso que pregunta** |
| PDH `\GPU Process Memory(*)` (`Dedicated Usage`, `Shared Usage`, `Total Committed`) | Memoria de cada proceso | Por PID y LUID |
| PDH `\GPU Adapter Memory(*)` | Memoria de toda la tarjeta | Por LUID |
| `D3D12CreateDevice`, `CreateCommittedResource`, listas de copia, `ID3D12Fence` | Reservar y usar memoria propia | Propio proceso |
| `ID3D12Device1::SetResidencyPriority` | Prioridad alta a los recursos **propios** | Propio proceso |
| `ID3D12Device::GetDeviceRemovedReason` | Saber si el controlador quitó el dispositivo | Propio proceso |
| `GlobalMemoryStatusEx`, `GetPerformanceInfo` | RAM y memoria comprometida | Sistema |
| `CreateJobObjectW` con cierre al terminar | El juego de prueba no sobrevive al laboratorio | Proceso hijo propio |
| NVML (`nvml.dll` de System32, carga dinámica) | Contraste independiente; si no está, se omite | Tarjeta NVIDIA |

**ETW no está implementado.** El proveedor `Microsoft-Windows-DxgKrnl` da los movimientos de memoria
uno a uno, pero abrir esa sesión exige administrador y NOVA funciona sin él por diseño
([ADR-0003](adr/0003-nova-agent.md)). Para contrastar a mano, ver
[BENCHMARKS](QRX_GPU_PRESSURE_BENCHMARKS.md#contraste-manual-con-etw).

## Protocolo con el agente

Una línea JSON por mensaje. El agente escribe la petición y, si hace falta, `cancel`. El laboratorio
responde con `phase`, `sample`, `op`, `finished` o `failed`. El fin de su entrada estándar significa
que el agente ya no está: suelta la memoria y termina.

| Petición IPC | Efecto |
|---|---|
| `gpu_lab_state` | Política, tarjeta, límites, experimento en curso, último informe |
| `gpu_lab_set_policy` `{mode, real_games}` | Guarda los permisos en la tabla de ajustes existente, sin migración |
| `gpu_lab_run` `{mode, session_id, full_vram, confirm}` | Empieza. La presión sin `confirm` responde `CONFIRM_REQUIRED` |
| `gpu_lab_cancel` | Detiene y suelta |

## Pruebas

| Conjunto | Cuántas | Tipo |
|---|---|---|
| `nova-gpulab` | 21 | **Simuladas**: comprueban la lógica, no a Windows |
| `nova-engine` (`gpu_lab_tests`) | 6 | Simuladas: permisos, confirmación, cancelación, proceso que muere |
| `nova-memory` | 4 | Nombres de contador y separación por adaptador |
| `nova-gpu-lab` (juego de prueba) | 2 | Patrón de contenido, sin tarjeta |
| `nova-qr-lab gpu-lab` | 9 comprobaciones | **Reales**: motor del agente, proceso y tarjeta reales, datos temporales |

Que una prueba simulada dé `SUCCESS` significa que el verificador reconoce ese caso. No es evidencia
de que Windows libere VRAM.

En Linux, Clippy no ve el código de `nova-gpu-lab` (es `cfg(windows)`); lo cubren los trabajos
`windows-cross` y de Windows de la CI.

## Habilitar la integración más adelante

1. Compila el laboratorio junto al agente: `cargo build -p nova-agent -p nova-qr-lab`. No va en el
   instalador.
2. En **Ajustes, Laboratorio de VRAM**, elige **Medir y probar**.
3. Haz la prueba con el juego de prueba. Solo tiene sentido seguir si con la tarjeta llena da
   `SUCCESS` o `PARTIAL` y el contenido vuelve intacto.
4. Para observar un juego real hay que pedir el permiso aparte, a propósito sin botón:
   `gpu_lab_set_policy` con `{"mode":"CONTROLLED","real_games":true}`.
5. Suspende tú el juego desde NOVA y lanza `gpu_lab_run` con su `session_id` y `confirm: true`. El
   laboratorio no lo suspende ni lo reanuda.
6. Si los datos lo justifican, el punto donde QR-X podría usarlo es **después** de suspender un juego
   y **antes** de abrir el siguiente. No está conectado.

Para apagarlo todo: política **Desactivado**.
