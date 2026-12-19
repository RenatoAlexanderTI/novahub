// La luz del juego: un color sacado de su arte que tiñe muy levemente las superficies de NOVA.
//
// Se calcula en el propio equipo con la imagen local que ya se muestra (un lienzo de 28×28): el
// tono que más pesa, contando más los píxeles con color que los grises. Solo se usa como tinte de
// fondos, nunca como color de texto, así que el contraste no depende de la imagen.

import { useEffect } from "react";

import { artVersion, hasArt, nameHue } from "./format";
import { artUrl } from "./transport";
import type { ArtworkKind, Game } from "./types";

const SIZE = 28;
const BUCKETS = 18;
const cache = new Map<string, string>();

function hslOf(r: number, g: number, b: number): [number, number, number] {
  const max = Math.max(r, g, b) / 255;
  const min = Math.min(r, g, b) / 255;
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return [0, 0, l];
  const s = d / (1 - Math.abs(2 * l - 1));
  const R = r / 255;
  const G = g / 255;
  const B = b / 255;
  const h = max === R ? ((G - B) / d) % 6 : max === G ? (B - R) / d + 2 : (R - G) / d + 4;
  return [(h * 60 + 360) % 360, Math.min(1, s), l];
}

/** Tono dominante de unos píxeles RGBA. `null`: imagen sin color (blanco y negro). */
export function dominant(px: Uint8ClampedArray): { h: number; s: number } | null {
  const weight = new Float64Array(BUCKETS);
  const x = new Float64Array(BUCKETS);
  const y = new Float64Array(BUCKETS);
  const sat = new Float64Array(BUCKETS);
  let total = 0;
  for (let i = 0; i < px.length; i += 4) {
    if (px[i + 3] < 128) continue;
    const [h, s, l] = hslOf(px[i], px[i + 1], px[i + 2]);
    total++;
    // Ni negro ni blanco quemado: ahí el tono no significa nada.
    const w = s * Math.max(0, 1 - Math.abs(l - 0.45) * 2.1);
    if (w < 0.04) continue;
    const b = Math.floor((h / 360) * BUCKETS) % BUCKETS;
    weight[b] += w;
    x[b] += w * Math.cos((h * Math.PI) / 180);
    y[b] += w * Math.sin((h * Math.PI) / 180);
    sat[b] += w * s;
  }
  let best = -1;
  for (let i = 0; i < BUCKETS; i++) if (best < 0 || weight[i] > weight[best]) best = i;
  if (!total || weight[best] / total < 0.015) return null;
  return { h: (Math.atan2(y[best], x[best]) * 180) / Math.PI, s: sat[best] / weight[best] };
}

/** Color de tinte: luminosidad fija y croma acotado, para que ningún juego vuelva chillona la interfaz. */
function toCss(c: { h: number; s: number } | null): string {
  if (!c) return "#3d4443";
  return `hsl(${Math.round((c.h + 360) % 360)} ${Math.round(22 + c.s * 40)}% 36%)`;
}

function kindFor(g: Game): ArtworkKind | null {
  for (const k of ["HERO", "HEADER", "COVER"] as const) if (hasArt(g, k)) return k;
  return null;
}

export async function tintOf(g: Game): Promise<string> {
  const kind = kindFor(g);
  const fallback = `hsl(${nameHue(g.name)} 30% 34%)`;
  if (!kind) return fallback;
  const src = artUrl(g.id, kind, artVersion(g, kind));
  const hit = cache.get(src);
  if (hit) return hit;
  let css = fallback;
  try {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.decoding = "async";
    img.src = src;
    await img.decode();
    const c = document.createElement("canvas");
    c.width = c.height = SIZE;
    const ctx = c.getContext("2d", { willReadFrequently: true });
    if (ctx) {
      ctx.drawImage(img, 0, 0, SIZE, SIZE);
      css = toCss(dominant(ctx.getImageData(0, 0, SIZE, SIZE).data));
    }
  } catch {
    // Sin permiso de lectura o imagen rota: se queda el tono del nombre. Es solo un tinte.
  }
  cache.set(src, css);
  return css;
}

/** Aplica al documento el tinte del juego. Sin juego, vuelve al grafito de NOVA. */
export function useTint(game: Game | null | undefined, enabled = true) {
  useEffect(() => {
    const root = document.documentElement;
    if (!enabled || !game) {
      root.style.removeProperty("--tint");
      return;
    }
    let cancelled = false;
    // Al recorrer una fila deprisa no se calcula cada portada por la que se pasa.
    const t = window.setTimeout(() => {
      void tintOf(game).then((c) => !cancelled && root.style.setProperty("--tint", c));
    }, 140);
    return () => {
      cancelled = true;
      window.clearTimeout(t);
    };
  }, [game, enabled]);
}
