import { getPrefs } from "./prefs";
import { isTauri, onNative } from "./transport";

/** Pulsaciones que envía la capa nativa (XInput leído por NOVA HUB). */
export type PadButton = "up" | "down" | "left" | "right" | "a" | "b" | "x" | "y" | "lb" | "rb" | "lt" | "rt" | "view" | "menu";

/**
 * Mando en la interfaz. En la app de escritorio, NOVA HUB lee los mandos XInput de forma nativa
 * (la API Gamepad de WebView2 no los ve de forma fiable) y envía las pulsaciones a la ventana que
 * está delante. En el navegador (desarrollo) se usa la API Gamepad.
 */
let nativeCount = 0;
const presence = new Set<(n: number) => void>();

if (isTauri) {
  onNative<number>("nova://pad-presence", (n) => {
    nativeCount = n;
    presence.forEach((f) => f(n));
  });
  import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke<number>("pad_status"))
    .then((n) => {
      nativeCount = n;
      presence.forEach((f) => f(n));
    })
    .catch(() => {});
}

/** Mandos XInput que ve la capa nativa. */
export const nativePadCount = () => nativeCount;

export function onPadPresence(cb: (n: number) => void): () => void {
  presence.add(cb);
  return () => presence.delete(cb);
}

export function onPadPress(cb: (b: PadButton) => void): () => void {
  return onNative<PadButton>("nova://pad", cb);
}

/** Botones mantenidos (bits de XInput; LT/RT = 0x400/0x800), para capturar combinaciones. */
export function onPadState(cb: (buttons: number) => void): () => void {
  return onNative<{ buttons: number }>("nova://pad-state", (p) => cb(p.buttons));
}

/** Pulso de vibración (solo si está activado en Ajustes → Mandos y hay un mando XInput). */
export function rumble(strength = 0.35, ms = 120) {
  if (!isTauri || !getPrefs().haptics || nativeCount === 0) return;
  void import("@tauri-apps/api/core").then(({ invoke }) => invoke("pad_rumble", { strength, ms })).catch(() => {});
}
