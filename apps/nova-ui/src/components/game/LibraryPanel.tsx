import { ArrowUpRight, Download, Info, Loader2, MoreHorizontal, Play, RotateCcw } from "lucide-react";

import { SourceBadge } from "../SourceBadge";
import { SessionMechanism } from "../qrx/Mechanism";
import { Button } from "../ui/Button";
import { PadGlyph } from "../ui/PadGlyph";
import { NavZone, openOptions } from "../../nav";
import { bytes, installText, originText, ownerShort, relative } from "../../lib/format";
import { STATUS_LABEL, gameStatus } from "../../lib/sessions";
import { play } from "../../lib/sound";
import type { Game, Session } from "../../lib/types";
import { primaryOf, useGameActions, type PrimaryKind } from "../../state/actions";
import { useStore } from "../../state/store";
import { WideArt } from "./GameCard";

const PRIMARY_ICON: Partial<Record<PrimaryKind, React.ReactNode>> = {
  play: <Play size={18} />,
  resume: <RotateCcw size={18} />,
  focus: <ArrowUpRight size={18} />,
  install: <Download size={18} />,
  progress: <Loader2 size={18} />,
  busy: <Loader2 size={18} className="spin" />,
  details: <Info size={18} />,
};

/** Estado de Quick Resume del juego, en palabras (sesión viva o nada que reanudar). */
function qrText(g: Game, s: Session | null): string {
  if (s) {
    const st = gameStatus(g, s);
    if (s.state === "SUSPENDED" || s.state === "SAVED") return `${STATUS_LABEL[st]} ${relative(s.captured_at ?? s.launched_at ?? 0).toLowerCase()}`;
    return STATUS_LABEL[st];
  }
  if (g.compat?.level === "BLOCKED") return "No compatible";
  return g.install_state === "INSTALLED" || g.install_state === "UPDATING" ? "Sin sesión guardada" : "No disponible sin instalar";
}

/**
 * Panel lateral permanente de la Biblioteca: el juego seleccionado en la cuadrícula.
 *
 * Se actualiza con la selección (foco de una portada) pero **nunca toma el foco**: no tiene
 * `autoFocus`, va después de la cuadrícula en el DOM (el foco inicial cae en la primera portada)
 * y solo se entra en él con → desde la última columna, con el ratón o con el teclado. Con el
 * mando, las acciones están también en la portada: A Detalles, Y acción principal, X Opciones.
 */
export function LibraryPanel({ game, session }: { game: Game | null; session: Session | null }) {
  const { navigate } = useStore();
  const actions = useGameActions();

  if (!game) {
    return (
      <aside className="lpanel lpanel--empty" aria-label="Juego seleccionado">
        <p>Selecciona un juego para ver sus detalles.</p>
      </aside>
    );
  }

  const primary = primaryOf(game, session);
  const status = gameStatus(game, session);
  const card = () => document.querySelector<HTMLElement>(`[data-focus-key="lib:${CSS.escape(game.id)}"]`);
  // Antes de salir a otra pantalla, la selección vuelve a la portada: al regresar, el foco y el
  // desplazamiento se recuperan en la cuadrícula, no en el panel.
  const toCard = () => card()?.focus({ preventScroll: true });
  const details = () => {
    toCard();
    play("select");
    navigate({ name: "game", id: game.id });
  };
  const options = () => {
    toCard();
    openOptions();
  };
  const runPrimary = () => {
    if (primary.kind === "details" || primary.kind === "progress") {
      details();
      return;
    }
    toCard();
    void actions.primary(game, session);
  };
  const origin = originText(game);
  const owner = game.origin === "FAMILY_SHARED" ? ownerShort(game.origin_owner) : null;
  const busy = game.install_state === "INSTALLING" || game.install_state === "UPDATING";
  const stateText = status === "closed" || status === "absent" ? installText(game) : STATUS_LABEL[status];

  return (
    <aside className="lpanel" aria-label={`Seleccionado: ${game.name}`} aria-live="polite" data-install={game.install_state.toLowerCase()}>
      <div className="lpanel__art" key={game.id}>
        <WideArt game={game} name={game.name} />
      </div>

      <div className="lpanel__body">
        <h2 className="lpanel__name" title={game.name} data-long={game.name.length > 38 ? "" : undefined}>
          {game.name}
        </h2>
        <p className="lpanel__tags">
          <SourceBadge source={game.display_source} />
          {session && <SessionMechanism s={session} size="sm" />}
        </p>

        <dl className="lpanel__facts">
          <div>
            <dt>Estado</dt>
            <dd>{stateText}</dd>
          </div>
          {busy && (
            <div className="lpanel__progress" aria-hidden>
              <span className="lpanel__bar" style={{ "--p": `${game.progress ?? 0}%` } as React.CSSProperties} data-indeterminate={game.progress == null ? "" : undefined} />
            </div>
          )}
          {origin && (
            <div>
              <dt>Origen</dt>
              <dd>
                {origin}
                {owner && <span className="lpanel__sub"> de {owner}</span>}
              </dd>
            </div>
          )}
          <div>
            <dt>Última partida</dt>
            <dd>{game.last_played_at ? relative(game.last_played_at) : "Nunca"}</dd>
          </div>
          {game.size_on_disk ? (
            <div>
              <dt>Tamaño</dt>
              <dd className="num">{bytes(game.size_on_disk)}</dd>
            </div>
          ) : null}
          <div>
            <dt>Quick Resume</dt>
            <dd>{qrText(game, session)}</dd>
          </div>
        </dl>
      </div>

      <NavZone id="library-panel" axis="y" className="lpanel__actions">
        <Button variant="star" icon={PRIMARY_ICON[primary.kind]} onClick={runPrimary} disabled={primary.kind === "busy"} focusKey="libpanel:primary">
          <span className="lpanel__action">
            {primary.label}
            <span className="only-pad">
              <PadGlyph b="Y" size="sm" />
            </span>
          </span>
        </Button>
        <div className="lpanel__row">
          <Button variant="glass" size="sm" icon={<Info size={16} />} onClick={details} focusKey="libpanel:details">
            <span className="lpanel__action">
              Detalles
              <span className="only-pad">
                <PadGlyph b="A" size="sm" />
              </span>
            </span>
          </Button>
          <Button variant="glass" size="sm" icon={<MoreHorizontal size={16} />} onClick={options} focusKey="libpanel:options">
            <span className="lpanel__action">
              Opciones
              <span className="only-pad">
                <PadGlyph b="X" size="sm" />
              </span>
            </span>
          </Button>
        </div>
      </NavZone>
    </aside>
  );
}
