import { useEffect, useRef, useState } from "react";
import { Lock } from "lucide-react";

import { Cover, wideArt } from "../Cover";
import { SourceBadge } from "../SourceBadge";
import { focusable, inputMode } from "../../nav";
import { anticheatOf, artVersion, hasArt, installText } from "../../lib/format";
import { CHIP_STATES, STATUS_LABEL, gameStatus } from "../../lib/sessions";
import { artUrl } from "../../lib/transport";
import type { Game, Session } from "../../lib/types";
import { GameMenu } from "./GameMenu";

export type CardVariant = "cover" | "wide";

/**
 * Tarjeta de juego de NOVA (filas de Inicio, Biblioteca, Quick Resume).
 *
 * - `cover`: portada 2:3.
 * - `wide`: arte panorámico 16:9 con el logotipo del juego (Quick Resume): se reconoce el juego de
 *   un vistazo y deja sitio a su estado.
 *
 * El foco lo dibuja el anillo único alrededor del arte (`ring: ".gcard__art"`); la tarjeta solo
 * se eleva. X o clic derecho abren sus opciones (GameMenu).
 */
export function GameCard({
  game,
  session,
  name,
  meta,
  variant = "cover",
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
  variant?: CardVariant;
  /** Muestra la plataforma bajo el nombre. */
  platform?: boolean;
  focusKey: string;
  autoFocus?: boolean;
  onFocus?: () => void;
  onActivate: () => void;
  options?: boolean;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState<DOMRect | null>(null);
  const status = gameStatus(game, session);
  const chip = CHIP_STATES.includes(status);
  // Estado de instalación sobre la portada (solo sin sesión: la sesión manda).
  const inst = game?.install_state ?? "INSTALLED";
  const showInstall = !!game && !chip && (inst !== "INSTALLED" || !!game.install_requested_at);
  const busy = inst === "INSTALLING" || inst === "UPDATING";
  const blocked = game ? anticheatOf(game).length > 0 : false;

  useEffect(() => {
    const el = ref.current;
    if (!el || !options || !game) return;
    const onOptions = (e: Event) => {
      e.preventDefault();
      setMenu(el.querySelector(".gcard__art")!.getBoundingClientRect());
    };
    el.addEventListener("nova-options", onOptions);
    return () => el.removeEventListener("nova-options", onOptions);
  }, [options, game]);

  return (
    <>
      <button
        ref={ref}
        type="button"
        className={`gcard gcard--${variant}`}
        data-status={status}
        data-install={inst}
        onFocus={onFocus}
        onMouseEnter={() => {
          // Con ratón, pasar por encima selecciona (como en una consola); con mando no se toca el foco.
          if (inputMode() === "mouse" && document.activeElement !== ref.current) ref.current?.focus({ preventScroll: true });
        }}
        onClick={onActivate}
        onContextMenu={(e) => {
          if (!options || !game) return;
          e.preventDefault();
          ref.current?.focus({ preventScroll: true });
          setMenu(ref.current!.querySelector(".gcard__art")!.getBoundingClientRect());
        }}
        aria-label={`${name}, ${showInstall && game ? installText(game) : STATUS_LABEL[status]}`}
        {...focusable("card", focusKey, { autoFocus, options: options && !!game, ring: ".gcard__art" })}
      >
        <span className="gcard__art">
          {variant === "wide" ? <WideArt game={game} name={name} /> : game ? <Cover game={game} /> : <TypeCover name={name} />}
          {chip && (
            <span className={`chip chip--${status}`}>
              <span className="chip__dot" aria-hidden />
              {STATUS_LABEL[status]}
            </span>
          )}
          {showInstall && game && (
            <span className={`gstate gstate--${inst.toLowerCase()}`}>{installText(game)}</span>
          )}
          {busy && game && (
            <span className="gprogress" aria-hidden data-indeterminate={game.progress == null || undefined}>
              <span className="gprogress__bar" style={{ "--p": `${game.progress ?? 0}%` } as React.CSSProperties} />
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
      {menu && game && <GameMenu game={game} session={session ?? null} anchor={menu} onClose={() => setMenu(null)} />}
    </>
  );
}

function TypeCover({ name }: { name: string }) {
  return (
    <span className="cover cover--type" style={{ "--h": 220 } as React.CSSProperties}>
      <span className="cover__title">{name}</span>
    </span>
  );
}

/** Arte panorámico (hero → cabecera) con el logotipo encima; sin arte ancho, la portada compuesta. */
function WideArt({ game, name }: { game: Game | null; name: string }) {
  const [failed, setFailed] = useState(false);
  const kind = game ? wideArt(game) : null;
  if (!game || !kind || kind === "COVER" || failed) return game ? <Cover game={game} /> : <TypeCover name={name} />;
  const logo = hasArt(game, "LOGO");
  return (
    <span className="wide">
      <img className="wide__img" src={artUrl(game.id, kind, artVersion(game, kind))} alt="" loading="lazy" decoding="async" draggable={false} onError={() => setFailed(true)} />
      <span className="wide__shade" aria-hidden />
      {logo ? (
        <img className="wide__logo" src={artUrl(game.id, "LOGO", artVersion(game, "LOGO"))} alt="" loading="lazy" decoding="async" draggable={false} />
      ) : (
        <span className="wide__title">{name}</span>
      )}
    </span>
  );
}
