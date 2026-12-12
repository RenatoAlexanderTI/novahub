import { useSyncExternalStore } from "react";

/**
 * Familia de mando para los glifos (solo cambia cómo se dibujan, nunca qué hace cada botón).
 *
 * - `xbox`: letras A/B/X/Y (XInput y la mayoría de mandos de PC). Es lo predeterminado: la capa
 *   nativa de NOVA lee XInput y XInput no dice el fabricante.
 * - `playstation`: cruz/círculo/cuadrado/triángulo cuando la API Gamepad informa un mando de Sony
 *   (fabricante 054c), p. ej. un DualSense que Windows o Steam Input exponen.
 * - `generic`: otros mandos con disposición estándar (letras, sin colores de marca).
 *
 * El botón inferior se llama siempre «A» en el código: el glifo se adapta, el binding no.
 */
export type PadStyle = "xbox" | "playstation" | "generic";

let current: PadStyle = "xbox";
const subs = new Set<() => void>();

export function styleFromId(id: string): PadStyle {
  const s = id.toLowerCase();
  if (/054c|sony|dualsense|dualshock|wireless controller/.test(s)) return "playstation";
  if (/045e|xbox|xinput/.test(s)) return "xbox";
  return s ? "generic" : "xbox";
}

export function setPadStyle(s: PadStyle) {
  if (s === current) return;
  current = s;
  document.documentElement.dataset.padstyle = s;
  subs.forEach((f) => f());
}

export function usePadStyle(): PadStyle {
  return useSyncExternalStore(
    (cb) => {
      subs.add(cb);
      return () => subs.delete(cb);
    },
    () => current,
  );
}

/** Detecta la familia con la API Gamepad (si el navegador la expone); si no, queda «xbox». */
export function watchPadStyle(): () => void {
  const check = () => {
    const pad = (navigator.getGamepads?.() ?? []).find((p) => p && p.connected);
    if (pad) setPadStyle(styleFromId(pad.id));
  };
  window.addEventListener("gamepadconnected", check);
  check();
  return () => window.removeEventListener("gamepadconnected", check);
}
