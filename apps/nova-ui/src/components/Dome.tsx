import { useEffect, useState } from "react";

import { artUrl } from "../lib/transport";
import { artVersion, nameHue } from "../lib/format";
import { usePrefs } from "../lib/prefs";
import type { Game } from "../lib/types";
import { wideArt } from "./Cover";

interface Plate {
  key: string;
  src: string | null;
  /** La imagen es una portada (vertical): se proyecta desenfocada, no estirada. */
  cover: boolean;
  hue: number;
}

function plateFor(g: Game): Plate {
  const k = wideArt(g);
  return { key: g.id + (k ?? ""), src: k ? artUrl(g.id, k, artVersion(g, k)) : null, cover: k === "COVER", hue: nameHue(g.name) };
}

/**
 * La cúpula del planetario: cielo profundo con la retícula celeste, y el arte del juego
 * enfocado proyectado encima con un fundido cruzado. Una imagen antigua nunca aparece después
 * de cambiar de selección (solo se muestra la placa actual; las demás se desvanecen).
 */
export function Dome({ game, mode }: { game: Game | null; mode: "hero" | "soft" | "off" }) {
  const prefs = usePrefs();
  const [plates, setPlates] = useState<Plate[]>([]);
  const [current, setCurrent] = useState<string | null>(null);
  const show = prefs.dynamicBackground && mode !== "off" ? game : null;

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
    <div className={`dome dome--${mode}`} aria-hidden>
      {plates.map((p) => (
        <div
          key={p.key}
          className={`dome__plate ${p.cover ? "dome__plate--cover" : ""} ${p.key === current ? "is-current" : "is-leaving"}`}
          style={p.src ? { backgroundImage: `url("${p.src}")` } : ({ "--h": p.hue } as React.CSSProperties)}
          data-tone={p.src ? undefined : "hue"}
        />
      ))}
      <div className="dome__shade" />
      <Graticule />
    </div>
  );
}

/**
 * Retícula celeste de un atlas estelar, vista desde dentro de la cúpula: los meridianos
 * convergen en el polo (fuera de la pantalla, arriba a la derecha) y los paralelos son círculos
 * alrededor de él. La eclíptica, algo más luminosa, cruza la parte baja: sobre ella se apoyan las
 * filas de Inicio.
 */
export function Graticule() {
  const pole = { x: 1180, y: -620 };
  const radii = [880, 1040, 1200, 1360, 1520, 1680];
  const angles = [-58, -46, -34, -22, -10, 2, 14, 26, 38];
  const R = 2600;
  return (
    <svg className="graticule" viewBox="0 0 1600 900" preserveAspectRatio="xMidYMid slice">
      {radii.map((r) => (
        <circle key={r} cx={pole.x} cy={pole.y} r={r} />
      ))}
      {angles.map((a) => {
        const rad = ((90 + a) * Math.PI) / 180;
        return <line key={a} x1={pole.x} y1={pole.y} x2={pole.x + R * Math.cos(rad)} y2={pole.y + R * Math.sin(rad)} />;
      })}
      <path className="graticule__ecliptic" d="M -60 700 C 420 600 980 560 1660 640" />
    </svg>
  );
}
