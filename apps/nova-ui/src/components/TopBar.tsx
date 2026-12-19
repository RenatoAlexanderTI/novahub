import { useEffect, useState } from "react";
import { Gamepad2, Maximize2, Minimize2, Minus, X } from "lucide-react";
import { focusable } from "../nav";

import { play } from "../lib/sound";
import { nativePadCount, onPadPresence } from "../lib/pad";
import { useFullscreen, windowControls } from "../lib/transport";
import { useStore, type Route } from "../state/store";
import { NovaMark } from "./NovaMark";

/** Secciones principales, en el orden que recorren LB/RB. */
export const SECTIONS: { route: Route["name"]; label: string }[] = [
  { route: "home", label: "Inicio" },
  { route: "library", label: "Biblioteca" },
  { route: "quick-resume", label: "Quick Resume" },
  { route: "settings", label: "Ajustes" },
];

function useClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const id = window.setInterval(() => setNow(new Date()), 15_000);
    return () => window.clearInterval(id);
  }, []);
  return now.toLocaleTimeString("es", { hour: "2-digit", minute: "2-digit" });
}

function usePadConnected() {
  const [api, setApi] = useState(false);
  const [native, setNative] = useState(nativePadCount() > 0);
  useEffect(() => {
    const check = () => setApi(Array.from(navigator.getGamepads?.() ?? []).some((p) => p?.connected));
    check();
    window.addEventListener("gamepadconnected", check);
    window.addEventListener("gamepaddisconnected", check);
    const off = onPadPresence((n) => setNative(n > 0));
    return () => {
      off();
      window.removeEventListener("gamepadconnected", check);
      window.removeEventListener("gamepaddisconnected", check);
    };
  }, []);
  return api || native;
}

/**
 * Barra superior: marca, secciones (LB/RB con el mando), estado del sistema y reloj. Es también
 * la zona para arrastrar la ventana (sin marco).
 */
export function TopBar() {
  const { route, navigate, qr, metrics } = useStore();
  const clock = useClock();
  const pad = usePadConnected();
  const full = useFullscreen();
  const current = route.name === "game" ? "library" : route.name;
  const suspended = qr?.sessions.filter((s) => s.state === "SUSPENDED" || s.state === "SAVED").length ?? 0;
  const sys = metrics?.system;
  const ramPct = sys?.ram_total_bytes && sys.ram_available_bytes != null ? Math.round((1 - sys.ram_available_bytes / sys.ram_total_bytes) * 100) : null;
  const pressure = qr?.pressure ?? metrics?.quick_resume.pressure ?? "UNKNOWN";

  return (
    <header className="topbar" data-nav-region="topbar" data-tauri-drag-region>
      <div className="topbar__brand" data-tauri-drag-region>
        <NovaMark className="topbar__mark" />
        <span className="topbar__name">NOVA</span>
      </div>

      <nav className="tabs" aria-label="Secciones" data-nav-zone="tabs" data-nav-axis="x">
        <span className="tabs__hint only-pad" aria-hidden>
          LB
        </span>
        {SECTIONS.map((s) => (
          <button
            key={s.route}
            className="tab"
            aria-current={current === s.route ? "page" : undefined}
            onClick={() => {
              if (current !== s.route) play("section");
              navigate({ name: s.route } as Route);
            }}
            {...focusable("tab", `tab:${s.route}`)}
          >
            {s.label}
            {s.route === "quick-resume" && suspended > 0 && <span className="tab__count num">{suspended}</span>}
          </button>
        ))}
        <span className="tabs__hint only-pad" aria-hidden>
          RB
        </span>
      </nav>

      <div className="topbar__status" data-tauri-drag-region>
        <span className={`sysdot sysdot--${pressure.toLowerCase()}`} title="Memoria del sistema (medida por NOVA Agent)">
          <span className="sysdot__bar" aria-hidden>
            <span style={{ "--p": (ramPct ?? 0) / 100 } as React.CSSProperties} />
          </span>
          RAM {ramPct != null ? `${ramPct} %` : "no disponible"}
        </span>
        <Gamepad2 size={18} className={pad ? "topbar__pad is-on" : "topbar__pad"} aria-label={pad ? "Mando conectado" : "Sin mando"} />
        <span className="topbar__clock num">{clock}</span>
        {windowControls.available && (
          <span className="winctl" data-nav-zone="winctl" data-nav-axis="x">
            <button className="winbtn" aria-label="Minimizar" onClick={() => windowControls.minimize()}>
              <Minus size={16} />
            </button>
            <button
              className="winbtn"
              aria-label={full ? "Salir de pantalla completa (F11)" : "Pantalla completa (F11)"}
              title={full ? "Salir de pantalla completa (F11)" : "Pantalla completa (F11)"}
              onClick={() => void windowControls.toggleFullscreen()}
            >
              {full ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
            </button>
            <button className="winbtn winbtn--close" aria-label="Cerrar" onClick={() => windowControls.close()}>
              <X size={17} />
            </button>
          </span>
        )}
      </div>
    </header>
  );
}
