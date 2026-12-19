import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import "@fontsource-variable/archivo/wdth.css";
import "@fontsource-variable/geist/wght.css";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/components.css";
import "./styles/app.css";
import "./styles/views.css";
import "./styles/shell.css";
import "./styles/qrx.css";
import "./styles/gpulab.css";
import "./styles/focus.css";

import { App } from "./App";
import { watchPadStyle } from "./lib/padStyle";
import { applyPrefs, getPrefs } from "./lib/prefs";
import { play, preloadSounds } from "./lib/sound";
import { StoreProvider } from "./state/store";
import { TransitionProvider } from "./state/transition";
import { SwitcherApp } from "./switcher/SwitcherApp";

// La misma página sirve dos ventanas: la principal y el Switcher (`?view=switcher`).
const isSwitcher = new URLSearchParams(window.location.search).get("view") === "switcher";
if (isSwitcher) {
  import("./styles/switcher.css");
  document.documentElement.classList.add("is-switcher");
}

// Preferencias de este equipo (acento, movimiento, densidad) y efectos de sonido precargados.
applyPrefs();
// Familia del mando para los glifos (A/B/X/Y o cruz/círculo/cuadrado/triángulo).
watchPadStyle();
void preloadSounds().then(() => {
  // Sonido de inicio solo en la ventana principal, una vez por arranque de la interfaz.
  if (!isSwitcher && getPrefs().sound.startup && !sessionStorage.getItem("nova.started")) {
    sessionStorage.setItem("nova.started", "1");
    play("startup");
  }
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {isSwitcher ? (
      <SwitcherApp />
    ) : (
      <StoreProvider>
        <TransitionProvider>
          <App />
        </TransitionProvider>
      </StoreProvider>
    )}
  </StrictMode>,
);
