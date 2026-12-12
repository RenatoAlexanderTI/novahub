import { useState } from "react";

import { artUrl } from "../lib/transport";
import { artVersion, hasArt, nameHue } from "../lib/format";
import type { ArtworkKind, Game } from "../lib/types";

/**
 * Portada de un juego. Sin arte local, se compone una portada tipográfica con el nombre
 * real del juego: nunca una imagen inventada.
 */
export function Cover({ game, kind = "COVER", className = "" }: { game: Game; kind?: ArtworkKind; className?: string }) {
  const [failed, setFailed] = useState<ArtworkKind | null>(null);
  const art = hasArt(game, kind) && failed !== kind;
  if (art) {
    return (
      <img
        className={`cover ${className}`}
        src={artUrl(game.id, kind, artVersion(game, kind))}
        alt=""
        loading="lazy"
        decoding="async"
        draggable={false}
        onError={() => setFailed(kind)}
      />
    );
  }
  // Sin portada vertical pero con arte ancho real (cabecera o hero): se compone la portada con
  // esa imagen sobre una versión difuminada de sí misma. Sigue siendo arte real del juego.
  const wide = kind === "COVER" ? (["HEADER", "HERO"] as const).find((k) => hasArt(game, k) && failed !== k) : undefined;
  if (wide) {
    const src = artUrl(game.id, wide, artVersion(game, wide));
    return (
      <span className={`cover cover--composed ${className}`} aria-hidden>
        <img className="cover__blur" src={src} alt="" loading="lazy" decoding="async" draggable={false} />
        <img className="cover__wide" src={src} alt="" loading="lazy" decoding="async" draggable={false} onError={() => setFailed(wide)} />
        <span className="cover__name">{game.name}</span>
      </span>
    );
  }
  const hue = nameHue(game.name);
  return (
    <div className={`cover cover--type ${className}`} style={{ "--h": hue } as React.CSSProperties} aria-hidden>
      <span className="cover__title">{game.name}</span>
      <span className="cover__initial">{initials(game.name)}</span>
    </div>
  );
}

/** Iniciales para portadas diminutas (miniaturas de listas): «Valorant» → «V», «Sea of Thieves» → «ST». */
function initials(name: string): string {
  const words = name.replace(/[^\p{L}\p{N}\s]/gu, " ").split(/\s+/).filter((w) => w && !/^(of|the|de|la|el|and|y)$/i.test(w));
  return (words.length > 1 ? words[0][0] + words[1][0] : (words[0] ?? name).slice(0, 1)).toUpperCase();
}

/** Mejor imagen ancha disponible para fondos: hero → cabecera → portada. */
export function wideArt(game: Game): ArtworkKind | null {
  for (const k of ["HERO", "HEADER", "COVER"] as const) if (hasArt(game, k)) return k;
  return null;
}
