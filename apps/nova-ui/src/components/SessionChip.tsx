import { VISIBLE_LABEL, type VisibleState } from "../lib/sessions";

/** Indicador de sesión (proyección de Quick Resume sobre la biblioteca, ADR-0001). */
export function SessionChip({ state, compact = false }: { state: VisibleState; compact?: boolean }) {
  const busy = state === "suspending" || state === "resuming" || state === "starting" || state === "closing";
  return (
    <span className={`session-chip session-chip--${state}${compact ? " session-chip--compact" : ""}`} aria-busy={busy || undefined}>
      <span className="session-chip__dot" aria-hidden />
      {VISIBLE_LABEL[state]}
    </span>
  );
}
