import { useEffect, useMemo, useState } from "react";
import { ChevronDown, HardDrive, Info, Layers, Lock, MemoryStick } from "lucide-react";

import { Cover } from "../components/Cover";
import { HibernateButton, useHibernateSupport } from "../components/HibernateButton";
import { SessionChip } from "../components/SessionChip";
import { ResourceDetails, SessionFigures } from "../components/SessionResources";
import { WideArt } from "../components/game/GameCard";
import { SessionCard, sessionWhen } from "../components/game/SessionCard";
import { HibernationPanel } from "../components/qrx/HibernationPanel";
import { SessionMechanism, SessionNotes, SurvivalList } from "../components/qrx/Mechanism";
import { SavedStates } from "../components/qrx/SavedStates";
import { SessionActions } from "../components/qrx/SessionActions";
import { Button } from "../components/ui/Button";
import { EmptyState, LoadingState } from "../components/ui/EmptyState";
import { MetricCard, type MetricTone } from "../components/ui/MetricCard";
import { NavZone, focusable } from "../nav";
import { anticheatOf, bytes, relative } from "../lib/format";
import { ramHeld, useQrxGame } from "../lib/qrx";
import { STAGE_LABEL, visibleState } from "../lib/sessions";
import { shell } from "../lib/transport";
import type { Capacity, Game, Session } from "../lib/types";
import { useGameActions } from "../state/actions";
import { useStore } from "../state/store";

const CAPACITY: Record<Capacity, { label: string; tone: MetricTone }> = {
  SUFFICIENT: { label: "Hay margen", tone: "ok" },
  TIGHT: { label: "Justo", tone: "warn" },
  INSUFFICIENT: { label: "Sin margen", tone: "bad" },
  UNKNOWN: { label: "No medible", tone: "unknown" },
};
const PRESSURE: Record<string, { label: string; tone: MetricTone }> = {
  NORMAL: { label: "Estable", tone: "ok" },
  HIGH: { label: "Alta", tone: "warn" },
  CRITICAL: { label: "Crítica", tone: "bad" },
  UNKNOWN: { label: "No medida", tone: "unknown" },
};

/** «12.8 GB» → valor y unidad por separado (la unidad se compone más pequeña). */
function split(b: number): [string, string] {
  const t = bytes(b);
  const i = t.lastIndexOf(" ");
  return i > 0 ? [t.slice(0, i), t.slice(i + 1)] : [t, ""];
}

/**
 * Quick Resume: las sesiones que puedes recuperar (ADR-0001) y, a la derecha, todo lo que NOVA sabe
 * de la elegida. Los datos vienen del motor QR-X; las cifras son mediciones y lo no medido se dice.
 */
export function QuickResumeView() {
  const { games, qr, navigate, refreshQr, setAmbient } = useStore();
  const actions = useGameActions();
  const hibernate = useHibernateSupport();
  const [selId, setSelId] = useState<string | null>(null);
  const [memOpen, setMemOpen] = useState(false);
  const blocked = useMemo(() => games.filter((g) => anticheatOf(g).length > 0), [games]);
  const byId = useMemo(() => new Map(games.map((g) => [g.id, g])), [games]);
  const sessions = useMemo(() => (qr?.sessions ?? []).filter((s) => s.state !== "ENDED"), [qr]);
  const sel = sessions.find((s) => s.id === selId) ?? sessions[0] ?? null;
  const selGame = sel?.game_id ? byId.get(sel.game_id) ?? null : null;
  const mem = qr?.memory;

  useEffect(() => {
    refreshQr();
  }, [refreshQr]);
  useEffect(() => {
    setAmbient(selGame);
  }, [selGame, setAmbient]);

  const ramUsed = mem?.ram_total_bytes != null && mem.ram_available_bytes != null ? mem.ram_total_bytes - mem.ram_available_bytes : null;
  const heldBySuspended = (qr?.sessions ?? []).filter((x) => x.state === "SUSPENDED").map(ramHeld);
  const ramSuspended = heldBySuspended.every((x) => x != null) ? heldBySuspended.reduce<number>((a, x) => a + x!, 0) : null;
  const ramRatio = ramUsed != null && mem?.ram_total_bytes ? ramUsed / mem.ram_total_bytes : null;
  const commitRatio = mem?.commit_used_bytes != null && mem.commit_limit_bytes ? mem.commit_used_bytes / mem.commit_limit_bytes : null;
  const ratioTone = (r: number | null): MetricTone => (r == null ? "unknown" : r > 0.9 ? "bad" : r > 0.78 ? "warn" : "neutral");
  const pressure = PRESSURE[qr?.pressure ?? "UNKNOWN"] ?? PRESSURE.UNKNOWN;
  const cap = CAPACITY[qr?.capacity?.capacity ?? "UNKNOWN"];
  const [ramV, ramU] = ramUsed != null ? split(ramUsed) : ["", ""];
  const [comV, comU] = mem?.commit_used_bytes != null ? split(mem.commit_used_bytes) : ["", ""];
  const [headV, headU] = qr?.capacity?.headroom != null ? split(qr.capacity.headroom) : ["", ""];

  return (
    <div className="page qrv">
      <header className="pagehead">
        <h1 className="page-title">Quick Resume</h1>
        <NavZone id="qr-head" axis="x" className="pagehead__actions">
          <Button icon={<Layers size={18} />} onClick={() => shell.showSwitcher()} focusKey="qr:switcher">
            Abrir Switcher
          </Button>
          {hibernate?.available && <HibernateButton focusKey="qr:hibernate" />}
        </NavZone>
      </header>

      <div className={sel ? "split" : undefined}>
        <div className="split__main">
          {!qr ? (
            <LoadingState kind="wide" count={2} />
          ) : sessions.length === 0 ? (
            <EmptyState
              title="No hay juegos en pausa"
              actions={
                <NavZone id="qr-empty" axis="x" className="empty__actions">
                  <Button size="sm" onClick={() => navigate({ name: "library" })} focusKey="qr-empty:library" autoFocus>
                    Elegir un juego
                  </Button>
                </NavZone>
              }
            >Abre un juego desde NOVA y cambia a otro con el Switcher: quedará aquí, listo para volver sin reiniciarlo.</EmptyState>
          ) : (
            <NavZone id="qr-grid" axis="grid" className="sgrid" aria-label="Sesiones">
              {sessions.map((s, i) => {
                const g = s.game_id ? byId.get(s.game_id) ?? null : null;
                return (
                  <SessionCard
                    key={s.id}
                    session={s}
                    game={g}
                    selected={s.id === sel?.id}
                    autoFocus={i === 0}
                    focusKey={`qrs:${s.id}`}
                    onFocus={() => setSelId(s.id)}
                    onActivate={() => actions.primary(g, s)}
                  />
                );
              })}
            </NavZone>
          )}

          <section className="metrics" aria-label="Memoria del sistema">
            <MetricCard title="RAM en uso" value={ramUsed != null ? ramV : null} unit={ramU} ratio={ramRatio} tone={ratioTone(ramRatio)} detail={mem?.ram_total_bytes ? `${Math.round((ramRatio ?? 0) * 100)} % de ${bytes(mem.ram_total_bytes)}` : undefined} />
            <MetricCard
              title="Memoria comprometida"
              value={mem?.commit_used_bytes != null ? comV : null}
              unit={comU}
              ratio={commitRatio}
              tone={ratioTone(commitRatio)}
              detail={mem?.commit_limit_bytes ? `de ${bytes(mem.commit_limit_bytes)} de límite` : "Límite no medible"}
            />
            <MetricCard title="Presión de memoria" value={pressure.tone === "unknown" ? null : pressure.label} tone={pressure.tone} detail={pressure.tone === "unknown" ? "El agente no la pudo medir" : "Según Windows y la reserva de NOVA"} />
            <MetricCard
              title="En memoria"
              value={String(qr?.native_suspended ?? 0)}
              unit={qr?.max_native_suspended != null ? `de ${qr.max_native_suspended}` : undefined}
              ratio={qr?.max_native_suspended ? (qr.native_suspended ?? 0) / qr.max_native_suspended : null}
              detail={qr?.policy.mode === "MANUAL" ? "Límite manual" : "Límite automático según recursos"}
            />
            <MetricCard
              title="Margen para otro juego"
              value={cap.tone === "unknown" ? null : qr?.capacity?.headroom != null ? headV : cap.label}
              unit={qr?.capacity?.headroom != null && cap.tone !== "unknown" ? headU : undefined}
              tone={cap.tone}
              ratio={qr?.capacity?.headroom != null && qr.capacity.need ? qr.capacity.headroom / Math.max(qr.capacity.headroom, qr.capacity.need) : null}
              detail={qr?.capacity ? (qr.capacity.headroom != null ? `${cap.label}; hacen falta ${bytes(qr.capacity.need)}` : "Margen no medido") : "Sin datos del agente"}
            />
          </section>

          <NavZone id="qr-memnote" axis="x" className={`memnote${memOpen ? " is-open" : ""}`}>
            <button type="button" className="memnote__toggle" aria-expanded={memOpen} onClick={() => setMemOpen((v) => !v)} {...focusable("item", "qr:memnote")}>
              <ChevronDown size={17} aria-hidden /> Cómo se calcula
            </button>
            {memOpen && (
              <p className="memnote__text">
                {qr && qr.native_suspended > 0 && (
                  <>
                    Los juegos suspendidos retienen {bytes(qr.suspended_totals.commit)} de memoria comprometida
                    {qr.suspended_totals.vram_dedicated != null && <> y {bytes(qr.suspended_totals.vram_dedicated)} de VRAM</>}
                    {ramSuspended != null && <>; en RAM física ocupan {bytes(ramSuspended)}, contando lo que Windows guarda comprimido</>}.{" "}
                  </>
                )}
                {qr?.capacity?.reasons[0] && <>{qr.capacity.reasons[0]} </>}
                {mem?.gpu_dedicated_used_bytes != null ? <>VRAM dedicada en uso (todos los procesos): {bytes(mem.gpu_dedicated_used_bytes)}.</> : <>VRAM: no medible en este sistema.</>}
              </p>
            )}
          </NavZone>

          <section className="tiers" aria-label="Cómo se conserva cada juego">
            <article className="tier tier--mem">
              <h2 className="tier__title">
                <MemoryStick aria-hidden /> Juegos de Windows: en memoria
              </h2>
              <p>El juego se congela en la RAM y vuelve al instante. Retiene su memoria y su VRAM mientras espera.</p>
              <SurvivalList survives={["SWITCH", "SLEEP", "HIBERNATE"]} />
            </article>
            <article className="tier tier--disk">
              <h2 className="tier__title">
                <HardDrive aria-hidden /> Emuladores: guardado en disco
              </h2>
              <p>RetroArch y PCSX2 guardan la partida en un archivo. NOVA lo comprueba y cierra el emulador, así que no ocupa memoria.</p>
              <SurvivalList survives={["SWITCH", "SLEEP", "HIBERNATE", "SHUTDOWN", "REBOOT"]} />
            </article>
          </section>

          {blocked.length > 0 && (
            <section className="blocked" aria-label="Juegos no compatibles">
              <h2 className="carousel__title blocked__title">
                <Lock size={16} aria-hidden /> Sin Quick Resume por su anticheat <span className="carousel__count num">{blocked.length}</span>
              </h2>
              <NavZone id="qr-blocked" axis="grid" as="ul" className="blocked__list">
                {blocked.map((g) => (
                  <li key={g.id}>
                    <button type="button" className="blocked__item" onClick={() => navigate({ name: "game", id: g.id })} {...focusable("item", `blk:${g.id}`)}>
                      <Cover game={g} className="blocked__thumb" />
                      <span className="blocked__name">{g.name}</span>
                      <span className="blocked__why">{anticheatOf(g).join(", ")}</span>
                    </button>
                  </li>
                ))}
              </NavZone>
            </section>
          )}
        </div>
        {sel && <SessionInspector key={sel.id} s={sel} game={selGame} />}
      </div>
    </div>
  );
}

/** Todo sobre la sesión elegida: qué es, qué aguanta, qué se puede hacer, estados y pruebas. */
function SessionInspector({ s, game }: { s: Session; game: Game | null }) {
  const { navigate } = useStore();
  const { data, error, reload } = useQrxGame(s.game_id, `${s.id}:${s.state}`);
  const live = s.state === "SUSPENDED" || s.state === "RUNNING" || s.state === "SAVED" || s.state === "CLOSING";
  return (
    <aside className="inspector" aria-label={`Sesión de ${s.game_name}`}>
      <div className="inspector__art">
        <WideArt game={game} name={s.game_name} />
      </div>
      <div className="inspector__body">
        <header className="inspector__head">
          <h2 className="inspector__name">{s.game_name}</h2>
          <p className="inspector__state">
            <SessionChip state={visibleState(s)} />
            <SessionMechanism s={s} />
          </p>
          <p className="inspector__when num">
            {sessionWhen(s)}
            {s.emulator && ` con ${s.emulator}`}
            {s.state === "SUSPENDED" && s.last_resumed_at && `. Última reanudación ${relative(s.last_resumed_at).toLowerCase()}`}
            {s.resume_stage && s.state === "RUNNING" && s.resume_stage !== "FOREGROUND_CONFIRMED" && `. ${STAGE_LABEL[s.resume_stage]}`}
          </p>
        </header>

        <SessionActions s={s} game={game} zone="qr-actions">
          {game && (
            <Button variant="quiet" icon={<Info size={17} />} onClick={() => navigate({ name: "game", id: game.id })} focusKey="qr-actions:game">
              Ficha del juego
            </Button>
          )}
        </SessionActions>

        {s.qrx && s.qrx.survives.length > 0 && (
          <section className="block">
            <h3 className="block__title">Qué aguanta ahora</h3>
            <SurvivalList survives={s.qrx.survives} />
          </section>
        )}
        <SessionNotes s={s} />

        {error && <p className="snotes__text snotes__text--bad">No se pudieron leer los datos de continuidad: {error}</p>}
        {data && data.tier === "QRE" && game && (
          <section className="block" data-nav-zone="qr-states">
            <h3 className="block__title">Estados guardados</h3>
            <SavedStates game={game} session={s} data={data} reload={reload} />
          </section>
        )}
        {data && data.tier === "QR1" && (
          <section className="block" data-nav-zone="qr-s4">
            <h3 className="block__title">Prueba de hibernación</h3>
            <HibernationPanel data={data} reload={reload} />
          </section>
        )}

        {live && <SessionFigures s={s} />}
        {(s.state === "SUSPENDED" || s.state === "RUNNING") && (
          <NavZone id="qr-tech" axis="y">
            <ResourceDetails s={s} />
          </NavZone>
        )}
      </div>
    </aside>
  );
}
