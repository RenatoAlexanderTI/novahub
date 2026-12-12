import { useEffect, useLayoutEffect, useRef } from "react";
import { AlertTriangle, ArrowLeft, Maximize2, Minimize2, RotateCcw } from "lucide-react";
import { focusable } from "../nav";

import { wideArt } from "./Cover";
import { artVersion, hasArt } from "../lib/format";
import { focusFirst } from "../nav";
import { motionAllowed } from "../lib/prefs";
import { artUrl, windowControls } from "../lib/transport";
import { useTransition } from "../state/transition";

const KIND_LINE = { play: "Iniciando", resume: "Reanudando", focus: "Volviendo al juego" } as const;

/**
 * Capa de transición «NOVA → juego»: la portada elegida se expande, su arte ocupa la pantalla
 * con un movimiento de cámara y aparece el título. Dura lo que tarde la operación real: si el
 * juego llega enseguida no se retrasa; si tarda, aparece una carga discreta. Cuando Windows
 * confirma el juego delante, NOVA se minimiza (sigue residente). Si algo falla, la capa ofrece
 * una salida (reintentar o volver) y se maneja con el mando.
 */
export function GameTransition() {
  const { state, dismiss, retryFront } = useTransition();
  const rootRef = useRef<HTMLDivElement>(null);
  const cardRef = useRef<HTMLImageElement>(null);
  const { phase, game, kind } = state;
  const visible = phase === "entering" || phase === "waiting" || phase === "background" || phase === "failed" || phase === "untracked";
  const interactive = phase === "background" || phase === "failed" || phase === "untracked" || phase === "waiting";

  // La portada de origen se expande hasta su sitio (FLIP con transform: sin recalcular el layout).
  useLayoutEffect(() => {
    if (phase !== "entering" || !cardRef.current || !state.from || !motionAllowed()) return;
    const to = cardRef.current.getBoundingClientRect();
    const f = state.from;
    if (!to.width || !f.width) return;
    const dx = f.left - to.left;
    const dy = f.top - to.top;
    const sx = f.width / to.width;
    const sy = f.height / to.height;
    cardRef.current.animate(
      [
        { transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`, opacity: 1 },
        { transform: "none", opacity: 1 },
      ],
      { duration: 520, easing: "cubic-bezier(0.16, 1, 0.3, 1)", fill: "backwards" },
    );
  }, [phase, state.from]);

  // Con acciones a la vista, el foco entra en la capa (el mando no se queda detrás).
  // Mientras se espera, el foco queda en la propia capa: una pulsación de más de A no hace nada
  // (B vuelve a NOVA; abajo está «Esperar en NOVA»).
  useEffect(() => {
    if (!visible || !interactive) return;
    const id = requestAnimationFrame(() => {
      if (!rootRef.current) return;
      if (phase === "waiting") rootRef.current.focus({ preventScroll: true });
      else focusFirst(rootRef.current);
    });
    return () => cancelAnimationFrame(id);
  }, [visible, interactive, phase]);

  // B / Escape: quedarse en NOVA (el juego sigue como esté; nunca se cierra desde aquí).
  useEffect(() => {
    const el = rootRef.current;
    if (!el || !interactive) return;
    const onCancel = () => dismiss();
    el.addEventListener("nova-cancel", onCancel);
    return () => el.removeEventListener("nova-cancel", onCancel);
  }, [interactive, dismiss]);

  if (!visible || !game) return null;
  const wide = wideArt(game);
  const via = game.display_source_label === "CUSTOM" ? null : game.display_source_label;
  const line =
    phase === "background"
      ? "En segundo plano"
      : phase === "failed"
        ? "No se pudo completar"
        : phase === "untracked"
          ? "Abierto sin seguimiento"
          : phase === "waiting" && kind === "play"
            ? via
              ? `Abriendo con ${via}`
              : "Abriendo"
            : KIND_LINE[kind];

  return (
    <div
      ref={rootRef}
      className={`gt gt--${phase}`}
      role="dialog"
      aria-modal="true"
      aria-label={`${line}: ${game.name}`}
      aria-busy={phase === "entering" || phase === "waiting"}
      data-nav-modal={interactive ? "" : undefined}
      tabIndex={-1}
    >
      <div className="gt__veil" />
      {wide && <img className="gt__hero" src={artUrl(game.id, wide, artVersion(game, wide))} alt="" draggable={false} />}
      <div className="gt__shade" />
      <div className="gt__stage">
        {hasArt(game, "COVER") && <img ref={cardRef} className="gt__card" src={artUrl(game.id, "COVER", artVersion(game, "COVER"))} alt="" draggable={false} />}
        <div className="gt__copy">
          <h2 className="gt__title">{game.name}</h2>
          <p className="gt__line">
            {line}
            {(phase === "entering" || phase === "waiting") && <span className="gt__dots" aria-hidden />}
          </p>
          {state.note && (
            <p className="gt__note" role={phase === "failed" ? "alert" : "status"}>
              {phase === "failed" && <AlertTriangle size={16} />} {state.note}
            </p>
          )}
          {phase === "background" && (
            <div className="gt__actions">
              <button className="btn btn--star btn--lg" onClick={retryFront} {...focusable("button", undefined, { autoFocus: true })}>
                <Maximize2 size={18} /> Traer al frente
              </button>
              <button className="btn btn--glass btn--lg" onClick={dismiss} {...focusable("button")}>
                <ArrowLeft size={18} /> Quedarme en NOVA
              </button>
            </div>
          )}
          {phase === "failed" && (
            <div className="gt__actions">
              {state.sessionId && (
                <button className="btn btn--star btn--lg" onClick={retryFront} {...focusable("button", undefined, { autoFocus: true })}>
                  <RotateCcw size={18} /> Seguir esperando
                </button>
              )}
              <button className="btn btn--glass btn--lg" onClick={dismiss} {...focusable("button", undefined, { autoFocus: !state.sessionId })}>
                <ArrowLeft size={18} /> Volver a NOVA
              </button>
            </div>
          )}
          {phase === "untracked" && (
            <div className="gt__actions">
              <button className="btn btn--star btn--lg" onClick={() => void windowControls.minimize().then(dismiss)} {...focusable("button", undefined, { autoFocus: true })}>
                <Minimize2 size={18} /> Minimizar NOVA
              </button>
              <button className="btn btn--glass btn--lg" onClick={dismiss} {...focusable("button")}>
                <ArrowLeft size={18} /> Volver a NOVA
              </button>
            </div>
          )}
          {phase === "waiting" && (
            <div className="gt__actions gt__actions--quiet">
              <button className="btn btn--quiet" onClick={dismiss} {...focusable("button")}>
                <ArrowLeft size={16} /> Esperar en NOVA
              </button>
            </div>
          )}
        </div>
      </div>
      {phase === "waiting" && <div className="gt__progress" aria-hidden />}
    </div>
  );
}
