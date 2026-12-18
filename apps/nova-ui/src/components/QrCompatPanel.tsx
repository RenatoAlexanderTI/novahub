import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, CircleDashed, History, Lock, RotateCcw, ShieldAlert } from "lucide-react";

import { focusable } from "../nav";
import { Toggle } from "./ui/Toggle";
import { request } from "../lib/transport";
import type { QrAttempt, QrAttemptOutcome, QrCompatStatus, QrGameCompat } from "../lib/types";
import { useStore } from "../state/store";

/** Tono de cada estado: una incompatibilidad confirmada nunca se pinta igual que un fallo temporal. */
const TONE: Record<QrCompatStatus, "ok" | "pending" | "warn" | "blocked"> = {
  COMPATIBLE: "ok",
  PENDING_TESTS: "pending",
  TEMPORARY_FAILURE: "warn",
  PARTIAL_SUSPENSION: "warn",
  INCONCLUSIVE: "warn",
  PERMISSION_ERROR: "warn",
  RECOVERY_INCOMPLETE: "blocked",
  CONFIRMED_INCOMPATIBLE: "blocked",
};

const OUTCOME_LABEL: Record<QrAttemptOutcome, string> = {
  SUSPENDED: "Suspendido y verificado",
  SUSPENDED_KERNEL_WAIT: "Suspendido (excepción controlada)",
  RESUMED: "Reanudado y verificado",
  PARTIAL_SUSPENSION: "Suspensión parcial, cancelada",
  INCONCLUSIVE: "Verificación inconclusa, cancelada",
  TEMPORARY_FAILURE: "Suspensión fallida, cancelada",
  PERMISSION_ERROR: "Error de permisos",
  RECOVERY_INCOMPLETE: "Recuperación incompleta",
  LEGACY: "Bloqueo de una versión anterior (no cuenta)",
};

function roleText(a: { process: string | null; process_role: string | null; pid?: number | null }): string | null {
  if (!a.process) return null;
  const pid = a.pid != null ? ` (#${a.pid})` : "";
  return a.process_role === "main" ? `ejecutable principal ${a.process}${pid}` : `proceso auxiliar ${a.process}${pid}`;
}

function StatusIcon({ status }: { status: QrCompatStatus }) {
  const tone = TONE[status];
  if (tone === "ok") return <CheckCircle2 size={16} />;
  if (tone === "pending") return <CircleDashed size={16} />;
  if (status === "CONFIRMED_INCOMPATIBLE") return <Lock size={16} />;
  if (status === "RECOVERY_INCOMPLETE") return <ShieldAlert size={16} />;
  return <AlertTriangle size={16} />;
}

/**
 * Estado de compatibilidad de Quick Resume de un juego (a partir de su historial real de intentos):
 * qué pasó, en qué proceso, si NOVA canceló y recuperó la suspensión y si se volverá a intentar.
 * `refreshKey`: cambia cuando la sesión cambia, para recargar.
 */
export function QrCompatPanel({ gameId, refreshKey }: { gameId: string; refreshKey?: string }) {
  const { run, notify } = useStore();
  const [data, setData] = useState<QrGameCompat | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [showAll, setShowAll] = useState(false);

  const load = useCallback(async () => {
    try {
      setData(await request<QrGameCompat>({ method: "qr_game_compat", params: { game_id: gameId } }));
      setError(null);
    } catch (e) {
      // Sin ocultar el error: se muestra tal cual.
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [gameId]);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  if (error) return <p className="panel__note panel__note--warn">No se pudo leer el estado de compatibilidad: {error}</p>;
  if (!data) return null;

  const c = data.compat;
  const tone = TONE[c.status];
  const last = c.last;
  const lastFailed = last && !["SUSPENDED", "SUSPENDED_KERNEL_WAIT", "RESUMED"].includes(last.outcome);
  const canReevaluate = c.blocks || data.policy_block != null || c.counted_attempts > 0;
  const attempts = showAll ? data.attempts : data.attempts.slice(0, 6);

  const reevaluate = async () => {
    const r = await run(() => request({ method: "qr_reset_game_compat", params: { game_id: gameId } }));
    if (r) {
      notify("Se volverá a evaluar la compatibilidad la próxima vez que abras el juego. El historial se conserva.", "info");
      void load();
    }
  };

  const setNever = async (never: boolean) => {
    const r = await run(() => request({ method: "qr_set_never", params: { game_id: gameId, never } }));
    if (r) void load();
  };

  const setControlled = async (on: boolean) => {
    const mode = on ? "CONTROLLED" : "STANDARD";
    const r = await run(() => request({ method: "qr_set_window_mode", params: { game_id: gameId, mode } }));
    if (r) void load();
  };

  return (
    <div className={`qrc qrc--${tone}`}>
      <p className="qrc__status">
        <StatusIcon status={c.status} />
        <strong>{c.label}</strong>
      </p>
      <p className="panel__note">{c.reason}</p>
      {lastFailed && last && (
        <dl className="facts facts--compact qrc__facts">
          {roleText(last) && (
            <div>
              <dt>Proceso que falló</dt>
              <dd>{roleText(last)}</dd>
            </div>
          )}
          <div>
            <dt>Suspensión</dt>
            <dd>{last.outcome === "RECOVERY_INCOMPLETE" ? "Cancelada; recuperación sin confirmar" : "Cancelada por NOVA"}</dd>
          </div>
          {last.rollback && (
            <div className="facts__wide">
              <dt>Recuperación</dt>
              <dd>{last.rollback}</dd>
            </div>
          )}
          <div>
            <dt>¿Se reintentará?</dt>
            <dd>{c.retry_automatic ? "Sí, al volver a cambiar de juego o en el próximo lanzamiento" : "No, hasta que lo vuelvas a evaluar"}</dd>
          </div>
        </dl>
      )}
      {data.policy_block && <p className="panel__note panel__note--warn">{data.policy_block}</p>}
      {data.attempts.length > 0 && (
        <details className="qrc__history">
          <summary {...focusable("item", `qrc:hist:${gameId}`)}>
            <History size={14} /> Historial de intentos ({c.total_attempts}; cuentan {c.counted_attempts}, verificador v{data.verifier})
          </summary>
          <ol className="timeline">
            {attempts.map((a: QrAttempt, i) => (
              <li key={`${a.at}-${i}`}>
                <time className="num">{new Date(a.at * 1000).toLocaleString("es")}</time>
                <span>
                  <strong>{OUTCOME_LABEL[a.outcome]}</strong>
                  {roleText(a) ? ` · ${roleText(a)}` : ""}
                  {a.kind ? ` · ${a.kind}` : ""}
                  {a.threads.length ? ` · hilos ${a.threads.slice(0, 6).join(", ")}${a.threads.length > 6 ? "…" : ""}` : ""}
                  {` — ${a.cause}`}
                  {a.rollback ? ` Recuperación: ${a.rollback}.` : ""}
                  {a.recovery_ms != null ? ` (${a.recovery_ms} ms)` : ""}
                </span>
              </li>
            ))}
          </ol>
          {data.attempts.length > 6 && (
            <button type="button" className="btn btn--sm btn--quiet" onClick={() => setShowAll((v) => !v)} {...focusable("button")}>
              {showAll ? "Ver menos" : `Ver los ${data.attempts.length}`}
            </button>
          )}
        </details>
      )}
      <div className="setting">
        <div className="setting__text">
          <span className="setting__title">No suspender nunca este juego</span>
          <span className="setting__hint">NOVA lo seguirá (tiempo de juego, cambio de juego), pero lo cerrarás tú: nunca lo congela.</span>
        </div>
        <Toggle label="No suspender nunca este juego" on={data.never ?? false} onChange={setNever} />
      </div>
      <div className="setting">
        <div className="setting__text">
          <span className="setting__title">Activación controlada</span>
          <span className="setting__hint">
            Para juegos que fallan si otra ventana se pone encima (pantalla completa exclusiva, pantalla negra al volver).
            NOVA minimiza el juego antes de mostrar el Switcher y espera más a que vuelva al frente.
          </span>
        </div>
        <Toggle label="Activación controlada" on={data.window_mode === "CONTROLLED"} onChange={setControlled} />
      </div>
      {canReevaluate && (
        <button className="btn btn--sm btn--quiet" onClick={reevaluate} {...focusable("button", `qrc:reeval:${gameId}`)}>
          <RotateCcw size={15} /> Volver a evaluar la compatibilidad
        </button>
      )}
    </div>
  );
}
