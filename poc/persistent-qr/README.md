# POC aislada: Quick Resume persistente

No forma parte de NOVA ni la modifica. Resultados y análisis en `docs/PERSISTENT-QUICK-RESUME-POC.md`.

- `gen_rom.py` — genera una ROM de NES propia con un contador de fotogramas en RAM.
- `poc_cycle.py` — ciclo guardar → validar → cerrar → medir → restaurar → verificar, comparado con
  la suspensión nativa. Solo Linux (métricas de `/proc`).
- `results/` — datos de la ejecución del 2026-12-02 (5 ciclos) y un manifiesto de ejemplo.

```
python3 -I gen_rom.py counter.nes
python3 -I poc_cycle.py /usr/bin/retroarch <ruta>/nestopia_libretro.so counter.nes salida 5
```
