# QR-X — matriz de compatibilidad

Estado: 2026-12-18. Solo se marca «Sí» lo comprobado. «Simulado» significa que la lógica pasa sus
pruebas con una plataforma de mentira.

## Por tipo de juego

| Tipo | Mecanismo | Cambiar de juego | Hibernar | Apagar o reiniciar |
|---|---|---|---|---|
| Juego Win32 (D3D9 a D3D12, Vulkan, OpenGL) | QR1 | Sí, según el juego | Simulado | No es posible |
| Juego con anticheat conocido | QR0 | No se suspende | No aplica | No |
| RetroArch con un núcleo que admita estados | QRE | Simulado | Simulado | Simulado |
| PCSX2 con PINE activado | QRE | Simulado | Simulado | Simulado |
| Otros emuladores | QR1 | Como un juego Win32 | Simulado | No |

## Por juego, en este equipo

| Juego | Suspender y volver | Hibernación (S4) |
|---|---|---|
| LIMBO | 2 de 3 ciclos verificados en el registro local, anteriores a estos cambios. La pantalla negra del overlay está corregida en el código, **sin confirmar** con el juego | Sin probar |
| God of War | Suspensión completa implementada, **sin confirmar** con el juego | Sin probar |

NOVA guarda estos resultados por juego y los enseña en su ficha. Esta tabla solo los resume.

## Qué cambia al actualizar

| Qué cambió desde que se guardó | Qué hace NOVA |
|---|---|
| El juego (contenido del archivo) | No carga el estado |
| El núcleo de RetroArch o PCSX2 | Pide confirmación |
| RetroArch o un ajuste relevante | Avisa |
| Estado guardado por una versión anterior de NOVA, sin huella | Lo carga: el entorno es desconocido, no incompatible |

## Sistema

| | Estado |
|---|---|
| Windows 11 x64 | Compilado y probado con la suite |
| Windows 10 x64 | Compatible por las API usadas `[INF]`; sin probar |
| Varias GPU | Sin probar |
| HDR y pantalla completa exclusiva | Depende del juego. Existe «Activación controlada» por juego |
