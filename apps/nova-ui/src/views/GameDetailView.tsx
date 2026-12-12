import { useEffect, useState } from "react";
import { ArrowLeft, Download, EyeOff, FolderOpen, History, Lock, OctagonX, Pause, Pencil, Play, RotateCcw, Star, Trash2, X } from "lucide-react";
import { focusable } from "../nav";

import { Cover } from "../components/Cover";
import { QrCompatPanel } from "../components/QrCompatPanel";
import { Dialog } from "../components/Dialog";
import { ResourceDetails, SessionFigures } from "../components/SessionResources";
import { SourceBadge } from "../components/SourceBadge";
import { OWNERSHIP_LABEL, anticheatOf, originText, ownerShort, artVersion, bytes, hasArt, installText, launchSummary, relative } from "../lib/format";
import { STAGE_LABEL, TIER_LABEL, VISIBLE_LABEL, persistenceNote, visibleState } from "../lib/sessions";
import { play } from "../lib/sound";
import { artUrl, request } from "../lib/transport";
import type { Game, SessionEvent } from "../lib/types";
import { primaryOf, sessionOf, useGameActions } from "../state/actions";
import { useStore } from "../state/store";
import { GameFormDialog } from "./GameFormDialog";

const LAUNCHER_LABEL: Record<Game["needs_launcher"], string> = {
  REQUIRED: "Necesita su launcher abierto",
  NOT_REQUIRED: "Se abre directamente",
  UNKNOWN: "Sin determinar",
};

/** Qué hacer cuando no hay acción directa (estado explicado, sin inventar). */
function installNotice(g: Game): string {
  const client = g.source === "EPIC" ? "el Epic Games Launcher" : g.source === "STEAM" ? "Steam" : g.display_source_label;
  switch (g.install_state) {
    case "PATH_MISSING":
      return `${g.display_source_label} indica que está instalado, pero su carpeta no existe. Revísalo en ${client}.`;
    case "INSTALLING":
      return `${client} lo está instalando. Podrás jugar cuando termine; NOVA lo detecta sola.`;
    case "UPDATING":
      return `${client} lo está actualizando. NOVA lo detecta cuando termine.`;
    case "UNAVAILABLE":
      return "Ya no aparece en la biblioteca de tu cuenta (reembolso, préstamo terminado o retirado). NOVA conserva su ficha.";
    case "UNKNOWN":
      return g.meta.state_detail ?? `${client} no da información fiable sobre este juego. Ábrelo en ${client}.`;
    case "NOT_INSTALLED":
      return g.install_requested_at
        ? `Se abrió ${client}. Elige la unidad y confirma allí; aquí aparecerá el progreso en cuanto empiece la descarga.`
        : `Instálalo desde ${g.display_source_label} y NOVA lo detectará sola.`;
    default:
      return "";
  }
}

export function GameDetailView({ id }: { id: string }) {
  const { games, hiddenGames, back, run, notify, setAmbient, qr } = useStore();
  const actions = useGameActions();
  const game = games.find((g) => g.id === id) ?? hiddenGames.find((g) => g.id === id);
  const session = sessionOf(qr?.sessions, game?.id);
  const [editing, setEditing] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [history, setHistory] = useState<SessionEvent[] | null>(null);

  useEffect(() => {
    if (game) setAmbient(game);
  }, [game, setAmbient]);

  if (!game) {
    return (
      <div className="page empty">
        <p className="empty__title">Este juego ya no está en la biblioteca.</p>
        <button className="btn btn--glass" onClick={back} {...focusable("button", undefined, { autoFocus: true })}>
          <ArrowLeft size={18} /> Volver
        </button>
      </div>
    );
  }

  const installed = game.install_state === "INSTALLED";
  const ac = anticheatOf(game);
  const isCustom = game.source === "CUSTOM";
  const logo = hasArt(game, "LOGO");
  const p = primaryOf(game, session);
  const can = (a: string) => session?.actions.includes(a as never) ?? false;

  const toggleFav = async () => {
    play("select");
    await run(() => request<Game>({ method: "game_update", params: { id: game.id, patch: { favorite: !game.favorite } } }));
  };
  const openFolder = () => run(() => request({ method: "game_open_folder", params: { id: game.id } }));
  const remove = async () => {
    const r = await run(() => request<{ removed: boolean; hidden: boolean }>({ method: "game_remove", params: { id: game.id } }));
    setConfirming(false);
    if (r) {
      notify(r.removed ? `${game.name} se eliminó de NOVA. Sus archivos no se tocaron.` : `${game.name} está oculto. Puedes mostrarlo de nuevo en Ajustes.`, "ok");
      back();
    }
  };
  const showHistory = async () => {
    if (!session) return;
    play("panel");
    const ev = await run(() => request<SessionEvent[]>({ method: "session_events", params: { id: session.id } }));
    if (ev) setHistory(ev);
  };
  const resetCompat = async () => {
    await run(() => request({ method: "qr_reset_game_compat", params: { game_id: game.id } }));
    notify("Se volverá a evaluar la compatibilidad la próxima vez que abras el juego.", "info");
  };

  return (
    <div className="page detail">
      <button
        className="back"
        onClick={() => {
          play("back");
          back();
        }}
        aria-label="Volver"
        {...focusable("button", "detail:back")}
      >
        <ArrowLeft size={18} /> Volver
      </button>

      <section className="detail__stage">
        <div className="detail__cover">
          <Cover game={game} />
        </div>
        <div className="detail__copy">
          {logo ? (
            <h1 className="detail__logo">
              <img src={artUrl(game.id, "LOGO", artVersion(game, "LOGO"))} alt={game.name} />
            </h1>
          ) : (
            <h1 className="detail__title">{game.name}</h1>
          )}
          <p className="detail__line">
            <SourceBadge source={game.display_source} size="md" />
            <span>{session ? VISIBLE_LABEL[visibleState(session)] : installText(game)}</span>
            {game.last_played_at && <span>Jugado {relative(game.last_played_at).toLowerCase()}</span>}
            {game.hidden && <span>Oculto</span>}
          </p>

          {(game.install_state === "INSTALLING" || game.install_state === "UPDATING") && (
            <div className="detail__progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={game.progress ?? undefined} aria-label={installText(game)}>
              <span className="detail__progress-bar" style={{ "--p": `${game.progress ?? 0}%` } as React.CSSProperties} data-indeterminate={game.progress == null || undefined} />
              <span className="detail__progress-text">
                {installText(game)} en {game.source === "EPIC" ? "Epic Games Launcher" : "Steam"}
                {game.progress == null ? " (el launcher no informa el porcentaje)" : ""}
              </span>
            </div>
          )}

          <div className="detail__actions" data-nav-zone="detail-actions" data-nav-axis="x">
            {p.kind === "play" || p.kind === "resume" || p.kind === "focus" || p.kind === "busy" ? (
              <button className="btn btn--star btn--xl" onClick={() => actions.primary(game, session)} disabled={p.kind === "busy"} {...focusable("button", "detail:primary", { autoFocus: true })}>
                <Play size={22} fill="currentColor" /> {p.label}
              </button>
            ) : p.kind === "install" ? (
              <button className="btn btn--star btn--xl" onClick={() => actions.primary(game, session)} {...focusable("button", "detail:primary", { autoFocus: true })}>
                <Download size={22} /> Instalar
              </button>
            ) : (
              <p className="detail__notice">{installNotice(game)}</p>
            )}
            {session && can("suspend") && (
              <button className="btn btn--lg btn--glass" onClick={() => actions.suspend(session)} {...focusable("button")}>
                <Pause size={18} /> Suspender
              </button>
            )}
            {session && can("close") && (
              <button className="btn btn--lg btn--glass" onClick={() => actions.close(session)} {...focusable("button")}>
                <X size={18} /> Cerrar juego
              </button>
            )}
            {session && can("force_close") && (
              <button className="btn btn--lg btn--quiet" onClick={() => actions.forceClose(session)} {...focusable("button")}>
                <OctagonX size={18} /> Forzar cierre
              </button>
            )}
            <button className="btn btn--lg btn--glass btn--icon" aria-pressed={game.favorite} onClick={toggleFav} title={game.favorite ? "Quitar de favoritos" : "Añadir a favoritos"} {...focusable("button")}>
              <Star size={19} fill={game.favorite ? "currentColor" : "none"} />
              <span className="sr-only">Favorito</span>
            </button>
          </div>
        </div>
      </section>

      <div className="detail__panels">
        <section className="panel" aria-label="Quick Resume" data-nav-zone="detail-qr">
          <h2 className="panel__title">Quick Resume</h2>
          {ac.length ? (
            <p className="panel__state panel__state--blocked">
              <Lock size={16} /> No compatible: {ac.join(", ")}. NOVA nunca suspende un juego con anticheat; se abre y se cierra con normalidad.
            </p>
          ) : session ? (
            <>
              <p className="panel__state">
                {VISIBLE_LABEL[visibleState(session)]} · {TIER_LABEL[session.tier]}
                {session.resume_stage && session.state === "RUNNING" && session.resume_stage !== "FOREGROUND_CONFIRMED" ? ` · ${STAGE_LABEL[session.resume_stage]}` : ""}
              </p>
              <p className="panel__note">{persistenceNote(session)}</p>
              {(session.recover_note || session.detail) && <p className="panel__note panel__note--warn">{session.recover_note ?? session.detail}</p>}
              <SessionFigures s={session} />
              <ResourceDetails s={session} />
              <div className="actions">
                <button className="btn btn--sm btn--glass" onClick={showHistory} {...focusable("button")}>
                  <History size={15} /> Historial
                </button>
              </div>
            </>
          ) : !installed && game.install_state !== "UPDATING" ? (
            <p className="panel__state">Quick Resume estará disponible cuando el juego esté instalado en este PC.</p>
          ) : (
            <p className="panel__state">Sin sesión. Ábrelo desde NOVA y, al cambiar a otro juego con el Switcher, quedará suspendido en memoria para volver sin reiniciarlo.</p>
          )}
          {!installed && game.install_state !== "UPDATING" && !session ? null : ac.length > 0 ? (
            game.compat &&
            game.compat.level !== "NOT_EVALUATED" && (
              <button className="btn btn--sm btn--quiet" onClick={resetCompat} {...focusable("button")}>
                <RotateCcw size={15} /> Volver a evaluar la compatibilidad
              </button>
            )
          ) : (
            <QrCompatPanel gameId={game.id} refreshKey={session ? `${session.id}:${session.state}:${session.tier}:${session.detail ?? ""}` : "none"} />
          )}
        </section>

        <section className="panel" aria-label="Información" data-nav-zone="detail-info">
          <h2 className="panel__title">Información</h2>
          <dl className="facts">
            <div>
              <dt>Última vez</dt>
              <dd>{relative(game.last_played_at)}</dd>
            </div>
            <div>
              <dt>Tiempo jugado</dt>
              <dd className="muted">NOVA aún no lo registra</dd>
            </div>
            {game.size_on_disk != null && (
              <div>
                <dt>Tamaño</dt>
                <dd className="num">{bytes(game.size_on_disk)}</dd>
              </div>
            )}
            <div>
              <dt>Launcher</dt>
              <dd>{LAUNCHER_LABEL[game.needs_launcher]}</dd>
            </div>
            {game.owned_via && (
              <div className="facts__wide">
                <dt>En tu biblioteca</dt>
                <dd>{OWNERSHIP_LABEL[game.owned_via]}</dd>
              </div>
            )}
            {originText(game) && (
              <div className="facts__wide">
                <dt>Origen</dt>
                <dd>
                  {originText(game)}
                  {game.origin === "FAMILY_SHARED" && ownerShort(game.origin_owner) ? ` de ${ownerShort(game.origin_owner)}` : ""}
                  {game.origin === "FAMILY_SHARED" && game.loan_ended_at ? ". La biblioteca familiar ya no lo comparte: Steam decidirá si puede abrirse." : ""}
                  {game.origin === "UNKNOWN" ? " (no se pudo comprobar a qué cuenta pertenece la licencia)" : ""}
                </dd>
              </div>
            )}
            {game.meta.state_detail && (
              <div className="facts__wide">
                <dt>Estado</dt>
                <dd>{game.meta.state_detail}</dd>
              </div>
            )}
            {game.meta.library && (
              <div className="facts__wide">
                <dt>Biblioteca de Steam</dt>
                <dd className="mono">{game.meta.library}</dd>
              </div>
            )}
            {game.meta.third_party_launcher && (
              <div className="facts__wide">
                <dt>Requiere</dt>
                <dd>{game.meta.third_party_launcher} (además del Epic Games Launcher)</dd>
              </div>
            )}
            {game.source_id && (
              <div>
                <dt>{game.source === "STEAM" ? "App ID" : "Identificador"}</dt>
                <dd className="mono">{game.source_id}</dd>
              </div>
            )}
            {game.install_path && (
              <div className="facts__wide">
                <dt>Ubicación</dt>
                <dd className="mono">{game.install_path}</dd>
              </div>
            )}
            <div className="facts__wide">
              <dt>Lanzamiento</dt>
              <dd className="mono">{launchSummary(game)}</dd>
            </div>
            {game.source_override && game.source_override !== game.source && (
              <div className="facts__wide">
                <dt>Origen</dt>
                <dd>
                  Marcado manualmente como {game.display_source_label} (detectado como {game.source})
                </dd>
              </div>
            )}
          </dl>
          <div className="actions">
            {game.install_path && installed && (
              <button className="btn btn--sm btn--glass" onClick={openFolder} {...focusable("button")}>
                <FolderOpen size={15} /> Abrir carpeta
              </button>
            )}
            <button className="btn btn--sm btn--glass" onClick={() => setEditing(true)} {...focusable("button")}>
              <Pencil size={15} /> {isCustom ? "Editar" : "Portada y origen"}
            </button>
            <button className="btn btn--sm btn--quiet" onClick={() => setConfirming(true)} {...focusable("button")}>
              {isCustom ? <Trash2 size={15} /> : <EyeOff size={15} />} {isCustom ? "Eliminar" : "Ocultar"}
            </button>
          </div>
        </section>
      </div>

      {editing && <GameFormDialog game={game} onClose={() => setEditing(false)} />}
      {confirming && (
        <Dialog
          title={isCustom ? `¿Eliminar ${game.name}?` : `¿Ocultar ${game.name}?`}
          onClose={() => setConfirming(false)}
          width={480}
          footer={
            <>
              <button className="btn btn--glass" onClick={() => setConfirming(false)} {...focusable("button", undefined, { autoFocus: true })}>
                Cancelar
              </button>
              <button className={`btn ${isCustom ? "btn--danger" : "btn--star"}`} onClick={remove} {...focusable("button")}>
                {isCustom ? "Eliminar de NOVA" : "Ocultar"}
              </button>
            </>
          }
        >
          <p className="prose">
            {isCustom
              ? "Se quitará de tu biblioteca junto con su portada personalizada. Los archivos del juego no se tocan."
              : `${game.display_source_label} lo seguirá detectando, así que NOVA lo oculta en lugar de borrarlo. Puedes mostrarlo otra vez en Ajustes → Integraciones.`}
          </p>
        </Dialog>
      )}
      {history && session && (
        <Dialog title={`Historial · ${session.game_name}`} onClose={() => setHistory(null)} width={600} footer={<button className="btn btn--glass" onClick={() => setHistory(null)} {...focusable("button", undefined, { autoFocus: true })}>Cerrar</button>}>
          <ol className="qr-history">
            {history.map((e, i) => (
              <li key={i}>
                <time className="num">{new Date(e.at * 1000).toLocaleString("es")}</time>
                <span>
                  {e.to_state ? VISIBLE_LABEL[visibleState({ state: e.to_state, tier: session.tier })] : "Nota"}
                  {e.detail ? ` — ${e.detail}` : ""}
                </span>
              </li>
            ))}
          </ol>
        </Dialog>
      )}
    </div>
  );
}
