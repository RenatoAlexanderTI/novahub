import { useState } from "react";
import { Lock } from "lucide-react";

import { Cover, wideArt } from "../Cover";
import { SourceBadge } from "../SourceBadge";
import { anticheatOf, artVersion, hasArt, installText } from "../../lib/format";
import { CHIP_STATES, STATUS_LABEL, gameStatus } from "../../lib/sessions";
import { artUrl } from "../../lib/transport";
import type { Game, Session } from "../../lib/types";
import { useCard } from "./useCard";

/**
 * Portada 2:3 de NOVA (Biblioteca y filas de Inicio): arte, estado real encima si lo hay, nombre y
 * plataforma debajo. El anillo de foco rodea el arte.
 */
export function GameCard({
  game,
  session,
  name,
  meta,
  platform = false,
  focusKey,
  autoFocus,
  onFocus,
  onActivate,
  options = true,
}: {
  game: Game | null;
  session?: Session | null;
  name: string;
  /** Línea bajo el nombre (cuándo, cuánto…). */
  meta?: string;
  /** Muestra la plataforma bajo el nombre. */
  platform?: boolean;
  focusKey: string;
  autoFocus?: boolean;
  onFocus?: () => void;
  onActivate: () => void;
  options?: boolean;
}) {
  const { props, menu } = useCard({ game, session, focusKey, autoFocus, ring: ".gcard__art", options, onFocus, onActivate });
  const status = gameStatus(game, session);
  const chip = CHIP_STATES.includes(status);
  // Estado de instalación sobre la portada (solo sin sesión: la sesión manda).
  const inst = game?.install_state ?? "INSTALLED";
  const showInstall = !!game && !chip && (inst !== "INSTALLED" || !!game.install_requested_at);
  const busy = inst === "INSTALLING" || inst === "UPDATING";
  const blocked = game ? anticheatOf(game).length > 0 : false;

  return (
    <>
      <button {...props} className="gcard" data-status={status} data-install={inst} aria-label={`${name}, ${showInstall && game ? installText(game) : STATUS_LABEL[status]}`}>
        <span className="gcard__art" data-art>
          {game ? <Cover game={game} /> : <TypeCover name={name} />}
          {chip && <StateChip status={status} />}
          {showInstall && game && <span className={`gstate gstate--${inst.toLowerCase()}`}>{installText(game)}</span>}
          {busy && game && (
            <span className="gprogress" aria-hidden data-indeterminate={game.progress == null || undefined}>
              <span className="gprogress__bar" style={{ "--p": (game.progress ?? 0) / 100 } as React.CSSProperties} />
            </span>
          )}
          {blocked && (
            <span className="gcard__lock" title="Quick Resume no disponible: anticheat">
              <Lock size={13} />
            </span>
          )}
        </span>
        <span className="gcard__body">
          <span className="gcard__name">{name}</span>
          {(platform || meta) && (
            <span className="gcard__meta">
              {platform && game && <SourceBadge source={game.display_source} />}
              {meta && <span className="gcard__when">{meta}</span>}
            </span>
          )}
        </span>
      </button>
      {menu}
    </>
  );
}

export function StateChip({ status }: { status: keyof typeof STATUS_LABEL }) {
  return (
    <span className={`chip chip--${status}`}>
      <span className="chip__dot" aria-hidden />
      {STATUS_LABEL[status]}
    </span>
  );
}

export function TypeCover({ name }: { name: string }) {
  return (
    <span className="cover cover--type" style={{ "--h": 160 } as React.CSSProperties}>
      <span className="cover__title">{name}</span>
    </span>
  );
}

/** Arte panorámico (hero → cabecera) con el logotipo encima; sin arte ancho, la portada compuesta. */
export function WideArt({ game, name }: { game: Game | null; name: string }) {
  const [failed, setFailed] = useState(false);
  const kind = game ? wideArt(game) : null;
  if (!game || !kind || kind === "COVER" || failed) return game ? <Cover game={game} /> : <TypeCover name={name} />;
  const logo = hasArt(game, "LOGO");
  return (
    <span className="wide">
      <img className="wide__img" src={artUrl(game.id, kind, artVersion(game, kind))} alt="" loading="lazy" decoding="async" draggable={false} onError={() => setFailed(true)} />
      {/* La cabecera de las tiendas ya lleva el nombre del juego dibujado. */}
      {kind === "HERO" && (
        <>
          <span className="wide__shade" aria-hidden />
          {logo ? (
            <img className="wide__logo" src={artUrl(game.id, "LOGO", artVersion(game, "LOGO"))} alt="" loading="lazy" decoding="async" draggable={false} />
          ) : (
            <span className="wide__title">{name}</span>
          )}
        </>
      )}
    </span>
  );
}
