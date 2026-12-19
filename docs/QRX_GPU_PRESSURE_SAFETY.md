# QR-X GPU Pressure Lab: seguridad

Estado: 2026-12-18. Código: `crates/nova-gpulab/src/safety.rs` y `pressure.rs`.

## Lo que nunca hace

- No abre, inyecta, intercepta ni modifica otros procesos. De los demás solo lee contadores públicos.
- No suspende ni reanuda juegos instalados. Solo suspende su propio juego de prueba.
- No cambia el TDR, el controlador gráfico, la energía ni ningún ajuste global de Windows.
- No usa funciones no documentadas para forzar expulsiones.
- No necesita administrador ni añade migraciones a la base de datos.

## Límites

Se comprueban **antes de cada reserva** y con cada muestra. Ante una medición que falta, se detiene.

| Límite | De fábrica | Con «Llenar la tarjeta» | Tope que no se puede superar |
|---|---|---|---|
| Memoria experimental | 2 GB | 90 % de la VRAM | 90 % de la VRAM |
| Cada reserva | 128 MB cada 200 ms | 256 MB cada 150 ms | De 16 a 512 MB |
| VRAM libre mínima | 768 MB | No se aplica | Mínimo 256 MB |
| Margen con el presupuesto | 256 MB | No se aplica | Mínimo 128 MB |
| Por encima de la VRAM libre | 0 | 1 GB | 4 GB |
| RAM y memoria comprometida libres | 2 GB | 2 GB, contando lo que irá a la RAM | Mínimo 1 GB |
| VRAM perdida por otros programas | 384 MB | 384 MB | Configurable |
| Mantener la presión | 3 s | 3 s | El tiempo máximo |
| Tiempo máximo | 30 s | 30 s | 120 s |

Con `allow_full_vram` el presupuesto no puede ser el límite: Windows lo recorta cuando la tarjeta se
llena, así que quien lo respeta no desplaza a nadie
([mediciones](QRX_GPU_PRESSURE_BENCHMARKS.md#el-presupuesto-baja-por-el-juego-suspendido)). Por eso
hay un tope propio sobre lo que estaba libre al empezar.

## Qué detiene un experimento

| Código | Motivo | Qué sigue |
|---|---|---|
| `MAX_REACHED`, `VRAM_FLOOR`, `BUDGET_MARGIN`, `OVER_FREE`, `LAB_DISPLACED` | Fin previsto | Mantiene la presión y mide |
| `RAM_LOW`, `COMMIT_LOW`, `COLLATERAL`, `TIMEOUT` | Peligro | Suelta enseguida |
| `CANCELLED`, `CONTROL_LOST` | Cancelación o agente perdido | Suelta enseguida |
| `ALLOCATION_FAILED`, `DEVICE_LOST`, `TELEMETRY_LOST` | Error | Suelta, no reintenta, informa `ERROR` |

En todos los casos la memoria se suelta y el juego de prueba se reanuda y se comprueba byte a byte.
Si no se pudiera soltar, el informe lo dice (`released: false`) y el resultado es `ERROR`.

## Si algo falla de verdad

| Fallo | Protección | Comprobado con procesos reales |
|---|---|---|
| El agente se cierra | Fin de la entrada estándar: suelta y termina | Sí, 623 ms |
| El usuario cancela | Suelta y termina | Sí, 599 ms |
| El laboratorio muere | Windows recupera su memoria; el juego de prueba termina con él (Job) | Sí, no queda ningún proceso |
| La tarjeta no responde | Espera máxima de 5 s por operación | No provocado |
| El laboratorio se bloquea | Vigilante: sin señales durante 20 s, termina el proceso | No provocado |

El agente además cancela la presión si se abre o reanuda un juego y cancela todo si Windows va a
suspenderse. No empieza con un juego en marcha ni con Quick Resume trabajando. Esto está comprobado
con un laboratorio simulado.

## Registro

Cada reserva, parada y liberación queda en `ops` del informe y en el log del agente, con
instante, bytes y error.

## Riesgo que queda

Llenar la tarjeta afecta a los programas abiertos: pueden ir a tirones unos segundos mientras Windows
mueve su memoria. Por eso ese modo está apagado, vuelve a estarlo en cada visita a Ajustes y pide confirmación.
