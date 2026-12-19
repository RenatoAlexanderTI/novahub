# QR-X GPU Pressure Lab: limitaciones

Estado: 2026-12-18.

## De Windows

- **No existe una orden documentada** para sacar de la tarjeta la memoria de otro proceso. Solo se
  puede pedir memoria propia y observar qué decide Windows.
- `QueryVideoMemoryInfo` describe solo al proceso que pregunta. No hay forma documentada de leer el
  presupuesto de un juego.
- Los contadores por proceso son los del Administrador de tareas: dan bytes, no qué recursos están
  fuera. NOVA los presenta como contadores, no como residencia exacta.
- Los contadores se leen a intervalos. Un movimiento más corto que una lectura no se ve.
- Windows decide según versión, controlador, fabricante y carga. Un resultado vale para ese equipo y
  ese momento.

## De la idea

- **Presionar no equivale a abrir un juego.** Un juego que respeta su presupuesto se adapta a tener
  menos VRAM en vez de desplazar a nadie.
- Al soltar la presión, Windows puede devolver la memoria a su dueño aunque siga suspendido. Entonces
  el siguiente juego no encuentra más sitio. El informe lo mide en `still_displaced_bytes`.
- Lo desplazado va a la RAM: con 16 GB y un juego grande puede faltar memoria.
- La memoria vuelve a la tarjeta al reanudar, con tirones.

## De la evidencia

- **No está demostrado** que Windows desplace a un proceso suspendido: falta la prueba con la tarjeta
  llena.
- Un solo equipo, una sola tarjeta (NVIDIA) y pocas repeticiones.
- El juego de prueba usa búferes de Direct3D 12. Un juego real usa texturas, otros motores y otros
  API, y podría reaccionar distinto.
- No se probó con juegos reales, AMD, Intel, gráficos integrados ni varios adaptadores.
- No se provocaron un reinicio del controlador ni un bloqueo: esas protecciones están escritas, no
  ejercitadas.
- Las pruebas con tarjeta simulada verifican el código, no a Windows.

## Del producto

- El laboratorio no se distribuye con el instalador. Sin compilarlo, la sección de Ajustes lo indica.
- Solo Windows. Sin VRAM dedicada, el agente rechaza la presión.
- ETW no está integrado porque exige administrador.
- QR-X no usa el laboratorio para decidir nada. Conectarlo exige primero evidencia repetida.
- El permiso para juegos reales no tiene botón. Cambiar de permiso en la interfaz lo apaga.
