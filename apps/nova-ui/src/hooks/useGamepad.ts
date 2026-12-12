import { useEffect } from "react";
import { activate, cancelModal, move, openOptions, setInputMode } from "../nav";
import { nativePadCount, onPadPress, type PadButton } from "../lib/pad";

/**
 * Mando: cruceta/stick → flechas, A → activar, B → volver, X → opciones del elemento enfocado
 * (`nova-options`) o, si no tiene, acción contextual de la vista (`nova-context`), Y → acción secundaria (`nova-secondary`), LB/RB → sección anterior/siguiente
 * (`nova-tab`), LT/RT → una pantalla arriba/abajo (`nova-page`), Menu → Switcher (`nova-menu`),
 * View → Inicio (`nova-view`). El botón Xbox lo reserva Windows (Game Bar).
 *
 * Fuente principal: XInput nativo de NOVA HUB (`nova://pad`), que funciona aunque WebView2 no
 * exponga el mando. Respaldo: la API Gamepad (navegador en desarrollo, o mandos que WebView2 sí
 * ve y XInput no), solo si la capa nativa no ve ningún mando. Mientras Ajustes → Mandos escucha
 * una combinación (`data-capture="on"`), el mando no navega.
 */
export function useGamepad(onBack: () => void) {
  useEffect(() => {
    const root = document.documentElement;
    const act = (b: PadButton) => {
      if (root.dataset.capture === "on") return;
      setInputMode("pad");
      const emit = (name: string, detail?: number) => window.dispatchEvent(new CustomEvent(name, { detail }));
      switch (b) {
        case "up":
          return void move("u");
        case "down":
          return void move("d");
        case "left":
          return void move("l");
        case "right":
          return void move("r");
        case "a":
          return activate();
        case "b":
          if (!cancelModal()) onBack();
          return;
        case "x":
          // Opciones del elemento enfocado (portadas); si no tiene, la acción contextual de la vista.
          if (!openOptions()) emit("nova-context");
          return;
        case "y":
          return emit("nova-secondary");
        case "lb":
          return emit("nova-tab", -1);
        case "rb":
          return emit("nova-tab", 1);
        case "lt":
          return emit("nova-page", -1);
        case "rt":
          return emit("nova-page", 1);
        case "view":
          return emit("nova-view");
        case "menu":
          return emit("nova-menu");
      }
    };
    const offNative = onPadPress(act);
    // Desarrollo en el navegador: simular el mando en pruebas automáticas.
    if (!("__TAURI_INTERNALS__" in window)) (window as unknown as { __novaPad: typeof act }).__novaPad = act;

    // ── Respaldo: API Gamepad ────────────────────────────────────────────────────────────
    let raf = 0;
    let last: Record<string, number> = {};
    const REPEAT_MS = 180;
    const loop = (t: number) => {
      raf = 0;
      if (nativePadCount() > 0) return; // la capa nativa ya envía las pulsaciones
      if (!document.hasFocus()) return;
      const pad = (navigator.getGamepads?.() ?? []).find((p) => p && p.connected);
      if (!pad) return;
      const ax = pad.axes[0] ?? 0;
      const ay = pad.axes[1] ?? 0;
      const btn = (i: number) => pad.buttons[i]?.pressed ?? false;
      const dirs: [PadButton, boolean][] = [
        ["up", btn(12) || ay < -0.6],
        ["down", btn(13) || ay > 0.6],
        ["left", btn(14) || ax < -0.6],
        ["right", btn(15) || ax > 0.6],
      ];
      for (const [b, on] of dirs) {
        if (on && t - (last[b] ?? 0) > REPEAT_MS) {
          last[b] = t;
          act(b);
        } else if (!on) last[b] = 0;
      }
      const edge = (b: PadButton, on: boolean) => {
        if (on && !last[b]) act(b);
        last[b] = on ? 1 : 0;
      };
      edge("a", btn(0));
      edge("b", btn(1));
      edge("x", btn(2));
      edge("y", btn(3));
      edge("lb", btn(4));
      edge("rb", btn(5));
      edge("lt", (pad.buttons[6]?.value ?? 0) > 0.5);
      edge("rt", (pad.buttons[7]?.value ?? 0) > 0.5);
      edge("view", btn(8));
      edge("menu", btn(9));
      schedule();
    };
    const schedule = () => {
      if (!raf) raf = requestAnimationFrame(loop);
    };
    window.addEventListener("gamepadconnected", schedule);
    window.addEventListener("focus", schedule);
    schedule();
    return () => {
      offNative();
      cancelAnimationFrame(raf);
      last = {};
      window.removeEventListener("gamepadconnected", schedule);
      window.removeEventListener("focus", schedule);
    };
  }, [onBack]);
}
