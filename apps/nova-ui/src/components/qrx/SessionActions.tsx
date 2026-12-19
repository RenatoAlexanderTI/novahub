import { useState, type ReactNode } from "react";
import { History, OctagonX, Pause, Play, RotateCcw, Save, Trash2, X } from "lucide-react";

import { NavZone } from "../../nav";
import { BUSY, VISIBLE_LABEL, visibleState } from "../../lib/sessions";
import { play } from "../../lib/sound";
import { request } from "../../lib/transport";
import type { Game, Session, SessionEvent } from "../../lib/types";
import { primaryOf, useGameActions } from "../../state/actions";
import { useStore } from "../../state/store";
import { Button } from "../ui/Button";
import { Modal } from "../ui/Modal";
import { NameDialog } from "./SavedStates";

/**
 * Todas las acciones reales de una sesión (las que el agente declara en `actions`), con sus
 * confirmaciones e historial. Quick Resume y la ficha del juego usan esta misma pieza.
 */
export function SessionActions({ s, game, zone, primary = true, children }: { s: Session; game: Game | null; zone: string; primary?: boolean; children?: ReactNode }) {
  const { run, notify, refreshQr, setConfirm } = useStore();
  const actions = useGameActions();
  const [history, setHistory] = useState<SessionEvent[] | null>(null);
  const [saving, setSaving] = useState(false);
  const busy = BUSY.includes(s.state);
  const p = primaryOf(game, s);
  const has = (a: Session["actions"][number]) => s.actions.includes(a);
  const key = (k: string) => `${zone}:${k}`;

  const showHistory = async () => {
    play("panel");
    const ev = await run(() => request<SessionEvent[]>({ method: "session_events", params: { id: s.id } }));
    if (ev) setHistory(ev);
  };
  const discard = () =>
    setConfirm({
      title: "¿Descartar la sesión?",
      body: s.checkpoint ? "Se borrará el estado guardado en disco. No se podrá recuperar." : "La sesión desaparecerá de Quick Resume.",
      accept: "Descartar",
      danger: true,
      run: async () => {
        const r = await run(() => request({ method: "session_discard", params: { id: s.id, confirm: true } }));
        if (r === undefined) return;
        play("qr-closed");
        notify("Sesión descartada.", "ok");
        refreshQr();
      },
    });
  const cancelWait = async () => {
    const r = await run(() => request({ method: "qr_cancel" }));
    if (r !== undefined) notify("NOVA deja de esperar. El juego sigue como esté.", "info");
    refreshQr();
  };

  return (
    <>
      <NavZone id={zone} axis="grid" className="sactions">
        {primary && (p.kind === "resume" || p.kind === "focus") && (
          <Button variant="star" icon={<Play size={18} fill="currentColor" />} onClick={() => actions.primary(game, s)} disabled={busy} focusKey={key("primary")}>
            {p.label}
          </Button>
        )}
        {has("suspend") && (
          <Button icon={<Pause size={17} />} onClick={() => actions.suspend(s)} disabled={busy} focusKey={key("suspend")}>
            Suspender
          </Button>
        )}
        {has("save_state") && (
          <Button icon={<Save size={17} />} onClick={() => setSaving(true)} disabled={busy} focusKey={key("save")}>
            Guardar estado
          </Button>
        )}
        {has("close") && (
          <Button icon={<X size={17} />} onClick={() => actions.close(s)} disabled={busy} focusKey={key("close")}>
            Cerrar juego
          </Button>
        )}
        {has("cancel_wait") && (
          <Button onClick={() => void cancelWait()} focusKey={key("cancel")}>
            Dejar de esperar
          </Button>
        )}
        {has("force_close") && (
          <Button variant="quiet" icon={<OctagonX size={17} />} onClick={() => actions.forceClose(s)} focusKey={key("force")}>
            Forzar cierre
          </Button>
        )}
        {has("discard") && (
          <Button variant="quiet" icon={<Trash2 size={17} />} onClick={discard} disabled={busy} focusKey={key("discard")}>
            Descartar
          </Button>
        )}
        <Button variant="quiet" icon={<History size={17} />} onClick={() => void showHistory()} focusKey={key("history")}>
          Historial
        </Button>
        {s.tier === "QR0" && s.game_id && (
          <Button
            variant="quiet"
            icon={<RotateCcw size={16} />}
            onClick={async () => {
              const r = await run(() => request({ method: "qr_reset_game_compat", params: { game_id: s.game_id! } }));
              if (r !== undefined) notify("Se volverá a evaluar la compatibilidad la próxima vez que abras el juego.", "info");
            }}
            focusKey={key("reeval")}
          >
            Volver a evaluar
          </Button>
        )}
        {children}
      </NavZone>

      {saving && (
        <NameDialog
          title="Guardar estado"
          initial={`Estado ${(s.qrx?.saved_states ?? 0) + 1}`}
          accept="Guardar"
          onClose={() => setSaving(false)}
          onAccept={(name) => actions.saveState(s, name)}
        />
      )}
      {history && (
        <Modal
          title={`Historial de ${s.game_name}`}
          onClose={() => setHistory(null)}
          width={640}
          footer={
            <Button onClick={() => setHistory(null)} autoFocus focusKey="history:close">
              Cerrar
            </Button>
          }
        >
          {history.length === 0 ? (
            <p className="muted">Sin eventos registrados.</p>
          ) : (
            <ol className="timeline">
              {history.map((e, i) => (
                <li key={i}>
                  <time className="num">{new Date(e.at * 1000).toLocaleString("es")}</time>
                  <span>
                    <strong>{e.to_state ? VISIBLE_LABEL[visibleState({ state: e.to_state, tier: s.tier })] : "Nota"}</strong>
                    {e.detail ? `. ${e.detail}` : ""}
                  </span>
                </li>
              ))}
            </ol>
          )}
        </Modal>
      )}
    </>
  );
}
