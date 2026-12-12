// Resultado real de «Reanudar», «Ir al juego» o un cambio de juego desde el Switcher.
//
// El proceso y la ventana se recuperan por separado. La capa nativa (Tauri) cede el derecho de
// primer plano al agente y, si hace falta, activa ella la ventana; después el agente confirma con
// GetForegroundWindow. Aquí solo se interpreta la respuesta: nunca se da por recuperado un juego
// que Windows dejó detrás de otra ventana.

import { request } from "./transport";
import type { FocusResult, ResumeStage, Session } from "./types";

export type FocusOutcome = "foreground" | "background" | "no_window" | "pending";

export const BACKGROUND_MSG = "El juego está activo en segundo plano. Selecciónalo para volver a él.";

interface AnyResp {
  focus?: FocusResult;
  stage?: ResumeStage | null;
  resume_stage?: ResumeStage | null;
  target?: AnyResp;
}

/** Etapa final que comunica una respuesta del agente (directa o dentro de `target`). */
export function stageOf(r: unknown): ResumeStage | null {
  const v = (r ?? {}) as AnyResp;
  return v.focus?.stage ?? v.target?.focus?.stage ?? v.resume_stage ?? v.stage ?? v.target?.resume_stage ?? v.target?.stage ?? null;
}

export function outcomeOf(r: unknown): FocusOutcome {
  switch (stageOf(r)) {
    case "FOREGROUND_CONFIRMED":
      return "foreground";
    case "BACKGROUND_ACTIVE":
      return "background";
    case "NO_WINDOW":
      return "no_window";
    case null:
      // Juego recién abierto (aún sin ventana que recuperar).
      return "foreground";
    default:
      return "pending";
  }
}

/** «Traer al frente» un juego en marcha. */
export async function bringToFront(s: Pick<Session, "id">): Promise<FocusOutcome> {
  return outcomeOf(await request({ method: "session_focus", params: { id: s.id } }));
}

/** Texto para el usuario según el resultado. `null` si no hay nada que decir. */
export function outcomeMessage(name: string, o: FocusOutcome, verb = "reanudado"): { text: string; tone: "ok" | "info" } {
  switch (o) {
    case "foreground":
      return { text: `${name} ${verb}.`, tone: "ok" };
    case "background":
      return { text: `${name}: ${BACKGROUND_MSG}`, tone: "info" };
    case "no_window":
      return { text: `${name} ${verb} (no tiene ventana que mostrar).`, tone: "ok" };
    case "pending":
      return { text: `${name} ${verb}; comprobando su ventana…`, tone: "info" };
  }
}

/**
 * Resultado real de entrar a un juego (Jugar, Reanudar, Ir al juego), para la transición:
 * - `foreground`: Windows confirmó el juego delante.
 * - `background`: en marcha, pero Windows lo dejó detrás.
 * - `waiting`: se está abriendo (p. ej. a través de Steam); aún no hay proceso o ventana.
 * - `no_window`: en marcha sin ventana que mostrar.
 * - `untracked`: se abrió, pero NOVA no puede identificar su proceso.
 * - `none`: no se hizo nada (error ya avisado, o hace falta una confirmación).
 */
export type EnterOutcome = "foreground" | "background" | "waiting" | "no_window" | "pending" | "untracked" | "none";
export interface EnterResult {
  outcome: EnterOutcome;
  sessionId?: string;
}
