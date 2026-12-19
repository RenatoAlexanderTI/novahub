import { useEffect, useRef, useState, type ReactNode } from "react";

import { focusable, inputMode } from "../../nav";
import type { Game, Session } from "../../lib/types";
import { GameMenu } from "./GameMenu";

/**
 * Comportamiento común de cualquier tarjeta de juego (portada, ficha de Inicio, sesión): un solo
 * botón navegable, selección al pasar el ratón por encima y opciones con X o clic derecho. Cada
 * tarjeta solo decide su aspecto. El elemento con `data-art` es el que el menú y la transición
 * toman como referencia.
 */
export function useCard({
  game,
  session,
  focusKey,
  autoFocus,
  ring,
  options = true,
  onFocus,
  onActivate,
}: {
  game: Game | null;
  session?: Session | null;
  focusKey: string;
  autoFocus?: boolean;
  /** Selector del hijo que rodea el anillo (por defecto, la tarjeta entera). */
  ring?: string;
  options?: boolean;
  onFocus?: () => void;
  onActivate: () => void;
}): { props: React.ButtonHTMLAttributes<HTMLButtonElement> & { ref: React.Ref<HTMLButtonElement> }; menu: ReactNode } {
  const ref = useRef<HTMLButtonElement>(null);
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const withMenu = options && !!game;
  const openMenu = () => setAnchor((ref.current?.querySelector("[data-art]") ?? ref.current)!.getBoundingClientRect());

  useEffect(() => {
    const el = ref.current;
    if (!el || !withMenu) return;
    const onOptions = (e: Event) => {
      e.preventDefault();
      openMenu();
    };
    el.addEventListener("nova-options", onOptions);
    return () => el.removeEventListener("nova-options", onOptions);
  }, [withMenu]);

  return {
    props: {
      ref,
      type: "button",
      onFocus,
      onClick: onActivate,
      onMouseEnter: () => {
        // Con ratón, pasar por encima selecciona; con mando no se toca el foco.
        if (inputMode() === "mouse" && document.activeElement !== ref.current) ref.current?.focus({ preventScroll: true });
      },
      onContextMenu: (e) => {
        if (!withMenu) return;
        e.preventDefault();
        ref.current?.focus({ preventScroll: true });
        openMenu();
      },
      ...focusable("card", focusKey, { autoFocus, options: withMenu, ring }),
    },
    menu: anchor && game ? <GameMenu game={game} session={session ?? null} anchor={anchor} onClose={() => setAnchor(null)} /> : null,
  };
}
