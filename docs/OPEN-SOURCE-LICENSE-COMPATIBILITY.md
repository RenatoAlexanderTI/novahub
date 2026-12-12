# Compatibilidad de licencias open source con NOVA

Fecha: 2026-12-02. **No soy abogado**: esto es un análisis técnico para decidir qué hacer y qué no;
antes de distribuir NOVA conviene una revisión legal.

## 0. Punto de partida: NOVA no tiene licencia declarada

En el repositorio no hay archivo `LICENSE` ni campo `license` en `Cargo.toml` (`[workspace.package]`)
ni en `package.json`. Sin licencia, el código es «todos los derechos reservados» por defecto. La
compatibilidad depende de cómo se vaya a distribuir NOVA, así que se analizan dos escenarios:

- **Escenario P:** NOVA cerrado o con licencia permisiva (MIT/Apache-2.0).
- **Escenario G:** NOVA bajo GPL-3.0.

Recomendación: decidir la licencia antes de integrar código de terceros. Con la arquitectura
propuesta (emuladores como procesos externos, ideas sin copiar código) **ninguna decisión de esta fase
obliga a usar GPL**.

## 1. Conceptos que se aplican

| Forma de uso | Qué implica |
|---|---|
| **Estudiar** | Leer código y documentación. Siempre permitido. |
| **Referenciar ideas** | Las ideas, algoritmos generales y APIs públicas de Windows no están protegidos por la licencia del proyecto que las usa. Se reimplementan desde la documentación oficial. |
| **Adaptar/copiar código** | El código copiado o adaptado conserva la licencia original. GPL obliga a que la obra derivada sea GPL. |
| **Dependencia enlazada** (crate, DLL) | GPL: la obra combinada debe ser GPL. LGPL: se permite enlazar desde código no GPL si el usuario puede sustituir la biblioteca. MIT/Apache: libre con aviso. |
| **Proceso externo** | Ejecutar otro programa y hablar con él por línea de comandos, sockets o archivos se considera habitualmente *agregación*, no obra derivada, si la comunicación es «a distancia» (posición de la FAQ de la FSF) [INF]. |
| **Modificar** | Hay que cumplir la licencia del original al distribuir la versión modificada. |
| **Distribuir** | Incluir el binario de otro en el instalador de NOVA exige cumplir su licencia (texto de licencia, oferta de código fuente en GPL, restricciones de EULA en software propietario). |

## 2. Tabla por proyecto

| Proyecto | Licencia | Estudiar | Referenciar ideas | Adaptar código | Dependencia | Proceso externo | Modificar | Distribuir junto a NOVA |
|---|---|---|---|---|---|---|---|---|
| Nyrna | GPL-3.0 | Sí | Sí | Solo escenario G | No aplica (Dart) | Sí, pero sin utilidad | Bajo GPL-3.0 | Solo con su licencia y código fuente |
| SuspendedNTime | MIT | Sí | Sí | **Sí**, conservando el aviso de copyright | No aplica (C#) | Sí | Sí | Sí, con aviso |
| Pavise-Game | GPL-3.0-only | Sí | Sí | Solo escenario G (exactamente GPL-3.0) | No | Sí | Bajo GPL-3.0 | Con su licencia y fuente |
| CRIU | GPL-2.0-only; `lib/` LGPL-2.1 | Sí | Sí | **No** en ningún escenario de NOVA (GPL-2.0-only no es compatible con GPL-3.0) | No aplica (Linux) | Solo en Linux | Bajo GPL-2.0 | No previsto |
| CRIU `plugins/cuda`, `plugins/amdgpu` | GPL-2.0 (árbol de CRIU) | Sí | Sí | No | No | No aplica | — | No |
| cuda-checkpoint | **Propietaria** (NVIDIA SDK EULA; ejemplos `LicenseRef-NvidiaProprietary`) | Sí (leer) | Sí | **No** | No | Solo si el usuario lo instala, en Linux | No | **No** sin revisar la EULA |
| RetroArch | GPL-3.0 | Sí | Sí | Solo escenario G | No | **Sí** — es lo que hace NOVA hoy | Bajo GPL-3.0 | Mejor no empaquetarlo: el usuario lo instala |
| `libretro.h` | MIT | Sí | Sí | Sí, con aviso | Sí | — | Sí | Sí |
| Protocolo PINE (PCSX2) | Especificación pública; servidor en PCSX2 (GPL) | Sí | Sí: implementar el protocolo desde la especificación | No copiar el servidor | Crate `pine-ipc` (MIT, según su `Cargo.toml`) [verificar antes de usar] | Sí (PCSX2 externo) | — | No empaquetar PCSX2 |
| Núcleos libretro | Cada uno con la suya (GPL, LGPL, no comerciales…) | Sí | Sí | — | — | Sí (los carga RetroArch) | — | **No** empaquetar núcleos |
| mGBA, Dolphin, PPSSPP, RPCS3, DuckStation | **No verificadas en esta fase** | Sí | Sí | No hasta leer su `LICENSE` | — | Sí, si su licencia lo permite | — | No |

Notas:
- En el escenario P, cualquier código GPL copiado obligaría a cambiar la licencia de NOVA. Por eso la
  regla del proyecto: **no copiar código antes de evaluar la licencia**.
- La GPL-2.0-only de CRIU no se puede combinar con GPL-3.0; aun en el escenario G no se podría
  incorporar su código.
- Las marcas (Xbox, Quick Resume, PlayStation, EasyAntiCheat…) no las cubren estas licencias. NOVA
  debe usarlas solo de forma descriptiva.

## 3. Dependencias actuales de NOVA (resumen)

Las dependencias de Rust del workspace (`serde`, `tokio`, `rusqlite`, `interprocess`, `uuid`,
`tracing`, `dirs`, etc.) se publican mayoritariamente con MIT o MIT/Apache-2.0 [INF: confirmar con
`cargo license` o `cargo deny` antes de una versión pública]. SQLite (incluido con `bundled`) es de
dominio público. No hay ninguna dependencia GPL en NOVA hoy.

## 4. Reglas propuestas

1. Mantener emuladores y herramientas de terceros como **procesos externos** que instala el usuario.
2. Reimplementar protocolos (RetroArch por red, PINE) desde su documentación; no copiar
   clientes/servidores GPL.
3. Si se adapta código MIT (SuspendedNTime, `libretro.h`), conservar el aviso en
   `THIRD_PARTY_NOTICES`.
4. Añadir `cargo deny` con lista de licencias permitidas antes de distribuir.
5. Decidir y declarar la licencia de NOVA.
