import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, Gamepad2, HardDrive, Keyboard, LayoutGrid, Loader2, MemoryStick, Moon, Volume1, Volume2, VolumeX } from "lucide-react";

import { Cover, wideArt } from "../components/Cover";
import { SessionChip } from "../components/SessionChip";
import { PadHint } from "../components/ui/PadGlyph";
import { useGamepad } from "../hooks/useGamepad";
import { useInputModality, useSpatialNav } from "../hooks/useSpatialNav";
import { FocusRing, focusable } from "../nav";
import { artVersion, bytes, hasArt, nameHue, relative } from "../lib/format";
import { BUSY, TIER_LABEL, visibleState } from "../lib/sessions";
import { BACKGROUND_MSG, bringToFront, outcomeOf } from "../lib/focus";
import { motionAllowed } from "../lib/prefs";
import { NovaError, artUrl, isTauri, onAgentEvent, onNativeReady, request, shell } from "../lib/transport";
import { hibernateNow, hibernatePrompt } from "../lib/hibernate";
import type { CloseCandidate, Game, PowerState, QuickResumeState, Session, VolumeState } from "../lib/types";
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
 * NOVA Switcher: capa sobre el juego para cambiar de partida.
 * Filas: Ahora (juego activo) · Quick Resume (sesiones recuperables) · Biblioteca (juegos).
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
        if (ev.kind === "session_changed" || ev.kind === "library_changed") load();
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
  const all = [nowItem, ...resumeRow, ...libraryRow].filter(Boolean) as Item[];
  const focused = all.find((i) => i.key === focusKey) ?? nowItem ?? all[0] ?? null;
  const hue = focused ? nameHue(focused.name) : 36;

  // ---------------------------------------------------------------- acciones

  const fail = useCallback((e: unknown) => {
    sound.error();
    setBusy(null);
    setError(e instanceof NovaError ? e.message : String(e));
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
      setLaunching({ item, from, verb: prev && active?.tier !== "QR0" ? `Suspendiendo ${prev} · ${verb.toLowerCase()}` : verb });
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

  // Fondo: el arte del juego actual (continuidad: el Switcher se abre «sobre» el juego).
  const backdrop = nowItem?.game && wideArt(nowItem.game) ? nowItem.game : null;
  const pressure = qr?.pressure ?? "UNKNOWN";
  const mem = qr?.memory;
  const ramUsedPct = mem?.ram_total_bytes && mem.ram_available_bytes != null ? 1 - mem.ram_available_bytes / mem.ram_total_bytes : null;

  const card = (item: Item, size: "now" | "qr" | "lib", index: number, first = false) => {
    const s = item.session;
    const vs = s ? visibleState(s) : null;
    const disabled = !!s && BUSY.includes(s.state);
    return (
      <button
        key={item.key}
        ref={first ? firstRef : undefined}
        className={`sw-card sw-card--${size}`}
        style={{ "--i": index } as React.CSSProperties}
        {...focusable("card", `sw:${item.key}`, { ring: ".sw-card__art" })}
        aria-disabled={disabled || undefined}
        aria-label={`${item.name}${vs ? `, ${vs}` : ""}`}
        onFocus={() => setFocusKey(item.key)}
        onMouseEnter={(e) => document.documentElement.dataset.input === "mouse" && e.currentTarget.focus({ preventScroll: true })}
        onClick={() => activate(item)}
      >
        <span className="sw-card__art">
          {item.game ? <Cover game={item.game} kind={size === "now" ? wideArt(item.game) ?? "COVER" : "COVER"} /> : <span className="sw-card__orphan">{item.name}</span>}
        </span>
        {size !== "lib" && vs && (
          <span className="sw-card__meta">
            <SessionChip state={vs} compact />
          </span>
        )}
        <span className="sw-card__name">{item.name}</span>
      </button>
    );
  };

  return (
    <div className={`sw sw--${phase}`} style={{ "--h": hue } as React.CSSProperties} key={epoch} onContextMenu={(e) => e.preventDefault()}>
      <div className="sw__scrim" onClick={() => backToGame()} />
      <FocusRing />
      {backdrop && (
        <div className="sw__backdrop" aria-hidden>
          <img src={artUrl(backdrop.id, wideArt(backdrop)!, artVersion(backdrop, wideArt(backdrop)!))} alt="" draggable={false} />
        </div>
      )}
      <header className="sw__top">
        <span className="sw__brand">NOVA</span>
        <div className="sw__mem" title="Valores medidos por NOVA Agent">
          <MemoryStick size={15} />
          <span>
            RAM {ramUsedPct != null ? `${Math.round(ramUsedPct * 100)} %` : "no disponible"}
            <span className="sw__mem-sub"> · libre {bytes(mem?.ram_available_bytes)}</span>
          </span>
          <span className={`sw__pressure sw__pressure--${pressure.toLowerCase()}`}>
            {pressure === "NORMAL" ? "Memoria estable" : pressure === "HIGH" ? "Memoria alta" : pressure === "CRITICAL" ? "Memoria crítica" : "Presión no medida"}
          </span>
          {qr?.capacity && qr.native_suspended + (active && active.tier === "QR1" ? 1 : 0) > 0 && (
            <span className={`sw__capacity sw__capacity--${qr.capacity.capacity.toLowerCase()}`} title={qr.capacity.reasons.join(" ")}>
              {CAPACITY_LABEL[qr.capacity.capacity]}
            </span>
          )}
          {qr && (
            <span className="sw__slots">
              Suspendidos {qr.native_suspended}
              {qr.max_native_suspended != null ? `/${qr.max_native_suspended}` : ""}
            </span>
          )}
        </div>
      </header>

      <main className="sw__body">
        {error && (
          <div className="sw__alert" role="alert">
            <AlertTriangle size={16} />
            <span>{error}</span>
          </div>
        )}

        <section className="sw-row sw-row--now" aria-label="Ahora" data-nav-zone="sw-now" data-nav-axis="x">
          <h2 className="sw-row__title">Ahora</h2>
          {nowItem ? (
            <div className="sw-now">
              {card(nowItem, "now", 0, true)}
              <div className="sw-now__info">
                <p className="sw-now__name">{nowItem.name}</p>
                <p className="sw-now__line">
                  {TIER_LABEL[nowItem.session!.tier]}
                  {nowItem.session!.emulator ? ` · ${nowItem.session!.emulator}` : ""}
                </p>
                {nowItem.session!.detail && <p className="sw-now__detail">{nowItem.session!.detail}</p>}
              </div>
            </div>
          ) : (
            <p className="sw-row__empty">No hay ningún juego abierto desde NOVA.</p>
          )}
        </section>

        <section className="sw-row" aria-label="Quick Resume" data-nav-zone="sw-qr" data-nav-axis="x">
          <h2 className="sw-row__title">
            Quick Resume <span className="sw-row__count">{resumeRow.length}</span>
          </h2>
          {resumeRow.length ? (
            <div className="sw-strip">{resumeRow.map((it, i) => card(it, "qr", i + 1, !nowItem && i === 0))}</div>
          ) : (
            <p className="sw-row__empty">Cuando cambies de juego, el anterior quedará aquí, listo para volver.</p>
          )}
        </section>

        <section className="sw-row" aria-label="Biblioteca" data-nav-zone="sw-lib" data-nav-axis="x">
          <h2 className="sw-row__title">Biblioteca</h2>
          <div className="sw-strip sw-strip--lib">
            {libraryRow.map((it, i) => card(it, "lib", i + 1 + resumeRow.length, !nowItem && !resumeRow.length && i === 0))}
            <button
              className="sw-card sw-card--lib sw-card--more"
              {...focusable("card", "sw:more")}
              style={{ "--i": libraryRow.length + resumeRow.length + 1 } as React.CSSProperties}
              onClick={() => shell.showMain("library")}
              onMouseEnter={(e) => document.documentElement.dataset.input === "mouse" && e.currentTarget.focus({ preventScroll: true })}
            >
              <LayoutGrid size={22} />
              <span>Toda la biblioteca</span>
            </button>
          </div>
        </section>

      </main>

      {volumeVisible && <VolumeOsd v={volume} error={volumeError} />}
      <div className="sw-detail-slot">{focused?.session && focused !== nowItem ? <FocusDetail s={focused.session} /> : <div className="sw-detail" />}</div>

      <footer className="sw__legend">
        <span className="sw__legend-mode" aria-hidden>
          <Keyboard size={14} className="only-kbd" />
          <Gamepad2 size={14} className="only-pad" />
        </span>
        <Hint k="Enter" pad="A" label={focused?.session === active && active ? "Volver al juego" : focused?.session ? "Reanudar" : "Jugar"} />
        {focused?.session && <SecondaryHint s={focused.session} />}
        <Hint k="Esc" pad="B" label={active ? "Volver al juego" : "Salir"} />
        <Hint k="Inicio" pad="View" label="NOVA" />
        <Hint k="− / +" pad="LT" label={<><span className="only-pad">/ RT </span>Volumen</>} />
        {canHibernate && (
          <button className="sw__open-main sw__hibernate" onClick={askHibernate} {...focusable("button", "sw:hibernate")}>
            <Moon size={16} aria-hidden /> Hibernar
          </button>
        )}
        <button className="sw__open-main" onClick={goHome} {...focusable("button", "sw:home")}>
          Ir a NOVA
        </button>
      </footer>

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
  SYSTEM_SUSPENDED: "Windows se suspendió con este juego en pausa",
  PRESERVED: "Conservado tras la suspensión o hibernación de Windows (mismo proceso, verificado)",
  LOST: "Se perdió con el apagado o el reinicio de Windows",
  RECOVERY_FAILED: "No se pudo comprobar al volver de la suspensión",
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

function FocusDetail({ s }: { s: Session }) {
  const facts: string[] = [];
  const live = s.live;
  if (s.state === "SUSPENDED") {
    facts.push(`Suspendido ${relative(s.captured_at).toLowerCase()}`);
    if (s.resident_ram_freed_bytes != null) facts.push(`liberó ${bytes(s.resident_ram_freed_bytes)} de RAM`);
    if (live?.commit != null) facts.push(`retiene ${bytes(live.commit)} comprometida`);
    if (live?.vram_dedicated != null) facts.push(`${bytes(live.vram_dedicated)} de VRAM`);
    if (live?.cpu_ms_while_suspended != null) facts.push(live.cpu_ms_while_suspended === 0 ? "sin uso de CPU" : `${live.cpu_ms_while_suspended} ms de CPU desde que se suspendió`);
  }
  if (s.state === "CLOSING") facts.push("Esperando a que el juego se cierre");
  if (s.state === "SAVED" && s.checkpoint) facts.push(`Guardado ${relative(s.checkpoint.saved_at).toLowerCase()} · ${bytes(s.checkpoint.bytes)} en disco · sin RAM ni VRAM retenidas`);
  if (s.resume_median_ms != null) facts.push(`vuelve en ~${s.resume_median_ms < 1000 ? `${s.resume_median_ms} ms` : `${(s.resume_median_ms / 1000).toFixed(1)} s`}`);
  return (
    <aside className="sw-detail" aria-live="polite">
      <p className="sw-detail__tier">
        {s.tier === "QRE" ? <HardDrive size={14} /> : <MemoryStick size={14} />}
        {TIER_LABEL[s.tier]}
        {s.tier === "QR1" && " · sobrevive a la suspensión y la hibernación; no a apagar ni reiniciar"}
        {s.tier === "QRE" && " · sobrevive también a apagar y reiniciar"}
      </p>
      {s.continuity && CONTINUITY_LABEL[s.continuity] && <p className={`sw-detail__continuity is-${s.continuity.toLowerCase()}`}>{CONTINUITY_LABEL[s.continuity]}</p>}
      {facts.length > 0 && <p className="sw-detail__facts">{facts.join(" · ")}</p>}
      {(s.recover_note || s.detail) && <p className="sw-detail__note">{s.recover_note ?? s.detail}</p>}
    </aside>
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
