# Validación de QR1 + hibernación (S4)

Protocolo reproducible para Windows 10 y 11 x64. **Hoy no hay ningún juego validado:** no se ha
ejecutado ninguna hibernación real con este código.

## Regla

Un juego queda **validado en este equipo** tras **cinco ciclos correctos seguidos**. Un fallo pone la
racha a cero y el juego pasa a «Falló al volver de una hibernación». Los fallos no se borran.

Un ciclo es: suspender → hibernar desde NOVA → encender → reanudar → confirmar.

## Antes de empezar

1. Guarda tu progreso dentro del juego. Si algo falla, se pierde lo no guardado.
2. Cierra lo que no quieras que hiberne: se guarda **toda** la memoria del equipo.
3. Comprueba que Windows puede hibernar:

   ```powershell
   powercfg /a
   ```

   Si «Hibernar» no aparece como disponible, NOVA lo dirá al pulsar el botón. NOVA **no** cambia la
   configuración de energía; activarla es decisión tuya.
4. Anota versión de Windows, GPU, driver y versión del juego.

## Pasos de un ciclo

1. Abre el juego desde NOVA y entra en una partida, no en un menú.
2. Suspéndelo desde el overlay (Ctrl+G).
3. Quick Resume → **Hibernar** y confirma. NOVA nunca hiberna sin esa confirmación.
4. Espera a que el equipo se apague del todo. Enciéndelo e inicia sesión.
5. Reanuda el juego desde NOVA.
6. Juega un minuto. Responde en la ficha: ¿se ve bien?, ¿se oye?, ¿responde el mando o el teclado?
7. Repite hasta cinco veces.

## Qué se registra

| Dato | Quién lo mide |
|---|---|
| PID antes y después | NOVA |
| Identidad del proceso (PID + hora de creación) | NOVA |
| Ventana presente y con respuesta | NOVA |
| Actividad 3D en la GPU | NOVA |
| RAM y VRAM antes y después | NOVA (la VRAM, según los contadores de Windows) |
| Tiempo de reanudación | NOVA |
| Juegos suspendidos a la vez | NOVA |
| Imagen, sonido, mando y nota | **Tú**, en la ficha del juego |
| Error del dispositivo gráfico | **Tú**: NOVA no puede verlo. Suele notarse como pantalla negra, imagen congelada o cierre |

Los ciclos se consultan en la ficha del juego → Prueba de hibernación → Ciclos registrados.

## Matriz mínima

| Caso | Juego | Ciclos | Resultado |
|---|---|:-:|---|
| A | LIMBO | 0 de 5 | Pendiente |
| B | God of War | 0 de 5 | Pendiente |
| C | Un juego Direct3D 11 | 0 de 5 | Pendiente |
| D | Un juego Direct3D 12 | 0 de 5 | Pendiente |
| E | Dos juegos suspendidos a la vez | 0 de 5 | Pendiente |

## Cuándo un ciclo falla

- El proceso no existe al volver, o el PID pertenece a otro proceso.
- La ventana no aparece o no responde.
- Respondes «No» a imagen, sonido o mando.
- La reanudación devuelve un error.

Si la ventana responde pero no hay actividad 3D, NOVA lo marca como «sin confirmar» y espera tu
respuesta: un menú estático puede no dibujar.

## Si algo sale mal

- **El juego no responde:** ciérralo desde NOVA. Si no basta, usa «Forzar cierre».
- **Pantalla negra:** `Win+Ctrl+Mayús+B` reinicia el driver gráfico. Anótalo como fallo.
- Registro del agente: `%LOCALAPPDATA%\NOVA`.
