import { LayoutGrid } from "lucide-react";

import { Cover } from "../Cover";
import { focusable } from "../../nav";
import { STATUS_LABEL, gameStatus } from "../../lib/sessions";
import type { Game, Session } from "../../lib/types";
import { StateChip, TypeCover, WideArt } from "./GameCard";
import { useCard } from "./useCard";

/**
 * Ficha de la fila de Inicio. En reposo es un cuadrado con la portada; la ficha elegida (`lead`) se
 * abre a 16:9 y muestra el arte panorámico. Es el único elemento de NOVA que cambia de tamaño al
 * recorrerlo: la fila cuenta dónde estás sin leer nada.
 */
export function HomeTile({
  game,
  session,
  name,
  lead,
  autoFocus,
  focusKey,
  onFocus,
  onActivate,
}: {
  game: Game | null;
  session: Session | null;
  name: string;
  lead: boolean;
  autoFocus?: boolean;
  focusKey: string;
  onFocus: () => void;
  onActivate: () => void;
}) {
  const { props, menu } = useCard({ game, session, focusKey, autoFocus, onFocus, onActivate });
  const status = gameStatus(game, session);
  return (
    <>
      <button {...props} className="htile" data-lead={lead || undefined} data-art aria-label={`${name}, ${STATUS_LABEL[status]}`}>
        <span className="htile__square" aria-hidden>
          {game ? <Cover game={game} /> : <TypeCover name={name} />}
        </span>
        <span className="htile__wide" aria-hidden>
          <WideArt game={game} name={name} />
        </span>
        {session && <StateChip status={status} />}
      </button>
      {menu}
    </>
  );
}

/** Última ficha de la fila: toda la biblioteca. */
export function LibraryTile({ count, onActivate }: { count: number; onActivate: () => void }) {
  return (
    <button type="button" className="htile htile--more" onClick={onActivate} {...focusable("card", "home:library")}>
      <LayoutGrid aria-hidden />
      <span className="htile__more-title">Toda la biblioteca</span>
      <span className="htile__more-count num">{count} juegos</span>
    </button>
  );
}
