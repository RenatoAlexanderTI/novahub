// Presentación de las sesiones de Quick Resume. Los estados vienen del agente; aquí solo se
// traducen a los nombres que ve el usuario.

import { relative } from "./format";
import type { Game, ResumeStage, Session, SessionBadge, SessionState, SessionTier } from "./types";

/** Estado visible en el Switcher y en Quick Resume. */
export type VisibleState =
  | "playing" | "background" | "suspending" | "suspended" | "saved" | "resuming" | "starting" | "closing" | "incompatible" | "lost" | "error";

export const VISIBLE_LABEL: Record<VisibleState, string> = {
  playing: "Jugando",
  background: "En segundo plano",
  suspending: "Suspendiendo",
  suspended: "Suspendido",
  // En disco (QRE): no hay proceso congelado, así que no se llama «suspendido».
  saved: "Guardado",
  resuming: "Reanudando",
  closing: "Cerrando",
  starting: "Iniciando",
  // QR-0 en esta sesión: puede ser por anticheat, por una incompatibilidad confirmada o por un fallo
  // temporal. El motivo exacto va en el detalle; la etiqueta no afirma que sea «no compatible».
  incompatible: "Sin Quick Resume",
  lost: "Sesión perdida",
  error: "Error de recuperación",
};

/** Etapas en las que el proceso ya corre pero la ventana aún no está confirmada al frente. */
const WINDOW_PENDING: ResumeStage[] = ["PROCESS_RESUMED", "WINDOW_DISCOVERY", "WINDOW_RESTORING", "FOCUS_REQUESTED"];

export const STAGE_LABEL: Record<ResumeStage, string> = {
  SUSPENDED: "Suspendido",
  RESUMING: "Reanudando procesos",
  PROCESS_RESUMED: "Procesos reanudados",
  WINDOW_DISCOVERY: "Buscando su ventana",
  WINDOW_RESTORING: "Restaurando su ventana",
  FOCUS_REQUESTED: "Trayéndolo al frente",
  FOREGROUND_CONFIRMED: "En primer plano",
  BACKGROUND_ACTIVE: "Activo en segundo plano",
  NO_WINDOW: "Sin ventana",
  RESUME_FAILED: "No se pudo reanudar",
};

export function visibleState(
  s: Pick<Session, "state" | "tier"> & {
    failure?: Session["failure"];
    lifecycle?: Session["lifecycle"];
    resume_stage?: Session["resume_stage"];
  },
): VisibleState {
  // El agente marca como ORPHANED una sesión «suspendida» cuyos procesos ya no existen.
  if (s.lifecycle === "ORPHANED") return "lost";
  // «Jugando» solo cuando la ventana está confirmada al frente (o el juego no tiene ventana).
  if (s.state === "RUNNING" && s.resume_stage === "BACKGROUND_ACTIVE") return "background";
  if (s.state === "RUNNING" && s.resume_stage && WINDOW_PENDING.includes(s.resume_stage)) return "resuming";
  switch (s.state) {
    case "LAUNCHING":
      return "starting";
    case "RUNNING":
      return s.tier === "QR0" ? "incompatible" : "playing";
    case "CAPTURING":
      return "suspending";
    case "SUSPENDED":
      return "suspended";
    case "SAVED":
      return "saved";
    case "RESTORING":
      return "resuming";
    case "CLOSING":
      return "closing";
    case "FAILED":
      return s.failure === "RESTORE_FAILED" || s.failure === "CORRUPT" ? "error" : "lost";
    case "ENDED":
      return "lost";
  }
}

export function badgeState(b: SessionBadge): VisibleState {
  return visibleState({ state: b.state, tier: b.tier });
}

export const TIER_LABEL: Record<SessionTier, string> = {
  QR1: "En memoria",
  QRE: "Guardada en disco",
  QR0: "Sin Quick Resume",
};

/** Estados en los que el agente está trabajando: los botones normales se desactivan. */
export const BUSY: SessionState[] = ["LAUNCHING", "CAPTURING", "RESTORING", "CLOSING"];

/** Explicación breve de qué sobrevive y qué no (nunca promete más de lo que hay). */
export function persistenceNote(s: Session): string {
  if (s.tier === "QRE") return "Sobrevive a apagar y reiniciar: el estado está guardado y verificado en disco.";
  if (s.tier === "QR0") return "En esta partida no se suspende: el motivo aparece abajo.";
  return "Sobrevive a la suspensión y a la hibernación de Windows. Se pierde si apagas (también con Inicio rápido) o reinicias, si cierras el juego o si el proceso termina.";
}

/** Qué pasó con la sesión la última vez que Windows se suspendió, hibernó o se apagó. */
export function continuityNote(s: Session): string | null {
  switch (s.continuity) {
    case "SYSTEM_SUSPENDED":
      return "Windows se está suspendiendo con esta sesión en pausa.";
    case "PRESERVED":
      return `Conservada tras la suspensión o hibernación de Windows${s.continuity_at ? ` (${relative(s.continuity_at).toLowerCase()})` : ""}: mismo proceso, verificado por NOVA.`;
    case "LOST":
      return "Se perdió con el apagado o el reinicio de Windows.";
    case "RECOVERY_FAILED":
      return "NOVA no pudo comprobarla al volver de la suspensión de Windows.";
    default:
      return null;
  }
}

/** Estado de un juego para portadas y filas: el de su sesión si la hay; si no, cerrado o no instalado. */
export type GameStatus = VisibleState | "closed" | "absent";

export const STATUS_LABEL: Record<GameStatus, string> = { ...VISIBLE_LABEL, closed: "Cerrado", absent: "No instalado" };

export function gameStatus(game: Pick<Game, "install_state" | "session"> | null, session?: Session | null): GameStatus {
  if (session && session.state !== "ENDED") return visibleState(session);
  if (game?.session && game.session.state !== "ENDED") return badgeState(game.session);
  if (game && game.install_state !== "INSTALLED" && game.install_state !== "UPDATING") return "absent";
  return "closed";
}

/** Estados que se marcan sobre la portada (los demás van en la línea de texto). */
export const CHIP_STATES: GameStatus[] = ["playing", "background", "suspending", "suspended", "saved", "resuming", "starting", "closing", "lost", "error", "incompatible"];
