// Acciones de juego compartidas por Inicio, Biblioteca, Detalle y Quick Resume. Todo lo hace
// NOVA Agent; aquí solo se piden las operaciones, se interpretan sus resultados reales y se
// acompañan de sonido y avisos. Las acciones destructivas siempre piden confirmación.

import { useCallback, useMemo } from "react";

import { outcomeOf, type EnterResult } from "../lib/focus";
import { play } from "../lib/sound";
import { NovaError, request } from "../lib/transport";
import type { Game, Session } from "../lib/types";
import { useStore } from "./store";
import { useTransition } from "./transition";

export type PrimaryKind = "resume" | "focus" | "play" | "install" | "progress" | "busy" | "details";

/** La acción principal según el estado REAL del juego (sesión del agente + instalación). */
export function primaryOf(g: Game | null | undefined, s: Session | null | undefined): { kind: PrimaryKind; label: string } {
  if (s) {
    if (s.state === "SUSPENDED" || s.state === "SAVED") return s.recoverable ? { kind: "resume", label: "Reanudar" } : { kind: "details", label: "Ver sesión" };
    if (s.state === "RUNNING") return { kind: "focus", label: s.resume_stage === "BACKGROUND_ACTIVE" ? "Traer al frente" : "Ir al juego" };
    if (s.state === "FAILED" && s.recoverable) return { kind: "resume", label: "Reintentar" };
    if (["LAUNCHING", "CAPTURING", "RESTORING", "CLOSING"].includes(s.state)) return { kind: "busy", label: "Un momento…" };
  }
  if (!g) return { kind: "details", label: "Detalles" };
  switch (g.install_state) {
    case "INSTALLED":
      return { kind: "play", label: "Jugar" };
    case "INSTALLING":
    case "UPDATING":
      return { kind: "progress", label: "Ver progreso" };
    case "NOT_INSTALLED":
      if (g.install_requested_at) return { kind: "progress", label: "Ver progreso" };
      return g.source === "STEAM" || g.source === "EPIC" ? { kind: "install", label: "Instalar" } : { kind: "details", label: "Ver detalles" };
    default:
      // Carpeta perdida, no disponible, estado desconocido: la ficha explica qué pasa.
      return { kind: "details", label: "Ver detalles" };
  }
}

/** Sesión viva de un juego, si la hay. */
export function sessionOf(sessions: Session[] | undefined, gameId: string | null | undefined): Session | null {
  if (!gameId || !sessions) return null;
  return sessions.find((s) => s.game_id === gameId && s.state !== "ENDED") ?? null;
}

export function useGameActions() {
  const { launch, run, notify, refreshQr, setConfirm, navigate, games, install } = useStore();
  const transition = useTransition();
  const gameOf = useCallback((s: Session) => (s.game_id ? games.find((g) => g.id === s.game_id) ?? null : null), [games]);

  const fail = useCallback(
    (e: unknown) => {
      play("qr-error");
      notify(e instanceof NovaError ? e.message : String(e), "error");
    },
    [notify],
  );

  /** Operación real de reanudar o traer al frente, traducida al resultado de la transición. */
  const sessionOp = useCallback(
    (method: "session_resume" | "session_focus", s: Session) => async (): Promise<EnterResult> => {
      try {
        const r = await request({ method, params: { id: s.id } });
        return { outcome: outcomeOf(r), sessionId: s.id };
      } catch (e) {
        fail(e);
        return { outcome: "none" };
      } finally {
        refreshQr();
      }
    },
    [fail, refreshQr],
  );

  // Reanudar y «Ir al juego» pasan por la transición (la capa muestra el juego y confirma con
  // Windows antes de apartar NOVA). Sin juego en la biblioteca, se hace sin transición.
  const resume = useCallback(
    async (s: Session) => {
      const g = gameOf(s);
      if (g) return transition.enter(g, "resume", sessionOp("session_resume", s));
      play("qr-resume");
      const r = await sessionOp("session_resume", s)();
      if (r.outcome !== "none") play("qr-resumed");
    },
    [gameOf, sessionOp, transition],
  );

  const focus = useCallback(
    async (s: Session) => {
      const g = gameOf(s);
      if (g) return transition.enter(g, "focus", sessionOp("session_focus", s));
      await sessionOp("session_focus", s)();
    },
    [gameOf, sessionOp, transition],
  );

  const offerClose = useCallback(
    (c: { session_id: string; game_name: string; commit: number | null; would_fix: boolean }, reason: string) => {
      play("qr-memory");
      setConfirm({
        title: `¿Cerrar ${c.game_name} para hacer sitio?`,
        body: `${reason} ${c.would_fix ? "" : "Cerrarlo puede no bastar. "}Se le pedirá que se cierre de forma ordenada; perderás lo que no hayas guardado dentro del juego.`,
        accept: `Cerrar ${c.game_name}`,
        danger: true,
        run: async () => {
          const r = await run(() => request({ method: "session_close", params: { id: c.session_id, confirm: true } }));
          if (r !== undefined) notify(`Cerrando ${c.game_name}…`, "info");
          refreshQr();
        },
      });
    },
    [notify, refreshQr, run, setConfirm],
  );

  const suspend = useCallback(
    async (s: Session) => {
      play("qr-suspend");
      try {
        await request({ method: "session_suspend", params: { id: s.id } });
        play("qr-suspended");
        notify(`${s.game_name} suspendido.`, "ok");
      } catch (e) {
        const c = e instanceof NovaError ? e.data?.close_candidate : undefined;
        if (e instanceof NovaError && c) offerClose(c, e.message);
        else fail(e);
      }
      refreshQr();
    },
    [fail, notify, offerClose, refreshQr],
  );

  const close = useCallback(
    (s: Session) => {
      play("menu-open");
      setConfirm({
        title: `¿Cerrar ${s.game_name}?`,
        body:
          (s.state === "SUSPENDED" ? "NOVA lo reanudará y le pedirá que se cierre de forma ordenada. " : "NOVA le pedirá que se cierre de forma ordenada. ") +
          "No todos los juegos guardan al cerrarse: perderás el progreso que no hayas guardado dentro del juego. Si no se cierra en unos segundos, te lo dirá y podrás forzarlo.",
        accept: "Cerrar juego",
        danger: true,
        run: async () => {
          try {
            await request({ method: "session_close", params: { id: s.id, confirm: true } });
            play("qr-closed");
            notify(`Cerrando ${s.game_name}…`, "info");
          } catch (e) {
            fail(e);
          }
          refreshQr();
        },
      });
    },
    [fail, notify, refreshQr, setConfirm],
  );

  const forceClose = useCallback(
    (s: Session) => {
      play("menu-open");
      setConfirm({
        title: `¿Forzar el cierre de ${s.game_name}?`,
        body: "Se terminarán sus procesos sin darle opción a guardar. Úsalo solo si el juego no responde: perderás todo lo que no esté guardado.",
        accept: "Forzar cierre",
        danger: true,
        run: async () => {
          try {
            await request({ method: "session_force_close", params: { id: s.id, confirm: true } });
            play("qr-closed");
            notify(`${s.game_name} cerrado a la fuerza.`, "ok");
          } catch (e) {
            fail(e);
          }
          refreshQr();
        },
      });
    },
    [fail, notify, refreshQr, setConfirm],
  );

  const playGame = useCallback(
    async (g: Game) => {
      transition.enter(g, "play", async () => {
        const r = await launch(g);
        refreshQr();
        return r;
      });
    },
    [launch, refreshQr, transition],
  );

  /** Ejecuta la acción principal del juego (la que muestra su botón principal). */
  const primary = useCallback(
    (g: Game | null, s: Session | null) => {
      const p = primaryOf(g, s);
      if (p.kind === "resume" && s) return resume(s);
      if (p.kind === "focus" && s) return focus(s);
      if (p.kind === "play" && g) return playGame(g);
      if (p.kind === "install" && g) {
        play("select");
        return install(g);
      }
      if ((p.kind === "details" || p.kind === "progress") && g) {
        play("select");
        navigate({ name: "game", id: g.id });
      }
    },
    [focus, install, navigate, playGame, resume],
  );

  return useMemo(
    () => ({ resume, focus, suspend, close, forceClose, playGame, primary, offerClose }),
    [resume, focus, suspend, close, forceClose, playGame, primary, offerClose],
  );
}
