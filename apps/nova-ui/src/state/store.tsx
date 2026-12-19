import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { outcomeOf, stageOf, type EnterResult } from "../lib/focus";
import { changesText, mismatchOf } from "../lib/qrx";
import { NovaError, agentStatus, onAgentEvent, onNative, request } from "../lib/transport";
import type { AgentInfo, Game, LaunchResult, LibraryAccounts, MetricsSnapshot, ProviderStatus, QuickResumeState } from "../lib/types";

export type Route =
  | { name: "home" }
  | { name: "library" }
  | { name: "game"; id: string }
  | { name: "quick-resume" }
  | { name: "settings"; section?: string };

export interface Toast { id: number; tone: "info" | "error" | "ok"; text: string }

/** Confirmación pendiente (p. ej. cambiar desde un juego que no se puede suspender). */
export interface PendingConfirm { title: string; body: string; accept: string; danger?: boolean; run: () => Promise<void> }

interface Store {
  games: Game[];
  hiddenGames: Game[];
  loaded: boolean;
  agent: AgentInfo | null;
  agentConnected: boolean;
  /** Causa real del último fallo de conexión con el agente (se muestra tal cual). */
  agentError: string | null;
  providers: ProviderStatus[];
  /** Bibliotecas de las cuentas (Steam, Epic): conexión y sincronización. */
  accounts: LibraryAccounts | null;
  refreshAccounts: () => Promise<void>;
  /** Actualiza la biblioteca completa (instalados + cuentas + portadas). */
  syncLibrary: (force?: boolean) => Promise<void>;
  /** Abre el instalador oficial del cliente (Steam, Epic Games Launcher). */
  install: (g: Game) => Promise<void>;
  metrics: MetricsSnapshot | null;
  /** Sesiones de Quick Resume y memoria (eventos `session_changed`). */
  qr: QuickResumeState | null;
  refreshQr: () => Promise<void>;
  scanning: boolean;
  route: Route;
  navigate: (r: Route) => void;
  back: () => void;
  canGoBack: boolean;
  ambient: Game | null;
  setAmbient: (g: Game | null) => void;
  toasts: Toast[];
  notify: (text: string, tone?: Toast["tone"]) => void;
  dismiss: (id: number) => void;
  refresh: () => Promise<void>;
  scan: () => Promise<void>;
  /** Abre o reanuda un juego (switch_to) y devuelve su resultado real. */
  launch: (g: Game, confirmQr0?: boolean) => Promise<EnterResult>;
  /** La capa de transición se registra aquí para que las confirmaciones vuelvan a pasar por ella. */
  registerLauncher: (fn: ((g: Game, confirmQr0: boolean) => void) | null) => void;
  confirm: PendingConfirm | null;
  setConfirm: (c: PendingConfirm | null) => void;
  /** Ejecuta una acción y muestra el error como aviso. */
  run: <T>(fn: () => Promise<T>) => Promise<T | undefined>;
}

const Ctx = createContext<Store | null>(null);

export function useStore(): Store {
  const s = useContext(Ctx);
  if (!s) throw new Error("useStore fuera de StoreProvider");
  return s;
}

export function StoreProvider({ children }: { children: ReactNode }) {
  const [games, setGames] = useState<Game[]>([]);
  const [hiddenGames, setHidden] = useState<Game[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [agent, setAgent] = useState<AgentInfo | null>(null);
  const [agentConnected, setConnected] = useState(true);
  const [agentError, setAgentError] = useState<string | null>(null);
  const [providers, setProviders] = useState<ProviderStatus[]>([]);
  const [accounts, setAccounts] = useState<LibraryAccounts | null>(null);
  const [metrics, setMetrics] = useState<MetricsSnapshot | null>(null);
  const [qr, setQr] = useState<QuickResumeState | null>(null);
  const qrRef = useRef(qr);
  qrRef.current = qr;
  const qrTimer = useRef<number | undefined>(undefined);
  const [scanning, setScanning] = useState(false);
  const [history, setHistory] = useState<Route[]>([{ name: "home" }]);
  const [ambient, setAmbient] = useState<Game | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [confirm, setConfirm] = useState<PendingConfirm | null>(null);
  const toastId = useRef(0);

  const notify = useCallback((text: string, tone: Toast["tone"] = "info") => {
    const id = ++toastId.current;
    setToasts((t) => [...t.slice(-2), { id, tone, text }]);
    window.setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), tone === "error" ? 7000 : 4000);
  }, []);
  const dismiss = useCallback((id: number) => setToasts((t) => t.filter((x) => x.id !== id)), []);

  const run = useCallback(
    async <T,>(fn: () => Promise<T>) => {
      try {
        return await fn();
      } catch (e) {
        notify(e instanceof NovaError ? e.message : String(e), "error");
        return undefined;
      }
    },
    [notify],
  );

  const refresh = useCallback(async () => {
    try {
      const all = await request<Game[]>({ method: "library_list", params: { include_hidden: true } });
      setGames(all.filter((g) => !g.hidden));
      setHidden(all.filter((g) => g.hidden));
      setLoaded(true);
      setConnected(true);
      setAgentError(null);
    } catch (e) {
      setLoaded(true);
      const unavailable = e instanceof NovaError && /UNAVAILABLE$/.test(e.code);
      if (unavailable) {
        // Sin agente: banner persistente con la causa exacta (no un aviso que desaparece).
        setConnected(false);
        setAgentError((e as Error).message);
      } else {
        notify(String((e as Error).message), "error");
      }
    }
  }, [notify]);

  // Varios eventos seguidos (una transición registra varios) → una sola petición.
  const refreshQr = useCallback(async () => {
    window.clearTimeout(qrTimer.current);
    await new Promise<void>((resolve) => {
      qrTimer.current = window.setTimeout(async () => {
        const s = await request<QuickResumeState>({ method: "quick_resume_state" }).catch(() => null);
        if (s) setQr(s);
        resolve();
      }, 60);
    });
  }, []);

  const refreshAccounts = useCallback(async () => {
    const a = await request<LibraryAccounts>({ method: "library_accounts" }).catch(() => null);
    if (a) setAccounts(a);
  }, []);

  const loadMeta = useCallback(async () => {
    const [info, prov] = await Promise.all([
      request<AgentInfo>({ method: "agent_info" }).catch(() => null),
      request<ProviderStatus[]>({ method: "providers_status" }).catch(() => null),
      refreshAccounts(),
    ]);
    if (info) {
      setAgent(info);
      setScanning(info.scanning);
    }
    if (prov) setProviders(prov);
  }, []);

  // Carga inicial + eventos del agente.
  useEffect(() => {
    agentStatus()
      .then((s) => {
        if (s && !s.connected && s.error) setAgentError(s.error);
      })
      .catch(() => {});
    refresh();
    loadMeta();
    refreshQr();
    return onAgentEvent(
      (ev) => {
        if (ev.kind === "library_changed") refresh();
        if (ev.kind === "session_changed" || ev.kind === "library_changed" || ev.kind === "qrx_changed") refreshQr();
        if (ev.kind === "agent_notice") notify(ev.message, ev.level === "error" ? "error" : "info");
        if (ev.kind === "scan_started") setScanning(true);
        if (ev.kind === "scan_finished") {
          setScanning(false);
          setProviders(ev.providers);
        }
        if (ev.kind === "library_accounts_changed") setAccounts((prev) => (prev ? { ...prev, accounts: ev.accounts } : prev));
      },
      (connected, error) => {
        setConnected(connected);
        if (connected) {
          setAgentError(null);
          refresh();
          loadMeta();
          refreshQr();
        } else {
          // Se conserva la causa más precisa (la de /rpc o la del arranque del agente) y se
          // vuelve a consultar para actualizarla.
          setAgentError((prev) => prev ?? error);
          refresh();
        }
      },
    );
  }, [refresh, loadMeta, refreshQr]);

  // Métricas: cada 5 s, solo con la ventana visible (no consumir en segundo plano).
  useEffect(() => {
    let timer: number | undefined;
    const tick = async () => {
      if (document.visibilityState === "visible") {
        const m = await request<MetricsSnapshot>({ method: "metrics_snapshot" }).catch(() => null);
        if (m) setMetrics(m);
      }
      timer = window.setTimeout(tick, 5000);
    };
    tick();
    const onVis = () => {
      if (document.visibilityState === "visible") {
        window.clearTimeout(timer);
        tick();
      }
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, []);

  const scan = useCallback(async () => {
    const r = await run(() => request<{ started: boolean }>({ method: "library_scan" }));
    if (r?.started) setScanning(true);
  }, [run]);

  const syncLibrary = useCallback(
    async (force = true) => {
      const r = await run(() => request<{ started: boolean }>({ method: "library_sync", params: { force } }));
      if (r?.started) setScanning(true);
    },
    [run],
  );

  const install = useCallback(
    async (g: Game) => {
      // El agente abre el cliente oficial; aquí no se finge que la instalación empezó.
      const r = await run(() => request<{ opened: string; message: string }>({ method: "game_install", params: { id: g.id } }));
      if (r) notify(r.message, "info");
      refresh();
    },
    [run, notify, refresh],
  );

  // «Jugar» es un cambio de juego: si hay otro abierto desde NOVA, se suspende (si es compatible)
  // igual que desde el Switcher. Nunca quedan dos juegos activos sin que el usuario lo decida.
  const launcher = useRef<((g: Game, confirmQr0: boolean) => void) | null>(null);
  const registerLauncher = useCallback((fn: ((g: Game, confirmQr0: boolean) => void) | null) => {
    launcher.current = fn;
  }, []);
  const launch = useCallback(
    async (g: Game, confirmQr0 = false): Promise<EnterResult> => {
      const again = async () => {
        if (launcher.current) launcher.current(g, true);
        else await launch(g, true);
      };
      let r: { previous: { action?: string; session_id?: string } | null; target: LaunchResult };
      try {
        r = await request({ method: "switch_to", params: { game_id: g.id, confirm_qr0: confirmQr0 } });
      } catch (e) {
        if (e instanceof NovaError && e.code === "CONFIRM_QR0") {
          setConfirm({ title: "El juego actual no se puede suspender", body: e.message, accept: `Abrir ${g.name}`, run: again });
          return { outcome: "none" };
        }
        const env = mismatchOf(e);
        const saved = qrRef.current?.sessions.find((s) => s.game_id === g.id && s.state === "SAVED");
        if (env?.canAccept && saved) {
          // El juego o su emulador cambiaron desde que se guardó: decide el usuario.
          setConfirm({
            title: `${g.name} ha cambiado desde que se guardó`,
            body: `${changesText(env.changes)}\n\nEl estado puede no cargar bien. Si lo intentas, el archivo guardado no se modifica.`,
            accept: "Reanudar de todas formas",
            run: async () => {
              await request({ method: "session_accept_environment", params: { id: saved.id } });
              await again();
            },
          });
          return { outcome: "none" };
        }
        const c = e instanceof NovaError ? e.data?.close_candidate : undefined;
        if (e instanceof NovaError && c) {
          // Sin memoria para suspender el juego actual: se propone cerrar una sesión concreta.
          // NOVA no la cierra sin que el usuario lo acepte.
          setConfirm({
            title: `¿Cerrar ${c.game_name} para hacer sitio?`,
            body: `${e.message} Se le pedirá que se cierre de forma ordenada; perderás lo que no hayas guardado dentro del juego. Cuando termine, vuelve a abrir ${g.name}.`,
            accept: `Cerrar ${c.game_name}`,
            run: async () => {
              try {
                await request({ method: "session_close", params: { id: c.session_id, confirm: true } });
                notify(`Cerrando ${c.game_name}…`, "info");
              } catch (err) {
                notify(err instanceof NovaError ? err.message : String(err), "error");
              }
            },
          });
          return { outcome: "none" };
        }
        notify(e instanceof NovaError ? e.message : String(e), "error");
        return { outcome: "none" };
      }
      const t = r.target;
      if (r.previous?.action === "suspended") notify("El juego anterior quedó suspendido.", "info");
      const o = outcomeOf(r);
      if (o === "background") return { outcome: "background", sessionId: "session_id" in t ? t.session_id : (t as { id?: string }).id };
      if ("action" in t) {
        if (t.action === "launched") return { outcome: "waiting", sessionId: t.session_id };
        if (t.action === "launching") return { outcome: "waiting", sessionId: t.session_id };
        if (t.action === "launched_untracked") return { outcome: "untracked", sessionId: t.session_id };
        // «focused»: ya estaba en marcha y se pidió el primer plano.
        return { outcome: o === "foreground" && stageOf(r) === null ? "pending" : o, sessionId: t.session_id };
      }
      return { outcome: o, sessionId: (t as { id?: string }).id };
    },
    [notify],
  );

  const navigate = useCallback((r: Route) => {
    setHistory((h) => {
      const top = h[h.length - 1];
      if (JSON.stringify(top) === JSON.stringify(r)) return h;
      // Las secciones principales reinician la pila; el detalle se apila.
      return r.name === "game" ? [...h, r] : [r];
    });
  }, []);
  const back = useCallback(() => setHistory((h) => (h.length > 1 ? h.slice(0, -1) : h)), []);
  // El Switcher puede abrir la ventana principal en una sección concreta.
  useEffect(
    () =>
      onNative<string>("nova://navigate", (r) => {
        if (r === "quick-resume" || r === "library" || r === "settings" || r === "home") navigate({ name: r });
        else if (r.startsWith("game:")) navigate({ name: "game", id: r.slice(5) });
      }),
    [navigate],
  );

  const value = useMemo<Store>(
    () => ({
      games,
      hiddenGames,
      loaded,
      agent,
      agentConnected,
      agentError,
      providers,
      accounts,
      refreshAccounts,
      syncLibrary,
      install,
      metrics,
      qr,
      refreshQr,
      scanning,
      route: history[history.length - 1],
      navigate,
      back,
      canGoBack: history.length > 1,
      ambient,
      setAmbient,
      toasts,
      notify,
      dismiss,
      refresh,
      scan,
      launch,
      registerLauncher,
      confirm,
      setConfirm,
      run,
    }),
    [games, hiddenGames, loaded, agent, agentConnected, agentError, providers, accounts, refreshAccounts, syncLibrary, install, metrics, qr, refreshQr, scanning, history, navigate, back, ambient, toasts, notify, dismiss, refresh, scan, launch, registerLauncher, confirm, run],
  );

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
