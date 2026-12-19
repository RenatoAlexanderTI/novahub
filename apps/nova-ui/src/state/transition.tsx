// Transiciones entre NOVA y los juegos (ventana principal).
//
// La animación pertenece a NOVA; el cambio real de ventana lo hacen NOVA Agent y la capa nativa
// con Win32 (AllowSetForegroundWindow → SetForegroundWindow → GetForegroundWindow). Esta máquina
// de estados solo da por «dentro del juego» lo que Windows confirmó:
//
//   idle ──Jugar/Reanudar──▶ entering ──resultado──▶ active        (primer plano confirmado: NOVA se minimiza)
//                                  │                 ├▶ waiting     (abriéndose, p. ej. vía Steam: se espera
//                                  │                 │               el proceso y su ventana, sin plazo artificial)
//                                  │                 ├▶ background  (en marcha, pero Windows lo dejó detrás)
//                                  │                 ├▶ untracked   (abierto sin seguimiento)
//                                  │                 └▶ idle        (error ya avisado o hace falta confirmar)
//   waiting ──ventana confirmada──▶ active · ──fallo/plazo──▶ failed
//   active ──NOVA vuelve a primer plano──▶ returning ──▶ idle
//
// Mientras hay una transición en curso, Jugar/Reanudar se ignoran: pulsar A varias veces no abre
// el mismo juego dos veces. NOVA nunca se cierra: solo se minimiza cuando el juego está delante.

import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { bringToFront, type EnterResult } from "../lib/focus";
import { focusEl } from "../nav";
import { rumble } from "../lib/pad";
import { play } from "../lib/sound";
import { onNative, request, windowControls } from "../lib/transport";
import type { Game, QuickResumeState } from "../lib/types";
import { useStore } from "./store";

export type Phase = "idle" | "entering" | "waiting" | "active" | "background" | "untracked" | "failed" | "returning";
export type EnterKind = "play" | "resume" | "focus";

export interface TransitionState {
  phase: Phase;
  game: Game | null;
  kind: EnterKind;
  sessionId?: string;
  /** Rectángulo de la portada de origen (para expandirla). */
  from: DOMRect | null;
  note: string | null;
  /** Desde cuándo se espera (para mostrar la carga solo si tarda). */
  since: number;
}

interface Ctx {
  state: TransitionState;
  /** Entra en un juego con transición. `run` hace la operación real y devuelve su resultado. */
  enter: (game: Game, kind: EnterKind, run: () => Promise<EnterResult>) => void;
  /** Cierra la capa de transición y se queda en NOVA (el juego sigue como esté). */
  dismiss: () => void;
  /** Reintenta traer el juego al frente (botón de la capa). */
  retryFront: () => void;
  busy: boolean;
}

const IDLE: TransitionState = { phase: "idle", game: null, kind: "play", from: null, note: null, since: 0 };
const WAIT_LIMIT_MS = 120_000;
const POLL_MS = 1200;

const TransitionContext = createContext<Ctx | null>(null);

export function useTransition(): Ctx {
  const c = useContext(TransitionContext);
  if (!c) throw new Error("useTransition fuera de TransitionProvider");
  return c;
}

/** Portada de origen: la que tiene el foco (si es una portada), para expandirla. */
function sourceRect(): DOMRect | null {
  const a = document.activeElement as HTMLElement | null;
  const art = a?.matches("[data-art]") ? a : a?.querySelector("[data-art]") ?? a?.closest(".hero")?.querySelector(".hero__title, .hero__logo");
  return art ? art.getBoundingClientRect() : null;
}

export function TransitionProvider({ children }: { children: ReactNode }) {
  const { launch, registerLauncher, notify, refreshQr, games } = useStore();
  const [state, setState] = useState<TransitionState>(IDLE);
  const ref = useRef(state);
  ref.current = state;
  const poll = useRef<number | undefined>(undefined);
  /** Dónde estaba el foco al entrar: al volver a NOVA se recupera ahí (o en su sucesor). */
  const origin = useRef<{ el: HTMLElement | null; key: string | null }>({ el: null, key: null });
  const restoreFocus = useCallback(() => {
    requestAnimationFrame(() => {
      const { el, key } = origin.current;
      const byKey = key ? document.querySelector<HTMLElement>(`[data-focus-key="${CSS.escape(key)}"]`) : null;
      const target =
        (el?.isConnected && el.matches("[data-nav]:not([disabled])") ? el : null) ??
        byKey ??
        document.querySelector<HTMLElement>("main [data-autofocus]:not([disabled])") ??
        document.querySelector<HTMLElement>("main [data-nav]:not([disabled])");
      if (target) focusEl(target, { sound: false });
    });
  }, []);

  const stopPoll = () => {
    window.clearTimeout(poll.current);
    poll.current = undefined;
  };

  const set = useCallback((s: Partial<TransitionState>) => setState((prev) => ({ ...prev, ...s })), []);

  /** El juego está delante (confirmado por Windows): NOVA se aparta sin cerrarse. */
  const arrived = useCallback(() => {
    stopPoll();
    play("game-start");
    set({ phase: "active", note: null });
    void windowControls.minimize().catch(() => {});
    refreshQr();
  }, [refreshQr, set]);

  const handle = useCallback(
    (r: EnterResult) => {
      const sessionId = r.sessionId ?? ref.current.sessionId;
      switch (r.outcome) {
        case "foreground":
          set({ sessionId });
          arrived();
          return;
        case "background":
          stopPoll();
          play("qr-memory");
          set({ phase: "background", sessionId, note: "El juego está activo en segundo plano: Windows no permitió traerlo al frente." });
          return;
        case "waiting":
        case "pending":
          set({ phase: "waiting", sessionId, since: ref.current.since || performance.now() });
          return;
        case "no_window":
          stopPoll();
          set({ phase: "untracked", sessionId, note: "El juego está en marcha pero no tiene ventana que mostrar." });
          return;
        case "untracked":
          stopPoll();
          set({ phase: "untracked", sessionId, note: "Se abrió, pero NOVA no puede seguir su proceso: no puede confirmar cuándo está delante." });
          return;
        case "none":
          stopPoll();
          setState(IDLE);
          restoreFocus();
          return;
      }
    },
    [arrived, set, restoreFocus],
  );

  // Espera real: sesión en marcha → pedir su ventana al frente → confirmar con Windows.
  const tick = useCallback(async () => {
    const s = ref.current;
    if (s.phase !== "waiting" || !s.sessionId) return;
    if (performance.now() - s.since > WAIT_LIMIT_MS) {
      play("transition-error");
      set({ phase: "failed", note: "El juego aún no ha mostrado su ventana. Puede seguir abriéndose: puedes esperar o volver a NOVA." });
      return;
    }
    try {
      const qr = await request<QuickResumeState>({ method: "quick_resume_state" });
      const sess = qr.sessions.find((x) => x.id === s.sessionId);
      if (!sess || sess.state === "ENDED" || sess.state === "FAILED") {
        play("transition-error");
        set({ phase: "failed", note: sess?.detail ?? "El juego se cerró o no llegó a abrirse." });
        return;
      }
      if (sess.state === "RUNNING") {
        // La ventana de NOVA sigue delante: la capa nativa puede ceder el primer plano al juego.
        const o = await bringToFront(sess);
        if (ref.current.phase !== "waiting") return;
        if (o === "foreground") return arrived();
        if (o === "background" && sess.main_hwnd != null) return handle({ outcome: "background", sessionId: sess.id });
        // Sin ventana todavía (o pendiente): se sigue esperando.
      }
    } catch {
      // El agente puede estar ocupado un instante: se reintenta.
    }
    if (ref.current.phase === "waiting") poll.current = window.setTimeout(() => void tick(), POLL_MS);
  }, [arrived, handle, set]);

  useEffect(() => {
    if (state.phase === "waiting" && poll.current === undefined) poll.current = window.setTimeout(() => void tick(), 300);
    if (state.phase !== "waiting") stopPoll();
  }, [state.phase, tick]);

  const enter = useCallback(
    (game: Game, kind: EnterKind, run: () => Promise<EnterResult>) => {
      const p = ref.current.phase;
      // Una transición a la vez: pulsar A varias veces no abre el juego dos veces.
      if (p === "entering" || p === "waiting") return;
      const a = document.activeElement as HTMLElement | null;
      origin.current = { el: a, key: a?.closest("[data-focus-key]")?.getAttribute("data-focus-key") ?? null };
      setState({ phase: "entering", game, kind, from: sourceRect(), note: null, since: performance.now(), sessionId: undefined });
      play("game-enter");
      rumble(0.35, 110);
      void run()
        .then(handle)
        .catch((e: unknown) => {
          play("transition-error");
          set({ phase: "failed", note: e instanceof Error ? e.message : String(e) });
        });
    },
    [handle, set],
  );

  // Las confirmaciones (QR0, cerrar para hacer sitio) vuelven a entrar por aquí.
  useEffect(() => {
    registerLauncher((g, confirmQr0) => enter(g, "play", () => launch(g, confirmQr0)));
    return () => registerLauncher(null);
  }, [enter, launch, registerLauncher]);

  // Relevo desde el Switcher: un juego que se está abriendo y aún no tiene ventana.
  const gamesRef = useRef(games);
  gamesRef.current = games;
  useEffect(
    () =>
      onNative<string>("nova://navigate", (r) => {
        if (!r.startsWith("enter:")) return;
        const [, gameId, sessionId] = r.split(":");
        const game = gamesRef.current.find((g) => g.id === gameId);
        if (!game) return;
        stopPoll();
        setState({ phase: "waiting", game, kind: "play", sessionId, from: null, note: null, since: performance.now() });
      }),
    [],
  );

  const dismiss = useCallback(() => {
    stopPoll();
    const s = ref.current;
    if (s.phase === "waiting" && s.game) notify(`${s.game.name} sigue abriéndose. NOVA lo mostrará en Quick Resume cuando esté en marcha.`, "info");
    play("back");
    setState(IDLE);
    restoreFocus();
  }, [notify, restoreFocus]);

  const retryFront = useCallback(() => {
    const s = ref.current;
    if (!s.sessionId) return;
    set({ phase: "waiting", since: performance.now() });
  }, [set]);

  // Vuelta a NOVA (Switcher → Inicio, la combinación del mando, Alt+Tab, la barra de tareas):
  // si estábamos dentro de un juego, transición de regreso. El estado de la app no se perdió:
  // la ventana solo estaba minimizada.
  useEffect(() => {
    // Minimizada u oculta → vuelve a verse: regreso (aunque el juego se abriera desde el Switcher).
    let wasHidden = document.visibilityState === "hidden";
    const returning = () => {
      // Un instante de margen: si la vuelta es un relevo del Switcher (capa de espera), gana ese.
      window.setTimeout(() => {
        const p = ref.current.phase;
        if (p !== "active" && p !== "idle") return;
        setState({ ...IDLE, phase: "returning" });
        play("home-return");
        if (!document.activeElement || document.activeElement === document.body) restoreFocus();
        window.setTimeout(() => setState((s) => (s.phase === "returning" ? IDLE : s)), 520);
      }, 80);
    };
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        wasHidden = true;
        return;
      }
      if (wasHidden) {
        wasHidden = false;
        returning();
      }
    };
    // Alt+Tab o clic en la barra de tareas con NOVA detrás del juego (sin minimizar).
    const onFocus = () => {
      if (ref.current.phase === "active") returning();
    };
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("focus", onFocus);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("focus", onFocus);
    };
  }, [restoreFocus]);

  const busy = state.phase === "entering" || state.phase === "waiting";
  const value = useMemo(() => ({ state, enter, dismiss, retryFront, busy }), [state, enter, dismiss, retryFront, busy]);
  return <TransitionContext.Provider value={value}>{children}</TransitionContext.Provider>;
}
