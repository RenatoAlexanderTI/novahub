import { useState } from "react";
import { Check, ChevronDown, Moon, X } from "lucide-react";

import { NavZone, focusable } from "../../nav";
import { bytes } from "../../lib/format";
import { HEALTH_TEXT, S4_TEXT } from "../../lib/qrx";
import { request } from "../../lib/transport";
import type { QrxGame, S4Cycle } from "../../lib/types";
import { useStore } from "../../state/store";
import { Button } from "../ui/Button";
import { Segmented } from "../ui/Segmented";

const STATUS: Record<S4Cycle["status"], string> = {
  PENDING: "Sin reanudar todavía",
  AWAITING_USER: "Falta tu revisión",
  PASSED: "Correcto",
  FAILED: "Fallido",
};

/**
 * Validación con hibernación de un juego (docs/QR-X-S4-VALIDATION.md). NOVA mide el proceso, la
 * ventana y la respuesta; la imagen, el audio y el mando los confirma quien juega, porque ningún
 * programa externo puede comprobarlos sin meterse en el juego.
 */
export function HibernationPanel({ data, reload }: { data: QrxGame; reload: () => void }) {
  const [open, setOpen] = useState(false);
  const s4 = data.s4;
  const waiting = data.cycles.find((c) => c.status === "AWAITING_USER");
  return (
    <div className="s4">
      <div className="s4__head">
        <div>
          <p className={`s4__level s4__level--${s4.level.toLowerCase()}`}>{S4_TEXT[s4.level]}</p>
          <p className="s4__text">
            {s4.level === "VALIDATED"
              ? `${s4.streak} ciclos correctos seguidos en este equipo.`
              : s4.level === "UNTESTED"
                ? `Suspende el juego, hiberna desde NOVA y reanúdalo. Con ${s4.required} ciclos correctos seguidos queda validado en este equipo.`
                : `${s4.streak} de ${s4.required} ciclos correctos seguidos${s4.failed ? `, ${s4.failed} ${s4.failed === 1 ? "fallido" : "fallidos"} en total` : ""}.`}
          </p>
        </div>
        <span className="s4__pips" role="img" aria-label={`${Math.min(s4.streak, s4.required)} de ${s4.required} ciclos seguidos`}>
          {Array.from({ length: s4.required }, (_, i) => (
            <span key={i} className={i < s4.streak ? "is-on" : undefined} />
          ))}
        </span>
      </div>
      {waiting && <CycleReview key={waiting.id} cycle={waiting} onDone={reload} />}
      {data.cycles.length > 0 && (
        <div className={`techdetails${open ? " is-open" : ""}`}>
          <button type="button" className="techdetails__toggle" aria-expanded={open} onClick={() => setOpen((v) => !v)} {...focusable("item", "s4:history")}>
            <ChevronDown size={18} aria-hidden />
            Ciclos registrados ({data.cycles.length})
          </button>
          {open && (
            <ol className="cycles">
              {data.cycles.map((c) => (
                <CycleRow key={c.id} c={c} />
              ))}
            </ol>
          )}
        </div>
      )}
    </div>
  );
}

function CycleRow({ c }: { c: S4Cycle }) {
  const d = c.data;
  const facts: string[] = [];
  if (d.pid_before != null) facts.push(d.pid_after != null ? (d.pid_before === d.pid_after ? `mismo proceso (${d.pid_before})` : `proceso ${d.pid_before} → ${d.pid_after}`) : `proceso ${d.pid_before}`);
  if (d.resume_ms != null) facts.push(`volvió en ${d.resume_ms < 1000 ? `${d.resume_ms} ms` : `${(d.resume_ms / 1000).toFixed(1)} s`}`);
  if (d.ram_before != null && d.ram_after != null) facts.push(`RAM ${bytes(d.ram_before)} → ${bytes(d.ram_after)}`);
  if (d.vram_before != null && d.vram_after != null) facts.push(`VRAM ${bytes(d.vram_before)} → ${bytes(d.vram_after)}`);
  if (d.concurrent && d.concurrent > 1) facts.push(`${d.concurrent} juegos a la vez`);
  return (
    <li className={`cycle cycle--${c.status.toLowerCase()}`}>
      <span className="cycle__mark" aria-hidden>
        {c.status === "PASSED" ? <Check size={15} /> : c.status === "FAILED" ? <X size={15} /> : <Moon size={14} />}
      </span>
      <div>
        <p className="cycle__title">
          {STATUS[c.status]} <time className="num">{new Date(c.at * 1000).toLocaleString("es", { dateStyle: "medium", timeStyle: "short" })}</time>
        </p>
        {d.failure && <p className="cycle__fail">{d.failure}</p>}
        {facts.length > 0 && <p className="cycle__facts num">{facts.join(", ")}.</p>}
        {d.health && <p className="cycle__facts">{HEALTH_TEXT[d.health]}</p>}
        {d.user?.note && <p className="cycle__facts">Tu nota: {d.user.note}</p>}
      </div>
    </li>
  );
}

type Answer = "yes" | "no" | "none";
const QUESTIONS = [
  { id: "image", label: "¿Se ve bien la imagen?" },
  { id: "audio", label: "¿Se oye el audio?" },
  { id: "input", label: "¿Responde al mando o al teclado?" },
] as const;

function CycleReview({ cycle, onDone }: { cycle: S4Cycle; onDone: () => void }) {
  const { run, notify } = useStore();
  const [a, setA] = useState<Record<(typeof QUESTIONS)[number]["id"], Answer>>({ image: "none", audio: "none", input: "none" });
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const ready = QUESTIONS.every((q) => a[q.id] !== "none");
  const save = async () => {
    setBusy(true);
    const r = await run(() =>
      request({ method: "s4_confirm", params: { cycle_id: cycle.id, image: a.image === "yes", audio: a.audio === "yes", input: a.input === "yes", note: note.trim() || null } }),
    );
    setBusy(false);
    if (r) {
      notify(QUESTIONS.every((q) => a[q.id] === "yes") ? "Ciclo correcto registrado." : "Fallo registrado. No se cuenta como compatible.", "ok");
      onDone();
    }
  };
  return (
    <div className="review">
      <p className="review__title">El juego volvió de la hibernación. ¿Funciona todo?</p>
      {QUESTIONS.map((q) => (
        <div key={q.id} className="review__row">
          <span>{q.label}</span>
          <Segmented<Answer>
            id={`review-${q.id}`}
            label={q.label}
            value={a[q.id]}
            options={[
              { v: "yes", label: "Sí" },
              { v: "no", label: "No" },
            ]}
            onChange={(v) => setA((x) => ({ ...x, [q.id]: v }))}
          />
        </div>
      ))}
      <label className="field">
        <span className="field__label">Nota (opcional)</span>
        <input className="input" value={note} maxLength={300} onChange={(e) => setNote(e.target.value)} placeholder="Qué viste o qué falló" {...focusable("field", "review:note")} />
      </label>
      <NavZone id="review-actions" axis="x" className="actions">
        <Button size="sm" variant="star" disabled={!ready || busy} busy={busy} onClick={() => void save()} focusKey="review:save">
          Guardar resultado
        </Button>
      </NavZone>
    </div>
  );
}
