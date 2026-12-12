import { useEffect, useMemo, useState } from "react";
import { FolderPlus, Info, LayoutGrid, Layers, MemoryStick, Pause, Play, RefreshCw, Settings2, X } from "lucide-react";

import { SourceBadge } from "../components/SourceBadge";
import { GameCard } from "../components/game/GameCard";
import { GameCarousel } from "../components/game/GameCarousel";
import { Button } from "../components/ui/Button";
import { EmptyState, LoadingState } from "../components/ui/EmptyState";
import { PadHint } from "../components/ui/PadGlyph";
import { NavZone, focusable } from "../nav";
import { artUrl } from "../lib/transport";
import { anticheatOf, artVersion, bytes, hasArt, installText, onThisPc, relative } from "../lib/format";
import { HOME_MODULES, usePrefs, type HomeModule } from "../lib/prefs";
import { STAGE_LABEL, STATUS_LABEL, TIER_LABEL, VISIBLE_LABEL, gameStatus, visibleState } from "../lib/sessions";
import { play } from "../lib/sound";
import type { Game, Session } from "../lib/types";
import { primaryOf, sessionOf, useGameActions } from "../state/actions";
import { useStore } from "../state/store";

interface Featured {
  game: Game | null;
  session: Session | null;
}

const LIVE_ROW = ["RUNNING", "SUSPENDED", "SAVED", "LAUNCHING", "CAPTURING", "RESTORING", "CLOSING"];

const ms = (v: number) => (v < 1000 ? `${v} ms` : `${(v / 1000).toFixed(1)} s`);

/** Estado del juego destacado, con datos reales del agente: palabra de estado + detalles. */
function stateOf(f: Featured): { word: string; tone: string; details: string[] } {
  const s = f.session;
  if (s) {
    const vs = visibleState(s);
    const details: string[] = [];
    let word = VISIBLE_LABEL[vs];
    if (s.state === "SUSPENDED" || s.state === "SAVED") {
      details.push(TIER_LABEL[s.tier].toLowerCase());
      if (s.captured_at) details.push(relative(s.captured_at).toLowerCase());
      if (s.resume_median_ms != null) details.push(`vuelve en ~${ms(s.resume_median_ms)}`);
    } else if (s.state === "RUNNING") {
      if (s.resume_stage && s.resume_stage !== "FOREGROUND_CONFIRMED" && s.resume_stage !== "NO_WINDOW") word = STAGE_LABEL[s.resume_stage];
      const since = s.last_resumed_at ?? s.launched_at;
      if (since) details.push(s.last_resumed_at ? `reanudado ${relative(since).toLowerCase()}` : `abierto ${relative(since).toLowerCase()}`);
    }
    return { word, tone: vs, details };
  }
  const g = f.game;
  if (!g) return { word: "", tone: "closed", details: [] };
  if (g.install_state !== "INSTALLED") return { word: installText(g), tone: "absent", details: [] };
  return { word: g.last_played_at ? "Listo para jugar" : "Sin jugar todavía", tone: "closed", details: g.last_played_at ? [`jugado ${relative(g.last_played_at).toLowerCase()}`] : [] };
}

export function HomeView({ onAdd }: { onAdd: () => void }) {
  const { games, loaded, qr, navigate, setAmbient, providers, scanning, scan, metrics } = useStore();
  const prefs = usePrefs();
  const actions = useGameActions();
  const byId = useMemo(() => new Map(games.map((g) => [g.id, g])), [games]);
  const sessions = qr?.sessions ?? [];

  // Quick Resume: solo sesiones que de verdad se pueden recuperar o que están en marcha.
  const qrRow = useMemo(
    () =>
      sessions
        .filter((s) => LIVE_ROW.includes(s.state) && s.lifecycle !== "ORPHANED" && (s.state !== "SUSPENDED" || s.recoverable))
        .sort((a, b) => Number(b.active) - Number(a.active) || (b.captured_at ?? b.last_resumed_at ?? 0) - (a.captured_at ?? a.last_resumed_at ?? 0)),
    [sessions],
  );
  const inQr = useMemo(() => new Set(qrRow.map((s) => s.game_id).filter(Boolean)), [qrRow]);
  const recent = useMemo(
    () =>
      games
        // Solo juegos en este PC: la biblioteca de la cuenta también trae fechas de partidas de
        // juegos que ya no están instalados.
        .filter((g) => g.last_played_at && !inQr.has(g.id) && onThisPc(g))
        .sort((a, b) => (b.last_played_at ?? 0) - (a.last_played_at ?? 0))
        .slice(0, 16),
    [games, inQr],
  );
  const favorites = useMemo(() => games.filter((g) => g.favorite).sort((a, b) => a.name.localeCompare(b.name, "es")), [games]);
  const installed = useMemo(() => games.filter((g) => g.install_state === "INSTALLED"), [games]);

  const fallback: Featured = useMemo(() => {
    const s = qrRow.find((x) => x.active) ?? qrRow[0];
    if (s) return { game: s.game_id ? byId.get(s.game_id) ?? null : null, session: s };
    const g = recent[0] ?? installed[0] ?? null;
    return { game: g, session: null };
  }, [qrRow, recent, installed, games, byId]);

  const [featuredKey, setFeaturedKey] = useState<string | null>(null);
  const featured: Featured = useMemo(() => {
    if (featuredKey?.startsWith("s:")) {
      const s = sessions.find((x) => x.id === featuredKey.slice(2));
      if (s) return { game: s.game_id ? byId.get(s.game_id) ?? null : null, session: s };
    } else if (featuredKey?.startsWith("g:")) {
      const g = byId.get(featuredKey.slice(2));
      if (g) return { game: g, session: sessionOf(sessions, g.id) };
    }
    return fallback;
  }, [featuredKey, sessions, byId, fallback]);

  useEffect(() => {
    setAmbient(featured.game);
  }, [featured.game, setAmbient]);

  if (!loaded)
    return (
      <div className="page home home--loading">
        <div className="hero" />
        <LoadingState kind="wide" count={4} />
      </div>
    );

  if (games.length === 0) {
    const steam = providers.find((p) => p.source === "STEAM");
    return (
      <div className="page first-light">
        <img src="/nova-mark.svg" alt="" className="first-light__mark" />
        <h1 className="first-light__title">La cúpula está vacía</h1>
        <p className="first-light__text">
          {steam?.presence.state === "DETECTED"
            ? `Steam está instalado en ${steam.presence.location}, pero no tiene juegos instalados.`
            : "No se encontró ningún launcher compatible. Añade cualquier juego a mano: ejecutables, accesos directos, scripts o protocolos de launchers."}
        </p>
        <NavZone id="first-light" axis="x" className="actions">
          <Button variant="star" size="lg" icon={<FolderPlus size={19} />} onClick={onAdd} autoFocus focusKey="fl:add">
            Añadir juego
          </Button>
          <Button size="lg" icon={<RefreshCw size={18} className={scanning ? "spin" : ""} />} onClick={scan} disabled={scanning} focusKey="fl:scan">
            {scanning ? "Buscando…" : "Buscar de nuevo"}
          </Button>
        </NavZone>
      </div>
    );
  }

  const f = featured;
  const p = primaryOf(f.game, f.session);
  const st = stateOf(f);
  const logo = f.game && hasArt(f.game, "LOGO");
  const name = f.game?.name ?? f.session?.game_name ?? "";
  const canSuspend = f.session?.actions.includes("suspend");
  const canClose = f.session?.actions.includes("close");
  const sys = metrics?.system;
  const suspendedN = sessions.filter((s) => s.state === "SUSPENDED" || s.state === "SAVED").length;
  const swapKey = featuredKey ?? fallback.session?.id ?? fallback.game?.id ?? "none";

  const modules: Record<HomeModule, React.ReactNode> = {
    "quick-resume": <QuickResumeModule key="qr" rows={qrRow} byId={byId} onFocus={(s) => setFeaturedKey(`s:${s.id}`)} onOpen={(g, s) => actions.primary(g, s)} />,
    "jump-back-in":
      recent.length > 0 ? (
        <GameCarousel key="jump" id="row-jump" title="Jump Back In">
          {recent.map((g) => {
            const s = sessionOf(sessions, g.id);
            const status = gameStatus(g, s);
            return (
              <GameCard
                key={g.id}
                game={g}
                session={s}
                name={g.name}
                meta={status === "closed" ? relative(g.last_played_at) : `${STATUS_LABEL[status]} · ${relative(g.last_played_at).toLowerCase()}`}
                platform
                focusKey={`recent:${g.id}`}
                onFocus={() => setFeaturedKey(`g:${g.id}`)}
                onActivate={() => actions.primary(g, s)}
              />
            );
          })}
        </GameCarousel>
      ) : qrRow.length === 0 ? (
        <GameCarousel key="installed" id="row-installed" title="Instalados" count={installed.length}>
          {installed.slice(0, 16).map((g) => (
            <GameCard key={g.id} game={g} name={g.name} platform focusKey={`inst:${g.id}`} onFocus={() => setFeaturedKey(`g:${g.id}`)} onActivate={() => actions.primary(g, null)} />
          ))}
        </GameCarousel>
      ) : null,
    favorites:
      favorites.length > 0 ? (
        <GameCarousel key="fav" id="row-fav" title="Favoritos" count={favorites.length}>
          {favorites.map((g) => {
            const s = sessionOf(sessions, g.id);
            return <GameCard key={g.id} game={g} session={s} name={g.name} platform focusKey={`fav:${g.id}`} onFocus={() => setFeaturedKey(`g:${g.id}`)} onActivate={() => actions.primary(g, s)} />;
          })}
        </GameCarousel>
      ) : null,
    shortcuts: (
      <section key="sc" className="shortcuts" aria-label="Acceso rápido">
        <h2 className="carousel__title shortcuts__title">Acceso rápido</h2>
        <NavZone id="row-shortcuts" axis="x" as="nav" className="legend" aria-label="Acceso rápido">
          <Shortcut icon={<LayoutGrid size={20} />} title="Biblioteca" detail={`${games.length} ${games.length === 1 ? "juego" : "juegos"} · ${installed.length} instalados`} onClick={() => navigate({ name: "library" })} focusKey="sc:library" />
          <Shortcut
            icon={<Layers size={20} />}
            title="Quick Resume"
            detail={`${suspendedN} en memoria · ${qr?.capacity ? { SUFFICIENT: "hay margen para otro juego", TIGHT: "margen justo", INSUFFICIENT: "sin margen para otro juego", UNKNOWN: "margen no medible" }[qr.capacity.capacity] : "sin datos del agente"}`}
            onClick={() => navigate({ name: "quick-resume" })}
            focusKey="sc:qr"
          />
          <Shortcut
            icon={<MemoryStick size={20} />}
            title="Sistema"
            detail={sys?.ram_total_bytes && sys.ram_available_bytes != null ? `RAM ${bytes(sys.ram_total_bytes - sys.ram_available_bytes)} de ${bytes(sys.ram_total_bytes)}` : "RAM no disponible"}
            onClick={() => navigate({ name: "settings", section: "memory" })}
            focusKey="sc:system"
          />
          <Shortcut icon={<Settings2 size={20} />} title="Ajustes" detail="Sonido, mandos, apariencia" onClick={() => navigate({ name: "settings" })} focusKey="sc:settings" />
        </NavZone>
      </section>
    ),
  };

  const facts: [string, string][] = [];
  if (f.game) {
    facts.push(["Plataforma", f.game.display_source === "CUSTOM" ? "Juego personalizado" : f.game.display_source_label]);
    if (f.game.last_played_at) facts.push(["Última partida", relative(f.game.last_played_at)]);
    if (f.game.size_on_disk) facts.push(["En disco", bytes(f.game.size_on_disk)]);
    const ac = anticheatOf(f.game);
    if (ac.length) facts.push(["Quick Resume", `No disponible (${ac.join(", ")})`]);
  }
  if (f.session?.state === "SUSPENDED" && (f.session.hidden_windows?.length ?? 0) > 0) facts.push(["Ventanas", "Ocultas de Alt+Tab y la barra de tareas"]);

  return (
    <div className="page home">
      <section className="hero" aria-label="Juego destacado">
        <div className="hero__copy" key={swapKey}>
          {logo && f.game ? (
            <h1 className="hero__logo">
              <img src={artUrl(f.game.id, "LOGO", artVersion(f.game, "LOGO"))} alt={name} />
            </h1>
          ) : (
            <h1 className="hero__title">{name}</h1>
          )}
          <p className="hero__line">
            {f.game && <SourceBadge source={f.game.display_source} size="md" />}
            <span className={`hero__state hero__state--${st.tone}`}>{st.word}</span>
            {st.details.map((d) => (
              <span key={d} className="hero__detail">
                {d}
              </span>
            ))}
          </p>
          {f.session?.detail && f.session.state === "RUNNING" && <p className="hero__note">{f.session.detail}</p>}
          <NavZone id="hero" axis="x" className="hero__actions">
            <Button variant="star" size="xl" icon={<Play size={22} fill="currentColor" />} onClick={() => actions.primary(f.game, f.session)} disabled={p.kind === "busy"} autoFocus focusKey="hero:primary">
              {p.label}
            </Button>
            {f.game && (
              <Button
                size="lg"
                icon={<Info size={19} />}
                onClick={() => {
                  play("select");
                  navigate({ name: "game", id: f.game!.id });
                }}
                focusKey="hero:details"
              >
                Detalles
              </Button>
            )}
            {canSuspend && f.session && (
              <Button size="lg" icon={<Pause size={18} />} onClick={() => actions.suspend(f.session!)} focusKey="hero:suspend">
                Suspender
              </Button>
            )}
            {canClose && f.session && (
              <Button size="lg" icon={<X size={18} />} onClick={() => actions.close(f.session!)} focusKey="hero:close">
                Cerrar juego
              </Button>
            )}
          </NavZone>
        </div>
        {facts.length > 0 && (
          <dl className="hero__facts" key={`facts:${swapKey}`}>
            {facts.map(([k, v]) => (
              <div key={k}>
                <dt>{k}</dt>
                <dd>{v}</dd>
              </div>
            ))}
          </dl>
        )}
        <p className="hero__hint" aria-hidden>
          <PadHint b="X" label="Opciones del juego" />
        </p>
      </section>

      <div className="home__modules">{HOME_MODULES.filter((m) => prefs.home[m.id]).map((m) => modules[m.id])}</div>
    </div>
  );
}

/**
 * Quick Resume en Inicio: tarjetas panorámicas grandes. Con una sola sesión, la tarjeta se
 * acompaña de su ficha (no queda perdida); sin sesiones, un estado vacío que explica cómo llenarla.
 */
function QuickResumeModule({ rows, byId, onFocus, onOpen }: { rows: Session[]; byId: Map<string, Game>; onFocus: (s: Session) => void; onOpen: (g: Game | null, s: Session) => void }) {
  const { navigate } = useStore();
  const metaOf = (s: Session) => (s.state === "SUSPENDED" || s.state === "SAVED" ? `Suspendido ${relative(s.captured_at).toLowerCase()}` : s.active ? "En primer plano" : TIER_LABEL[s.tier]);
  if (rows.length === 0)
    return (
      <section className="qr-module qr-module--empty" aria-label="Quick Resume">
        <h2 className="carousel__title">Quick Resume</h2>
        <EmptyState
          compact
          title="Nada en pausa"
          actions={
            <NavZone id="qr-empty" axis="x" className="empty__actions">
              <Button size="sm" icon={<Layers size={16} />} onClick={() => navigate({ name: "quick-resume" })} focusKey="qr-empty:open">
                Cómo funciona
              </Button>
            </NavZone>
          }
        >
          Abre un juego desde NOVA y cambia a otro con el Switcher: el primero quedará aquí, congelado donde lo dejaste.
        </EmptyState>
      </section>
    );
  const card = (s: Session) => {
    const g = s.game_id ? byId.get(s.game_id) ?? null : null;
    return <GameCard key={s.id} variant="wide" game={g} session={s} name={s.game_name} meta={metaOf(s)} platform focusKey={`qr:${s.id}`} onFocus={() => onFocus(s)} onActivate={() => onOpen(g, s)} />;
  };
  if (rows.length === 1) {
    const s = rows[0];
    const vs = visibleState(s);
    return (
      <section className="qr-module qr-module--solo" aria-label="Quick Resume">
        <h2 className="carousel__title">
          Quick Resume <span className="carousel__count num">1</span>
        </h2>
        <div className="qr-solo">
          <NavZone id="row-qr" axis="x" className="qr-solo__card">
            {card(s)}
          </NavZone>
          <div className="qr-solo__facts">
            <p className="qr-solo__state">
              <span className={`chip chip--${vs}`}>
                <span className="chip__dot" aria-hidden />
                {VISIBLE_LABEL[vs]}
              </span>
              <span>{TIER_LABEL[s.tier]}</span>
            </p>
            <dl>
              {s.captured_at && (
                <div>
                  <dt>Suspendido</dt>
                  <dd>{relative(s.captured_at)}</dd>
                </div>
              )}
              {s.resume_median_ms != null && (
                <div>
                  <dt>Vuelve en</dt>
                  <dd className="num">~{ms(s.resume_median_ms)}</dd>
                </div>
              )}
              {s.last_resumed_at && (
                <div>
                  <dt>Última reanudación</dt>
                  <dd>{relative(s.last_resumed_at)}</dd>
                </div>
              )}
              <div>
                <dt>Se pierde si</dt>
                <dd>{s.tier === "QRE" ? "Borras el estado guardado" : "Reinicias Windows o cierras el juego"}</dd>
              </div>
            </dl>
          </div>
        </div>
      </section>
    );
  }
  return (
    <GameCarousel id="row-qr" title="Quick Resume" count={rows.length} variant="wide">
      {rows.map(card)}
    </GameCarousel>
  );
}

function Shortcut({ title, detail, onClick, focusKey, icon }: { title: string; detail: string; onClick: () => void; focusKey: string; icon: React.ReactNode }) {
  return (
    <button
      type="button"
      className="legend__item"
      onClick={() => {
        play("select");
        onClick();
      }}
      {...focusable("item", focusKey)}
    >
      <span className="legend__icon" aria-hidden>
        {icon}
      </span>
      <span className="legend__text">
        <span className="legend__title">{title}</span>
        <span className="legend__detail">{detail}</span>
      </span>
    </button>
  );
}
