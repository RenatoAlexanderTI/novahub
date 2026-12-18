import { useEffect, useMemo, useState } from "react";
import { ChevronDown, Gauge, HardDrive, History, Layers, Lock, MemoryStick, OctagonX, Pause, Play, RotateCcw, Snowflake, Trash2, X } from "lucide-react";

import { Cover } from "../components/Cover";
import { HibernateButton, useHibernateSupport } from "../components/HibernateButton";
import { SessionChip } from "../components/SessionChip";
import { ResourceDetails, SessionFigures } from "../components/SessionResources";
import { GameCard } from "../components/game/GameCard";
import { GameCarousel } from "../components/game/GameCarousel";
import { Button } from "../components/ui/Button";
import { EmptyState } from "../components/ui/EmptyState";
import { MetricCard, type MetricTone } from "../components/ui/MetricCard";
import { Modal } from "../components/ui/Modal";
import { NavZone, focusable } from "../nav";
import { anticheatOf, bytes, relative } from "../lib/format";
import { BUSY, STAGE_LABEL, TIER_LABEL, VISIBLE_LABEL, continuityNote, persistenceNote, visibleState } from "../lib/sessions";
import { play } from "../lib/sound";
import { request, shell } from "../lib/transport";
import type { Capacity, Session, SessionEvent } from "../lib/types";
import { primaryOf, useGameActions } from "../state/actions";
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
 * Quick Resume: las sesiones que puedes recuperar (ADR-0001). Todo viene del motor de sesiones
 * de NOVA Agent; las cifras de memoria son mediciones y lo no medido se dice.
 */
export function QuickResumeView() {
  const { games, qr, navigate, run, notify, refreshQr, setConfirm } = useStore();
  const actions = useGameActions();
  const hibernate = useHibernateSupport();
  const [selId, setSelId] = useState<string | null>(null);
  const [memOpen, setMemOpen] = useState(false);
  const [history, setHistory] = useState<{ s: Session; ev: SessionEvent[] } | null>(null);
  const blocked = useMemo(() => games.filter((g) => anticheatOf(g).length > 0), [games]);
  const byId = useMemo(() => new Map(games.map((g) => [g.id, g])), [games]);
  const sessions = useMemo(() => (qr?.sessions ?? []).filter((s) => s.state !== "ENDED"), [qr]);
  const sel = sessions.find((s) => s.id === selId) ?? sessions[0] ?? null;
  const mem = qr?.memory;

  useEffect(() => {
    refreshQr();
  }, [refreshQr]);

  const showHistory = async (s: Session) => {
    play("panel");
    const ev = await run(() => request<SessionEvent[]>({ method: "session_events", params: { id: s.id } }));
    if (ev) setHistory({ s, ev });
  };
  const discard = (s: Session) =>
    setConfirm({
      title: "¿Descartar la sesión?",
      body: s.checkpoint ? "Se borrará el estado guardado en disco. No se podrá recuperar." : "La sesión desaparecerá de Quick Resume.",
      accept: "Descartar",
      danger: true,
      run: async () => {
        await run(() => request({ method: "session_discard", params: { id: s.id, confirm: true } }));
        play("qr-closed");
        notify("Sesión descartada.", "ok");
        refreshQr();
      },
    });
  const cancelWait = async () => {
    await run(() => request({ method: "qr_cancel" }));
    notify("NOVA deja de esperar. El juego sigue como esté.", "info");
    refreshQr();
  };

  const ramUsed = mem?.ram_total_bytes != null && mem.ram_available_bytes != null ? mem.ram_total_bytes - mem.ram_available_bytes : null;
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

      <section className="metrics" aria-label="Memoria del sistema">
        <MetricCard icon={<MemoryStick />} title="RAM en uso" value={ramUsed != null ? ramV : null} unit={ramU} ratio={ramRatio} tone={ratioTone(ramRatio)} detail={mem?.ram_total_bytes ? `de ${bytes(mem.ram_total_bytes)} · ${Math.round((ramRatio ?? 0) * 100)} %` : undefined} />
        <MetricCard
          icon={<Gauge />}
          title="Memoria comprometida"
          value={mem?.commit_used_bytes != null ? comV : null}
          unit={comU}
          ratio={commitRatio}
          tone={ratioTone(commitRatio)}
          detail={mem?.commit_limit_bytes ? `de ${bytes(mem.commit_limit_bytes)} de límite` : "límite no medible"}
        />
        <MetricCard title="Presión de memoria" value={pressure.tone === "unknown" ? null : pressure.label} tone={pressure.tone} detail={pressure.tone === "unknown" ? "El agente no la pudo medir" : "Según Windows y la reserva de NOVA"} />
        <MetricCard
          icon={<Snowflake />}
          title="Sesiones suspendidas"
          value={String(qr?.native_suspended ?? 0)}
          unit={qr?.max_native_suspended != null ? `de ${qr.max_native_suspended}` : undefined}
          ratio={qr?.max_native_suspended ? (qr.native_suspended ?? 0) / qr.max_native_suspended : null}
          detail={qr?.policy.mode === "MANUAL" ? "Límite manual" : "Límite automático según recursos"}
        />
        <MetricCard
          title="Otro juego más"
          value={cap.tone === "unknown" ? null : qr?.capacity?.headroom != null ? headV : cap.label}
          unit={qr?.capacity?.headroom != null && cap.tone !== "unknown" ? headU : undefined}
          tone={cap.tone}
          ratio={qr?.capacity?.headroom != null && qr.capacity.need ? qr.capacity.headroom / Math.max(qr.capacity.headroom, qr.capacity.need) : null}
          detail={qr?.capacity ? (qr.capacity.headroom != null ? `${cap.label} · hacen falta ${bytes(qr.capacity.need)}` : "Margen no medido") : "Sin datos del agente"}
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
                {qr.suspended_totals.working_set != null && <>; en RAM física ocupan {bytes(qr.suspended_totals.working_set)}</>}.{" "}
              </>
            )}
            {qr?.capacity?.reasons[0] && <>{qr.capacity.reasons[0]} </>}
            {mem?.gpu_dedicated_used_bytes != null ? <>VRAM dedicada en uso (todos los procesos): {bytes(mem.gpu_dedicated_used_bytes)}.</> : <>VRAM: no medible en este sistema.</>}
          </p>
        )}
      </NavZone>

      {sessions.length === 0 ? (
        <EmptyState title="No hay sesiones">Abre un juego desde NOVA y, cuando cambies a otro con el Switcher, quedará aquí listo para volver sin reiniciarlo.</EmptyState>
      ) : (
        <>
          <div className="qrv__sessions">
            <GameCarousel id="qr-strip" title="Sesiones" count={sessions.length} variant="wide">
              {sessions.map((s) => {
                const g = s.game_id ? byId.get(s.game_id) ?? null : null;
                const meta = s.state === "SUSPENDED" || s.state === "SAVED" ? `Suspendido ${relative(s.captured_at).toLowerCase()}` : s.active ? "En primer plano" : TIER_LABEL[s.tier];
                return <GameCard key={s.id} variant="wide" game={g} session={s} name={s.game_name} meta={meta} platform focusKey={`qrs:${s.id}`} onFocus={() => setSelId(s.id)} onActivate={() => actions.primary(g, s)} />;
              })}
            </GameCarousel>
          </div>
          {sel && <SessionPanel s={sel} onHistory={showHistory} onDiscard={discard} onCancelWait={cancelWait} onDetails={(id) => navigate({ name: "game", id })} />}
        </>
      )}

      <section className="tiers" aria-label="Cómo funciona">
        <article className="tier">
          <MemoryStick size={22} className="tier__icon" />
          <h2 className="tier__title">Juegos nativos · En memoria</h2>
          <ul className="tier__facts">
            <li>El juego se congela; con la suspensión profunda NOVA pide a Windows que recorte su RAM residente.</li>
            <li>
              La memoria comprometida <strong>no</strong> baja y la VRAM <strong>sigue retenida</strong>.
            </li>
            <li>Se pierde al reiniciar Windows, al cerrar el juego o si su proceso termina.</li>
          </ul>
        </article>
        <article className="tier">
          <HardDrive size={22} className="tier__icon" />
          <h2 className="tier__title">Emuladores · Guardada en disco</h2>
          <ul className="tier__facts">
            <li>Usa los save states del propio emulador: RetroArch (comandos de red) y PCSX2 (PINE).</li>
            <li>El emulador se cierra: libera RAM y VRAM. Sobrevive a reinicios.</li>
            <li>Antes de cargar, NOVA comprueba la huella del archivo; si cambió, no lo carga.</li>
          </ul>
        </article>
      </section>

      {blocked.length > 0 && (
        <section className="blocked" aria-label="Juegos no compatibles">
          <h2 className="carousel__title blocked__title">
            <Lock size={16} /> No compatibles por anticheat <span className="carousel__count num">{blocked.length}</span>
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

      {history && (
        <Modal
          title={`Historial · ${history.s.game_name}`}
          onClose={() => setHistory(null)}
          width={640}
          footer={
            <Button onClick={() => setHistory(null)} autoFocus focusKey="history:close">
              Cerrar
            </Button>
          }
        >
          {history.ev.length === 0 ? (
            <p className="muted">Sin eventos registrados.</p>
          ) : (
            <ol className="timeline">
              {history.ev.map((e, i) => (
                <li key={i}>
                  <time className="num">{new Date(e.at * 1000).toLocaleString("es")}</time>
                  <span>
                    {e.to_state ? VISIBLE_LABEL[visibleState({ state: e.to_state, tier: history.s.tier })] : "Nota"}
                    {e.detail ? ` — ${e.detail}` : ""}
                  </span>
                </li>
              ))}
            </ol>
          )}
        </Modal>
      )}
    </div>
  );
}

function SessionPanel({
  s,
  onHistory,
  onDiscard,
  onCancelWait,
  onDetails,
}: {
  s: Session;
  onHistory: (s: Session) => void;
  onDiscard: (s: Session) => void;
  onCancelWait: () => void;
  onDetails: (gameId: string) => void;
}) {
  const { games, run, notify } = useStore();
  const actions = useGameActions();
  const g = s.game_id ? games.find((x) => x.id === s.game_id) ?? null : null;
  const vs = visibleState(s);
  const busy = BUSY.includes(s.state);
  const p = primaryOf(g, s);
  const has = (a: string) => s.actions.includes(a as never);
  const live = s.state === "SUSPENDED" || s.state === "RUNNING" || s.state === "SAVED" || s.state === "CLOSING";
  return (
    <section className="spanel" aria-label={`Sesión de ${s.game_name}`} aria-live="polite" key={s.id}>
      <header className="spanel__head">
        <div className="spanel__id">
          <h2 className="spanel__name">{s.game_name}</h2>
          <p className="spanel__state">
            <SessionChip state={vs} />
            <span>
              {s.tier === "QRE" ? <HardDrive size={15} /> : <MemoryStick size={15} />} {TIER_LABEL[s.tier]}
              {s.emulator ? ` · ${s.emulator}` : ""}
            </span>
            {s.active && <span className="spanel__active">En primer plano</span>}
          </p>
          <p className="spanel__when">
            Iniciado {relative(s.launched_at).toLowerCase()}
            {s.captured_at && s.state === "SUSPENDED" && <> · suspendido {relative(s.captured_at).toLowerCase()}</>}
            {s.last_resumed_at && <> · última reanudación {relative(s.last_resumed_at).toLowerCase()}</>}
            {s.resume_stage && s.state === "RUNNING" && s.resume_stage !== "FOREGROUND_CONFIRMED" && <> · {STAGE_LABEL[s.resume_stage]}</>}
          </p>
          <p className="spanel__persist">{persistenceNote(s)}</p>
          {continuityNote(s) && <p className="spanel__persist">{continuityNote(s)}</p>}
          {s.state === "SUSPENDED" && (s.hidden_windows?.length ?? 0) > 0 && (
            <p className="spanel__persist">
              Oculto de Alt+Tab y de la barra de tareas · {s.hidden_windows!.length} {s.hidden_windows!.length === 1 ? "ventana" : "ventanas"}
            </p>
          )}
          {(s.recover_note || s.detail) && <p className="spanel__note">{s.recover_note ?? s.detail}</p>}
          {!s.game_installed && s.state !== "RUNNING" && <p className="spanel__note">El juego ya no está instalado o no está en la biblioteca.</p>}
        </div>
      </header>

      <NavZone id="qr-actions" axis="x" className="spanel__actions">
        {(p.kind === "resume" || p.kind === "focus") && (
          <Button variant="star" size="lg" icon={<Play size={18} fill="currentColor" />} onClick={() => actions.primary(g, s)} disabled={busy} focusKey="qra:primary">
            {p.label}
          </Button>
        )}
        {has("suspend") && (
          <Button size="lg" icon={<Pause size={17} />} onClick={() => actions.suspend(s)} disabled={busy} focusKey="qra:suspend">
            Suspender
          </Button>
        )}
        {has("close") && (
          <Button size="lg" icon={<X size={17} />} onClick={() => actions.close(s)} disabled={busy} focusKey="qra:close">
            Cerrar juego
          </Button>
        )}
        {has("cancel_wait") && (
          <Button size="lg" onClick={onCancelWait} focusKey="qra:cancel">
            Dejar de esperar
          </Button>
        )}
        {has("force_close") && (s.state === "CLOSING" || s.state === "RUNNING" || s.state === "FAILED" || s.state === "SUSPENDED") && (
          <Button variant="quiet" icon={<OctagonX size={17} />} onClick={() => actions.forceClose(s)} focusKey="qra:force">
            Forzar cierre
          </Button>
        )}
        {has("discard") && (
          <Button variant="quiet" icon={<Trash2 size={17} />} onClick={() => onDiscard(s)} disabled={busy} focusKey="qra:discard">
            Descartar
          </Button>
        )}
        <Button variant="quiet" icon={<History size={17} />} onClick={() => onHistory(s)} focusKey="qra:history">
          Historial
        </Button>
        {s.game_id && g && (
          <Button variant="quiet" onClick={() => onDetails(s.game_id!)} focusKey="qra:game">
            Ficha del juego
          </Button>
        )}
        {s.tier === "QR0" && s.game_id && (
          <Button
            variant="quiet"
            icon={<RotateCcw size={16} />}
            onClick={async () => {
              await run(() => request({ method: "qr_reset_game_compat", params: { game_id: s.game_id! } }));
              notify("Se volverá a evaluar la compatibilidad la próxima vez que abras el juego.", "info");
            }}
            focusKey="qra:reeval"
          >
            Volver a evaluar
          </Button>
        )}
      </NavZone>

      {live && <SessionFigures s={s} />}
      {(s.state === "SUSPENDED" || s.state === "RUNNING") && (
        <NavZone id="qr-tech" axis="y">
          <ResourceDetails s={s} />
        </NavZone>
      )}
    </section>
  );
}
