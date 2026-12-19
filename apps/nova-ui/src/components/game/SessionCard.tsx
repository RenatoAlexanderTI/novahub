import { relative } from "../../lib/format";
import { retained } from "../../lib/qrx";
import { VISIBLE_LABEL, visibleState } from "../../lib/sessions";
import type { Game, Session } from "../../lib/types";
import { SessionMechanism } from "../qrx/Mechanism";
import { StateChip, WideArt } from "./GameCard";
import { useCard } from "./useCard";

/** Cuándo pasó lo último que importa de la sesión. */
export function sessionWhen(s: Session): string {
  if (s.state === "SUSPENDED") return `Suspendido ${relative(s.captured_at).toLowerCase()}`;
  if (s.state === "SAVED") return `Guardado ${relative(s.checkpoint?.saved_at ?? s.captured_at).toLowerCase()}`;
  if (s.state === "RUNNING") return s.last_resumed_at ? `Reanudado ${relative(s.last_resumed_at).toLowerCase()}` : `Abierto ${relative(s.launched_at).toLowerCase()}`;
  return VISIBLE_LABEL[visibleState(s)];
}

/**
 * Sesión de Quick Resume: arte, estado, cómo se conserva y cuánto retiene. `selected` marca la que
 * muestra el panel de la derecha (distinto del foco).
 */
export function SessionCard({
  session: s,
  game,
  focusKey,
  selected = false,
  autoFocus,
  onFocus,
  onActivate,
}: {
  session: Session;
  game: Game | null;
  focusKey: string;
  selected?: boolean;
  autoFocus?: boolean;
  onFocus?: () => void;
  onActivate: () => void;
}) {
  const { props, menu } = useCard({ game, session: s, focusKey, autoFocus, onFocus, onActivate });
  const vs = visibleState(s);
  const r = retained(s);
  return (
    <>
      <button {...props} className="scard" data-status={vs} data-selected={selected || undefined} aria-label={`${s.game_name}, ${VISIBLE_LABEL[vs]}`}>
        <span className="scard__art" data-art>
          <WideArt game={game} name={s.game_name} />
          <StateChip status={vs} />
        </span>
        <span className="scard__body">
          <span className="scard__top">
            <span className="scard__name">{s.game_name}</span>
            <SessionMechanism s={s} size="sm" />
          </span>
          <span className="scard__facts num">
            <span>{sessionWhen(s)}</span>
            {r.disk ? <span>{r.disk} en disco</span> : <span>RAM {r.ram}</span>}
            {!r.disk && <span>VRAM {r.vram}</span>}
            {!!s.qrx?.saved_states && (
              <span>
                {s.qrx.saved_states} {s.qrx.saved_states === 1 ? "estado guardado" : "estados guardados"}
              </span>
            )}
          </span>
        </span>
      </button>
      {menu}
    </>
  );
}
