import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, Gauge, Square, Timer } from "lucide-react";

import { NavZone } from "../nav";
import { bytes, relative } from "../lib/format";
import { NovaError, onAgentEvent, request } from "../lib/transport";
import type { GpuLabMode, GpuLabPhase, GpuLabReport, GpuLabSample, GpuLabState } from "../lib/types";
import { useStore } from "../state/store";
import { Button } from "./ui/Button";
import { Segmented } from "./ui/Segmented";
import { SettingsGroup, SettingsRow } from "./ui/SettingsRow";
import { Toggle } from "./ui/Toggle";

const PHASE: Record<GpuLabPhase, string> = {
  BEFORE: "En marcha",
  SUSPENDED: "Suspendido",
  RAMP: "Presión",
  HOLD: "Presión",
  RELEASED: "Liberado",
  RESUMED: "Reanudado",
  OBSERVE: "Midiendo",
};

const OUTCOME: Record<GpuLabReport["verdict"]["outcome"], string> = {
  SUCCESS: "Windows sacó de la tarjeta casi toda la VRAM del proceso suspendido",
  PARTIAL: "Windows sacó de la tarjeta una parte de la VRAM del proceso suspendido",
  NO_EFFECT: "Windows no movió la VRAM del proceso suspendido",
  INCONCLUSIVE: "La prueba no permite sacar conclusiones",
  ERROR: "La prueba falló",
};
const CONFIDENCE = { LOW: "baja", MEDIUM: "media", HIGH: "alta" } as const;

/**
 * Laboratorio de VRAM (experimental). Todas las cifras son mediciones del agente; lo que no se
 * pudo medir se dice. Los informes simulados de las pruebas se marcan como tales.
 */
export function GpuLab() {
  const { run, setConfirm } = useStore();
  const [st, setSt] = useState<GpuLabState | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [full, setFull] = useState(false);
  const busy = useRef(false);
  const again = useRef(false);

  // Durante un experimento llegan varios avisos por segundo: una petición a la vez.
  const load = useCallback(async () => {
    if (busy.current) {
      again.current = true;
      return;
    }
    busy.current = true;
    do {
      again.current = false;
      try {
        setSt(await request<GpuLabState>({ method: "gpu_lab_state" }));
        setErr(null);
      } catch (e) {
        setErr((e as Error).message);
      }
    } while (again.current);
    busy.current = false;
  }, []);

  useEffect(() => {
    void load();
    return onAgentEvent((ev) => {
      if (ev.kind === "gpu_lab_changed") void load();
    });
  }, [load]);

  if (err) return <p className="status-line is-bad">{err}</p>;
  if (!st) return <p className="status-line">Consultando el laboratorio…</p>;

  const setPolicy = (mode: GpuLabMode) =>
    void run(() => request({ method: "gpu_lab_set_policy", params: { mode, real_games: false } })).then(() => load());
  const start = (mode: GpuLabMode, confirm: boolean) =>
    request({ method: "gpu_lab_run", params: { mode, session_id: null, full_vram: full, confirm } }).then(() => load());
  const measure = () => void run(() => start("PASSIVE", false));
  const press = () =>
    void run(async () => {
      try {
        await start("CONTROLLED", false);
      } catch (e) {
        if (!(e instanceof NovaError) || e.code !== "CONFIRM_REQUIRED") throw e;
        setConfirm({
          title: full ? "¿Llenar la tarjeta durante unos segundos?" : "¿Empezar la prueba?",
          body: full
            ? "NOVA abre su propio juego de prueba, lo suspende y pide más VRAM de la que hay libre. Los programas abiertos pueden ir a tirones unos segundos. Guarda antes lo que tengas a medias."
            : `NOVA abre su propio juego de prueba, lo suspende y reserva VRAM poco a poco, dejando siempre libres ${bytes(st.limits.min_free_vram)}. No toca tus juegos.`,
          accept: full ? "Llenar la tarjeta" : "Empezar",
          danger: full,
          run: async () => {
            await run(() => start("CONTROLLED", true));
          },
        });
      }
    });

  const gpu = st.info?.adapters.find((a) => a.index === st.info?.selected);
  const now = st.running?.samples.at(-1);
  const shown = st.running ?? (st.last ? { mode: st.last.mode, samples: st.last.samples } : null);
  const total = gpu?.dedicated_video_memory ?? st.last?.adapter?.dedicated_video_memory ?? null;

  return (
    <>
      <p className="settings__lede">
        Comprueba si Windows saca de la tarjeta la VRAM de un juego suspendido cuando otro programa la necesita. No garantiza liberar la memoria de otros programas: eso lo decide Windows, y aquí solo se
        mide.
      </p>
      <SettingsGroup>
        <SettingsRow title="Permisos" hint="«Medir y probar» permite reservar VRAM con un juego de prueba propio. Cada prueba se confirma aparte.">
          <Segmented<GpuLabMode>
            id="gpu-lab-policy"
            label="Permisos del laboratorio"
            value={st.policy}
            options={[
              { v: "DISABLED", label: "Desactivado" },
              { v: "PASSIVE", label: "Solo medir" },
              { v: "CONTROLLED", label: "Medir y probar" },
            ]}
            onChange={setPolicy}
          />
        </SettingsRow>
        {st.policy === "CONTROLLED" && (
          <SettingsRow title="Llenar la tarjeta en la prueba" hint="Pide más VRAM de la que hay libre. Es lo único que obliga a Windows a mover memoria, y puede ralentizar lo que tengas abierto.">
            <Toggle on={full} onChange={setFull} label="Llenar la tarjeta en la prueba" focusKey="gpu-lab:full" disabled={!!st.running} />
          </SettingsRow>
        )}
      </SettingsGroup>

      {!st.available && (
        <p className="status-line">
          <AlertTriangle size={17} aria-hidden /> El laboratorio no está instalado. Compílalo con <code>cargo build -p nova-qr-lab</code>.
        </p>
      )}
      {st.error && (
        <p className="status-line is-bad">
          <AlertTriangle size={17} aria-hidden /> {st.error}
        </p>
      )}

      {st.policy !== "DISABLED" && st.available && (
        <NavZone id="gpu-lab-actions" axis="x" className="actions lab__actions">
          {st.running ? (
            <Button icon={<Square size={15} fill="currentColor" />} onClick={() => void run(() => request({ method: "gpu_lab_cancel" }))} focusKey="gpu-lab:cancel">
              Cancelar
            </Button>
          ) : (
            <>
              <Button icon={<Timer size={17} />} onClick={measure} focusKey="gpu-lab:measure">
                Medir 10 segundos
              </Button>
              {st.policy === "CONTROLLED" && (
                <Button icon={<Gauge size={17} />} onClick={press} focusKey="gpu-lab:press">
                  Probar con el juego de prueba
                </Button>
              )}
            </>
          )}
          <span className="lab__status" role="status">
            {st.running ? `${st.running.phase ? PHASE[st.running.phase] : "Preparando"}…` : "En reposo"}
          </span>
        </NavZone>
      )}

      {st.info && (
        <dl className="facts lab__facts">
          <Fact k="Tarjeta gráfica" v={gpu ? gpu.name : "Sin VRAM dedicada"} />
          <Fact k="VRAM dedicada en uso" v={`${bytes(now?.adapter?.dedicated ?? st.info.memory?.dedicated)}${total ? ` de ${bytes(total)}` : ""}`} />
          <Fact k="VRAM compartida en uso" v={bytes(now?.adapter?.shared ?? st.info.memory?.shared)} />
          <Fact k="Presupuesto que da Windows" v={bytes(now?.budget?.local.budget ?? st.info.budget?.local.budget)} />
          <Fact k="Memoria experimental" v={now?.experimental ? bytes(now.experimental) : "Ninguna"} />
          <Fact k="Seguridad" v={safety(st)} />
        </dl>
      )}

      {shown && shown.samples.length > 1 && total && (
        <section className="sgroup lab__result">
          <h3 className="sgroup__title">{st.running ? "Prueba en curso" : `Última prueba, ${relative(st.last!.started_at_ms / 1000).toLowerCase()}`}</h3>
          <Timeline samples={shown.samples} total={total} />
          {!st.running && st.last && <Result r={st.last} />}
        </section>
      )}
    </>
  );
}

function safety(st: GpuLabState): string {
  if (st.running) return st.running.mode === "CONTROLLED" ? "Vigilando los límites" : "Solo se mide";
  const p = st.last?.pressure;
  if (!p) return "Nada reservado";
  return p.released ? "Memoria de la prueba liberada" : "La última prueba no liberó toda su memoria";
}

function Fact({ k, v }: { k: string; v: string }) {
  return (
    <div>
      <dt>{k}</dt>
      <dd className="num">{v}</dd>
    </div>
  );
}

function Result({ r }: { r: GpuLabReport }) {
  const v = r.verdict;
  const x = r.recovery;
  const rows = r.phases.filter((p) => p.phase !== "OBSERVE");
  const pressed = r.mode === "CONTROLLED";
  return (
    <div className="lab__verdict">
      {pressed && (
        <p className="lab__outcome">
          {r.simulated && "Simulado. "}
          {OUTCOME[v.outcome]}.<span> Confianza {CONFIDENCE[v.confidence]}.</span>
        </p>
      )}
      <ul className="lab__reasons">
        {v.reasons.map((t) => (
          <li key={t}>{t}</li>
        ))}
        {v.displaced_bytes != null && <li>VRAM desplazada: {v.displaced_bytes > 0 ? bytes(v.displaced_bytes) : "nada"}.</li>}
        {r.pressure && <li>{r.pressure.message}</li>}
        {x?.content_intact != null && <li>{x.content_intact ? "El juego de prueba volvió con su VRAM intacta." : "El contenido de la VRAM del juego de prueba cambió."}</li>}
      </ul>
      {rows.length > 0 && (
        <table className="lab__table">
          <thead>
            <tr>
              <th scope="col">Momento</th>
              <th scope="col">Juego de prueba</th>
              <th scope="col">En memoria compartida</th>
              <th scope="col">Laboratorio</th>
              <th scope="col">Toda la tarjeta</th>
              <th scope="col">Presupuesto</th>
            </tr>
          </thead>
          <tbody className="num">
            {rows.map((p) => (
              <tr key={p.phase}>
                <th scope="row">{PHASE[p.phase]}</th>
                <td>{bytes(p.target_dedicated)}</td>
                <td>{bytes(p.target_shared)}</td>
                <td>{bytes(p.lab_dedicated)}</td>
                <td>{bytes(p.adapter_dedicated)}</td>
                <td>{bytes(p.budget)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- gráfico

const W = 1000;
const H = 260;

/** Qué ocupa la tarjeta en cada momento. El proceso observado va abajo: su cambio se lee directo. */
function Timeline({ samples, total }: { samples: GpuLabSample[]; total: number }) {
  const [at, setAt] = useState<number | null>(null);
  const s = samples.filter((x) => x.adapter);
  if (s.length < 2) return null;
  const t0 = s[0].t_ms;
  const span = Math.max(1, s[s.length - 1].t_ms - t0);
  const x = (i: number) => ((s[i].t_ms - t0) / span) * W;
  const y = (v: number) => H - (Math.min(v, total) / total) * H;
  const target = s.map((p) => p.target?.dedicated ?? 0);
  const lab = s.map((p) => p.lab?.dedicated ?? 0);
  const all = s.map((p) => p.adapter!.dedicated);
  const mid = target.map((v, i) => v + lab[i]);
  const area = (low: number[], high: number[]) =>
    `M${high.map((v, i) => `${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join("L")}L${low
      .map((v, i) => `${x(i).toFixed(1)} ${y(v).toFixed(1)}`)
      .reverse()
      .join("L")}Z`;
  const line = (v: number[]) => `M${v.map((n, i) => `${x(i).toFixed(1)} ${y(n).toFixed(1)}`).join("L")}`;
  const zero = s.map(() => 0);
  const hasTarget = target.some((v) => v > 0);

  // Comienzo de cada fase (rampa y mantenimiento son la misma para quien mira).
  const marks: { x: number; label: string }[] = [];
  s.forEach((p, i) => {
    const label = PHASE[p.phase];
    if (marks.at(-1)?.label !== label) marks.push({ x: x(i), label });
  });

  const move = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * W;
    let best = 0;
    for (let i = 1; i < s.length; i++) if (Math.abs(x(i) - px) < Math.abs(x(best) - px)) best = i;
    setAt(best);
  };
  const sel = at != null && at < s.length ? at : null;

  return (
    <figure className="lab__chart">
      <figcaption className="lab__legend">
        {hasTarget && (
          <span>
            <i className="lab__key lab__key--target" /> Proceso observado
          </span>
        )}
        <span>
          <i className="lab__key lab__key--lab" /> Laboratorio
        </span>
        <span>
          <i className="lab__key lab__key--rest" /> Otros programas
        </span>
        <span className="num">VRAM dedicada, sobre {bytes(total)}</span>
      </figcaption>
      <div className="lab__plot" onPointerMove={move} onPointerLeave={() => setAt(null)}>
        <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label="VRAM dedicada durante la prueba, por dueño. Los valores están en la tabla.">
          {[0.25, 0.5, 0.75].map((g) => (
            <line key={g} className="lab__grid" x1={0} x2={W} y1={H * g} y2={H * g} />
          ))}
          <path className="lab__rest" d={area(mid, all)} />
          <path className="lab__lab" d={area(target, mid)} />
          <path className="lab__target" d={area(zero, target)} />
          <path className="lab__edge lab__edge--lab" d={line(mid)} />
          {hasTarget && <path className="lab__edge lab__edge--target" d={line(target)} />}
          {marks.slice(1).map((m) => (
            <line key={m.x} className="lab__phase" x1={m.x} x2={m.x} y1={0} y2={H} />
          ))}
          {sel != null && <line className="lab__cross" x1={x(sel)} x2={x(sel)} y1={0} y2={H} />}
        </svg>
        {sel != null && (
          <div className="lab__tip num" style={x(sel) > W / 2 ? { right: `${100 - x(sel) / 10}%` } : { left: `${x(sel) / 10}%` }}>
            <strong>
              {((s[sel].t_ms - t0) / 1000).toFixed(1)} s, {PHASE[s[sel].phase].toLowerCase()}
            </strong>
            {hasTarget && (
              <span>
                <b>{bytes(target[sel])}</b> proceso observado
              </span>
            )}
            <span>
              <b>{bytes(lab[sel])}</b> laboratorio
            </span>
            <span>
              <b>{bytes(all[sel])}</b> toda la tarjeta
            </span>
            <span>
              <b>{bytes(s[sel].budget?.local.budget)}</b> presupuesto
            </span>
          </div>
        )}
      </div>
      <div className="lab__phases" aria-hidden>
        {marks.map((m, i) => (
          <span key={m.x} style={{ left: `${m.x / 10}%`, width: `${((marks[i + 1]?.x ?? W) - m.x) / 10}%` }}>
            {m.label}
          </span>
        ))}
      </div>
    </figure>
  );
}
