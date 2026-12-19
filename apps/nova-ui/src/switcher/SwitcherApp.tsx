import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, Home, LayoutGrid, Loader2, Moon, Pause, Play, Save, Volume1, Volume2, VolumeX, X } from "lucide-react";

import { Cover, wideArt } from "../components/Cover";
import { NovaMark } from "../components/NovaMark";
import { SessionChip } from "../components/SessionChip";
import { sessionWhen } from "../components/game/SessionCard";
import { SessionMechanism } from "../components/qrx/Mechanism";
import { Button } from "../components/ui/Button";
import { PadHint } from "../components/ui/PadGlyph";
import { useGamepad } from "../hooks/useGamepad";
import { useInputModality, useSpatialNav } from "../hooks/useSpatialNav";
import { FocusRing, NavZone, focusable } from "../nav";
import { artVersion, bytes, hasArt, nameHue } from "../lib/format";
import { FAULT_TEXT, MECHANISM, changesText, keepText, mechanismOf, mismatchOf, retained } from "../lib/qrx";
import { BUSY, VISIBLE_LABEL, visibleState } from "../lib/sessions";
import { useTint } from "../lib/tint";
import { BACKGROUND_MSG, bringToFront, outcomeOf } from "../lib/focus";
import { motionAllowed } from "../lib/prefs";
import { NovaError, artUrl, isTauri, onAgentEvent, onNativeReady, request, shell } from "../lib/transport";
import { hibernateNow, hibernatePrompt } from "../lib/hibernate";
import type { CloseCandidate, Game, PowerState, QrGameCompat, QuickResumeState, Session, VolumeState, WindowMode } from "../lib/types";
import { sound } from "./sound";

/** Un elemento del Switcher: una sesión (con o sin juego en la biblioteca) o un juego. */
interface Item {
  key: string;
  name: string;
  game: Game | null;
  session: Session | null;
}

interface Confirm {
  title: string;
  body: string;
  accept: string;
  danger?: boolean;
  run: () => Promise<void>;
}

const LIBRARY_LIMIT = 14;

/**
 * NOVA Switcher: panel lateral sobre el juego, que sigue a la vista, para cambiar de partida.
 * Bloques: Ahora (juego activo y sus acciones), Quick Resume (sesiones) y Abrir otro juego.
 * Todo lo que muestra viene del agente: no hay estados ni cifras inventadas.
 */
export function SwitcherApp() {
  const [open, setOpen] = useState(!isTauri);
  const [epoch, setEpoch] = useState(0);
  const [games, setGames] = useState<Game[]>([]);
  const [qr, setQr] = useState<QuickResumeState | null>(null);
  /** ¿Se puede hibernar desde el Switcher? (según NOVA Agent; sin agente, no se ofrece). */
  const [canHibernate, setCanHibernate] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  /** Fase visual: abierto, cerrándose (animación de salida) o cambiando a otro juego. */
  const [phase, setPhase] = useState<"open" | "closing" | "switching">("open");
  const [launching, setLaunching] = useState<{ item: Item; from: DOMRect | null; verb: string } | null>(null);
  const firstRef = useRef<HTMLButtonElement | null>(null);
  const closingRef = useRef(false);
  /** Volumen del sistema (OSD): visible un momento tras cada cambio. */
  const [volume, setVolume] = useState<VolumeState | null>(null);
  const [volumeShownAt, setVolumeShownAt] = useState(0);
  const [volumeError, setVolumeError] = useState<string | null>(null);
  /** Modo de foco y overlay del juego en curso: con «Activación controlada» el juego se minimizó
   *  antes de abrir el Switcher (no se ve debajo); en el modo estándar sigue visible. */
  const [nowWindowMode, setNowWindowMode] = useState<{ gameId: string; mode: WindowMode; compat: string } | null>(null);

  useSpatialNav();
  useInputModality();

  const load = useCallback(async () => {
    try {
      const [g, s] = await Promise.all([
        request<Game[]>({ method: "library_list", params: { include_hidden: false } }),
        request<QuickResumeState>({ method: "quick_resume_state" }),
      ]);
      setGames(g);
      setQr(s);
      setError(null);
      request<PowerState>({ method: "power_state" })
        .then((p) => setCanHibernate(p.hibernate?.available === true))
        .catch(() => setCanHibernate(false));
    } catch (e) {
      setError(e instanceof NovaError ? e.message : String(e));
    }
  }, []);

  /** Oculta el Switcher. `animate`: animación de salida breve (no retrasa nada real). */
  const close = useCallback((animate = true) => {
    if (closingRef.current) return;
    closingRef.current = true;
    setConfirm(null);
    setBusy(null);
    sound.close();
    const done = () => {
      setOpen(false);
      setPhase("open");
      setLaunching(null);
      closingRef.current = false;
      void shell.hideSwitcher();
    };
    if (animate && motionAllowed()) {
      setPhase("closing");
      window.setTimeout(done, 170);
    } else done();
  }, []);

  // Apertura: atajo global (agente → Tauri) o petición de otra ventana.
  // Primero se registran las escuchas y después se avisa a la capa nativa de que React está
  // listo; esta responde si el Switcher debe abrirse ya (p. ej. NOVA se abrió con el atajo).
  useEffect(() => {
    const onOpen = () => {
      closingRef.current = false;
      setOpen(true);
      setPhase("open");
      setLaunching(null);
      setEpoch((e) => e + 1);
      setConfirm(null);
      setBusy(null);
      sound.open();
      load();
    };
    const offs: Array<() => void> = [];
    let cancelled = false;
    (async () => {
      offs.push(await onNativeReady("switcher://open", onOpen));
      offs.push(
        await onNativeReady("switcher://closed", () => {
          closingRef.current = false;
          setOpen(false);
          setPhase("open");
          setLaunching(null);
        }),
      );
      if (cancelled) return;
      if (await shell.switcherReady()) onOpen();
    })();
    offs.push(
      onAgentEvent((ev) => {
        if (ev.kind === "session_changed" || ev.kind === "library_changed" || ev.kind === "qrx_changed") load();
        if (ev.kind === "volume_changed") {
          setVolume({ level: ev.level, muted: ev.muted });
          setVolumeShownAt(Date.now());
        }
      }),
    );
    load();
    return () => {
      cancelled = true;
      offs.forEach((f) => f());
    };
  }, [load]);

  // Al abrir, el foco va al primer elemento (el juego activo, si lo hay).
  useEffect(() => {
    if (open) requestAnimationFrame(() => firstRef.current?.focus());
  }, [open, epoch]);

  const byId = useMemo(() => new Map(games.map((g) => [g.id, g])), [games]);
  const sessions = qr?.sessions ?? [];
  const active = sessions.find((s) => s.active) ?? sessions.find((s) => s.state === "RUNNING") ?? null;
  const resumeRow: Item[] = sessions
    .filter((s) => s !== active)
    .map((s) => ({ key: `s:${s.id}`, name: s.game_name, game: s.game_id ? byId.get(s.game_id) ?? null : null, session: s }));
  const inSession = new Set(sessions.map((s) => s.game_id).filter(Boolean));
  const libraryRow: Item[] = games
    .filter((g) => g.install_state === "INSTALLED" && !inSession.has(g.id))
    .sort((a, b) => (b.last_played_at ?? 0) - (a.last_played_at ?? 0) || a.name.localeCompare(b.name))
    .slice(0, LIBRARY_LIMIT)
    .map((g) => ({ key: `g:${g.id}`, name: g.name, game: g, session: null }));
  const nowItem: Item | null = active
    ? { key: `s:${active.id}`, name: active.game_name, game: active.game_id ? byId.get(active.game_id) ?? null : null, session: active }
    : null;
  const nowGameId = active?.state === "RUNNING" ? active.game_id ?? null : null;
  useEffect(() => {
    if (!open || !nowGameId) return;
    let cancelled = false;
    request<QrGameCompat>({ method: "qr_game_compat", params: { game_id: nowGameId } })
      .then((c) => !cancelled && setNowWindowMode({ gameId: nowGameId, mode: c.window_mode ?? "STANDARD", compat: c.compat.label }))
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [open, epoch, nowGameId]);
  const all = [nowItem, ...resumeRow, ...libraryRow].filter(Boolean) as Item[];
  const focused = all.find((i) => i.key === focusKey) ?? nowItem ?? all[0] ?? null;
  const hue = focused ? nameHue(focused.name) : 160;
  useTint(focused?.game, open);
  const clock = new Date().toLocaleTimeString("es", { hour: "2-digit", minute: "2-digit" });

  // ---------------------------------------------------------------- acciones

  const fail = useCallback((e: unknown) => {
    sound.error();
    setBusy(null);
    setError(e instanceof Error ? e.message : String(e));
  }, []);

  const switchTo = useCallback(
    async (item: Item, confirmQr0 = false) => {
      const gameId = item.session?.game_id ?? item.game?.id;
      if (!gameId) return;
      setError(null);
      const prev = active && active.game_id !== gameId ? active.game_name : null;
      const verb = item.session ? "Reanudando" : "Abriendo";
      // Transición: la portada elegida se expande sobre el Switcher mientras ocurre el cambio real.
      const from = (document.activeElement as HTMLElement | null)?.querySelector(".sw-card__art")?.getBoundingClientRect() ?? null;
      setLaunching({ item, from, verb: prev && active?.tier !== "QR0" ? `Suspendiendo ${prev} y ${verb.toLowerCase()}` : verb });
      setPhase("switching");
      setBusy(null);
      sound.switchGame();
      try {
        const r = await request({ method: "switch_to", params: { game_id: gameId, confirm_qr0: confirmQr0 } });
        if (outcomeOf(r) === "background") {
          // Reanudado, pero Windows lo dejó detrás: se dice y se ofrece traerlo al frente (Enter).
          setPhase("open");
          setLaunching(null);
          setError(`${item.name}: ${BACKGROUND_MSG}`);
          load();
          return;
        }
        // Se está abriendo (p. ej. a través de Steam) y aún no hay ventana: no se da por hecho.
        // NOVA toma el relevo con su capa de espera, que confirma con Windows y se aparta sola.
        const t = (r as { target?: { action?: string; session_id?: string } }).target;
        if (t && (t.action === "launched" || t.action === "launching") && t.session_id) {
          closingRef.current = false;
          setOpen(false);
          setPhase("open");
          setLaunching(null);
          void shell.showMain(`enter:${gameId}:${t.session_id}`);
          return;
        }
        // Hecho y confirmado: el juego ya está delante; el Switcher desaparece sin más espera.
        close(false);
      } catch (e) {
        setPhase("open");
        setLaunching(null);
        const candidate = e instanceof NovaError ? e.data?.close_candidate : undefined;
        if (e instanceof NovaError && candidate) {
          // Falta memoria: NOVA propone qué sesión cerrar, pero solo la cierra si el usuario acepta.
          setBusy(null);
          setConfirm(offerClose(candidate, e.message, item.name, load));
          return;
        }
        const env = mismatchOf(e);
        const saved = item.session;
        if (env && saved) {
          if (!env.canAccept) {
            fail(new Error(`${item.name} no se puede reanudar: ${env.changes.map((c) => c.message).join(" ")}`));
            return;
          }
          setConfirm({
            title: `${item.name} ha cambiado desde que se guardó`,
            body: `${changesText(env.changes)}\n\nEl estado puede no cargar bien. Si lo intentas, el archivo guardado no se modifica.`,
            accept: "Reanudar de todas formas",
            run: async () => {
              await request({ method: "session_accept_environment", params: { id: saved.id } });
              void switchTo(item);
            },
          });
          return;
        }
        if (e instanceof NovaError && e.code === "CONFIRM_QR0") {
          setBusy(null);
          setConfirm({
            title: "Este juego no se puede suspender",
            body: e.message,
            accept: `Abrir ${item.name}`,
            run: () => switchTo(item, true),
          });
          return;
        }
        fail(e);
      }
    },
    [active, close, fail, load],
  );

  const activate = useCallback(
    (item: Item) => {
      // Un cambio a la vez: pulsar A otra vez durante la transición no hace nada.
      if (phase !== "open" || closingRef.current) return;
      const s = item.session;
      if (s && BUSY.includes(s.state)) return;
      if (s && s === active) {
        // Volver al juego activo: traerlo al frente (la interfaz tiene el derecho de primer plano
        // porque acaba de recibir la pulsación) y comprobar que Windows lo aceptó.
        sound.select();
        bringToFront(s)
          .then((o) => {
            if (o === "background") {
              setError(`${s.game_name}: Windows no permitió traerlo al frente. Vuelve a pulsar para reintentarlo.`);
              load();
            } else {
              close(false);
            }
          })
          .catch(fail);
        return;
      }
      if (s && !s.recoverable && s.state !== "RUNNING") {
        setError(s.recover_note ?? s.detail ?? "Esta sesión no se puede recuperar.");
        sound.error();
        return;
      }
      if (!s?.game_id && !item.game) {
        setError("El juego ya no está en la biblioteca.");
        return;
      }
      switchTo(item);
    },
    [active, close, switchTo, fail, load, phase],
  );

  const secondary = useCallback(
    (item: Item | null) => {
      const s = item?.session;
      if (!s) return;
      // Cierre que no terminó (o que sigue esperando): la única salida es forzarlo, con confirmación.
      const stuck = s.actions.includes("force_close") && (s.state === "CLOSING" || s.state === "RUNNING");
      if (stuck || (!s.actions.includes("close") && s.actions.includes("force_close"))) {
        setConfirm(forceClose(s, load, setBusy));
      } else if (s.actions.includes("close")) {
        setConfirm({
          title: `¿Cerrar ${s.game_name}?`,
          body:
            (s.state === "SUSPENDED" ? "NOVA lo reanudará y le pedirá que se cierre de forma ordenada. " : "NOVA le pedirá que se cierre de forma ordenada. ") +
            "No todos los juegos guardan al cerrarse: perderás el progreso que no hayas guardado dentro del juego. Si no se cierra, te lo dirá y podrás forzarlo.",
          accept: "Cerrar juego",
          danger: true,
          run: async () => {
            setBusy(`Cerrando ${s.game_name}…`);
            await request({ method: "session_close", params: { id: s.id, confirm: true } });
            setBusy(null);
            load();
          },
        });
      } else if (s.actions.includes("discard")) {
        setConfirm({
          title: `¿Descartar la sesión de ${s.game_name}?`,
          body: s.checkpoint ? "Se borrará el estado guardado. No se podrá recuperar." : "La sesión desaparecerá de Quick Resume.",
          accept: "Descartar",
          danger: true,
          run: async () => {
            await request({ method: "session_discard", params: { id: s.id, confirm: true } });
            load();
          },
        });
      }
    },
    [load],
  );

  /** Acciones del juego en curso sin salir del panel: suspender y guardar un estado. */
  const suspendNow = useCallback(
    async (s: Session) => {
      sound.select();
      setError(null);
      setBusy(`Suspendiendo ${s.game_name}…`);
      try {
        await request({ method: "session_suspend", params: { id: s.id } });
        setBusy(null);
        load();
      } catch (e) {
        fail(e);
      }
    },
    [fail, load],
  );
  const saveNow = useCallback(
    async (s: Session) => {
      sound.select();
      setError(null);
      setBusy(`Guardando un estado de ${s.game_name}…`);
      const name = `Estado del ${new Date().toLocaleString("es", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}`;
      try {
        await request({ method: "state_save", params: { session_id: s.id, name } });
        setBusy(`${name} guardado.`);
        window.setTimeout(() => setBusy(null), 1800);
        load();
      } catch (e) {
        fail(e);
      }
    },
    [fail, load],
  );

  /**
   * Salir del Switcher (B / Esc / Menu): si hay un juego activo, se le devuelve el primer plano
   * —el Switcher está delante y puede cederlo— para que un juego a pantalla completa que se
   * minimizó al perder el foco vuelva de verdad. Después se oculta.
   */
  const backToGame = useCallback(() => {
    if (active && active.state === "RUNNING") {
      bringToFront(active)
        .catch(() => "background" as const)
        .finally(() => close(false));
      return;
    }
    close();
  }, [active, close]);

  /** Ir a NOVA (View / Inicio): la ventana principal vuelve en Inicio; el juego sigue como esté. */
  const goHome = useCallback(() => {
    sound.home();
    closingRef.current = false;
    setOpen(false);
    void shell.showMain("home");
  }, []);

  // Teclado: Esc vuelve al juego (o cancela la confirmación), Supr/Y = acción secundaria, Inicio = NOVA.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!open) return;
      if (e.key === "Escape") {
        e.preventDefault();
        if (confirm) setConfirm(null);
        else backToGame();
      } else if (e.key === "Delete" && !confirm) {
        secondary(focused);
      } else if (e.key === "Home" && !confirm) {
        goHome();
      }
    };
    const onSecondary = () => !confirm && secondary(focused);
    const onView = () => !confirm && goHome();
    const onMenu = () => !confirm && backToGame();
    window.addEventListener("keydown", onKey);
    window.addEventListener("nova-secondary", onSecondary);
    window.addEventListener("nova-view", onView);
    window.addEventListener("nova-menu", onMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("nova-secondary", onSecondary);
      window.removeEventListener("nova-view", onView);
      window.removeEventListener("nova-menu", onMenu);
    };
  }, [open, confirm, secondary, focused, backToGame, goHome]);

  // Volumen del sistema: LT/RT (o − / + en el teclado) bajan/suben un 5 %; M silencia.
  // Lo cambia NOVA Agent con Core Audio (el mismo volumen que las teclas de Windows).
  const changeVolume = useCallback(async (params: { delta?: number; muted?: boolean }) => {
    try {
      const v = await request<VolumeState>({ method: "volume_set", params });
      setVolume(v);
      setVolumeShownAt(Date.now());
      setVolumeError(null);
    } catch (e) {
      setVolumeError(e instanceof NovaError ? e.message : String(e));
      setVolumeShownAt(Date.now());
    }
  }, []);
  useEffect(() => {
    if (!open) return;
    const onPage = (e: Event) => {
      if (confirm) return;
      const dir = (e as CustomEvent<number>).detail;
      void changeVolume({ delta: dir > 0 ? 0.05 : -0.05 });
    };
    const onKey = (e: KeyboardEvent) => {
      if (confirm || e.target instanceof HTMLInputElement) return;
      if (e.key === "-" || e.key === "+" || e.key === "=") {
        e.preventDefault();
        void changeVolume({ delta: e.key === "-" ? -0.05 : 0.05 });
      } else if (e.key === "m" || e.key === "M") {
        void changeVolume({ muted: !(volume?.muted ?? false) });
      }
    };
    window.addEventListener("nova-page", onPage);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("nova-page", onPage);
      window.removeEventListener("keydown", onKey);
    };
  }, [open, confirm, changeVolume, volume?.muted]);
  const [, setTick] = useState(0);
  useEffect(() => {
    if (!volumeShownAt) return;
    const t = window.setTimeout(() => setTick((n) => n + 1), 1600);
    return () => window.clearTimeout(t);
  }, [volumeShownAt]);
  const volumeVisible = volumeShownAt > 0 && Date.now() - volumeShownAt < 1500;

  /** Hibernar: el agente explica qué se conserva; solo con «Hibernar» confirmado se hace. */
  const askHibernate = useCallback(async () => {
    const r = await hibernatePrompt();
    if (!r.ok) {
      setError(r.message);
      return;
    }
    setConfirm({
      title: "¿Hibernar el equipo?",
      body: `${r.message} Apagar o reiniciar en lugar de hibernar cerraría los juegos suspendidos.`,
      accept: "Hibernar",
      run: async () => {
        await hibernateNow();
        setBusy("Hibernando…");
        // Si Windows se negara, el agente lo anota en el diario; el aviso no se queda colgado.
        window.setTimeout(() => setBusy(null), 5000);
      },
    });
  }, []);

  const onBack = useCallback(() => (confirm ? setConfirm(null) : backToGame()), [confirm, backToGame]);
  useGamepad(onBack);

  if (!open) return <div className="sw sw--closed" aria-hidden />;

  // Fondo: el Switcher se abre «sobre» el juego. Si el juego sigue en pantalla (modo estándar),
  // se ve el juego en vivo debajo de la capa; el arte solo lo sustituye cuando el juego no está
  // visible: se minimizó por «Activación controlada» o no está en marcha.
  const liveBehind = !!nowGameId && !(nowWindowMode?.gameId === nowGameId && nowWindowMode.mode === "CONTROLLED");
  const backdrop = !liveBehind && nowItem?.game && wideArt(nowItem.game) ? nowItem.game : null;
  const pressure = qr?.pressure ?? "UNKNOWN";
  const mem = qr?.memory;
  const ramUsedPct = mem?.ram_total_bytes && mem.ram_available_bytes != null ? 1 - mem.ram_available_bytes / mem.ram_total_bytes : null;

  const vram = mem?.gpu_dedicated_used_bytes ?? null;
  const pressureText = { NORMAL: null, HIGH: "Memoria alta", CRITICAL: "Memoria crítica", UNKNOWN: "Presión no medida" }[pressure];

  const hover = (e: React.MouseEvent<HTMLElement>) => document.documentElement.dataset.input === "mouse" && e.currentTarget.focus({ preventScroll: true });
  /** Fila de sesión o ficha de juego: un solo botón navegable. */
  const card = (item: Item, size: "now" | "qr" | "lib", first = false) => {
    const s = item.session;
    const vs = s ? visibleState(s) : null;
    const disabled = !!s && BUSY.includes(s.state);
    const r = s ? retained(s) : null;
    return (
      <button
        key={item.key}
        ref={first ? firstRef : undefined}
        className={`sw-card sw-card--${size}`}
        {...focusable("card", `sw:${item.key}`, size === "lib" ? { ring: ".sw-card__art" } : {})}
        aria-disabled={disabled || undefined}
        aria-label={`${item.name}${vs ? `, ${VISIBLE_LABEL[vs]}` : ""}`}
        onFocus={() => setFocusKey(item.key)}
        onMouseEnter={hover}
        onClick={() => activate(item)}
      >
        <span className="sw-card__art">
          {item.game ? <Cover game={item.game} kind={size === "now" ? wideArt(item.game) ?? "COVER" : "COVER"} /> : <span className="sw-card__orphan">{item.name}</span>}
        </span>
        <span className="sw-card__text">
          <span className="sw-card__name">{item.name}</span>
          {s && size === "qr" && r && (
            <>
              <span className="sw-card__tags">
                <SessionMechanism s={s} size="sm" />
                {vs !== "suspended" && vs !== "saved" && <SessionChip state={vs!} compact />}
              </span>
              <span className="sw-card__facts num">{[sessionWhen(s), r.disk ? `${r.disk} en disco` : `RAM ${r.ram}`, r.disk ? null : `VRAM ${r.vram}`].filter(Boolean).join(", ")}</span>
            </>
          )}
        </span>
      </button>
    );
  };
  const now = nowItem?.session ?? null;

  return (
    <div className={`sw sw--${phase}`} style={{ "--h": hue } as React.CSSProperties} key={epoch} onContextMenu={(e) => e.preventDefault()}>
      <div className="sw__scrim" onClick={() => backToGame()} />
      <FocusRing />
      {backdrop && (
        <div className="sw__backdrop" aria-hidden>
          <img src={artUrl(backdrop.id, wideArt(backdrop)!, artVersion(backdrop, wideArt(backdrop)!))} alt="" draggable={false} />
        </div>
      )}

      <aside className="sw-panel" aria-label="NOVA Switcher">
        <header className="sw-panel__head">
          <span className="sw-panel__brand">
            <NovaMark /> NOVA
          </span>
          <span className="sw-panel__clock num">{clock}</span>
        </header>

        <div className="sw-meters" title="Valores medidos por NOVA Agent">
          <div className="sw-meter" data-tone={pressure === "CRITICAL" ? "bad" : pressure === "HIGH" ? "warn" : undefined}>
            <span>RAM</span>
            <strong className="num">{ramUsedPct != null ? `${Math.round(ramUsedPct * 100)} %` : "No disponible"}</strong>
            <span className="sw-meter__bar" aria-hidden>
              <span style={{ transform: `scaleX(${ramUsedPct ?? 0})` }} />
            </span>
            <small>{pressureText ?? (mem?.ram_available_bytes != null ? `${bytes(mem.ram_available_bytes)} libres` : "Sin medir")}</small>
          </div>
          <div className="sw-meter">
            <span>VRAM en uso</span>
            <strong className="num">{vram != null ? bytes(vram) : "No disponible"}</strong>
            <small>{qr?.capacity ? CAPACITY_LABEL[qr.capacity.capacity] : "Sin datos del agente"}</small>
          </div>
        </div>

        <main className="sw-panel__body">
          {error && (
            <div className="sw__alert" role="alert">
              <AlertTriangle size={16} />
              <span>{error}</span>
            </div>
          )}

          <section className="sw-sec" aria-label="Ahora">
            <h2 className="sw-sec__title">Ahora</h2>
            {nowItem && now ? (
              <>
                <NavZone id="sw-now" axis="x">
                  {card(nowItem, "now", true)}
                </NavZone>
                <p className="sw-now__line">
                  <SessionChip state={visibleState(now)} compact />
                  <span>
                    {keepText(now)}
                    {now.emulator ? `, ${now.emulator}` : ""}
                    {nowWindowMode?.gameId === now.game_id ? `. ${nowWindowMode.compat}` : ""}
                  </span>
                </p>
                {now.fault && <p className="sw-now__detail">{FAULT_TEXT[now.fault].text}</p>}
                {now.detail && <p className="sw-now__detail">{now.detail}</p>}
                <NavZone id="sw-now-actions" axis="x" className="sw-now__actions">
                  <Button size="sm" icon={<Play size={15} fill="currentColor" />} onClick={() => activate(nowItem)} focusKey="sw:now:back">
                    Volver
                  </Button>
                  {now.actions.includes("suspend") && (
                    <Button size="sm" icon={<Pause size={15} />} onClick={() => void suspendNow(now)} disabled={!!busy} focusKey="sw:now:suspend">
                      Suspender
                    </Button>
                  )}
                  {now.actions.includes("save_state") && (
                    <Button size="sm" icon={<Save size={15} />} onClick={() => void saveNow(now)} disabled={!!busy} focusKey="sw:now:save">
                      Guardar estado
                    </Button>
                  )}
                  {(now.actions.includes("close") || now.actions.includes("force_close")) && (
                    <Button size="sm" variant="quiet" icon={<X size={16} />} onClick={() => secondary(nowItem)} focusKey="sw:now:close">
                      Cerrar
                    </Button>
                  )}
                </NavZone>
              </>
            ) : (
              <p className="sw-sec__empty">No hay ningún juego abierto desde NOVA.</p>
            )}
          </section>

          <section className="sw-sec" aria-label="Quick Resume">
            <h2 className="sw-sec__title">
              Quick Resume
              {qr && (
                <span className="sw-sec__count num">
                  {qr.native_suspended}
                  {qr.max_native_suspended != null ? ` de ${qr.max_native_suspended}` : ""} en memoria
                </span>
              )}
            </h2>
            {resumeRow.length ? (
              <NavZone id="sw-qr" axis="y" className="sw-list">
                {resumeRow.map((it, i) => card(it, "qr", !nowItem && i === 0))}
              </NavZone>
            ) : (
              <p className="sw-sec__empty">Cuando cambies de juego, el anterior quedará aquí, listo para volver.</p>
            )}
          </section>

          <section className="sw-sec" aria-label="Abrir otro juego">
            <h2 className="sw-sec__title">Abrir otro juego</h2>
            <NavZone id="sw-lib" axis="x" className="sw-strip">
              {libraryRow.map((it, i) => card(it, "lib", !nowItem && !resumeRow.length && i === 0))}
              <button className="sw-card sw-card--lib sw-card--more" {...focusable("card", "sw:more")} onClick={() => shell.showMain("library")} onMouseEnter={hover}>
                <LayoutGrid size={22} />
                <span>Toda la biblioteca</span>
              </button>
            </NavZone>
          </section>
        </main>

        {focused?.session && focused !== nowItem && <FocusDetail s={focused.session} />}

        <footer className="sw-panel__foot">
          <NavZone id="sw-foot" axis="x" className="sw-foot__actions">
            <Button size="sm" icon={<Home size={16} />} onClick={goHome} focusKey="sw:home">
              Ir a NOVA
            </Button>
            {canHibernate && (
              <Button size="sm" variant="quiet" icon={<Moon size={16} />} onClick={() => void askHibernate()} focusKey="sw:hibernate">
                Hibernar
              </Button>
            )}
          </NavZone>
          <p className="sw-legend">
            <Hint k="Enter" pad="A" label={focused?.session === active && active ? "Volver" : focused?.session ? "Reanudar" : "Jugar"} />
            {focused?.session && <SecondaryHint s={focused.session} />}
            <Hint k="Esc" pad="B" label={active ? "Al juego" : "Salir"} />
            <Hint k="− / +" pad="LT" label={<><span className="only-pad">/ RT </span>Volumen</>} />
          </p>
        </footer>
      </aside>

      {volumeVisible && <VolumeOsd v={volume} error={volumeError} />}

      {launching && <SwitchLaunch item={launching.item} from={launching.from} verb={launching.verb} />}

      {busy && (
        <div className="sw__busy" role="status">
          <Loader2 size={18} className="spin" />
          {busy}
        </div>
      )}

      {confirm && <ConfirmPanel c={confirm} onCancel={() => setConfirm(null)} onError={fail} />}
    </div>
  );
}

const CAPACITY_LABEL = {
  SUFFICIENT: "Margen para otro juego",
  TIGHT: "Margen justo",
  INSUFFICIENT: "Sin margen para otro juego",
  UNKNOWN: "Margen no medible",
} as const;

/** Qué hace Supr/Y sobre la sesión enfocada (misma prioridad que `secondary`). */
/**
 * Cambio de juego: la portada elegida crece desde su tarjeta hasta ocupar el centro, con el arte
 * del juego detrás, mientras el agente suspende/reanuda de verdad. Se retira en cuanto el juego
 * está delante (no hay espera artificial).
 */
function SwitchLaunch({ item, from, verb }: { item: Item; from: DOMRect | null; verb: string }) {
  const card = useRef<HTMLImageElement>(null);
  const g = item.game;
  useLayoutEffect(() => {
    const el = card.current;
    if (!el || !from || !motionAllowed()) return;
    const to = el.getBoundingClientRect();
    if (!to.width) return;
    el.animate(
      [{ transform: `translate(${from.left - to.left}px, ${from.top - to.top}px) scale(${from.width / to.width}, ${from.height / to.height})` }, { transform: "none" }],
      { duration: 460, easing: "cubic-bezier(0.16, 1, 0.3, 1)", fill: "backwards" },
    );
  }, [from]);
  const wide = g ? wideArt(g) : null;
  return (
    <div className="sw-launch" role="status" aria-live="polite" aria-busy="true">
      {g && wide && <img className="sw-launch__hero" src={artUrl(g.id, wide, artVersion(g, wide))} alt="" draggable={false} />}
      <div className="sw-launch__shade" />
      <div className="sw-launch__stage">
        {g && hasArt(g, "COVER") && <img ref={card} className="sw-launch__card" src={artUrl(g.id, "COVER", artVersion(g, "COVER"))} alt="" draggable={false} />}
        <p className="sw-launch__name">{item.name}</p>
        <p className="sw-launch__verb">
          {verb}
          <span className="gt__dots" aria-hidden />
        </p>
      </div>
    </div>
  );
}

function SecondaryHint({ s }: { s: Session }) {
  const stuck = s.actions.includes("force_close") && (s.state === "CLOSING" || s.state === "RUNNING");
  if (stuck || (!s.actions.includes("close") && s.actions.includes("force_close"))) return <Hint k="Supr" pad="Y" label="Forzar cierre" />;
  if (s.actions.includes("close")) return <Hint k="Supr" pad="Y" label="Cerrar juego" />;
  if (s.actions.includes("discard")) return <Hint k="Supr" pad="Y" label="Descartar" />;
  return null;
}

/** Propuesta de cierre cuando no hay memoria para suspender otro juego. */
function offerClose(c: CloseCandidate, reason: string, target: string, reload: () => void): Confirm {
  return {
    title: `¿Cerrar ${c.game_name} para hacer sitio?`,
    body:
      `${reason} ` +
      (c.commit != null ? `${c.game_name} retiene ${bytes(c.commit)} de memoria comprometida. ` : "") +
      (c.would_fix ? "" : "Cerrarlo puede no bastar. ") +
      `Se le pedirá que se cierre de forma ordenada; perderás lo que no hayas guardado dentro del juego. Cuando termine, vuelve a elegir ${target}.`,
    accept: `Cerrar ${c.game_name}`,
    danger: true,
    run: async () => {
      await request({ method: "session_close", params: { id: c.session_id, confirm: true } });
      reload();
    },
  };
}

/** Cierre forzado: solo tras confirmación explícita (el agente lo exige también). */
function forceClose(s: Session, reload: () => void, setBusy: (b: string | null) => void): Confirm {
  return {
    title: `¿Forzar el cierre de ${s.game_name}?`,
    body:
      (s.state === "CLOSING"
        ? "El juego aún no ha respondido a la petición de cierre. "
        : s.state === "RUNNING"
          ? "El juego no se cerró cuando se le pidió. "
          : "") +
      "Forzar el cierre termina sus procesos sin que el juego pueda guardar: perderás todo lo que no esté guardado.",
    accept: "Forzar cierre",
    danger: true,
    run: async () => {
      setBusy(`Forzando el cierre de ${s.game_name}…`);
      try {
        await request({ method: "session_force_close", params: { id: s.id, confirm: true } });
      } finally {
        setBusy(null);
        reload();
      }
    },
  };
}

const CONTINUITY_LABEL: Record<string, string> = {
  SYSTEM_SUSPENDED: "Windows se suspendió con este juego en pausa.",
  PRESERVED: "Conservado tras suspender o hibernar Windows: mismo proceso, comprobado.",
  LOST: "Se perdió con el apagado o el reinicio de Windows.",
  RECOVERY_FAILED: "No se pudo comprobar al volver de la suspensión.",
};

/** Indicador de volumen (OSD) del Switcher. */
function VolumeOsd({ v, error }: { v: VolumeState | null; error: string | null }) {
  if (error) {
    return (
      <div className="sw-osd sw-osd--error" role="status">
        <AlertTriangle size={18} /> {error}
      </div>
    );
  }
  if (!v) return null;
  const pct = Math.round(v.level * 100);
  const Icon = v.muted || pct === 0 ? VolumeX : pct < 50 ? Volume1 : Volume2;
  return (
    <div className="sw-osd" role="status" aria-live="polite" aria-label={v.muted ? "Silenciado" : `Volumen ${pct} %`}>
      <Icon size={20} />
      <span className="sw-osd__bar" aria-hidden>
        <span className="sw-osd__fill" style={{ width: `${v.muted ? 0 : pct}%` }} />
      </span>
      <span className="sw-osd__value num">{v.muted ? "Silencio" : `${pct}`}</span>
    </div>
  );
}

function Hint({ k, pad, label }: { k: string; pad: string; label: React.ReactNode }) {
  return <PadHint b={pad} k={k} label={label} />;
}

/** Qué le pasa a la sesión enfocada: si se pierde al apagar, cuánto tarda en volver y avisos. */
function FocusDetail({ s }: { s: Session }) {
  const back = s.resume_median_ms != null ? ` Vuelve en unos ${s.resume_median_ms < 1000 ? `${s.resume_median_ms} ms` : `${(s.resume_median_ms / 1000).toFixed(1)} s`}.` : "";
  const warn = s.recover_note ?? (s.fault ? FAULT_TEXT[s.fault].text : s.detail) ?? s.qrx?.environment?.changes[0]?.message;
  return (
    <div className="sw-detail" aria-live="polite">
      <p>
        {MECHANISM[mechanismOf(s)].explain}
        {back}
      </p>
      {s.continuity && CONTINUITY_LABEL[s.continuity] && <p>{CONTINUITY_LABEL[s.continuity]}</p>}
      {s.state === "CLOSING" && <p>Esperando a que el juego se cierre.</p>}
      {warn && <p className="sw-detail__note">{warn}</p>}
    </div>
  );
}

function ConfirmPanel({ c, onCancel, onError }: { c: Confirm; onCancel: () => void; onError: (e: unknown) => void }) {
  const [working, setWorking] = useState(false);
  const ref = useRef<HTMLButtonElement | null>(null);
  useEffect(() => ref.current?.focus(), []);
  return (
    <div
      className="sw-confirm"
      role="alertdialog"
      aria-modal
      aria-labelledby="sw-confirm-title"
      data-nav-modal=""
      ref={(el) => {
        if (el && !el.dataset.bound) {
          el.dataset.bound = "1";
          el.addEventListener("nova-cancel", onCancel);
        }
      }}
    >
      <div className="sw-confirm__panel">
        <h3 id="sw-confirm-title" className="sw-confirm__title">{c.title}</h3>
        <p className="sw-confirm__body">{c.body}</p>
        <div className="sw-confirm__actions">
          <button className="btn btn--glass" onClick={onCancel} {...focusable("button", "sw:cancel")} ref={ref}>
            Cancelar
          </button>
          <button
            className={`btn ${c.danger ? "btn--danger" : "btn--primary"}`}
            {...focusable("button", "sw:accept")}
            disabled={working}
            onClick={async () => {
              setWorking(true);
              try {
                await c.run();
                onCancel();
              } catch (e) {
                onCancel();
                onError(e);
              }
            }}
          >
            {c.accept}
          </button>
        </div>
      </div>
    </div>
  );
}
