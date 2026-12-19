# QR-X GPU Pressure Lab: mediciones

Estado: 2026-12-18. Todo lo de esta página se midió en un equipo real **con procesos propios del
laboratorio**. Ningún juego instalado intervino. Las pruebas simuladas no aparecen aquí.

Equipo: NVIDIA GeForce RTX 4060 (7,8 GB de VRAM, controlador 32.0.16.2147), 16 GB de RAM, Windows 11
compilación 26300, sin administrador. Las cifras por fase son medianas.

## Resumen

| Pregunta | Respuesta |
|---|---|
| ¿Se puede medir la VRAM de un proceso suspendido? | Sí, por proceso y por tarjeta |
| ¿Suspender un proceso libera su VRAM? | **No.** La conservó entera |
| ¿La presión que respeta los límites de Windows la mueve? | **No**, hasta 7,0 GB ocupados de 7,8 |
| ¿La mueve Windows con la tarjeta llena? | **Sin medir** |
| ¿El proceso vuelve intacto tras la presión? | Sí, byte a byte, en las pruebas hechas |

**No hay evidencia de que NOVA pueda recuperar la VRAM de un juego suspendido.**

## Reserva y liberación propias

| Tamaño | Reservar | Soltar |
|---|---|---|
| 1 GB | 47 ms | 15 ms |
| 4 GB | 639 ms | 32 ms |
| 6 GB | 237 ms | 35 ms |

Con 256 MB, los contadores pasaron de 14 a 270 MB: coinciden con lo reservado. NVML siguió a los
contadores con una diferencia constante de 0,22 GB.

## Presión con un proceso suspendido

| Informe | Juego de prueba | Presión | Tarjeta al máximo | Juego durante la presión | Resultado |
|---|---|---|---|---|---|
| `gpu-1797644348918` | 1 GB | 1 GB | 3,1 GB | Sin cambios | `NO_EFFECT` |
| `gpu-1797644364174` | 2 GB | 4 GB | 7,0 GB | Sin cambios (2,01 GB) | `NO_EFFECT`, parada `VRAM_FLOOR` |
| `gpu-1797644464038` | Ninguno | 6 GB | 7,0 GB | No aplica | Control |

En todas quedaron libres al menos 768 MB. Con sitio libre, Windows no tiene por qué mover nada: este
`NO_EFFECT` **no** dice qué haría con la tarjeta llena.

### El presupuesto baja por el juego suspendido

Con la tarjeta ocupada por igual (7,0 GB), el presupuesto que Windows daba al laboratorio fue:

| Situación | Presupuesto |
|---|---|
| Al empezar | 7,02 GB |
| Al final, sin juego suspendido | 6,73 GB |
| Al final, con un juego de 2 GB suspendido | 4,67 GB |

La diferencia, 2,06 GB, coincide con la VRAM del proceso suspendido (2,01 GB). Interpretación: Windows le sigue guardando
su parte, y un juego nuevo que respete su presupuesto dispone de 2 GB menos y no desplaza a nadie. Es
una sola pareja de medidas en un solo equipo.

## Fluidez tras reanudar

Control con un juego de 2 GB y 64 MB de presión, sin desplazamiento (`gpu-1797644446506`):

| | Mediana | p95 | Máximo |
|---|---|---|---|
| Antes de suspender | 5,51 ms | 9,27 ms | 11,86 ms |
| Tras reanudar | 6,96 ms | 10,95 ms | 13,67 ms |

Los tiempos de fotograma varían mucho al cambiar la frecuencia de la tarjeta. Una diferencia de este
tamaño es el ruido de la propia suspensión y no se debe atribuir a la VRAM.

## Integración con el agente

`nova-qr-lab gpu-lab` usa el motor del agente y el proceso reales con una carpeta de datos temporal:
9 comprobaciones correctas, entre ellas cancelar a mitad de la presión y un experimento completo.

## Repetir las mediciones

```powershell
cargo build -p nova-qr-lab
```

```powershell
.\target\debug\nova-gpu-lab.exe info
```

```powershell
.\target\debug\nova-gpu-lab.exe monitor --seconds 10
```

```powershell
.\target\debug\nova-gpu-lab.exe bench --cycles 3 --max 1024
```

```powershell
.\target\debug\nova-gpu-lab.exe run --game 1024 --max 1024
```

```powershell
.\target\debug\nova-qr-lab.exe gpu-lab
```

Los informes quedan en `target/gpu-lab`: un JSON y un CSV por experimento, y `resumen.csv` con una
fila por cada uno. Los del agente, en la subcarpeta `gpu-lab` de los datos de NOVA.

## La prueba decisiva, pendiente

Llena la tarjeta durante unos segundos con el juego de prueba. **No se ha ejecutado**: guarda antes tu
trabajo y cierra juegos y editores de vídeo.

```powershell
.\target\debug\nova-gpu-lab.exe run --game 2048 --max 7000 --step 256 --allow-full-vram --over-free 1024
```

Cómo leerla:

| Resultado | Qué significa |
|---|---|
| `SUCCESS` o `PARTIAL`, contenido intacto | Windows mueve la VRAM de un suspendido. Repetir al menos 5 veces antes de seguir |
| `NO_EFFECT` con la tarjeta llena | Windows prefiere mover al que presiona. La vía no sirve en este equipo |
| Parada `COLLATERAL` | Perdieron VRAM otros programas antes que el suspendido |

Validar después con un juego real: sigue los pasos de
[IMPLEMENTATION](QRX_GPU_PRESSURE_IMPLEMENTATION.md#habilitar-la-integración-más-adelante).

### Contraste manual con ETW

Desde una consola de administrador, con las herramientas de rendimiento de Windows instaladas:

```powershell
wpr -start GPU -filemode
```

Ejecuta la prueba en otra consola y guarda el registro:

```powershell
wpr -stop gpu-lab.etl
```

GPUView o Windows Performance Analyzer muestran en él los movimientos de memoria del proceso. Este
procedimiento no se ha probado aquí.
