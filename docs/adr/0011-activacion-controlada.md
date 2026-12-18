# ADR-0011 — Modo de compatibilidad de foco y overlay por juego («Activación controlada»)

Estado: aceptada · 2026-12-18

## Contexto

La directiva (§5.3) pide «un modo de compatibilidad para juegos que no toleren la activación de
ventanas externas». El Switcher y NOVA HUB son ventanas propias de Tauri. Con el atajo (Ctrl+G o la
combinación del mando) aparecen «siempre encima» y con foco sobre el juego en marcha. Casi todos
los juegos lo toleran, sobre todo en ventana o en pantalla completa sin bordes. Algunos no:

- en **pantalla completa exclusiva**, perder el foco frente a otra ventana obliga a Windows a
  cambiar de modo, y algunos juegos pierden el dispositivo gráfico, muestran pantalla negra al
  volver o se cuelgan;
- ese cambio de modo puede tardar más que la confirmación de primer plano de 0,4 s
  (`QUICK-RESUME-FOCUS.md`, §5), y NOVA mostraba «Activo en segundo plano» aunque el juego acabara
  volviendo.

## Decisión

Un modo por juego, guardado en `qr.window.<juego>`. Se cambia con `qr_set_window_mode {game_id,
mode}` y se consulta en `qr_game_compat.window_mode`. En la interfaz aparece en la ficha del juego,
dentro de Quick Resume, como «Activación controlada».

| | Estándar (por defecto) | Activación controlada |
|---|---|---|
| Atajo con el juego en primer plano | La capa de NOVA aparece encima | NOVA pide al juego que se minimice (`ShowWindowAsync(SW_MINIMIZE)`), espera hasta 1,5 s a que lo procese y después muestra la capa |
| Suspender (QR1) | Minimizar y ocultar de Alt+Tab | Solo minimizar, sin ocultar (menos cambios en su ventana) |
| Confirmar el primer plano al volver | 0,4 s | 3 s (cambio de modo de la pantalla completa exclusiva) |

Reglas:

- Solo se minimizan las ventanas del juego: sin dueño, en Alt+Tab y de los procesos de la sesión
  cuya identidad (PID y hora de creación) se comprueba en ese momento. Nunca se tocan ventanas de
  otros programas.
- La espera tiene límite. Si el juego no procesa la orden (por ejemplo, porque está ocupado), la
  capa de NOVA aparece igual.
- Si hay una operación de procesos en curso (cambiar de juego, suspender), no se espera a que
  termine: la capa aparece al momento.
- Al volver al juego (B o Esc en el Switcher, «Ir al juego»), el camino es el de siempre: restaurar
  y pedir el primer plano con `SetForegroundWindow`, ahora con más tiempo para confirmarlo.
- Sin inyección de código, sin ganchos de DirectX y sin tocar anticheats: solo mensajes de ventana
  estándar de Windows.
- NOVA no activa el modo por su cuenta. Lo elige el usuario para cada juego.

## Alternativas descartadas

- **Mostrar el Switcher sin activarlo** (`WS_EX_NOACTIVATE`): el teclado seguiría yendo al juego y
  los botones del mando llegarían a la vez al juego y al Switcher.
- **Detectar la pantalla completa exclusiva y aplicar el modo solo:** Windows no expone de forma
  fiable si un juego usa el modo exclusivo o el modo sin bordes con optimizaciones de pantalla
  completa. Una heurística por tamaño de ventana trataría igual a los juegos sin bordes, que no lo
  necesitan.
- **Quitar el «siempre encima» del Switcher:** el Switcher quedaría detrás de juegos que se ponen
  ellos mismos encima.

## Consecuencias

- Con «Activación controlada», el Switcher aparece sobre el escritorio y no sobre la imagen del
  juego, y tarda en aparecer lo que tarde el juego en minimizarse (como mucho 1,5 s).
- **Validación:**
  - probado con una plataforma de ventanas simulada (solo se minimiza el juego; una ventana que
    no responde no bloquea; con un primer plano concedido tarde, el modo estándar no lo confirma y
    el controlado sí);
  - probado en el motor con procesos reales en Linux y en la interfaz contra el agente real (E2E);
  - **falta en Windows real** con un juego en pantalla completa exclusiva y con
    `nova-qr-lab overlay`.
