import { useEffect, useMemo, useState } from "react";
import { FolderPlus, Info, Layers, LayoutGrid, MemoryStick, Pause, Play, RefreshCw, Settings2, X } from "lucide-react";

import { NovaMark } from "../components/NovaMark";
import { SourceBadge } from "../components/SourceBadge";
import { GameCard } from "../components/game/GameCard";
import { GameCarousel } from "../components/game/GameCarousel";
import { HomeTile, LibraryTile } from "../components/game/HomeTile";
import { SessionCard } from "../components/game/SessionCard";
import { SessionMechanism } from "../components/qrx/Mechanism";
import { Button } from "../components/ui/Button";
import { EmptyState, LoadingState } from "../components/ui/EmptyState";
import { PadHint } from "../components/ui/PadGlyph";
import { NavZone, focusable, inputMode } from "../nav";
import { artUrl } from "../lib/transport";
import { anticheatOf, artVersion, bytes, hasArt, installText, onThisPc, relative } from "../lib/format";
import { HOME_MODULES, usePrefs, type HomeModule } from "../lib/prefs";
import { STAGE_LABEL, VISIBLE_LABEL, visibleState } from "../lib/sessions";
import { play } from "../lib/sound";
import type { Game, Session } from "../lib/types";
import { primaryOf, sessionOf, useGameActions } from "../state/actions";
import { useStore } from "../state/store";

interface Featured {
  game: Game | null;
  session: Session | null;
}

const LIVE_ROW = ["RUNNING", "SUSPENDED", "SAVED", "LAUNCHING", "CAPTURING", "RESTORING", "CLOSING"];
const RAIL_MAX = 14;

const ms = (v: number) => (v < 1000 ? `${v} ms` : `${(v / 1000).toFixed(1)} s`);

/** Estado del juego destacado, con datos reales del agente: palabra de estado + detalles. */
function stateOf(f: Featured): { word: string; tone: string; details: string[] } {
  const s = f.session;
  if (s) {
    const vs = visibleState(s);
    const details: string[] = [];
    let word = VISIBLE_LABEL[vs];
    if (s.state === "SUSPENDED" || s.state === "SAVED") {
      if (s.captured_at) details.push(relative(s.captured_at));
      if (s.resume_median_ms != null) details.push(`Vuelve en unos ${ms(s.resume_median_ms)}`);
    } else if (s.state === "RUNNING") {
      if (s.resume_stage && s.resume_stage !== "FOREGROUND_CONFIRMED" && s.resume_stage !== "NO_WINDOW") word = STAGE_LABEL[s.resume_stage];
      const since = s.last_resumed_at ?? s.launched_at;
      if (since) details.push(s.last_resumed_at ? `Reanudado ${relative(since).toLowerCase()}` : `Abierto ${relative(since).toLowerCase()}`);
    }
    return { word, tone: vs, details };
  }
  const g = f.game;
  if (!g) return { word: "", tone: "closed", details: [] };
  if (g.install_state !== "INSTALLED") return { word: installText(g), tone: "absent", details: [] };
  const details = g.last_played_at ? [`Jugado ${relative(g.last_played_at).toLowerCase()}`] : [];
  if (anticheatOf(g).length) details.push("Sin Quick Resume (anticheat)");
  return { word: g.last_played_at ? "Listo para jugar" : "Sin jugar todavía", tone: "closed", details };
}

export function HomeView({ onAdd }: { onAdd: () => void }) {
  const { games, loaded, qr, navigate, setAmbient, providers, scanning, scan, metrics } = useStore();
  const prefs = usePrefs();
  const actions = useGameActions();
  const byId = useMemo(() => new Map(games.map((g) => [g.id, g])), [games]);
  const sessions = qr?.sessions ?? [];

  // Solo sesiones que de verdad se pueden recuperar o que están en marcha.
  const qrRow = useMemo(
    () =>
      sessions
        .filter((s) => LIVE_ROW.includes(s.state) && s.lifecycle !== "ORPHANED" && (s.state !== "SUSPENDED" || s.recoverable))
        .sort((a, b) => Number(b.active) - Number(a.active) || (b.captured_at ?? b.last_resumed_at ?? 0) - (a.captured_at ?? a.last_resumed_at ?? 0)),
    [sessions],
  );
  const installed = useMemo(() => games.filter((g) => g.install_state === "INSTALLED"), [games]);
  // La fila principal: lo que está abierto o en pausa, después lo último jugado y, si aún queda
  // sitio, lo instalado. Solo juegos de este PC (la cuenta también trae partidas de juegos ausentes).
  const rail = useMemo(() => {
    const live = qrRow.map((s) => ({ key: `s:${s.id}`, name: s.game_name, game: s.game_id ? byId.get(s.game_id) ?? null : null, session: s as Session | null }));
    const used = new Set(qrRow.map((s) => s.game_id));
    const recent = games
      .filter((g) => g.last_played_at && !used.has(g.id) && onThisPc(g))
      .sort((a, b) => (b.last_played_at ?? 0) - (a.last_played_at ?? 0));
    recent.forEach((g) => used.add(g.id));
    const rest = installed.filter((g) => !used.has(g.id));
    return [...live, ...[...recent, ...rest].map((g) => ({ key: `g:${g.id}`, name: g.name, game: g as Game | null, session: sessionOf(sessions, g.id) }))].slice(0, Math.max(RAIL_MAX, live.length));
  }, [qrRow, games, installed, byId, sessions]);
  const favorites = useMemo(() => games.filter((g) => g.favorite).sort((a, b) => a.name.localeCompare(b.name, "es")), [games]);

  const [featuredKey, setFeaturedKey] = useState<string | null>(null);
  /** Ficha abierta de la fila. Con ratón no cambia al pasar por encima: las demás se moverían bajo el puntero. */
  const [leadKey, setLeadKey] = useState<string | null>(null);
  const lead = rail.some((r) => r.key === leadKey) ? leadKey : rail[0]?.key ?? null;
  const featured: Featured = useMemo(() => {
    if (featuredKey?.startsWith("s:")) {
      const s = sessions.find((x) => x.id === featuredKey.slice(2));
      if (s) return { game: s.game_id ? byId.get(s.game_id) ?? null : null, session: s };
    } else if (featuredKey?.startsWith("g:")) {
      const g = byId.get(featuredKey.slice(2));
      if (g) return { game: g, session: sessionOf(sessions, g.id) };
    }
    return { game: rail[0]?.game ?? games[0] ?? null, session: rail[0]?.session ?? null };
  }, [featuredKey, sessions, byId, rail, games]);

  useEffect(() => {
    setAmbient(featured.game);
  }, [featured.game, setAmbient]);

  if (!loaded)
    return (
      <div className="page home home--loading" aria-busy>
        <div className="hero" />
        <LoadingState kind="wide" count={5} />
      </div>
    );

  if (games.length === 0) {
    const steam = providers.find((p) => p.source === "STEAM");
    return (
      <div className="page welcome">
        <NovaMark className="welcome__mark" />
        <h1 className="welcome__title">Añade tu primer juego</h1>
        <p className="welcome__text">
          {steam?.presence.state === "DETECTED"
            ? `Steam está instalado en ${steam.presence.location}, pero no tiene juegos instalados.`
            : "NOVA no encontró ningún launcher compatible. Puedes añadir a mano ejecutables, accesos directos, scripts o protocolos de launchers."}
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
  const can = (a: Session["actions"][number]) => f.session?.actions.includes(a) ?? false;
  const sys = metrics?.system;
  const inMemory = sessions.filter((s) => s.state === "SUSPENDED").length;
  const onDisk = sessions.filter((s) => s.state === "SAVED").length;
  const swapKey = f.session?.id ?? f.game?.id ?? "none";
  const showRail = prefs.home["jump-back-in"] && rail.length > 0;

  const modules: Record<HomeModule, React.ReactNode> = {
    "jump-back-in": null,
    "quick-resume": <QuickResumeRow key="qr" rows={qrRow} byId={byId} onFocus={(s) => setFeaturedKey(`s:${s.id}`)} onOpen={(g, s) => actions.primary(g, s)} />,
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
      <section key="sc" className="deck" aria-label="Tu equipo">
        <h2 className="carousel__title">Tu equipo</h2>
        <NavZone id="row-shortcuts" axis="x" as="nav" className="deck__row" aria-label="Accesos">
          <Shortcut
            icon={<MemoryStick />}
            title="Memoria"
            detail={sys?.ram_total_bytes && sys.ram_available_bytes != null ? `${bytes(sys.ram_available_bytes)} libres de ${bytes(sys.ram_total_bytes)}` : "RAM no disponible"}
            ratio={sys?.ram_total_bytes && sys.ram_available_bytes != null ? 1 - sys.ram_available_bytes / sys.ram_total_bytes : null}
            onClick={() => navigate({ name: "settings", section: "memory" })}
            focusKey="sc:system"
          />
          <Shortcut
            icon={<Layers />}
            title="Quick Resume"
            detail={`${inMemory} en memoria, ${onDisk} en disco. ${qr?.capacity ? { SUFFICIENT: "Hay margen para otro juego.", TIGHT: "Margen justo para otro.", INSUFFICIENT: "Sin margen para otro.", UNKNOWN: "Margen no medible." }[qr.capacity.capacity] : "Sin datos del agente."}`}
            onClick={() => navigate({ name: "quick-resume" })}
            focusKey="sc:qr"
          />
          <Shortcut
            icon={<LayoutGrid />}
            title="Biblioteca"
            detail={`${games.length} ${games.length === 1 ? "juego" : "juegos"}, ${installed.length} en este PC`}
            onClick={() => navigate({ name: "library" })}
            focusKey="sc:library"
          />
          <Shortcut icon={<Settings2 />} title="Ajustes" detail="Sonido, mandos y apariencia" onClick={() => navigate({ name: "settings" })} focusKey="sc:settings" />
        </NavZone>
      </section>
    ),
  };

  return (
    <div className="page home">
      <section className="hero" aria-label="Juego seleccionado">
        <div className="hero__copy" key={swapKey}>
          {logo && f.game ? (
            <h1 className="hero__logo">
              <img src={artUrl(f.game.id, "LOGO", artVersion(f.game, "LOGO"))} alt={name} />
            </h1>
          ) : (
            <h1 className="hero__title">{name}</h1>
          )}
          <p className="hero__line">
            <span className={`hero__state hero__state--${st.tone}`}>{st.word}</span>
            {f.session && f.session.state !== "RUNNING" && <SessionMechanism s={f.session} />}
            {st.details.map((d) => (
              <span key={d} className="hero__detail">
                {d}
              </span>
            ))}
            {f.game && <SourceBadge source={f.game.display_source} size="md" />}
          </p>
          {f.session?.detail && f.session.state === "RUNNING" && <p className="hero__note">{f.session.detail}</p>}
        </div>
        <NavZone id="hero" axis="x" className="hero__actions">
          <Button variant="star" size="lg" icon={<Play size={20} fill="currentColor" />} onClick={() => actions.primary(f.game, f.session)} disabled={p.kind === "busy"} autoFocus={!showRail} focusKey="hero:primary">
            {p.label}
          </Button>
          {can("suspend") && f.session && (
            <Button size="lg" icon={<Pause size={18} />} onClick={() => actions.suspend(f.session!)} focusKey="hero:suspend">
              Suspender
            </Button>
          )}
          {can("close") && f.session && (
            <Button size="lg" icon={<X size={18} />} onClick={() => actions.close(f.session!)} focusKey="hero:close">
              Cerrar juego
            </Button>
          )}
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
              Ver ficha
            </Button>
          )}
          <span className="hero__hint" aria-hidden>
            <PadHint b="X" label="Opciones del juego" />
          </span>
        </NavZone>
      </section>

      {showRail && (
        <section className="hrail" aria-label="Seguir jugando">
          <NavZone id="row-rail" axis="x" className="hrail__strip">
            {rail.map((r, i) => (
              <HomeTile
                key={r.key}
                game={r.game}
                session={r.session}
                name={r.name}
                lead={r.key === lead}
                autoFocus={i === 0}
                focusKey={`home:${r.key}`}
                onFocus={() => {
                  setFeaturedKey(r.key);
                  if (inputMode() !== "mouse") setLeadKey(r.key);
                }}
                onActivate={() => actions.primary(r.game, r.session)}
              />
            ))}
            <LibraryTile count={games.length} onActivate={() => navigate({ name: "library" })} />
          </NavZone>
        </section>
      )}

      <div className="home__modules">{HOME_MODULES.filter((m) => prefs.home[m.id]).map((m) => modules[m.id])}</div>
    </div>
  );
}

/** Quick Resume en Inicio: cada sesión con su estado, cómo se conserva y lo que retiene. */
function QuickResumeRow({ rows, byId, onFocus, onOpen }: { rows: Session[]; byId: Map<string, Game>; onFocus: (s: Session) => void; onOpen: (g: Game | null, s: Session) => void }) {
  const { navigate } = useStore();
  if (rows.length === 0)
    return (
      <section className="qrhome qrhome--empty" aria-label="Quick Resume">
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
          Abre un juego desde NOVA y cambia a otro: el primero quedará aquí, congelado donde lo dejaste.
        </EmptyState>
      </section>
    );
  return (
    <GameCarousel id="row-qr" title="Quick Resume" count={rows.length} variant="session">
      {rows.map((s) => {
        const g = s.game_id ? byId.get(s.game_id) ?? null : null;
        return <SessionCard key={s.id} session={s} game={g} focusKey={`qr:${s.id}`} onFocus={() => onFocus(s)} onActivate={() => onOpen(g, s)} />;
      })}
    </GameCarousel>
  );
}

function Shortcut({ title, detail, ratio, onClick, focusKey, icon }: { title: string; detail: string; ratio?: number | null; onClick: () => void; focusKey: string; icon: React.ReactNode }) {
  return (
    <button
      type="button"
      className="deck__item"
      onClick={() => {
        play("select");
        onClick();
      }}
      {...focusable("button", focusKey)}
    >
      <span className="deck__icon" aria-hidden>
        {icon}
      </span>
      <span className="deck__title">{title}</span>
      <span className="deck__detail num">{detail}</span>
      {ratio != null && (
        <span className="deck__meter" aria-hidden>
          <span style={{ "--p": Math.min(1, Math.max(0, ratio)) } as React.CSSProperties} data-high={ratio > 0.85 || undefined} />
        </span>
      )}
    </button>
  );
}
