import { useEffect, useState } from "react";

import { artUrl } from "../lib/transport";
import { artVersion, nameHue } from "../lib/format";
import { usePrefs } from "../lib/prefs";
import { useTint } from "../lib/tint";
import type { Game } from "../lib/types";
import { wideArt } from "./Cover";

interface Plate {
  key: string;
  src: string | null;
  /** La imagen es una portada vertical: se muestra desenfocada, no estirada. */
  cover: boolean;
  hue: number;
}

function plateFor(g: Game): Plate {
  const k = wideArt(g);
  return { key: g.id + (k ?? ""), src: k ? artUrl(g.id, k, artVersion(g, k)) : null, cover: k === "COVER", hue: nameHue(g.name) };
}

export type BackdropMode = "home" | "detail" | "soft" | "off";

/**
 * Fondo de NOVA: el arte del juego seleccionado a pantalla completa, con un fundido cruzado. En
 * Biblioteca y Quick Resume queda muy atenuado; en Ajustes no se muestra. También aplica el tinte
 * del juego a las superficies (lib/tint). Solo la placa actual es visible: una imagen que termina
 * de cargar tarde nunca sustituye a la del juego elegido después.
 */
export function Backdrop({ game, mode }: { game: Game | null; mode: BackdropMode }) {
  const prefs = usePrefs();
  const [plates, setPlates] = useState<Plate[]>([]);
  const [current, setCurrent] = useState<string | null>(null);
  const show = prefs.dynamicBackground && mode !== "off" ? game : null;
  useTint(game, prefs.dynamicBackground);

  useEffect(() => {
    const t = window.setTimeout(() => {
      if (!show) {
        setCurrent(null);
        return;
      }
      const next = plateFor(show);
      setCurrent(next.key);
      setPlates((ps) => (ps.some((p) => p.key === next.key) ? ps : [...ps.slice(-2), next]));
    }, 110); // recorrer una fila deprisa no provoca parpadeos
    return () => window.clearTimeout(t);
  }, [show]);

  return (
    <div className={`backdrop backdrop--${mode}`} aria-hidden>
      {plates.map((p) => (
        <div
          key={p.key}
          className={`backdrop__plate${p.cover ? " backdrop__plate--cover" : ""}${p.key === current ? " is-current" : ""}`}
          style={p.src ? { backgroundImage: `url("${p.src}")` } : ({ "--h": p.hue } as React.CSSProperties)}
          data-tone={p.src ? undefined : "hue"}
        />
      ))}
      <div className="backdrop__shade" />
    </div>
  );
}
