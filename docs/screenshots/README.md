# Capturas de revisión — Fase 2

Datos de prueba: una instalación de Steam simulada (manifiestos `.acf` reales en formato, sin
juegos instalados de verdad y sin arte) y tres juegos personalizados. Las portadas que se ven son
las **portadas tipográficas** que NOVA genera cuando no hay arte local. Con tu Steam real aparecerán
las portadas de `appcache/librarycache`.

- `home-*`, `library-*`, `detail*`, `quick-resume`, `settings`, `add-script`: UI en Chromium contra
  el agente real (vía `nova-devbridge`), a 1440×900 (tamaño inicial) y 1100×680 (mínimo).
- `tauri-app-linux.png`: la aplicación Tauri real ejecutándose (Linux, Xvfb).
