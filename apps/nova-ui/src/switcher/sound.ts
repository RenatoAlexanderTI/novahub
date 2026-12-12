// Sonidos del Switcher: los mismos efectos y preferencias que la ventana principal
// (NOVA Sound, en Ajustes). Esta capa solo traduce los momentos del Switcher a efectos.

import { play } from "../lib/sound";

export const sound = {
  open: () => play("sw-open"),
  close: () => play("sw-close"),
  select: () => play("confirm"),
  switchGame: () => play("game-switch"),
  home: () => play("home-return"),
  error: () => play("transition-error"),
};
