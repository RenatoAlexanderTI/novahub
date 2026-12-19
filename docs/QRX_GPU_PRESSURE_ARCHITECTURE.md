# QR-X GPU Pressure Lab: arquitectura

Estado: 2026-12-18. Experimental y **desactivado de fábrica**. Relacionados:
[implementación](QRX_GPU_PRESSURE_IMPLEMENTATION.md), [seguridad](QRX_GPU_PRESSURE_SAFETY.md),
[mediciones](QRX_GPU_PRESSURE_BENCHMARKS.md), [limitaciones](QRX_GPU_PRESSURE_LIMITATIONS.md).

## Qué pregunta responde

Un juego suspendido por QR1 conserva su VRAM. Windows (WDDM) puede sacar de la tarjeta la memoria de
un proceso cuando otro la necesita, y devolverla después. El laboratorio mide **si eso ocurre de
verdad con un proceso suspendido**, cuánto, en cuánto tiempo y si el proceso vuelve intacto.

No libera VRAM por sí mismo ni lo promete. Windows no ofrece ninguna función documentada para pedir
«expulsa la memoria de ese otro proceso».

## Piezas

```
 Interfaz (Ajustes, Laboratorio de VRAM)
        │ IPC existente: gpu_lab_state / set_policy / run / cancel, evento gpu_lab_changed
 NOVA Agent · crates/nova-engine/src/gpu_lab.rs        nunca usa la tarjeta
        │ abre un proceso; petición y progreso en JSON por stdin/stdout
 nova-gpu-lab (apps/nova-qr-lab/src/bin/nova-gpu-lab)  DXGI, Direct3D 12, NVML
        │ usa                                   │ abre
 crates/nova-gpulab (lógica pura, probada)      nova-gpu-lab testgame (juego de prueba propio)
        │ usa
 crates/nova-memory (contadores PDH)
```

| Pieza | Responsabilidad | No hace |
|---|---|---|
| `nova-gpulab` | Límites, presión, fases, veredicto, informes | No contiene código gráfico ni abre procesos |
| `nova-gpu-lab` | Mide, reserva memoria **suya**, controla su juego de prueba | No toca procesos ajenos |
| `gpu_lab.rs` del agente | Permisos, confirmación, cancelación, historial | No suspende, reanuda ni cambia estados |
| `nova-memory` | Lee los contadores de Windows | — |

## Decisiones

**Proceso aparte, no un módulo del agente.** Un fallo del controlador gráfico termina el proceso que
lo sufre. El agente guarda las sesiones: no puede depender de la tarjeta. Al morir el proceso,
Windows recupera toda su memoria sin que nadie tenga que limpiar.

**Todo en Rust.** Se usa el crate `windows` 0.62, que ya estaba en `Cargo.lock` a través de Tauri. No
se cambió la versión de ninguna dependencia.

**No se duplica QR-X.** Los contadores por proceso ya existían en `nova-memory` y se ampliaron. La
suspensión del juego de prueba usa el `ProcessController` de `nova-restore`. El resultado se anota en
el historial de la sesión con la función que ya existía.

**La máquina de 16 estados no cambia.** Ningún camino de suspender, reanudar o cambiar de juego llama
al laboratorio.

## Modos

| Modo | Qué permite |
|---|---|
| `DISABLED` (de fábrica) | Nada. El agente ni siquiera abre el proceso |
| `PASSIVE` | Medir. El controlador de memoria que se instala en este modo rechaza cualquier reserva |
| `CONTROLLED` | Además, presión con el juego de prueba del laboratorio, confirmada cada vez |
| `CONTROLLED` con `real_games` | Además, presión mientras se **observa** un juego que el usuario ya había suspendido. Permiso aparte, sin botón en la interfaz |

## Fases de un experimento

| Fase | Etiqueta | Qué se mide |
|---|---|---|
| A | `BEFORE` | El proceso en marcha (6 s: la tarjeta tarda en estabilizar su frecuencia) |
| B | `SUSPENDED` | Suspendido y sin presión: referencia |
| C | `RAMP`, `HOLD` | Presión creciente y mantenida |
| D | `RELEASED` | Presión liberada, proceso aún suspendido |
| E | `RESUMED` | Reanudado: contenido, dispositivo y tiempos de fotograma |

## Cómo se decide el resultado

Una bajada global de VRAM **nunca** cuenta como éxito. Hacen falta cuatro cosas a la vez:

1. Baja la dedicada del proceso observado, por encima del ruido medido (mínimo 32 MB o el 5 %).
2. Su contenido sigue existiendo: la memoria asignada no baja, o sube la compartida.
3. La presión pidió más VRAM de la que estaba libre.
4. El laboratorio obtuvo VRAM que antes no estaba libre.

| Resultado | Cuándo |
|---|---|
| `SUCCESS` | Las cuatro, con el 80 % o más desplazado |
| `PARTIAL` | Desplazamiento demostrado pero menor, o sin ganancia para el laboratorio |
| `NO_EFFECT` | La VRAM del proceso no cambió |
| `INCONCLUSIVE` | No se sabe de quién era la memoria, pudo liberarla el propio proceso, o no hubo presión real |
| `ERROR` | Fallo, contenido dañado o memoria sin soltar. Prevalece sobre cualquier éxito |

La confianza es alta solo con el juego de prueba, del que se conoce cada byte. Con un proceso ajeno
nunca pasa de media.
